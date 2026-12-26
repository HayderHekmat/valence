//! Roam: Saydo plugins (`.saydo/plugins/<id>/`) and the real-time shared board (`.saydo/board.json`).
//! Agents can create/collaborate on plugins (gated by human approval) and draw on the board live.

use crate::error::UiError;
use crate::live::LiveTurns;
use crate::state::sanitize_identifier;
use saydo_gemini::{ToolDescriptor, ToolSchema};
use saydo_sentinel::Sentinel;
use saydo_tools::{Tool, ToolError, ToolFuture, ToolOutput};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_PLUGIN_FILE_BYTES: usize = 512 * 1024;
const MAX_BOARD_ITEMS: usize = 2_000;

// ponytail: one process-wide lock per feature instead of per-cell lock maps; upgrade if many cells write concurrently.
fn roam_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

// ---------------------------------------------------------------------------
// Plugins
// ---------------------------------------------------------------------------

/// Metadata stored in `<cell>/.saydo/plugins/<id>/plugin.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginManifest {
    pub id: String,
    pub title: String,
    pub description: String,
    pub entry: String,
    /// Where the plugin mounts when enabled: `"panel"` (drawer/tab/window),
    /// `"widget"` (live dockable card over Saydo UI), or `"overlay"` (transparent pass-through layer).
    pub mount: String,
    pub created_by: String,
    pub collaborators: Vec<String>,
    /// Human approver must set this to `true` before the UI will serve/run the plugin.
    pub approved: bool,
    /// When `true` (and `approved`), the plugin stays mounted as an active extension in the Saydo UI.
    pub enabled: bool,
    pub updated_at_ms: u64,
}

impl Default for PluginManifest {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            description: String::new(),
            entry: "index.html".to_owned(),
            mount: "panel".to_owned(),
            created_by: "human".to_owned(),
            collaborators: Vec::new(),
            approved: false,
            enabled: false,
            updated_at_ms: 0,
        }
    }
}

fn normalize_mount(raw: Option<&str>) -> Option<String> {
    let m = raw?.trim().to_ascii_lowercase();
    match m.as_str() {
        "panel" | "widget" | "sidebar" | "overlay" => Some(m),
        _ => None,
    }
}

/// Validates a relative file path inside a plugin folder (no `..`, no absolute/prefix segments).
pub fn safe_plugin_rel_path(raw: &str) -> Result<PathBuf, UiError> {
    let trimmed = raw.trim().trim_start_matches('/');
    if trimmed.is_empty() || trimmed.len() > 200 || trimmed.contains('\\') {
        return Err(UiError::BadRequest(format!(
            "invalid plugin file path `{raw}`"
        )));
    }
    let rel = PathBuf::from(trimmed);
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => {}
            _ => {
                return Err(UiError::BadRequest(format!(
                    "plugin path `{raw}` must stay inside the plugin folder"
                )));
            }
        }
    }
    Ok(rel)
}

fn plugins_root(cell_dir: &Path) -> PathBuf {
    cell_dir.join(".saydo").join("plugins")
}

fn plugin_dir(cell_dir: &Path, id: &str) -> Result<PathBuf, UiError> {
    let clean = sanitize_identifier(id)?;
    Ok(plugins_root(cell_dir).join(clean))
}

/// Lists all valid plugins inside `<cell>/.saydo/plugins/`.
/// On a Cell's first load (no `.seeded` marker), seeds built-in starter examples
/// (`codeburn` and `snow-overlay`) so they are immediately available to inspect or enable.
pub fn load_plugins(cell_dir: &Path) -> Result<Vec<PluginManifest>, UiError> {
    let root = plugins_root(cell_dir);
    if !root.join(".seeded").exists() {
        let _ = seed_builtin_plugins(cell_dir, false);
    }
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let manifest_path = entry.path().join("plugin.json");
        if !manifest_path.is_file() {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&manifest_path)
            && let Ok(mut manifest) =
                serde_json::from_str::<PluginManifest>(saydo_core::strip_utf8_bom(&raw))
        {
            if manifest.id.is_empty() {
                manifest.id = entry.file_name().to_string_lossy().into_owned();
            }
            if manifest.entry.trim().is_empty() {
                manifest.entry = "index.html".to_owned();
            }
            if normalize_mount(Some(&manifest.mount)).is_none() {
                manifest.mount = "panel".to_owned();
            }
            if !manifest.approved {
                manifest.enabled = false;
            }
            // One-time upgrade for the built-in CodeBurn starter so it docks in the right sidebar.
            if manifest.id == "codeburn"
                && manifest.created_by == "saydo"
                && manifest.mount == "widget"
            {
                manifest.mount = "sidebar".to_owned();
                let _ = std::fs::write(
                    &manifest_path,
                    serde_json::to_string_pretty(&manifest).unwrap_or_default(),
                );
            }
            out.push(manifest);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Seeds built-in starter example plugins (`codeburn`, `proxywatch`, `snow-overlay`)
/// without overwriting any plugin folder that already exists.
pub fn seed_builtin_plugins(cell_dir: &Path, force: bool) -> Result<usize, UiError> {
    let _guard = roam_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = plugins_root(cell_dir);
    let marker = root.join(".seeded");
    if !force && marker.exists() {
        return Ok(0);
    }
    std::fs::create_dir_all(&root)?;
    let mut added = 0usize;

    let builtins: [(&str, &str, &str, &str, &str); 4] = [
        (
            "codeburn",
            "CodeBurn",
            "Live itemized AI bill & token tracker read from Saydo's real EventLedger (/api/ledger).",
            "sidebar",
            CODEBURN_PLUGIN_HTML,
        ),
        (
            "proxywatch",
            "ProxyWatch",
            "Live PASS / WARN / FLAG / BLOCK verdict histogram and call feed read from /api/ledger.",
            "sidebar",
            PROXYWATCH_PLUGIN_HTML,
        ),
        (
            "snow-overlay",
            "Snow Overlay",
            "Real transparent snowfall extension drawn directly over the live Saydo UI.",
            "overlay",
            SNOW_OVERLAY_PLUGIN_HTML,
        ),
        (
            "ui-canvas",
            "UI Canvas",
            "Interactive DOM mockup inspector: select, edit text, restyle, switch desktop/mobile viewports, and export structured .edits.json patches for Coder.",
            "panel",
            UI_CANVAS_PLUGIN_HTML,
        ),
    ];

    for (id, title, description, mount, html) in builtins {
        let dir = root.join(id);
        if dir.exists() {
            continue;
        }
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("index.html"), html)?;
        let manifest = PluginManifest {
            id: id.to_owned(),
            title: title.to_owned(),
            description: description.to_owned(),
            entry: "index.html".to_owned(),
            mount: mount.to_owned(),
            created_by: "saydo".to_owned(),
            collaborators: vec!["saydo".to_owned()],
            approved: true,
            enabled: false,
            updated_at_ms: now_ms(),
        };
        std::fs::write(
            dir.join("plugin.json"),
            serde_json::to_string_pretty(&manifest)?,
        )?;
        added += 1;
    }
    std::fs::write(marker, "1")?;
    Ok(added)
}

/// Loads one plugin manifest by id.
pub fn load_plugin(cell_dir: &Path, id: &str) -> Result<PluginManifest, UiError> {
    let dir = plugin_dir(cell_dir, id)?;
    let path = dir.join("plugin.json");
    if !path.is_file() {
        return Err(UiError::NotFound(format!("plugin `{id}` not found")));
    }
    let raw = std::fs::read_to_string(path)?;
    let mut m: PluginManifest = serde_json::from_str(saydo_core::strip_utf8_bom(&raw))?;
    if m.id.is_empty() {
        m.id = sanitize_identifier(id)?;
    }
    Ok(m)
}

/// Creates or updates a plugin manifest and optional files.
#[allow(clippy::too_many_arguments)]
pub fn save_plugin(
    cell_dir: &Path,
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
    entry: Option<&str>,
    mount: Option<&str>,
    files: &HashMap<String, String>,
    actor: &str,
    approved: bool,
) -> Result<PluginManifest, UiError> {
    let _guard = roam_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let clean_id = sanitize_identifier(id)?;
    let dir = plugins_root(cell_dir).join(&clean_id);
    std::fs::create_dir_all(&dir)?;

    let mut manifest = load_plugin(cell_dir, &clean_id).unwrap_or_else(|_| PluginManifest {
        id: clean_id.clone(),
        title: title.unwrap_or(&clean_id).trim().to_owned(),
        description: description.unwrap_or("").trim().to_owned(),
        entry: "index.html".to_owned(),
        mount: normalize_mount(mount).unwrap_or_else(|| "panel".to_owned()),
        created_by: actor.to_owned(),
        collaborators: vec![actor.to_owned()],
        approved,
        enabled: false,
        updated_at_ms: now_ms(),
    });

    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        manifest.title = t.to_owned();
    }
    if let Some(d) = description {
        manifest.description = d.trim().to_owned();
    }
    if let Some(e) = entry.map(str::trim).filter(|s| !s.is_empty()) {
        let rel = safe_plugin_rel_path(e)?;
        manifest.entry = rel.to_string_lossy().replace('\\', "/");
    }
    if let Some(m) = normalize_mount(mount) {
        manifest.mount = m;
    }
    if !manifest.collaborators.iter().any(|c| c == actor) {
        manifest.collaborators.push(actor.to_owned());
    }
    manifest.approved = approved;
    if !approved {
        manifest.enabled = false;
    }
    manifest.updated_at_ms = now_ms();

    // Validate all files before writing any of them so a bad entry never leaves partial writes.
    let mut validated: Vec<(PathBuf, &str)> = Vec::with_capacity(files.len());
    for (rel_str, content) in files {
        if content.len() > MAX_PLUGIN_FILE_BYTES {
            return Err(UiError::BadRequest(format!(
                "plugin file `{rel_str}` exceeds {MAX_PLUGIN_FILE_BYTES} bytes"
            )));
        }
        let rel = safe_plugin_rel_path(rel_str)?;
        if rel
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("plugin.json"))
            && rel.components().count() == 1
        {
            return Err(UiError::BadRequest(
                "plugin.json is managed by Saydo and cannot be overwritten directly".to_owned(),
            ));
        }
        validated.push((dir.join(&rel), content.as_str()));
    }
    let entry_path = dir.join(safe_plugin_rel_path(&manifest.entry)?);

    for (target, content) in validated {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, content)?;
    }

    if !entry_path.exists() {
        let escape_html = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&#39;")
        };
        let default_html = format!(
            "<!doctype html><html><body style=\"font-family:system-ui;background:#0b0d12;color:#e5e7eb;padding:16px\"><h2>{}</h2><p>{}</p></body></html>",
            escape_html(&manifest.title),
            escape_html(&manifest.description),
        );
        std::fs::write(entry_path, default_html)?;
    }

    std::fs::write(
        dir.join("plugin.json"),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    Ok(manifest)
}

/// Sets human approval status for a plugin (revoking also disables it).
pub fn set_plugin_approved(
    cell_dir: &Path,
    id: &str,
    approved: bool,
) -> Result<PluginManifest, UiError> {
    let _guard = roam_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut manifest = load_plugin(cell_dir, id)?;
    manifest.approved = approved;
    if !approved {
        manifest.enabled = false;
    }
    manifest.updated_at_ms = now_ms();
    let dir = plugin_dir(cell_dir, &manifest.id)?;
    std::fs::write(
        dir.join("plugin.json"),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    Ok(manifest)
}

/// Enables or disables an approved plugin as a live extension in the Saydo UI.
pub fn set_plugin_enabled(
    cell_dir: &Path,
    id: &str,
    enabled: bool,
) -> Result<PluginManifest, UiError> {
    let _guard = roam_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut manifest = load_plugin(cell_dir, id)?;
    if enabled && !manifest.approved {
        return Err(UiError::BadRequest(format!(
            "plugin `{id}` must be approved by a human before enabling"
        )));
    }
    manifest.enabled = enabled;
    manifest.updated_at_ms = now_ms();
    let dir = plugin_dir(cell_dir, &manifest.id)?;
    std::fs::write(
        dir.join("plugin.json"),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    Ok(manifest)
}

/// Reads all text files in `<cell>/.saydo/plugins/<id>/` (excluding `plugin.json`) for Library snapshots.
pub fn load_plugin_files(cell_dir: &Path, id: &str) -> Result<HashMap<String, String>, UiError> {
    let dir = plugin_dir(cell_dir, id)?;
    if !dir.is_dir() {
        return Err(UiError::NotFound(format!("plugin `{id}` not found")));
    }
    let mut files = HashMap::new();
    fn walk(base: &Path, cur: &Path, out: &mut HashMap<String, String>) -> Result<(), UiError> {
        for entry in std::fs::read_dir(cur)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out)?;
                continue;
            }
            if path.file_name().and_then(|n| n.to_str()) == Some("plugin.json") {
                continue;
            }
            if let Ok(rel) = path.strip_prefix(base)
                && let Ok(text) = std::fs::read_to_string(&path)
                && text.len() <= MAX_PLUGIN_FILE_BYTES
            {
                out.insert(rel.to_string_lossy().replace('\\', "/"), text);
            }
        }
        Ok(())
    }
    walk(&dir, &dir, &mut files)?;
    Ok(files)
}

/// Deletes a plugin folder.
pub fn delete_plugin(cell_dir: &Path, id: &str) -> Result<(), UiError> {
    let _guard = roam_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = plugin_dir(cell_dir, id)?;
    if !dir.exists() {
        return Err(UiError::NotFound(format!("plugin `{id}` not found")));
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// Reads a static file from an approved plugin (for the UI iframe).
pub fn read_approved_plugin_file(
    cell_dir: &Path,
    id: &str,
    rel_path: &str,
) -> Result<(Vec<u8>, &'static str), UiError> {
    let manifest = load_plugin(cell_dir, id)?;
    if !manifest.approved {
        return Err(UiError::BadRequest(format!(
            "plugin `{id}` is waiting for human approval"
        )));
    }
    let rel = safe_plugin_rel_path(if rel_path.trim().is_empty() {
        &manifest.entry
    } else {
        rel_path
    })?;
    let target = plugin_dir(cell_dir, &manifest.id)?.join(&rel);
    if !target.is_file() {
        return Err(UiError::NotFound(format!(
            "plugin file `{}` not found",
            rel.display()
        )));
    }
    let bytes = std::fs::read(&target)?;
    let mime = match target
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        _ => "text/plain; charset=utf-8",
    };
    Ok((bytes, mime))
}

/// Agent tool (`plugins`) so any agent can create or collaborate on Saydo plugins.
/// Agent-authored plugins always start unapproved (`approved: false`) until the human approves.
#[derive(Debug, Clone)]
pub struct PluginsTool {
    cell_dir: PathBuf,
    actor: Option<String>,
    live: Option<LiveTurns>,
}

impl PluginsTool {
    #[must_use]
    pub fn new(
        cell_dir: impl Into<PathBuf>,
        actor: Option<String>,
        live: Option<LiveTurns>,
    ) -> Self {
        Self {
            cell_dir: cell_dir.into(),
            actor,
            live,
        }
    }

    fn err(reason: impl Into<String>) -> ToolError {
        ToolError::InvalidArgs {
            tool: "plugins".to_owned(),
            reason: reason.into(),
        }
    }

    fn map_err(err: UiError) -> ToolError {
        match err {
            UiError::BadRequest(m) | UiError::NotFound(m) => Self::err(m),
            UiError::Io(e) => ToolError::Io(e),
            UiError::Json(e) => ToolError::Json(e),
            other => ToolError::Io(std::io::Error::other(other.to_string())),
        }
    }
}

impl Tool for PluginsTool {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "plugins".to_owned(),
            summary: "List, read, create, or collaborate on Saydo plugins inside `.saydo/plugins/<id>/` (human approval required to run).".to_owned(),
            actions: vec![
                "list".to_owned(),
                "read".to_owned(),
                "create".to_owned(),
                "write_file".to_owned(),
                "delete".to_owned(),
            ],
        }
    }

    fn schema(&self) -> ToolSchema {
        ToolSchema {
            name: "plugins".to_owned(),
            description: "List, read, create, or collaborate on real Saydo plugins/extensions inside `.saydo/plugins/<id>/`. Plugins run against the REAL Saydo UI and live HTTP APIs (GET /api/ledger, GET /api/state, GET /api/agents, GET /api/models, GET /api/board) — never simulate fake chat boxes or hardcode fake metrics. Set `mount`: `sidebar` for docked right-hand panels/dashboards (e.g. cost trackers like CodeBurn), `widget` for compact floating corner cards, `overlay` for transparent pass-through visual effects over the real Saydo UI (use `background: transparent` and avoid `<meta name=\"color-scheme\" content=\"dark light\">`, which causes an opaque backdrop in Chromium dark mode), or `panel` for standalone apps/reports that also open in a tab/window. Human approval is required before a plugin runs or can be enabled.".to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "read", "create", "write_file", "delete"],
                        "description": "Operation to perform."
                    },
                    "id": { "type": "string", "description": "Plugin slug id (e.g. `pomodoro`, `codeburn`, `snow-overlay`)." },
                    "title": { "type": "string", "description": "Display title for `create`." },
                    "description": { "type": "string", "description": "Short summary for `create`." },
                    "mount": {
                        "type": "string",
                        "enum": ["panel", "widget", "sidebar", "overlay"],
                        "description": "Extension mount target in the real Saydo UI (`panel` default, `sidebar` docked right panel, `widget` floating live card, `overlay` transparent full-UI layer)."
                    },
                    "entry": { "type": "string", "description": "Entry HTML file (default `index.html`)." },
                    "path": { "type": "string", "description": "Relative file path inside the plugin for `read` or `write_file`." },
                    "content": { "type": "string", "description": "File content for `create` (entry file) or `write_file`." }
                },
                "required": ["action"]
            }),
        }
    }

    fn execute<'a>(&'a self, args: Value, sentinel: &'a Sentinel) -> ToolFuture<'a> {
        Box::pin(async move {
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| Self::err("missing required string field `action`"))?;
            let actor_owned = saydo_tools::current_tool_actor()
                .or_else(|| self.actor.clone())
                .unwrap_or_else(|| "agent".to_owned());
            let actor = actor_owned.as_str();

            match action {
                "list" => {
                    let plugins = load_plugins(&self.cell_dir).map_err(Self::map_err)?;
                    if plugins.is_empty() {
                        return Ok(ToolOutput::ok("No plugins installed in this Cell."));
                    }
                    let lines: Vec<String> = plugins
                        .iter()
                        .map(|p| {
                            let status = if !p.approved {
                                "pending approval"
                            } else if p.enabled {
                                "approved, enabled"
                            } else {
                                "approved, disabled"
                            };
                            format!(
                                "- {} ({}) [{}, mount={}] by {} (collaborators: {}): {}",
                                p.id,
                                p.title,
                                status,
                                p.mount,
                                p.created_by,
                                p.collaborators.join(", "),
                                p.description
                            )
                        })
                        .collect();
                    Ok(ToolOutput::ok(lines.join("\n")))
                }
                "read" => {
                    let id = args
                        .get("id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| Self::err("`read` requires `id`"))?;
                    let manifest = load_plugin(&self.cell_dir, id).map_err(Self::map_err)?;
                    let rel = safe_plugin_rel_path(
                        args.get("path")
                            .and_then(Value::as_str)
                            .unwrap_or(&manifest.entry),
                    )
                    .map_err(Self::map_err)?;
                    let target = plugin_dir(&self.cell_dir, &manifest.id)
                        .map_err(Self::map_err)?
                        .join(&rel);
                    let content = std::fs::read_to_string(&target).unwrap_or_default();
                    Ok(ToolOutput::ok(format!(
                        "Plugin `{}` ({}, approved={})\nCollaborators: {}\nFile `{}`:\n{}",
                        manifest.id,
                        manifest.title,
                        manifest.approved,
                        manifest.collaborators.join(", "),
                        rel.display(),
                        content
                    )))
                }
                "create" | "write_file" => {
                    if sentinel.is_read_only() {
                        return Ok(ToolOutput::err(
                            "read-only mode (plan mode or advisor): cannot modify plugins",
                        ));
                    }
                    let id = args
                        .get("id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| Self::err("`id` is required"))?;
                    let mut files = HashMap::new();
                    let entry = args.get("entry").and_then(Value::as_str);
                    if let Some(content) = args.get("content").and_then(Value::as_str) {
                        let path = args
                            .get("path")
                            .and_then(Value::as_str)
                            .or(entry)
                            .unwrap_or("index.html");
                        files.insert(path.to_owned(), content.to_owned());
                    }
                    let manifest = save_plugin(
                        &self.cell_dir,
                        id,
                        args.get("title").and_then(Value::as_str),
                        args.get("description").and_then(Value::as_str),
                        entry,
                        args.get("mount").and_then(Value::as_str),
                        &files,
                        actor,
                        false,
                    )
                    .map_err(Self::map_err)?;
                    if let Some(live) = &self.live {
                        live.plugins_updated(&self.cell_dir, &manifest.id);
                    }
                    Ok(ToolOutput::ok(format!(
                        "Saved plugin `{}` (collaborators: {}). Waiting for human approval in Roam.",
                        manifest.id,
                        manifest.collaborators.join(", ")
                    )))
                }
                "delete" => {
                    if sentinel.is_read_only() {
                        return Ok(ToolOutput::err(
                            "read-only mode (plan mode or advisor): cannot delete plugins",
                        ));
                    }
                    let id = args
                        .get("id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| Self::err("`delete` requires `id`"))?;
                    delete_plugin(&self.cell_dir, id).map_err(Self::map_err)?;
                    if let Some(live) = &self.live {
                        live.plugins_updated(&self.cell_dir, id);
                    }
                    Ok(ToolOutput::ok(format!("Deleted plugin `{id}`.")))
                }
                other => Err(Self::err(format!("unsupported action `{other}`"))),
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Shared Board (Scribl / Excalidraw style)
// ---------------------------------------------------------------------------

/// One drawable item on the shared board (freehand stroke, circle, rect, arrow, or text).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardItem {
    pub id: String,
    /// `"stroke" | "circle" | "rect" | "arrow" | "text"`
    pub kind: String,
    pub author: String,
    pub color: String,
    pub width: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Default for BoardItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: "stroke".to_owned(),
            author: "human".to_owned(),
            color: "#f8fafc".to_owned(),
            width: 3.0,
            points: Vec::new(),
            x: None,
            y: None,
            x2: None,
            y2: None,
            r: None,
            w: None,
            h: None,
            text: None,
        }
    }
}

/// Persisted shared whiteboard state at `<cell>/.saydo/board.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardState {
    pub version: u64,
    pub title: String,
    pub items: Vec<BoardItem>,
}

impl Default for BoardState {
    fn default() -> Self {
        Self {
            version: 0,
            title: "Shared Board".to_owned(),
            items: Vec::new(),
        }
    }
}

fn board_path(cell_dir: &Path) -> PathBuf {
    cell_dir.join(".saydo").join("board.json")
}

/// Reads `<cell>/.saydo/board.json`, returning an empty board if absent.
pub fn load_board(cell_dir: &Path) -> Result<BoardState, UiError> {
    let path = board_path(cell_dir);
    if !path.is_file() {
        return Ok(BoardState::default());
    }
    let raw = std::fs::read_to_string(path)?;
    Ok(serde_json::from_str(saydo_core::strip_utf8_bom(&raw)).unwrap_or_default())
}

fn save_board_unlocked(cell_dir: &Path, board: &BoardState) -> Result<(), UiError> {
    let path = board_path(cell_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(board)?)?;
    Ok(())
}

/// Appends items to the shared board, stamping missing ids/authors and bumping `version`.
pub fn append_board_items(
    cell_dir: &Path,
    mut new_items: Vec<BoardItem>,
    default_author: &str,
) -> Result<BoardState, UiError> {
    let _guard = roam_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut board = load_board(cell_dir)?;
    let stamp = now_ms();
    for (idx, item) in new_items.iter_mut().enumerate() {
        if item.id.trim().is_empty() {
            item.id = format!("b-{stamp}-{}", board.items.len() + idx + 1);
        }
        if item.author.trim().is_empty() {
            item.author = default_author.to_owned();
        }
        if item.color.trim().is_empty() {
            item.color = "#f8fafc".to_owned();
        }
        if item.width <= 0.0 || !item.width.is_finite() {
            item.width = 3.0;
        }
    }
    board.items.extend(new_items);
    if board.items.len() > MAX_BOARD_ITEMS {
        let excess = board.items.len() - MAX_BOARD_ITEMS;
        board.items.drain(0..excess);
    }
    board.version = board.version.saturating_add(1);
    save_board_unlocked(cell_dir, &board)?;
    Ok(board)
}

/// Replaces or clears the shared board (used for undo, erase, clear, or import).
pub fn replace_board(
    cell_dir: &Path,
    items: Vec<BoardItem>,
    title: Option<String>,
) -> Result<BoardState, UiError> {
    let _guard = roam_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut board = load_board(cell_dir)?;
    board.items = items.into_iter().take(MAX_BOARD_ITEMS).collect();
    if let Some(t) = title.filter(|s| !s.trim().is_empty()) {
        board.title = t.trim().to_owned();
    }
    board.version = board.version.saturating_add(1);
    save_board_unlocked(cell_dir, &board)?;
    Ok(board)
}

/// Agent tool (`board`) so multiple agents can read and draw on the shared board in real time.
#[derive(Debug, Clone)]
pub struct BoardTool {
    cell_dir: PathBuf,
    actor: Option<String>,
    live: Option<LiveTurns>,
}

impl BoardTool {
    #[must_use]
    pub fn new(
        cell_dir: impl Into<PathBuf>,
        actor: Option<String>,
        live: Option<LiveTurns>,
    ) -> Self {
        Self {
            cell_dir: cell_dir.into(),
            actor,
            live,
        }
    }

    fn err(reason: impl Into<String>) -> ToolError {
        ToolError::InvalidArgs {
            tool: "board".to_owned(),
            reason: reason.into(),
        }
    }

    fn map_err(err: UiError) -> ToolError {
        match err {
            UiError::BadRequest(m) | UiError::NotFound(m) => Self::err(m),
            UiError::Io(e) => ToolError::Io(e),
            UiError::Json(e) => ToolError::Json(e),
            other => ToolError::Io(std::io::Error::other(other.to_string())),
        }
    }
}

impl Tool for BoardTool {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "board".to_owned(),
            summary: "Read or draw on the real-time shared whiteboard (stroke, circle, rect, arrow, text).".to_owned(),
            actions: vec!["read".to_owned(), "draw".to_owned(), "clear".to_owned()],
        }
    }

    fn schema(&self) -> ToolSchema {
        ToolSchema {
            name: "board".to_owned(),
            description: "Read or draw on the real-time shared whiteboard (canvas ~1000x600). Supports freehand `stroke`, `circle`, `rect`, `arrow`, and `text` items so humans and multiple agents can sketch diagrams together live.".to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["read", "draw", "clear"],
                        "description": "Board action."
                    },
                    "items": {
                        "type": "array",
                        "description": "Items to draw for `draw`. Each item: { kind: 'circle'|'rect'|'arrow'|'text'|'stroke', x, y, x2, y2, r, w, h, text, points, color, width }.",
                        "items": { "type": "object" }
                    }
                },
                "required": ["action"]
            }),
        }
    }

    fn execute<'a>(&'a self, args: Value, sentinel: &'a Sentinel) -> ToolFuture<'a> {
        Box::pin(async move {
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| Self::err("missing required string field `action`"))?;
            let actor_owned = saydo_tools::current_tool_actor()
                .or_else(|| self.actor.clone())
                .unwrap_or_else(|| "agent".to_owned());
            let actor = actor_owned.as_str();

            match action {
                "read" => {
                    let board = load_board(&self.cell_dir).map_err(Self::map_err)?;
                    Ok(ToolOutput::ok(
                        serde_json::to_string_pretty(&board).unwrap_or_default(),
                    ))
                }
                "draw" => {
                    if sentinel.is_read_only() {
                        return Ok(ToolOutput::err(
                            "read-only mode (plan mode or advisor): cannot draw on the shared board; use `read` and give feedback in text",
                        ));
                    }
                    let raw_items = args
                        .get("items")
                        .cloned()
                        .ok_or_else(|| Self::err("`draw` requires an `items` array"))?;
                    let mut items: Vec<BoardItem> = serde_json::from_value(raw_items)
                        .map_err(|e| Self::err(format!("invalid `items`: {e}")))?;
                    if items.is_empty() {
                        return Err(Self::err("`items` must not be empty"));
                    }
                    for item in &mut items {
                        item.author = actor.to_owned();
                    }
                    let count = items.len();
                    let board =
                        append_board_items(&self.cell_dir, items, actor).map_err(Self::map_err)?;
                    if let Some(live) = &self.live {
                        live.board_updated(&self.cell_dir, board.version, actor);
                    }
                    Ok(ToolOutput::ok(format!(
                        "Drew {count} item(s) on the shared board as `{actor}` (version {}, total items {}).",
                        board.version,
                        board.items.len()
                    )))
                }
                "clear" => {
                    if sentinel.is_read_only() {
                        return Ok(ToolOutput::err(
                            "read-only mode (plan mode or advisor): cannot clear the shared board",
                        ));
                    }
                    let board =
                        replace_board(&self.cell_dir, Vec::new(), None).map_err(Self::map_err)?;
                    if let Some(live) = &self.live {
                        live.board_updated(&self.cell_dir, board.version, actor);
                    }
                    Ok(ToolOutput::ok(format!(
                        "Cleared the shared board (version {}).",
                        board.version
                    )))
                }
                other => Err(Self::err(format!("unsupported action `{other}`"))),
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Built-in Starter Example Plugins (real Saydo APIs & real transparent overlay)
// ---------------------------------------------------------------------------

pub(crate) const CODEBURN_PLUGIN_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>CodeBurn — Your AI Bill, Itemized</title>
<style>
  :root { --bg:#141416; --card:#1c1d21; --line:#2a2c33; --muted:#9ca3af; --text:#f3f4f6; --blue:#4f7cff; --blue-dim:#2c427e; }
  * { box-sizing: border-box; margin: 0; padding: 0; }
  body { background: var(--bg); color: var(--text); font: 12px/1.4 system-ui, -apple-system, sans-serif; padding: 14px; }
  .wrap { max-width: 720px; margin: 0 auto; display: flex; flex-direction: column; gap: 12px; }
  .head { display: flex; justify-content: space-between; align-items: flex-start; }
  .brand { font-size: 15px; font-weight: 700; color: #f5b942; letter-spacing: 0.01em; }
  .sub { font-size: 11px; color: var(--muted); }
  .dot { width: 10px; height: 10px; border-radius: 50%; background: var(--blue); margin-top: 4px; }
  .providers { display: flex; gap: 6px; flex-wrap: wrap; }
  .pill { background: var(--card); border: 1px solid var(--line); color: var(--text); border-radius: 8px; padding: 6px 10px; font-weight: 600; cursor: pointer; font-size: 11px; }
  .pill.active { background: var(--blue); border-color: #6b91ff; color: #fff; }
  .hero { display: flex; justify-content: space-between; align-items: flex-end; gap: 10px; }
  .hero-date { font-size: 11px; color: #93c5fd; margin-bottom: 2px; }
  .hero-cost { font-size: 32px; font-weight: 800; color: var(--blue); letter-spacing: -0.02em; line-height: 1.1; }
  .hero-meta { text-align: right; color: var(--muted); font-size: 11px; }
  .seg { display: grid; grid-template-columns: repeat(6, 1fr); gap: 3px; background: var(--card); border: 1px solid var(--line); border-radius: 8px; padding: 3px; }
  .seg button { border: 0; background: transparent; color: var(--muted); padding: 5px 4px; border-radius: 6px; font-size: 11px; font-weight: 600; cursor: pointer; }
  .seg button.active { background: #2c2f38; color: var(--text); }
  .tabs { display: flex; gap: 4px; }
  .tabs button { flex: 1; border: 1px solid var(--line); background: var(--card); color: var(--muted); border-radius: 7px; padding: 5px 6px; font-size: 11px; font-weight: 600; cursor: pointer; }
  .tabs button.active { background: var(--blue); border-color: #6b91ff; color: #fff; }
  .chart-head { display: flex; justify-content: space-between; align-items: baseline; }
  .tok-big { font-size: 19px; font-weight: 700; }
  .bars { display: flex; align-items: flex-end; gap: 4px; height: 96px; padding: 10px 2px 0; border-bottom: 1px dashed #323642; }
  .bar { flex: 1; background: var(--blue); border-radius: 3px 3px 0 0; min-height: 3px; opacity: 0.85; position: relative; }
  .bar.zero { background: #262932; opacity: 1; min-height: 2px; }
  .bar.today { background: #6b91ff; opacity: 1; }
  .bar:hover { opacity: 1; filter: brightness(1.15); }
  .stats { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; font-size: 11px; }
  .stats span { color: var(--muted); display: block; font-size: 10px; }
  .stats strong { font-size: 12px; }
  .list { display: flex; flex-direction: column; gap: 6px; }
  .row { display: grid; grid-template-columns: 70px 1fr 64px 44px; align-items: center; gap: 8px; font-size: 11px; }
  .track { height: 6px; background: #252831; border-radius: 99px; overflow: hidden; }
  .fill { height: 100%; background: var(--blue); border-radius: 99px; }
  .name { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .num { text-align: right; color: var(--muted); font-variant-numeric: tabular-nums; }
  .num.cost { color: var(--text); font-weight: 600; }
  .empty { color: var(--muted); text-align: center; padding: 18px 8px; border: 1px dashed var(--line); border-radius: 8px; }
  .foot { display: flex; justify-content: space-between; gap: 6px; border-top: 1px solid var(--line); padding-top: 10px; flex-wrap: wrap; }
  .fbtn { background: var(--card); border: 1px solid var(--line); color: var(--text); border-radius: 7px; padding: 5px 9px; font-size: 11px; cursor: pointer; font-weight: 600; }
  .fbtn.primary { background: var(--blue); border-color: #6b91ff; color: #fff; }
</style>
</head>
<body>
<div class="wrap">
  <div class="head">
    <div>
      <div class="brand">CodeBurn</div>
      <div class="sub">Your AI Bill, Itemized · Live from Saydo Ledger</div>
    </div>
    <span class="dot" title="Live data"></span>
  </div>
  <div class="providers" id="providers"></div>
  <div class="hero">
    <div>
      <div class="hero-date" id="hero-date">Today</div>
      <div class="hero-cost" id="hero-cost">$0.00</div>
    </div>
    <div class="hero-meta"><div id="hero-calls">0 calls</div><div id="hero-sessions">0 tasks</div></div>
  </div>
  <div class="seg" id="ranges">
    <button data-r="1" class="active">Today</button>
    <button data-r="7">7D</button>
    <button data-r="30">30D</button>
    <button data-r="month">Month</button>
    <button data-r="180">6M</button>
    <button data-r="all">Life</button>
  </div>
  <div class="tabs" id="views">
    <button data-v="actors" class="active">Agents</button>
    <button data-v="models">Models</button>
    <button data-v="providers">Providers</button>
  </div>
  <div>
    <div class="chart-head">
      <div class="sub" id="chart-label">Last 14 days</div>
      <div class="tok-big" id="tok-total">0 tok</div>
    </div>
    <div class="bars" id="bars"></div>
  </div>
  <div class="stats">
    <div><span>Avg / day</span><strong id="st-avg">0 tok</strong></div>
    <div><span>Peak</span><strong id="st-peak">0 tok</strong></div>
    <div><span>Yesterday</span><strong id="st-yest">0 tok</strong></div>
  </div>
  <div class="list" id="breakdown"></div>
  <div class="foot">
    <div style="display:flex;gap:6px">
      <button class="fbtn" id="refresh-btn">Refresh</button>
      <button class="fbtn" id="export-btn">Export CSV</button>
    </div>
    <button class="fbtn primary" id="popout-btn">Open Full Report</button>
  </div>
</div>
<script>
const RATES = {
  hydrogen: { in: 0.25, cached: 0.0125, out: 1.0 },
  carbon: { in: 1.25, cached: 0.0625, out: 5.0 },
  neon: { in: 2.5, cached: 0.125, out: 12.0 }
};
let rawEntries = [];
let range = "1";
let view = "actors";
let providerFilter = "all";

const fmtUsd = (v) => "$" + (v < 0.01 && v > 0 ? v.toFixed(4) : v.toFixed(2));
const fmtTok = (n) => n >= 1e6 ? (n / 1e6).toFixed(1) + "M tok" : n >= 1e3 ? (n / 1e3).toFixed(1) + "K tok" : n + " tok";
const dayKey = (d) => d.getFullYear() + "-" + String(d.getMonth()+1).padStart(2,"0") + "-" + String(d.getDate()).padStart(2,"0");

function calcCall(e) {
  const p = e.payload || {};
  const u = p.usage || {};
  const inp = Number(u.input_tokens || 0);
  const cached = Math.min(Number(u.cached_input_tokens || 0), inp);
  const out = Number(u.output_tokens || 0) + Number(u.thinking_tokens || 0);
  const totalTok = inp + out;
  const tier = String(p.tier || "hydrogen").toLowerCase();
  const r = RATES[tier] || RATES.hydrogen;
  const cost = typeof p.total_cost_usd === "number"
    ? p.total_cost_usd
    : ((inp - cached) / 1e6) * r.in + (cached / 1e6) * r.cached + (out / 1e6) * r.out;
  const provider = String(p.provider || (String(p.model_id || "").includes("/") ? String(p.model_id).split("/")[0] : tier));
  return { ts: new Date(e.timestamp), actor: e.actor || "agent", model: p.model_id || tier, provider, totalTok, cost };
}

function inRange(ts, r) {
  const now = new Date();
  if (r === "all") return true;
  if (r === "month") return ts.getFullYear() === now.getFullYear() && ts.getMonth() === now.getMonth();
  const days = Number(r);
  const start = new Date(now);
  start.setHours(0, 0, 0, 0);
  start.setDate(start.getDate() - (days - 1));
  return ts >= start;
}

function render() {
  const calls = rawEntries.filter((e) => e.kind === "model_called").map(calcCall);
  const taskStarts = rawEntries.filter((e) => e.kind === "task_started");

  const provTotals = new Map();
  let grand = 0;
  for (const c of calls) {
    grand += c.cost;
    provTotals.set(c.provider, (provTotals.get(c.provider) || 0) + c.cost);
  }
  const provEl = document.getElementById("providers");
  provEl.innerHTML = [`<button class="pill ${providerFilter==="all"?"active":""}" data-p="all">All ${fmtUsd(grand)}</button>`]
    .concat([...provTotals.entries()].sort((a,b)=>b[1]-a[1]).slice(0,5).map(([k,v]) =>
      `<button class="pill ${providerFilter===k?"active":""}" data-p="${k.replace(/"/g,"")}">${k} ${fmtUsd(v)}</button>`
    )).join("");

  const scoped = calls.filter((c) => inRange(c.ts, range) && (providerFilter === "all" || c.provider === providerFilter));
  const totalCost = scoped.reduce((s,c)=>s+c.cost, 0);
  const totalTok = scoped.reduce((s,c)=>s+c.totalTok, 0);
  const tasksCount = taskStarts.filter((e)=>inRange(new Date(e.timestamp), range)).length;

  const labelMap = { "1": "Today · " + new Date().toDateString(), "7": "Last 7 Days", "30": "Last 30 Days", "month": "This Month", "180": "Last 6 Months", "all": "Lifetime" };
  document.getElementById("hero-date").textContent = labelMap[range] || "Range";
  document.getElementById("hero-cost").textContent = fmtUsd(totalCost);
  document.getElementById("hero-calls").textContent = scoped.length + " calls";
  document.getElementById("hero-sessions").textContent = tasksCount + " tasks";
  document.getElementById("tok-total").textContent = fmtTok(totalTok);

  const days = [];
  const today = new Date(); today.setHours(0,0,0,0);
  for (let i = 13; i >= 0; i--) {
    const d = new Date(today); d.setDate(d.getDate() - i);
    days.push({ key: dayKey(d), tok: 0, isToday: i === 0 });
  }
  const dayMap = new Map(days.map((d)=>[d.key, d]));
  for (const c of calls) {
    if (providerFilter !== "all" && c.provider !== providerFilter) continue;
    const slot = dayMap.get(dayKey(c.ts));
    if (slot) slot.tok += c.totalTok;
  }
  const maxTok = Math.max(1, ...days.map((d)=>d.tok));
  document.getElementById("bars").innerHTML = days.map((d) => {
    const h = d.tok ? Math.max(6, Math.round((d.tok / maxTok) * 86)) : 2;
    return `<div class="bar ${d.tok?"":"zero"} ${d.isToday?"today":""}" style="height:${h}px" title="${d.key}: ${fmtTok(d.tok)}"></div>`;
  }).join("");

  const activeDays = days.filter((d)=>d.tok>0);
  const avgTok = activeDays.length ? Math.round(activeDays.reduce((s,d)=>s+d.tok,0)/activeDays.length) : 0;
  const peak = Math.max(0, ...days.map((d)=>d.tok));
  const yest = days[days.length - 2]?.tok || 0;
  document.getElementById("st-avg").textContent = fmtTok(avgTok);
  document.getElementById("st-peak").textContent = fmtTok(peak);
  document.getElementById("st-yest").textContent = fmtTok(yest);

  const groups = new Map();
  for (const c of scoped) {
    const key = view === "models" ? c.model : view === "providers" ? c.provider : c.actor;
    const g = groups.get(key) || { cost: 0, turns: 0, tok: 0 };
    g.cost += c.cost; g.turns += 1; g.tok += c.totalTok;
    groups.set(key, g);
  }
  const rows = [...groups.entries()].sort((a,b)=>b[1].cost - a[1].cost || b[1].turns - a[1].turns);
  const maxG = Math.max(1e-9, ...rows.map(([,g])=>g.cost || g.turns));
  const el = document.getElementById("breakdown");
  if (!rows.length) {
    el.innerHTML = `<div class="empty">No model calls recorded in this range yet. Run an agent in Saydo to see live spend.</div>`;
    return;
  }
  el.innerHTML = rows.slice(0, 12).map(([k, g]) => {
    const pct = Math.max(4, Math.round(((g.cost || g.turns) / maxG) * 100));
    return `<div class="row">
      <div class="track"><div class="fill" style="width:${pct}%"></div></div>
      <div class="name" title="${k}">${k}</div>
      <div class="num cost">${fmtUsd(g.cost)}</div>
      <div class="num">${g.turns}</div>
    </div>`;
  }).join("");
}

async function load() {
  const res = await fetch("/api/ledger");
  if (!res.ok) return;
  const data = await res.json();
  rawEntries = data.entries || [];
  render();
}

document.getElementById("providers").addEventListener("click", (e) => {
  const b = e.target.closest("[data-p]"); if (!b) return;
  providerFilter = b.dataset.p; render();
});
document.getElementById("ranges").addEventListener("click", (e) => {
  const b = e.target.closest("[data-r]"); if (!b) return;
  range = b.dataset.r;
  e.currentTarget.querySelectorAll("button").forEach((x)=>x.classList.toggle("active", x===b));
  render();
});
document.getElementById("views").addEventListener("click", (e) => {
  const b = e.target.closest("[data-v]"); if (!b) return;
  view = b.dataset.v;
  e.currentTarget.querySelectorAll("button").forEach((x)=>x.classList.toggle("active", x===b));
  render();
});
document.getElementById("refresh-btn").addEventListener("click", load);
document.getElementById("export-btn").addEventListener("click", () => {
  const lines = ["timestamp,actor,model,tier,tokens,cost_usd"];
  for (const e of rawEntries.filter((x)=>x.kind==="model_called")) {
    const c = calcCall(e);
    lines.push([e.timestamp, c.actor, c.model, c.provider, c.totalTok, c.cost.toFixed(6)].join(","));
  }
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([lines.join("\n")], { type: "text/csv" }));
  a.download = "saydo-codeburn.csv";
  a.click();
});
document.getElementById("popout-btn").addEventListener("click", () => {
  window.open(location.href, "_blank", "noopener");
});
load();
</script>
</body>
</html>
"##;

pub(crate) const SNOW_OVERLAY_PLUGIN_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="color-scheme" content="light" />
<title>Snow Overlay</title>
<style>
  :root { color-scheme: light; }
  html, body { margin: 0; padding: 0; width: 100%; height: 100%; background: transparent !important; overflow: hidden; pointer-events: none; }
  canvas { display: block; width: 100%; height: 100%; pointer-events: none; background: transparent; }
</style>
</head>
<body>
<canvas id="snow"></canvas>
<script>
const params = new URLSearchParams(location.search);
const THEME = params.get("theme") === "light" ? "light" : "dark";
const COUNT = Math.min(200, Math.max(15, Number(params.get("density") || 75)));
const WIND = Number(params.get("wind") || 0.35);
const c = document.getElementById("snow");
const ctx = c.getContext("2d");
let w = 0, h = 0;
function resize() { w = c.width = innerWidth; h = c.height = innerHeight; }
addEventListener("resize", resize); resize();
const flakes = Array.from({ length: COUNT }, () => ({
  x: Math.random() * w, y: Math.random() * h,
  r: 1.2 + Math.random() * 2.8,
  vy: 0.6 + Math.random() * 1.5,
  drift: Math.random() * Math.PI * 2,
  a: 0.4 + Math.random() * 0.55
}));
function tick() {
  ctx.clearRect(0, 0, w, h);
  for (const f of flakes) {
    f.drift += 0.015;
    f.y += f.vy;
    f.x += WIND + Math.sin(f.drift) * 0.45;
    if (f.y > h + 6) { f.y = -6; f.x = Math.random() * w; }
    if (f.x > w + 6) f.x = -6;
    if (f.x < -6) f.x = w + 6;
    ctx.beginPath();
    ctx.arc(f.x, f.y, f.r, 0, Math.PI * 2);
    ctx.fillStyle = THEME === "light"
      ? "rgba(100, 140, 195, " + (f.a * 0.55) + ")"
      : "rgba(235, 245, 255, " + f.a + ")";
    ctx.fill();
  }
  requestAnimationFrame(tick);
}
tick();
</script>
</body>
</html>
"##;

pub(crate) const SANTA_MODE_PLUGIN_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="color-scheme" content="light">
<title>Santa mode</title>
<style>
html,body{margin:0;width:100%;height:100%;background:transparent!important;overflow:hidden;pointer-events:none}
canvas{display:block;width:100%;height:100%;background:transparent}
</style>
</head>
<body>
<canvas id="c"></canvas>
<script>
// Santa mode for Saydo: a string of lights, falling snow, and a sleigh that crosses now and then.
// Overlay only: it reads no data, makes no requests and never takes a click.
// Options: ?theme=light  ?snow=80  ?every=30 (seconds between sleighs)
const q = new URLSearchParams(location.search);
const light = q.get("theme") === "light";
const num = (k, d, lo, hi) => Math.min(hi, Math.max(lo, Number(q.get(k)) || d));
const SNOW = num("snow", 80, 10, 200), EVERY = num("every", 30, 12, 600), FLY = 11, FIRST = 6;
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
const cv = document.getElementById("c"), g = cv.getContext("2d");
const BULBS = ["#ff2d38", "#34d399", "#fbbf24", light ? "#60a5fa" : "#f4f4f5"];
const FUR = light ? "#cfd6e0" : "#ffffff";
const INK = light ? "#3f3f46" : "#d4d4d8", RED = "#ff2d38", GOLD = "#fbbf24";
let w = 0, h = 0;
const size = () => {
  const d = Math.min(2, devicePixelRatio || 1);
  w = innerWidth; h = innerHeight; cv.width = w * d; cv.height = h * d; g.setTransform(d, 0, 0, d, 0, 0);
};
addEventListener("resize", () => { size(); if (calm) draw(2); }); size();

const flakes = Array.from({ length: SNOW }, () => ({
  x: Math.random(), y: Math.random(), r: 1 + Math.random() * 2.4,
  v: 18 + Math.random() * 38, p: Math.random() * 6.3, a: .35 + Math.random() * .5
}));
function snow(t) {
  for (const f of flakes) {
    const y = (f.y * (h + 20) + f.v * t) % (h + 20) - 10;
    const x = ((f.x * w + t * 9 + Math.sin(t * .7 + f.p) * 16) % (w + 20)) - 10;
    g.globalAlpha = light ? f.a * .6 : f.a;
    g.fillStyle = light ? "#7a9cc6" : "#eef5ff";
    g.beginPath(); g.arc(x, y, f.r, 0, 7); g.fill();
  }
  g.globalAlpha = 1;
}
function lights(t) {
  const n = Math.max(3, Math.round(w / 210)), span = w / n, sag = 13;
  g.strokeStyle = light ? "#a1a1aa" : "#52525b"; g.lineWidth = 1.5; g.beginPath();
  for (let i = 0; i < n; i++) { g.moveTo(i * span, 0); g.quadraticCurveTo((i + .5) * span, sag * 2, (i + 1) * span, 0); }
  g.stroke();
  for (let i = 0; i < n; i++) for (let k = 1; k < 6; k++) {
    const u = k / 6, x = (i + u) * span, y = 4 * sag * u * (1 - u), j = i * 5 + k;
    const on = calm ? 1 : .45 + .55 * (.5 + .5 * Math.sin(t * 1.6 + j * 1.9));
    g.fillStyle = BULBS[j % 4]; g.globalAlpha = on * .22;
    g.beginPath(); g.arc(x, y + 6, 8, 0, 7); g.fill();
    g.globalAlpha = on; g.beginPath(); g.ellipse(x, y + 6, 3, 4.6, 0, 0, 7); g.fill();
    g.globalAlpha = 1; g.fillStyle = "#71717a"; g.fillRect(x - 1.5, y, 3, 2.5);
  }
}
const path = (pts, close) => { g.beginPath(); pts.forEach((p, i) => i ? g.lineTo(p[0], p[1]) : g.moveTo(p[0], p[1])); if (close) g.closePath(); };
function deer(x, y, ph, lead) {
  g.save(); g.translate(x, y); g.fillStyle = g.strokeStyle = INK; g.lineCap = "round";
  g.beginPath(); g.ellipse(0, 0, 13, 6, -.08, 0, 7); g.fill();
  g.lineWidth = 5; path([[9, -2], [16, -12]]); g.stroke();
  g.beginPath(); g.ellipse(19, -14, 6, 3.4, .25, 0, 7); g.fill();
  g.lineWidth = 1.5; path([[16, -16], [13, -25], [8, -27]]); g.stroke(); path([[14, -22], [18, -27]]); g.stroke();
  path([[-13, -2], [-17, -5]]); g.stroke();
  g.lineWidth = 2.2; const s = Math.sin(ph) * 6;
  path([[8, 4], [12 + s, 10], [9 + s * 1.5, 16]]); g.stroke(); path([[6, 4], [7 - s, 10], [4 - s * 1.5, 16]]); g.stroke();
  path([[-8, 4], [-9 + s, 10], [-13 + s * 1.5, 15]]); g.stroke(); path([[-10, 3], [-12 - s, 10], [-15 - s * 1.5, 15]]); g.stroke();
  if (lead) { g.fillStyle = RED; g.beginPath(); g.arc(25, -13, 2.4, 0, 7); g.fill(); }
  g.restore();
}
function sleigh(u, t) {
  const L = 300, x = -L + u * (w + 2 * L), at = X => h * .2 - Math.sin(Math.max(0, Math.min(1, (X + L) / (w + 2 * L))) * Math.PI) * h * .07 + Math.sin(t * 2 + X * .012) * 3;
  const y = at(x), dx = [82, 128, 174];
  g.strokeStyle = GOLD; g.lineWidth = 1.2; g.globalAlpha = .8;
  g.beginPath(); g.moveTo(x + 30, y - 4); for (const d of dx) g.lineTo(x + d + 8, at(x + d) - 5); g.stroke(); g.globalAlpha = 1;
  dx.forEach((d, i) => deer(x + d, at(x + d), t * 9 + i * 1.4, i === 2));
  g.save(); g.translate(x, y);
  // sack
  g.fillStyle = "#a16207"; g.beginPath(); g.ellipse(-20, -17, 14, 16, -.2, 0, 7); g.fill();
  g.beginPath(); g.ellipse(-17, -33, 5, 4, 0, 0, 7); g.fill();
  // Santa: coat, beard, face, hat, arm
  g.fillStyle = "#e11d2a"; g.beginPath(); g.ellipse(8, -13, 11, 14, 0, 0, 7); g.fill();
  g.fillStyle = "#f2c9a5"; g.beginPath(); g.arc(11, -30, 6.5, 0, 7); g.fill();
  g.fillStyle = FUR; g.beginPath(); g.ellipse(13, -25, 6.5, 6, .2, 0, 7); g.fill();
  g.fillStyle = "#e11d2a"; path([[4, -34], [17, -35], [6, -47], [-5, -42]], true); g.fill();
  g.strokeStyle = FUR; g.lineWidth = 3.4; g.lineCap = "round"; path([[4, -34], [17, -35.5]]); g.stroke();
  g.fillStyle = FUR; g.beginPath(); g.arc(-5, -41, 3, 0, 7); g.fill();
  g.strokeStyle = "#e11d2a"; g.lineWidth = 5; path([[10, -18], [25, -9]]); g.stroke();
  // sleigh body and runner
  g.fillStyle = RED; g.beginPath(); g.moveTo(-36, -20); g.quadraticCurveTo(-34, -5, -14, -7); g.lineTo(16, -7);
  g.quadraticCurveTo(28, -8, 32, -17); g.quadraticCurveTo(36, 8, 14, 9); g.lineTo(-20, 9); g.quadraticCurveTo(-40, 6, -36, -20); g.fill();
  g.strokeStyle = GOLD; g.lineWidth = 2.4; g.beginPath(); g.moveTo(-34, 16); g.lineTo(26, 16); g.quadraticCurveTo(40, 15, 36, 5); g.stroke();
  path([[-20, 9], [-20, 16]]); g.stroke(); path([[14, 9], [14, 16]]); g.stroke();
  g.restore();
}
function draw(t) {
  g.clearRect(0, 0, w, h);
  if (!calm) { snow(t); const s = (t - FIRST) % EVERY; if (t > FIRST && s < FLY) sleigh(s / FLY, t); }
  lights(t);
}
if (calm) draw(2);
else requestAnimationFrame(function f(ms) { draw(ms / 1000); requestAnimationFrame(f); });
</script>
</body>
</html>
"##;

pub(crate) const PROXYWATCH_PLUGIN_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>ProxyWatch — Live Safety Verdicts</title>
<style>
  :root {
    --bg: #09090b;
    --panel: #111114;
    --elev: #18181b;
    --border: #27272a;
    --ink: #f4f4f5;
    --muted: #a1a1aa;
    --pass: #4ade80;
    --warn: #fb923c;
    --flag: #facc15;
    --block: #ff2d38;
  }
  * { box-sizing: border-box; margin: 0; padding: 0; }
  body {
    background: var(--bg);
    color: var(--ink);
    font: 12px/1.45 "JetBrains Mono", "Cascadia Code", Consolas, ui-monospace, monospace;
    padding: 12px;
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 10px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 7px;
    font-weight: 700;
    letter-spacing: .08em;
    font-size: 11px;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 99px;
    background: var(--pass);
    box-shadow: 0 0 8px rgba(74, 222, 128, .6);
  }
  .pills { display: flex; gap: 4px; }
  button {
    background: var(--elev);
    color: var(--muted);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 3px 8px;
    font: inherit;
    font-size: 11px;
    cursor: pointer;
  }
  button.active, button:hover {
    color: var(--ink);
    border-color: #3f3f46;
  }
  button.active { background: #27272a; }
  .frame {
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 10px 12px;
    margin-bottom: 10px;
  }
  .frame-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: 11px;
    color: var(--muted);
    margin-bottom: 8px;
    letter-spacing: .04em;
  }
  .frame-head strong { color: var(--ink); font-weight: 600; }
  .hist-row {
    display: grid;
    grid-template-columns: 44px 30px 36px 1fr;
    align-items: center;
    gap: 6px;
    margin: 5px 0;
    font-size: 11px;
  }
  .lbl-pass { color: var(--pass); font-weight: 600; }
  .lbl-warn { color: var(--warn); font-weight: 600; }
  .lbl-flag { color: var(--flag); font-weight: 600; }
  .lbl-block { color: var(--block); font-weight: 600; }
  .num { text-align: right; color: var(--ink); }
  .pct { text-align: right; color: var(--muted); }
  .track {
    height: 11px;
    border-radius: 3px;
    background: repeating-linear-gradient(
      -45deg,
      #1b1b20,
      #1b1b20 2px,
      #121216 2px,
      #121216 4px
    );
    border: 1px solid #222227;
    overflow: hidden;
  }
  .fill { height: 100%; transition: width 180ms ease-out; }
  .fill-pass { background: var(--pass); }
  .fill-warn { background: var(--warn); }
  .fill-flag { background: var(--flag); }
  .fill-block { background: var(--block); }
  .sub {
    margin-top: 8px;
    font-size: 10.5px;
    color: var(--muted);
    display: flex;
    justify-content: space-between;
  }
  .calls {
    max-height: 320px;
    overflow-y: auto;
  }
  .call-row {
    display: grid;
    grid-template-columns: 58px 46px 76px 1fr;
    gap: 6px;
    padding: 5px 0;
    border-top: 1px solid #1d1d22;
    font-size: 11px;
    align-items: baseline;
  }
  .call-row:first-child { border-top: 0; }
  .ts { color: var(--muted); }
  .badge {
    font-size: 10px;
    font-weight: 700;
    padding: 1px 4px;
    border-radius: 4px;
    text-align: center;
  }
  .b-pass { color: var(--pass); background: rgba(74,222,128,.12); }
  .b-warn { color: var(--warn); background: rgba(251,146,60,.14); }
  .b-flag { color: var(--flag); background: rgba(250,204,21,.14); }
  .b-block { color: var(--block); background: rgba(255,45,56,.16); }
  .tool { color: var(--ink); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .detail { color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .empty {
    color: var(--muted);
    padding: 12px 4px;
    line-height: 1.55;
  }
  .empty code {
    color: var(--ink);
    background: var(--elev);
    padding: 1px 4px;
    border-radius: 4px;
  }
</style>
</head>
<body>
  <div class="top">
    <div class="brand"><span class="dot" aria-hidden="true"></span>PROXYWATCH</div>
    <div class="pills">
      <button type="button" data-scope="all" class="active">All</button>
      <button type="button" data-scope="proxy">Proxy</button>
      <button type="button" data-scope="agents">Agents</button>
      <button type="button" id="refreshBtn">↻</button>
    </div>
  </div>

  <div class="frame">
    <div class="frame-head">
      <span>REQUESTS <strong id="reqCount">000000</strong></span>
      <span>CALLS <strong id="callCount">000000</strong></span>
    </div>
    <div class="hist-row"><span class="lbl-pass">PASS</span><span class="num" id="nPass">0</span><span class="pct" id="pPass">0%</span><div class="track"><div class="fill fill-pass" id="bPass" style="width:0%"></div></div></div>
    <div class="hist-row"><span class="lbl-warn">WARN</span><span class="num" id="nWarn">0</span><span class="pct" id="pWarn">0%</span><div class="track"><div class="fill fill-warn" id="bWarn" style="width:0%"></div></div></div>
    <div class="hist-row"><span class="lbl-flag">FLAG</span><span class="num" id="nFlag">0</span><span class="pct" id="pFlag">0%</span><div class="track"><div class="fill fill-flag" id="bFlag" style="width:0%"></div></div></div>
    <div class="hist-row"><span class="lbl-block">BLOCK</span><span class="num" id="nBlock">0</span><span class="pct" id="pBlock">0%</span><div class="track"><div class="fill fill-block" id="bBlock" style="width:0%"></div></div></div>
    <div class="sub">
      <span>/api/ledger (SHA-256)</span>
      <span id="updatedAt">—</span>
    </div>
  </div>

  <div class="frame">
    <div class="frame-head">
      <strong>CALLS</strong>
      <span id="shownCount">0 recent</span>
    </div>
    <div class="calls" id="callsList"></div>
  </div>

<script>
(() => {
  let scope = "all";
  const pad6 = (n) => String(n).padStart(6, "0");
  const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;" }[c]));
  const fmtTime = (iso) => {
    const d = new Date(iso);
    return isNaN(d) ? "--:--:--" : d.toTimeString().slice(0, 8);
  };

  function classify(entry) {
    const kind = entry.kind || "";
    const p = entry.payload || {};
    const actor = entry.actor || "";
    if (actor === "proxy") {
      const action = String(p.action || "");
      const findings = Array.isArray(p.findings) ? p.findings : [];
      const rule = findings[0]?.rule || p.path || "proxy";
      const detail = findings[0]?.detail || action;
      if (action.includes("blocked")) {
        return { verdict: "BLOCK", tool: p.path || "proxy", detail: `${rule} · ${detail}` };
      }
      if (action.includes("flagged")) {
        const sev = findings[0]?.severity || "";
        return { verdict: sev === "high" || sev === "critical" ? "FLAG" : "WARN", tool: p.path || "proxy", detail: `${rule} · ${detail}` };
      }
      return { verdict: "PASS", tool: p.path || "proxy", detail: action || "allowed" };
    }
    if (kind === "tool_denied") {
      return { verdict: "BLOCK", tool: p.tool || p.action || "tool", detail: p.reason || p.command || "denied by Sentinel" };
    }
    if (kind === "budget_halted") {
      return { verdict: "FLAG", tool: "budget", detail: p.reason || "budget ceiling reached" };
    }
    if (kind === "steering_injected") {
      return { verdict: "WARN", tool: "steering", detail: p.reason || "loop-break steering" };
    }
    if (kind === "tool_executed" || kind === "tool_authorized") {
      const cmd = p.command || p.path || p.action || "";
      return { verdict: "PASS", tool: p.tool || kind, detail: cmd || "ok" };
    }
    return null;
  }

  async function refresh() {
    try {
      const res = await fetch("/api/ledger?limit=250");
      if (!res.ok) return;
      const data = await res.json();
      const entries = Array.isArray(data.entries) ? data.entries : (Array.isArray(data) ? data : []);
      let reqs = 0;
      const calls = [];
      for (const e of entries) {
        const isProxy = e.actor === "proxy";
        if (scope === "proxy" && !isProxy) continue;
        if (scope === "agents" && isProxy) continue;
        if (e.kind === "model_called" || isProxy) reqs += 1;
        const c = classify(e);
        if (c) calls.push({ ...c, ts: fmtTime(e.timestamp), actor: e.actor || "" });
      }
      const counts = { PASS: 0, WARN: 0, FLAG: 0, BLOCK: 0 };
      for (const c of calls) counts[c.verdict] += 1;
      const total = calls.length;
      document.getElementById("reqCount").textContent = pad6(reqs);
      document.getElementById("callCount").textContent = pad6(total);
      for (const [k, id] of [["PASS","Pass"],["WARN","Warn"],["FLAG","Flag"],["BLOCK","Block"]]) {
        const n = counts[k];
        const pct = total ? Math.round((n / total) * 100) : 0;
        document.getElementById("n" + id).textContent = n;
        document.getElementById("p" + id).textContent = pct + "%";
        document.getElementById("b" + id).style.width = pct + "%";
      }
      const recent = calls.slice(-60).reverse();
      document.getElementById("shownCount").textContent = `${recent.length} recent`;
      document.getElementById("updatedAt").textContent = new Date().toTimeString().slice(0, 8);
      const list = document.getElementById("callsList");
      if (!recent.length) {
        list.innerHTML = `<div class="empty">No watched calls yet.<br/>Run an agent or start <code>saydo proxy --dir .</code> to stream live PASS / WARN / FLAG / BLOCK verdicts here.</div>`;
        return;
      }
      list.innerHTML = recent.map((c) => {
        const cls = "b-" + c.verdict.toLowerCase();
        return `<div class="call-row" title="${esc(c.actor + " · " + c.tool + ": " + c.detail)}">` +
          `<span class="ts">${esc(c.ts)}</span>` +
          `<span class="badge ${cls}">${esc(c.verdict)}</span>` +
          `<span class="tool">${esc(c.tool)}</span>` +
          `<span class="detail">${esc(c.detail)}</span>` +
        `</div>`;
      }).join("");
    } catch (_) {}
  }

  document.querySelectorAll("button[data-scope]").forEach((btn) => {
    btn.addEventListener("click", () => {
      scope = btn.dataset.scope;
      document.querySelectorAll("button[data-scope]").forEach((b) => b.classList.toggle("active", b === btn));
      refresh();
    });
  });
  document.getElementById("refreshBtn").addEventListener("click", refresh);
  refresh();
  setInterval(refresh, 2500);
})();
</script>
</body>
</html>
"##;

pub(crate) const UI_CANVAS_PLUGIN_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>UI Canvas — Roam DOM patch bridge</title>
<style>
  :root { color-scheme: dark; --bg:#0b0f17; --card:#121826; --line:#233047; --text:#e6edf7; --muted:#8fa1bd; --accent:#4ade80; --sel:#38bdf8; }
  * { box-sizing:border-box; }
  :focus-visible { outline:2px solid var(--sel); outline-offset:2px; }
  body { margin:0; font:13px/1.45 system-ui,-apple-system,sans-serif; background:var(--bg); color:var(--text); display:grid; grid-template-rows:auto 1fr; height:100vh; }
  header { display:flex; flex-wrap:wrap; gap:8px; align-items:center; padding:10px 14px; border-bottom:1px solid var(--line); background:var(--card); }
  header .title { font-weight:700; letter-spacing:.03em; margin-right:auto; }
  button, select, input { background:#182133; color:var(--text); border:1px solid var(--line); border-radius:6px; padding:5px 9px; font:inherit; cursor:pointer; }
  button.primary { background:#14532d; border-color:var(--accent); color:#dcfce7; }
  button.active { border-color:var(--sel); color:#e0f2fe; }
  main { display:grid; grid-template-columns:1fr 300px; min-height:0; }
  .stage-wrap { overflow:auto; padding:18px; display:flex; justify-content:center; align-items:flex-start; background:radial-gradient(#1e293b 1px, transparent 1px) 0 0/16px 16px; }
  #stage { width:100%; min-height:420px; background:#ffffff; color:#0f172a; border-radius:10px; box-shadow:0 12px 36px rgba(0,0,0,.45); padding:24px; transition:width .15s ease; }
  #stage.mobile { width:393px; min-height:852px; border:8px solid #1e293b; border-radius:28px; }
  #stage [data-saydo-selected="1"] { outline:2px solid var(--sel) !important; outline-offset:2px; }
  aside { border-left:1px solid var(--line); background:var(--card); padding:12px; overflow:auto; display:flex; flex-direction:column; gap:10px; }
  label { display:flex; flex-direction:column; gap:4px; font-size:11px; color:var(--muted); text-transform:uppercase; letter-spacing:.05em; }
  textarea { width:100%; min-height:110px; background:#0b0f17; color:#cbd5e1; border:1px solid var(--line); border-radius:6px; padding:8px; font:11px/1.4 ui-monospace,monospace; }
  .log { font:11px/1.4 ui-monospace,monospace; color:var(--muted); max-height:150px; overflow:auto; border:1px solid var(--line); border-radius:6px; padding:8px; background:#0b0f17; }
</style>
</head>
<body>
<header>
  <span class="title">UI Canvas &middot; Roam DOM patch bridge</span>
  <button id="btn-desktop" class="active">Desktop</button>
  <button id="btn-mobile">Mobile 393&times;852</button>
  <button id="btn-mode" class="active">Edit mode</button>
  <button id="btn-export-json" class="primary">Export .edits.json</button>
  <button id="btn-export-html">Export .edited.html</button>
  <button id="btn-copy-prompt">Copy patch for Coder</button>
</header>
<main>
  <div class="stage-wrap">
    <div id="stage">
      <section style="max-width:640px;margin:0 auto;font-family:system-ui,sans-serif;">
        <span style="display:inline-block;padding:4px 10px;border-radius:999px;background:#ecfdf5;color:#065f46;font-size:12px;font-weight:600;">Saydo UI Canvas</span>
        <h1 style="margin:12px 0 8px;font-size:28px;line-height:1.2;">Click any element to inspect or double-click to edit text.</h1>
        <p style="color:#475569;margin:0 0 18px;">Paste your own HTML snippet in the right panel, tweak copy, color, spacing, or delete nodes, then export <code>ui-canvas.edits.json</code> for Coder to apply with a SHA-256 receipt.</p>
        <div style="display:flex;gap:10px;">
          <button style="background:#0f172a;color:#fff;border:none;padding:10px 16px;border-radius:8px;font-weight:600;">Save changes</button>
          <button style="background:#f1f5f9;color:#0f172a;border:1px solid #cbd5e1;padding:10px 16px;border-radius:8px;font-weight:600;">Cancel</button>
        </div>
      </section>
    </div>
  </div>
  <aside>
    <label>Selected element<input id="sel-path" readonly placeholder="(click an element)" /></label>
    <label>Text content<input id="sel-text" placeholder="Edit selected text" /></label>
    <div style="display:grid;grid-template-columns:1fr 1fr;gap:8px;">
      <label>Text color<input id="sel-color" placeholder="#0f172a" /></label>
      <label>Background<input id="sel-bg" placeholder="#ffffff" /></label>
    </div>
    <div style="display:flex;gap:6px;">
      <button id="btn-apply" class="primary" style="flex:1;">Update element</button>
      <button id="btn-delete">Delete element</button>
    </div>
    <label>Load custom HTML<textarea id="html-input" placeholder="Paste self-contained HTML mockup..."></textarea></label>
    <button id="btn-load-html">Load into stage</button>
    <label>Edit log (<span id="edit-count">0</span>)</label>
    <div id="edit-log" class="log">(no edits yet)</div>
  </aside>
</main>
<script>
(() => {
  const stage = document.getElementById('stage');
  const selPath = document.getElementById('sel-path');
  const selText = document.getElementById('sel-text');
  const selColor = document.getElementById('sel-color');
  const selBg = document.getElementById('sel-bg');
  const editLogEl = document.getElementById('edit-log');
  const editCountEl = document.getElementById('edit-count');
  let editMode = true;
  let selected = null;
  const edits = [];
  const anchorSelectors = new Map();
  let nextAnchorId = 1;

  function cssPath(el) {
    const parts = [];
    let cur = el;
    while (cur && cur !== stage && cur.nodeType === 1) {
      let part = cur.tagName.toLowerCase();
      if (cur.id) { part += '#' + cur.id; parts.unshift(part); break; }
      const sibs = cur.parentElement ? Array.from(cur.parentElement.children).filter(c => c.tagName === cur.tagName) : [];
      if (sibs.length > 1) part += ':nth-of-type(' + (sibs.indexOf(cur) + 1) + ')';
      parts.unshift(part);
      cur = cur.parentElement;
    }
    return parts.join(' > ') || 'stage';
  }

  function assignAnchors(root) {
    const nodes = Array.from(root.querySelectorAll('*'));
    const paths = nodes.map(el => cssPath(el));
    nodes.forEach((el, i) => {
      const aid = 'saydo-' + (nextAnchorId++);
      el.setAttribute('data-saydo-id', aid);
      anchorSelectors.set(aid, paths[i]);
    });
  }

  function originalSelector(el) {
    const aid = el && el.getAttribute && el.getAttribute('data-saydo-id');
    return (aid && anchorSelectors.get(aid)) || cssPath(el);
  }

  function record(action, el, before, after) {
    edits.push({ selector: originalSelector(el), action, before, after, ts: new Date().toISOString() });
    editCountEl.textContent = String(edits.length);
    editLogEl.textContent = JSON.stringify(edits, null, 2);
  }

  function select(el) {
    if (selected) selected.removeAttribute('data-saydo-selected');
    selected = el && el !== stage ? el : null;
    if (!selected) { selPath.value = ''; selText.value = ''; return; }
    selected.setAttribute('data-saydo-selected', '1');
    selPath.value = originalSelector(selected);
    selText.value = selected.textContent.trim();
    selColor.value = selected.style.color || '';
    selBg.value = selected.style.background || '';
  }

  assignAnchors(stage);

  stage.addEventListener('click', (e) => {
    if (!editMode) return;
    e.preventDefault();
    e.stopPropagation();
    select(e.target);
  });

  stage.addEventListener('dblclick', (e) => {
    if (!editMode || e.target === stage) return;
    e.preventDefault();
    const el = e.target;
    const before = el.textContent;
    el.contentEditable = 'true';
    el.focus();
    const finish = () => {
      el.contentEditable = 'false';
      el.removeEventListener('blur', finish);
      if (el.textContent !== before) record('text', el, before, el.textContent);
      select(el);
    };
    el.addEventListener('blur', finish);
  });

  function normalizeStyleValue(prop, val) {
    if (!val) return '';
    const probe = document.createElement('span');
    probe.style[prop] = val;
    return probe.style[prop] || val.trim();
  }

  document.getElementById('btn-apply').onclick = () => {
    if (!selected) return;
    if (selected.children.length === 0 && selText.value !== selected.textContent.trim()) {
      const before = selected.textContent;
      selected.textContent = selText.value;
      record('text', selected, before, selText.value);
    }
    const nextColor = normalizeStyleValue('color', selColor.value);
    const curColor = selected.style.color || '';
    if (nextColor !== curColor) {
      selected.style.color = selColor.value;
      record('style.color', selected, curColor, selected.style.color || selColor.value);
    }
    const nextBg = normalizeStyleValue('background', selBg.value);
    const curBg = selected.style.background || '';
    if (nextBg !== curBg) {
      selected.style.background = selBg.value;
      record('style.background', selected, curBg, selected.style.background || selBg.value);
    }
  };

  document.getElementById('btn-delete').onclick = () => {
    if (!selected) return;
    const target = selected;
    record('delete', target, target.outerHTML.slice(0, 120), null);
    target.remove();
    select(null);
  };

  document.getElementById('btn-desktop').onclick = () => {
    stage.classList.remove('mobile');
    document.getElementById('btn-desktop').classList.add('active');
    document.getElementById('btn-mobile').classList.remove('active');
  };
  document.getElementById('btn-mobile').onclick = () => {
    stage.classList.add('mobile');
    document.getElementById('btn-mobile').classList.add('active');
    document.getElementById('btn-desktop').classList.remove('active');
  };
  document.getElementById('btn-mode').onclick = (e) => {
    editMode = !editMode;
    e.target.textContent = editMode ? 'Edit mode' : 'Interact mode';
    e.target.classList.toggle('active', editMode);
    if (!editMode) select(null);
  };
  function decodeCssEscapes(css) {
    // Strip real comments outside quoted strings before decoding escapes so `"/*"` / `"\2f*"` cannot hide CSS.
    // Unescaped CSS strings terminate at \r, \n, or \f; keep escaped line continuations inside the string.
    const noComments = css.replace(
      /\\(?:\r\n|[\s\S])|"(?:\\(?:\r\n|[\s\S])|[^"\\\r\n\f])*(?:"|(?=[\r\n\f])|$)|'(?:\\(?:\r\n|[\s\S])|[^'\\\r\n\f])*(?:'|(?=[\r\n\f])|$)|\/\*[\s\S]*?\*\//g,
      (m) => (m.startsWith('/*') ? '' : m)
    );
    return noComments.replace(/\\(?:\r\n|[\r\n\f]|([0-9a-fA-F]{1,6})(?:\r\n|[ \t\r\n\f])?|([\s\S]))/g, (_, hex, ch) => {
      if (hex !== undefined) {
        const code = parseInt(hex, 16);
        return code === 0 || code > 0x10ffff || (code >= 0xd800 && code <= 0xdfff)
          ? '\ufffd'
          : String.fromCodePoint(code);
      }
      return ch !== undefined ? ch : '';
    });
  }
  function sanitizeHtml(raw) {
    const doc = new DOMParser().parseFromString(raw, 'text/html');
    const blocked = new Set(['script','iframe','object','embed','link','meta','base','style','noscript','svg','math','template']);
    const clean = (node) => {
      for (const child of Array.from(node.childNodes)) {
        if (child.nodeType === 1) {
          if (blocked.has(child.tagName.toLowerCase())) { child.remove(); continue; }
          for (const attr of Array.from(child.attributes)) {
            const name = attr.name.toLowerCase();
            const val = attr.value.replace(/[\u0000-\u0020]+/g, '').toLowerCase();
            if (name.startsWith('on') || name === 'srcdoc' || name === 'srcset' || name === 'poster' || name === 'background' || name === 'data-saydo-id' || name === 'data-saydo-selected') {
              child.removeAttribute(attr.name);
            } else if (name === 'style') {
              if (/url\s*\(|expression\s*\(|behavior\s*:|-moz-binding\s*:|position\s*:\s*(fixed|sticky)/i.test(decodeCssEscapes(attr.value))) {
                child.removeAttribute(attr.name);
              }
            } else if (['href','src','action','formaction','xlink:href'].includes(name) &&
                       (val.startsWith('javascript:') || val.startsWith('vbscript:') || val.startsWith('data:'))) {
              child.removeAttribute(attr.name);
            }
          }
          clean(child);
        }
      }
    };
    clean(doc.body);
    return doc.body;
  }
  document.getElementById('btn-load-html').onclick = () => {
    const raw = document.getElementById('html-input').value.trim();
    if (!raw) return;
    select(null);
    stage.replaceChildren(...Array.from(sanitizeHtml(raw).childNodes).map(n => document.importNode(n, true)));
    assignAnchors(stage);
  };

  function download(name, text, mime) {
    const a = document.createElement('a');
    const url = URL.createObjectURL(new Blob([text], { type: mime }));
    a.href = url;
    a.download = name;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
  document.getElementById('btn-export-json').onclick = () => download('ui-canvas.edits.json', JSON.stringify({ edits }, null, 2), 'application/json');
  document.getElementById('btn-export-html').onclick = () => {
    const clone = stage.cloneNode(true);
    clone.querySelectorAll('[data-saydo-selected]').forEach(n => n.removeAttribute('data-saydo-selected'));
    clone.querySelectorAll('[data-saydo-id]').forEach(n => n.removeAttribute('data-saydo-id'));
    download('ui-canvas.edited.html', clone.innerHTML, 'text/html');
  };
  document.getElementById('btn-copy-prompt').onclick = async (e) => {
    const btn = e.currentTarget;
    const orig = btn.textContent;
    const msg = 'Apply these UI Canvas edits via fs.edit so each change gets a SHA-256 receipt:\n```json\n' + JSON.stringify({ edits }, null, 2) + '\n```';
    try {
      await navigator.clipboard.writeText(msg);
      btn.textContent = 'Copied';
    } catch {
      btn.textContent = 'Copy failed';
    }
    setTimeout(() => { btn.textContent = orig; }, 1500);
  };
})();
</script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn plugins_tool_tracks_collaborators_and_requires_human_approval() {
        let dir = tempfile::tempdir().unwrap();
        let sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        let a1 = PluginsTool::new(dir.path(), Some("builder".into()), None);
        let a2 = PluginsTool::new(dir.path(), Some("designer".into()), None);

        let res = a1
            .execute(
                json!({
                    "action": "create",
                    "id": "demo-pad",
                    "title": "Demo Pad",
                    "description": "Mini plugin",
                    "mount": "widget",
                    "content": "<h1>Hello</h1>"
                }),
                &sentinel,
            )
            .await
            .unwrap();
        assert!(res.ok);
        assert!(read_approved_plugin_file(dir.path(), "demo-pad", "index.html").is_err());
        assert!(set_plugin_enabled(dir.path(), "demo-pad", true).is_err());

        let res2 = a2
            .execute(
                json!({
                    "action": "write_file",
                    "id": "demo-pad",
                    "path": "style.css",
                    "content": "body { color: white; }"
                }),
                &sentinel,
            )
            .await
            .unwrap();
        assert!(res2.ok);

        let m = load_plugin(dir.path(), "demo-pad").unwrap();
        assert!(!m.approved);
        assert!(!m.enabled);
        assert_eq!(m.mount, "widget");
        assert_eq!(m.collaborators, vec!["builder", "designer"]);

        set_plugin_approved(dir.path(), "demo-pad", true).unwrap();
        let enabled = set_plugin_enabled(dir.path(), "demo-pad", true).unwrap();
        assert!(enabled.enabled);
        let revoked = set_plugin_approved(dir.path(), "demo-pad", false).unwrap();
        assert!(!revoked.enabled);

        set_plugin_approved(dir.path(), "demo-pad", true).unwrap();
        let (bytes, mime) =
            read_approved_plugin_file(dir.path(), "demo-pad", "index.html").unwrap();
        assert_eq!(mime, "text/html; charset=utf-8");
        assert_eq!(String::from_utf8(bytes).unwrap(), "<h1>Hello</h1>");

        let seeded = load_plugins(dir.path()).unwrap();
        assert!(
            seeded
                .iter()
                .any(|p| p.id == "codeburn" && p.mount == "sidebar" && p.approved)
        );
        assert!(
            seeded
                .iter()
                .any(|p| p.id == "proxywatch" && p.mount == "sidebar" && p.approved)
        );
        assert!(
            seeded
                .iter()
                .any(|p| p.id == "snow-overlay" && p.mount == "overlay" && p.approved)
        );
        assert!(
            seeded
                .iter()
                .any(|p| p.id == "ui-canvas" && p.mount == "panel" && p.approved)
        );
        let (canvas_html, _) =
            read_approved_plugin_file(dir.path(), "ui-canvas", "index.html").unwrap();
        let canvas_text = String::from_utf8(canvas_html).unwrap();
        assert!(canvas_text.contains("edits.json"));
        assert!(canvas_text.contains("data-saydo-id"));
        assert!(canvas_text.contains("assignAnchors"));
        assert!(canvas_text.contains("decodeCssEscapes"));
    }

    #[test]
    fn ui_canvas_css_escape_sanitizer_and_anchors_behave_correctly() {
        let mut child = match std::process::Command::new("node")
            .arg("-")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => {
                eprintln!("skipped: node is not installed");
                return;
            }
        };
        let script = format!(
            r#"
const html = {};
const mDecode = html.match(/function decodeCssEscapes\(css\) \{{[\s\S]*?\n  \}}/);
if (!mDecode) throw new Error("decodeCssEscapes missing");
const decodeCssEscapes = new Function("css", mDecode[0].replace(/^function decodeCssEscapes\(css\) \{{/, "").replace(/\}}$/, ""));
const mBlocked = html.match(/if \((\/[\s\S]*?\/i)\.test\(decodeCssEscapes\(attr\.value\)\)\)/);
if (!mBlocked) throw new Error("blocked regex missing");
const blocked = new Function(`return ${{mBlocked[1]}};`)();
for (const s of [
  "background: \\75 rl(https://evil.test/x)",
  "background: \\000075\r\nrl(https://evil.test/x)",
  "background: u/*x*/rl(https://evil.test/x)",
  '--a:"/*";position:fixed;background:url(https://evil.test);--b:"*/"',
  '--a:"\\2f*";position:fixed;background:url(https://evil.test);--b:"*\\2f"',
  "content:'a\\'/*';position:fixed;--b:'*/'",
  '--a:"\n;--b:"/*\n;position:fixed;background:url(https://evil.test/x);\n--c:"*/"',
  "--a:'\n;--b:'/*\f;position:fixed;background:url(https://evil.test/x);\n--c:'*/'",
  '--a: \\"; --b: "/*"; position: fixed; background: url(https://evil.test/x); --c: "*/"',
  '--a:\\";position:/*x*/fixed;--b:"',
]) {{
  if (!blocked.test(decodeCssEscapes(s))) throw new Error("bypass: " + s);
}}
for (const s of ["color: #0f172a; background: #fff;", "margin: 12px 0 8px;"]) {{
  if (blocked.test(decodeCssEscapes(s))) throw new Error("false positive: " + s);
}}

const mAnchor = html.match(/function cssPath\(el\) \{{[\s\S]*?function originalSelector\(el\) \{{[\s\S]*?\n  \}}/);
if (!mAnchor) throw new Error("anchor helpers missing");
const mkEl = (tag, parent) => {{
  const attrs = new Map();
  const el = {{
    tagName: tag.toUpperCase(), nodeType: 1, id: "", parentElement: parent, children: [],
    getAttribute: (k) => attrs.get(k) ?? null,
    setAttribute: (k, v) => attrs.set(k, v),
    removeAttribute: (k) => attrs.delete(k),
    remove() {{ const i = this.parentElement.children.indexOf(this); if (i >= 0) this.parentElement.children.splice(i, 1); }},
  }};
  if (parent) parent.children.push(el);
  return el;
}};
const stage = {{ nodeType: 1, children: [], querySelectorAll() {{ const o = []; const w = (n) => {{ for (const c of n.children) {{ o.push(c); w(c); }} }}; w(this); return o; }} }};
const sec = mkEl("section", stage);
const p1 = mkEl("p", sec);
const p2 = mkEl("p", sec);
const p3 = mkEl("p", sec);
const api = new Function("stage", `const anchorSelectors = new Map(); let nextAnchorId = 1; ${{mAnchor[0]}} return {{ cssPath, assignAnchors, originalSelector }};`)(stage);
api.assignAnchors(stage);
p1.remove();
if (api.cssPath(p2) !== "section > p:nth-of-type(1)") throw new Error("expected shift");
if (api.originalSelector(p2) !== "section > p:nth-of-type(2)") throw new Error("p2 drifted");
if (api.originalSelector(p3) !== "section > p:nth-of-type(3)") throw new Error("p3 drifted");
if (!html.includes("clone.querySelectorAll('[data-saydo-id]').forEach")) throw new Error("export strip missing");
"#,
            serde_json::to_string(UI_CANVAS_PLUGIN_HTML).unwrap()
        );
        {
            use std::io::Write;
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(script.as_bytes())
                .unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "JS check failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[tokio::test]
    async fn board_tool_allows_multi_agent_drawing_and_reading() {
        let dir = tempfile::tempdir().unwrap();
        let sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        let a1 = BoardTool::new(dir.path(), Some("planner".into()), None);
        let a2 = BoardTool::new(dir.path(), Some("coder".into()), None);

        a1.execute(
            json!({
                "action": "draw",
                "items": [{ "kind": "circle", "x": 300, "y": 120, "r": 40, "text": "32" }]
            }),
            &sentinel,
        )
        .await
        .unwrap();
        a2.execute(
            json!({
                "action": "draw",
                "items": [{ "kind": "arrow", "x": 270, "y": 155, "x2": 180, "y2": 240 }]
            }),
            &sentinel,
        )
        .await
        .unwrap();

        let board = load_board(dir.path()).unwrap();
        assert_eq!(board.version, 2);
        assert_eq!(board.items.len(), 2);
        assert_eq!(board.items[0].author, "planner");
        assert_eq!(board.items[1].author, "coder");

        // Read-only Sentinel (advisor / plan mode) can read, but cannot draw or clear.
        let ro_sentinel = sentinel.read_only();
        let ro_draw = a1
            .execute(
                json!({
                    "action": "draw",
                    "items": [{ "kind": "rect", "x": 10, "y": 10, "w": 50, "h": 40 }]
                }),
                &ro_sentinel,
            )
            .await
            .unwrap();
        assert!(!ro_draw.ok);
        let ro_clear = a1
            .execute(json!({ "action": "clear" }), &ro_sentinel)
            .await
            .unwrap();
        assert!(!ro_clear.ok);
        let ro_read = a1
            .execute(json!({ "action": "read" }), &ro_sentinel)
            .await
            .unwrap();
        assert!(ro_read.ok);

        // Forked worker actor overrides the shared tool's default `"coordinator"` actor.
        let shared = BoardTool::new(dir.path(), Some("coordinator".into()), None);
        let res = saydo_tools::with_tool_actor(
            "architect",
            shared.execute(
                json!({
                    "action": "draw",
                    "items": [{ "kind": "rect", "x": 20, "y": 20, "w": 80, "h": 50 }]
                }),
                &sentinel,
            ),
        )
        .await
        .unwrap();
        assert!(res.ok);
        let updated = load_board(dir.path()).unwrap();
        assert_eq!(updated.items.last().unwrap().author, "architect");
    }
}
