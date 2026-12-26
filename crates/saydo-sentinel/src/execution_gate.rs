//! Unified pre-tool execution gate shared across Saydo's three tool adapters:
//! - Orchestrator (`saydo-orchestrator`)
//! - MCP Server (`saydo-tools::mcp_server`)
//! - Loopback safety proxy (`saydo-ui::proxy_guard`)
//!
//! Combines `SentinelPolicy` (path jailing, command allowlists, destructive-shell hard blocks)
//! with **GateGuard** first-touch pre-edit verification and parallel `batch-deny`.

use crate::error::SentinelError;
use crate::policy::SentinelPolicy;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Configuration governing `ExecutionGate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GateConfig {
    /// Enables first-touch pre-edit verification: before modifying a file for the
    /// first time in a session, the agent must have investigated it via search or code graph
    /// (`fs.search`, `fs.list`, `Glob`, `Grep`, `mcp` code-graph lookup, or read-only shell search).
    pub gate_guard: bool,
    /// When `gate_guard` denies a first-touch edit on a file, also deny later edits to the same
    /// file in the same parallel tool-call batch so partial edits do not land before the model
    /// reads the denial (`batch-deny`).
    pub batch_deny: bool,
    /// Optional per-session cap on first-touch denials (`SAYDO_GATE_GUARD_MAX_DENIALS`).
    /// Once reached, subsequent new paths pass through cleanly.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_first_touch_denials: Option<usize>,
    /// When `true` (e.g. `codebase-memory-mcp` is active for this Cell), edits touching public
    /// symbol declarations in `Code` files require a completed Code Graph (`trace_path` /
    /// `search_graph`) caller-impact check before proceeding.
    #[serde(default)]
    pub code_graph_active: bool,
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            gate_guard: false,
            batch_deny: true,
            max_first_touch_denials: None,
            code_graph_active: false,
        }
    }
}

/// Target file class used by GateGuard to tailor first-touch verification prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetClass {
    /// Executable source code (`.rs`, `.ts`, `.js`, `.py`, `.go`, `.java`, etc.).
    Code,
    /// Test files (`*test*`, `*spec*`, `tests/...`).
    Test,
    /// Configuration and manifests (`*.toml`, `*.json`, `*.yaml`, `*.yml`, `.env*`, `Dockerfile`).
    Config,
    /// Agent/repo instruction files (`SKILL.md`, `RULES.md`, `SOUL.md`, `AGENTS.md`, `CLAUDE.md`).
    Instruction,
    /// Documentation and prose (`*.md`, `*.txt`, `docs/...`).
    Prose,
}

impl TargetClass {
    /// Classifies a workspace-relative path for tailored GateGuard guidance.
    #[must_use]
    pub fn classify(path: &str) -> Self {
        let norm = normalize_rel_path(path);
        let lower = norm.to_ascii_lowercase();
        let file = lower.rsplit('/').next().unwrap_or(&lower);

        if matches!(
            file,
            "skill.md"
                | "rules.md"
                | "soul.md"
                | "agents.md"
                | "claude.md"
                | "identity.md"
                | "user.md"
                | "heartbeat.md"
        ) || lower.contains("/skills/")
            || lower.starts_with("skills/")
        {
            return Self::Instruction;
        }

        if lower.starts_with("tests/")
            || lower.contains("/tests/")
            || lower.contains("/__tests__/")
            || file.contains("_test.")
            || file.contains(".test.")
            || file.contains(".spec.")
            || file.starts_with("test_")
        {
            return Self::Test;
        }

        if matches!(
            file,
            "cargo.toml"
                | "package.json"
                | "tsconfig.json"
                | "pyproject.toml"
                | "dockerfile"
                | "makefile"
                | "saydo.json"
        ) || file.ends_with(".toml")
            || file.ends_with(".json")
            || file.ends_with(".yaml")
            || file.ends_with(".yml")
            || file.ends_with(".ini")
            || file.ends_with(".cfg")
            || file.starts_with(".env")
        {
            return Self::Config;
        }

        if file.ends_with(".md")
            || file.ends_with(".txt")
            || file.ends_with(".rst")
            || file.ends_with(".adoc")
        {
            return Self::Prose;
        }

        Self::Code
    }

    fn first_touch_prompt(self, path: &str) -> String {
        match self {
            Self::Code => format!(
                "GateGuard first-touch check on code file `{path}`: before editing, search for \
                 call sites or symbols (via `fs.search`, `codebase-memory` graph, or read-only \
                 search) and verify the affected callers and data invariants, then retry."
            ),
            Self::Test => format!(
                "GateGuard first-touch check on test file `{path}`: search for the subject under \
                 test and existing fixtures before modifying assertions, then retry."
            ),
            Self::Config => format!(
                "GateGuard first-touch check on config file `{path}`: search for where this \
                 config key or schema is loaded before changing it, then retry."
            ),
            Self::Instruction => format!(
                "GateGuard first-touch check on instruction file `{path}`: search for conflicting \
                 rules or downstream references before altering agent instructions, then retry."
            ),
            Self::Prose => format!(
                "GateGuard first-touch check on documentation file `{path}`: search for related \
                 references or terminology in the repo before editing, then retry."
            ),
        }
    }
}

/// Decision returned by `ExecutionGate::evaluate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateVerdict {
    /// Tool call is permitted; optional advisory note explains any credited investigation or pass-through.
    Allow { note: Option<String> },
    /// Tool call is deterministically blocked by Sentinel Policy or GateGuard.
    Deny { rule: &'static str, reason: String },
    /// Tool call matches an allowlisted prefix with a destructive form and requires one-shot consent.
    NeedsConsent { what: String, command: String },
}

/// Deep pre-tool execution gate unifying `SentinelPolicy`, GateGuard first-touch checks,
/// and parallel `batch-deny` behind one interface.
#[derive(Debug, Clone)]
pub struct ExecutionGate {
    config: GateConfig,
    /// Normalized paths already verified or edited in this session.
    checked_paths: HashSet<String>,
    /// Normalized paths denied on first touch in the *current* parallel batch.
    batch_denied_paths: HashSet<String>,
    /// Normalized paths/directory scopes covered by a completed, non-error search or code-graph call.
    investigated_scopes: HashSet<String>,
    /// Search queries/tokens executed in completed, non-error search or code-graph calls.
    investigated_queries: Vec<String>,
    /// Queries/symbols inspected via Code Graph (`search_graph`, `trace_path`, `get_code_snippet`).
    graph_investigated_queries: Vec<String>,
    /// Direct caller/callee neighbor file edges (undirected, normalized relative paths).
    graph_neighbors: HashMap<String, HashSet<String>>,
    /// Total first-touch denials issued in this session.
    denials_issued: usize,
}

impl ExecutionGate {
    /// Creates a stateful `ExecutionGate` for a session (Orchestrator or MCP Server).
    #[must_use]
    pub fn new(config: GateConfig) -> Self {
        Self {
            config,
            checked_paths: HashSet::new(),
            batch_denied_paths: HashSet::new(),
            investigated_scopes: HashSet::new(),
            investigated_queries: Vec::new(),
            graph_investigated_queries: Vec::new(),
            graph_neighbors: HashMap::new(),
            denials_issued: 0,
        }
    }

    /// Registers a direct caller/callee neighbor edge between two file paths so
    /// graph-scoped `batch-deny` (when `code_graph_active` is `true`) covers 1-hop neighbors.
    pub fn record_graph_neighbors(&mut self, a: &str, b: &str) {
        let na = normalize_rel_path(a);
        let nb = normalize_rel_path(b);
        if na.is_empty() || nb.is_empty() || na == nb {
            return;
        }
        self.graph_neighbors
            .entry(na.clone())
            .or_default()
            .insert(nb.clone());
        self.graph_neighbors.entry(nb).or_default().insert(na);
    }

    /// Creates a stateless `ExecutionGate` (`gate_guard = false`) suitable for single-request
    /// inspection in `saydo proxy`.
    #[must_use]
    pub fn stateless() -> Self {
        Self::new(GateConfig::default())
    }

    /// Begins a new parallel tool-call batch, clearing per-batch `batch-deny` state.
    pub fn begin_batch(&mut self) {
        self.batch_denied_paths.clear();
    }

    /// Evaluates one proposed tool call against `SentinelPolicy` (if supplied) and `GateGuard`.
    pub fn evaluate(
        &mut self,
        tool_name: &str,
        arguments: &Value,
        policy: Option<&SentinelPolicy>,
    ) -> GateVerdict {
        let kind = classify_tool_call(tool_name, arguments);

        // 1. SentinelPolicy authorization (exec allowlist + destructive hard-block + path jail).
        if let Some(pol) = policy {
            match &kind {
                ToolCallKind::ShellExec { command } => match pol.authorize_exec(command) {
                    Ok(()) => {}
                    Err(SentinelError::NeedsConsent { what, command }) => {
                        return GateVerdict::NeedsConsent { what, command };
                    }
                    Err(err) => {
                        return GateVerdict::Deny {
                            rule: "sentinel_exec_denied",
                            reason: err.to_string(),
                        };
                    }
                },
                ToolCallKind::FileWrite { path, .. } => {
                    if let Err(err) = pol.authorize_write(path) {
                        return GateVerdict::Deny {
                            rule: "sentinel_write_denied",
                            reason: err.to_string(),
                        };
                    }
                }
                ToolCallKind::FileRead { path } => {
                    if let Err(err) = pol.authorize_read(path) {
                        return GateVerdict::Deny {
                            rule: "sentinel_read_denied",
                            reason: err.to_string(),
                        };
                    }
                }
                ToolCallKind::Other => {}
            }
        }

        // 2. GateGuard first-touch & parallel batch-deny for file writes/edits.
        if !self.config.gate_guard {
            return GateVerdict::Allow { note: None };
        }
        let ToolCallKind::FileWrite {
            path,
            old_text,
            new_text,
        } = kind
        else {
            return GateVerdict::Allow { note: None };
        };

        let norm = normalize_rel_path(&path);
        if norm.is_empty() {
            return GateVerdict::Allow { note: None };
        }

        // Parallel batch-deny: block later same-file siblings in the same batch after a denial.
        if self.config.batch_deny && self.batch_denied_paths.contains(&norm) {
            return GateVerdict::Deny {
                rule: "gateguard_batch_deny",
                reason: format!(
                    "GateGuard batch-deny on `{norm}`: an earlier edit to this file in the same \
                     parallel batch was denied on first touch. Re-read the file and resend after \
                     investigating."
                ),
            };
        }

        // Graph-scoped batch-deny: when Code Graph is active, extend batch-deny to direct
        // (1-hop) caller/callee neighbors without adding the neighbor to `batch_denied_paths`.
        if self.config.batch_deny
            && self.config.code_graph_active
            && let Some(denied_neighbor) = self.batch_denied_graph_neighbor(&norm)
        {
            return GateVerdict::Deny {
                rule: "gateguard_batch_deny",
                reason: format!(
                    "GateGuard graph-scoped batch-deny on `{norm}`: direct caller/callee \
                     neighbor `{denied_neighbor}` was denied earlier in the same parallel batch. \
                     Re-check the call-graph boundary and resend after investigating."
                ),
            };
        }

        // Comment/whitespace-only edits pass with a note without marking the file checked.
        if let (Some(old), Some(new)) = (old_text.as_deref(), new_text.as_deref())
            && is_comment_or_whitespace_only_edit(&norm, old, new)
        {
            return GateVerdict::Allow {
                note: Some(format!(
                    "GateGuard: comment/whitespace-only edit on `{norm}` allowed without marking checked"
                )),
            };
        }

        // Graph-Backed GateGuard: when Code Graph is active and a `Code` edit touches public
        // symbol declarations, require a completed `trace_path` / `search_graph` caller-impact
        // check BEFORE the `checked_paths` shortcut, and do NOT mark `checked_paths` on denial.
        let class = TargetClass::classify(&norm);
        if self.config.code_graph_active && class == TargetClass::Code {
            let public_syms = touched_public_symbols(old_text.as_deref(), new_text.as_deref());
            if !public_syms.is_empty() {
                if self.has_graph_investigation(&norm, &public_syms) {
                    self.checked_paths.insert(norm.clone());
                    return GateVerdict::Allow {
                        note: Some(format!(
                            "GateGuard credited Code Graph caller-impact check for `{norm}`"
                        )),
                    };
                }
                if let Some(note) = self.try_cap_allow(&norm) {
                    return GateVerdict::Allow { note: Some(note) };
                }
                self.denials_issued += 1;
                self.batch_denied_paths.insert(norm.clone());
                return GateVerdict::Deny {
                    rule: "gateguard_graph_impact",
                    reason: format!(
                        "GateGuard Code-Graph check on `{norm}`: edit touches public symbol(s) \
                         `{}`. Run `mcp` `trace_path` or `search_graph` to inspect inbound callers \
                         before modifying public interfaces, then retry.",
                        public_syms.join("`, `")
                    ),
                };
            }
        }

        // Already checked in this session.
        if self.checked_paths.contains(&norm) {
            return GateVerdict::Allow { note: None };
        }

        // Credit prior completed investigation (`fs.search`, `fs.list`, `Glob`, `Grep`, code graph).
        if self.has_prior_investigation(&norm) {
            self.checked_paths.insert(norm.clone());
            return GateVerdict::Allow {
                note: Some(format!(
                    "GateGuard credited prior investigation covering `{norm}`"
                )),
            };
        }

        // Optional per-session denial cap (`SAYDO_GATE_GUARD_MAX_DENIALS`).
        if let Some(note) = self.try_cap_allow(&norm) {
            return GateVerdict::Allow { note: Some(note) };
        }

        // Issue first-touch denial and record for batch-deny + next-turn allowance.
        self.denials_issued += 1;
        self.batch_denied_paths.insert(norm.clone());
        self.checked_paths.insert(norm.clone());
        GateVerdict::Deny {
            rule: "gateguard_first_touch",
            reason: class.first_touch_prompt(&norm),
        }
    }

    /// Records a completed tool execution so GateGuard credits non-error searches/code-graph
    /// investigations and marks successfully edited paths as checked.
    /// Per GateGuard rules, failed calls (`!ok`) and plain `Read` calls never count as investigation.
    pub fn record_completed_call(&mut self, tool_name: &str, arguments: &Value, ok: bool) {
        self.record_completed_call_with_output(tool_name, arguments, ok, "");
    }

    /// Records a completed tool call along with its output so `trace_path` calls populate
    /// direct caller/callee neighbor edges for graph-scoped `batch-deny`.
    pub fn record_completed_call_with_output(
        &mut self,
        tool_name: &str,
        arguments: &Value,
        ok: bool,
        output: &str,
    ) {
        if !ok {
            return;
        }
        let lower = tool_name.trim().to_ascii_lowercase();
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase);

        // `fs.search` / `fs.list`
        if lower == "fs" && matches!(action.as_deref(), Some("search" | "list")) {
            if let Some(p) = extract_path_arg(arguments) {
                let norm = normalize_rel_path(&p);
                if !norm.is_empty() {
                    self.investigated_scopes.insert(norm);
                }
            } else {
                self.investigated_scopes.insert(".".to_owned());
            }
            if let Some(q) = arguments.get("query").and_then(Value::as_str) {
                let qt = q.trim().to_ascii_lowercase();
                if !qt.is_empty() {
                    self.investigated_queries.push(qt);
                }
            }
            return;
        }

        // External search tools (`glob`, `grep`, `search`, `ls`, `list_dir`)
        if matches!(
            lower.as_str(),
            "glob" | "grep" | "search" | "find_by_name" | "grep_search" | "ls" | "list_dir"
        ) {
            if let Some(p) = extract_path_arg(arguments) {
                let norm = normalize_rel_path(&p);
                if !norm.is_empty() {
                    self.investigated_scopes.insert(norm);
                }
            } else {
                self.investigated_scopes.insert(".".to_owned());
            }
            for key in ["query", "pattern", "name_pattern"] {
                if let Some(q) = arguments.get(key).and_then(Value::as_str) {
                    let qt = q.trim().to_ascii_lowercase();
                    if !qt.is_empty() {
                        self.investigated_queries.push(qt);
                    }
                }
            }
            return;
        }

        // Code Graph (`mcp` calling `search_graph` / `trace_path` / `get_code_snippet`)
        if lower == "mcp"
            || lower.contains("search_graph")
            || lower.contains("trace_path")
            || lower.contains("code_snippet")
        {
            let inner_tool = arguments
                .get("tool")
                .and_then(Value::as_str)
                .unwrap_or(&lower)
                .to_ascii_lowercase();
            if inner_tool.contains("search_graph")
                || inner_tool.contains("trace_path")
                || inner_tool.contains("get_architecture")
                || inner_tool.contains("get_code_snippet")
            {
                self.investigated_scopes.insert(".".to_owned());
                if let Some(args_obj) = arguments.get("arguments").or(Some(arguments)) {
                    for key in [
                        "name_pattern",
                        "function_name",
                        "qualified_name",
                        "file_pattern",
                        "query",
                    ] {
                        if let Some(q) = args_obj.get(key).and_then(Value::as_str) {
                            let qt = q.trim().to_ascii_lowercase();
                            if !qt.is_empty() {
                                self.investigated_queries.push(qt.clone());
                                self.graph_investigated_queries.push(qt);
                            }
                        }
                    }
                }
            }
            if !output.trim().is_empty() && inner_tool.contains("trace_path") {
                self.record_trace_path_neighbors(arguments, output);
            }
            return;
        }

        // Read-only search shell commands (`rg`, `grep`, `git grep`, `find`, `Get-ChildItem`)
        if is_shell_tool(&lower)
            && let Some(cmd) = extract_command_arg(arguments)
            && is_search_shell_command(&cmd)
        {
            self.investigated_scopes.insert(".".to_owned());
            self.investigated_queries.push(cmd.to_ascii_lowercase());
        }
    }

    fn record_trace_path_neighbors(&mut self, arguments: &Value, output: &str) {
        let args_obj = arguments.get("arguments").unwrap_or(arguments);
        let arg_anchor = extract_path_arg(args_obj).filter(|p| looks_like_source_path(p));

        if let Ok(val) = serde_json::from_str::<Value>(output) {
            // Explicit edge pairs avoid creating spurious cliques across 2-hop results.
            let mut saw_edges = false;
            if let Some(edges) = val.get("edges").and_then(Value::as_array) {
                for edge in edges {
                    let from = extract_node_file(edge, &["from", "source", "caller", "from_file"]);
                    let to = extract_node_file(edge, &["to", "target", "callee", "to_file"]);
                    if let (Some(a), Some(b)) = (from, to) {
                        self.record_graph_neighbors(&a, &b);
                        saw_edges = true;
                    }
                }
            }

            let root_anchor = arg_anchor
                .clone()
                .or_else(|| extract_entry_file(&val))
                .or_else(|| {
                    ["root", "node", "function", "target"]
                        .into_iter()
                        .find_map(|k| val.get(k).and_then(extract_entry_file))
                });

            if let Some(anchor) = root_anchor {
                const DIRECT_NEIGHBOR_KEYS: &[&str] =
                    &["callers", "callees", "inbound", "outbound", "neighbors"];
                const FALLBACK_LIST_KEYS: &[&str] = &["results", "nodes"];
                let fallback: &[&str] = if saw_edges { &[] } else { FALLBACK_LIST_KEYS };
                for key in DIRECT_NEIGHBOR_KEYS.iter().chain(fallback) {
                    if let Some(arr) = val.get(*key).and_then(Value::as_array) {
                        for item in arr {
                            // Only link direct (depth 1) neighbors when depth metadata is present.
                            if let Some(depth) = item.get("depth").and_then(Value::as_u64)
                                && depth > 1
                            {
                                continue;
                            }
                            if let Some(neighbor) = extract_entry_file(item) {
                                self.record_graph_neighbors(&anchor, &neighbor);
                            }
                        }
                    }
                }
            }
            return;
        }

        // Plain-text fallback: preserve 1-hop parent/child edges via indentation and inline chains.
        let mut stack: Vec<(Option<usize>, String)> = Vec::new();
        if let Some(anchor) = arg_anchor {
            stack.push((None, anchor));
        }
        for line in output.lines() {
            let trimmed = line.trim_start();
            if trimmed.is_empty() {
                continue;
            }
            let indent = line.len() - trimmed.len();
            let mut line_files: Vec<String> = Vec::new();
            for tok in trimmed.split(|c: char| {
                c.is_whitespace()
                    || matches!(c, ',' | ';' | '(' | ')' | '[' | ']' | '"' | '\'' | '`')
            }) {
                let cleaned = strip_line_suffix(tok.trim_end_matches(':'));
                if looks_like_source_path(cleaned) && !line_files.iter().any(|f| f == cleaned) {
                    line_files.push(cleaned.to_owned());
                }
            }
            let Some(first) = line_files.first() else {
                continue;
            };
            while stack
                .last()
                .is_some_and(|(prev_indent, _)| prev_indent.is_some_and(|p| p >= indent))
            {
                stack.pop();
            }
            if let Some((_, parent)) = stack.last() {
                self.record_graph_neighbors(parent, first);
            }
            for pair in line_files.windows(2) {
                self.record_graph_neighbors(&pair[0], &pair[1]);
            }
            stack.push((Some(indent), first.clone()));
        }
    }

    fn batch_denied_graph_neighbor(&self, norm: &str) -> Option<&str> {
        self.graph_neighbors
            .get(norm)?
            .iter()
            .filter(|n| self.batch_denied_paths.contains(n.as_str()))
            .min()
            .map(String::as_str)
    }

    fn try_cap_allow(&mut self, norm: &str) -> Option<String> {
        let cap = self.config.max_first_touch_denials?;
        if self.denials_issued >= cap {
            self.checked_paths.insert(norm.to_owned());
            return Some(format!(
                "GateGuard cap_allows `{norm}` (denial cap {cap} reached)"
            ));
        }
        None
    }

    fn has_graph_investigation(&self, norm_path: &str, public_syms: &[String]) -> bool {
        if self.graph_investigated_queries.is_empty() {
            return false;
        }
        let lower_path = norm_path.to_ascii_lowercase();
        let file_name = lower_path.rsplit('/').next().unwrap_or(&lower_path);
        let stem = file_name.rsplit_once('.').map_or(file_name, |(s, _)| s);
        self.graph_investigated_queries.iter().any(|q| {
            contains_word_boundary(q, file_name)
                || (stem.len() >= 3 && contains_word_boundary(q, stem))
                || public_syms.iter().any(|sym| {
                    let s = sym.to_ascii_lowercase();
                    s.len() >= 2 && contains_word_boundary(q, &s)
                })
        })
    }

    fn has_prior_investigation(&self, norm_path: &str) -> bool {
        let lower_path = norm_path.to_ascii_lowercase();
        let file_name = lower_path.rsplit('/').next().unwrap_or(&lower_path);
        let stem = file_name.rsplit_once('.').map_or(file_name, |(s, _)| s);

        // Must have a scope that covers `norm_path` AND either the path itself was scoped directly
        // or a search query named the file / stem.
        let direct_scope = self.investigated_scopes.contains(norm_path);
        if direct_scope {
            return true;
        }
        let covers_parent = self.investigated_scopes.iter().any(|scope| {
            scope == "."
                || norm_path.starts_with(&format!("{scope}/"))
                || lower_path.starts_with(&format!("{}/", scope.to_ascii_lowercase()))
        });
        covers_parent
            && self.investigated_queries.iter().any(|q| {
                contains_word_boundary(q, file_name)
                    || (stem.len() >= 3 && contains_word_boundary(q, stem))
                    || contains_word_boundary(q, &lower_path)
            })
    }
}

enum ToolCallKind {
    ShellExec {
        command: String,
    },
    FileWrite {
        path: String,
        old_text: Option<String>,
        new_text: Option<String>,
    },
    FileRead {
        path: String,
    },
    Other,
}

fn classify_tool_call(tool_name: &str, arguments: &Value) -> ToolCallKind {
    let lower = tool_name.trim().to_ascii_lowercase();
    let action = arguments
        .get("action")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);

    if lower == "fs" {
        return match action.as_deref() {
            Some("write" | "edit") => match extract_path_arg(arguments) {
                Some(path) => ToolCallKind::FileWrite {
                    path,
                    old_text: arguments
                        .get("old_text")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    new_text: arguments
                        .get("new_text")
                        .or_else(|| arguments.get("content"))
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                },
                None => ToolCallKind::Other,
            },
            Some("read" | "list" | "search") => match extract_path_arg(arguments) {
                Some(path) => ToolCallKind::FileRead { path },
                None => ToolCallKind::Other,
            },
            _ => ToolCallKind::Other,
        };
    }

    if is_shell_tool(&lower) {
        // For Saydo's `shell` tool, only `action == "exec"` (or omitted action for external tools).
        if lower == "shell" && action.as_deref().is_some_and(|a| a != "exec") {
            return ToolCallKind::Other;
        }
        if let Some(command) = extract_command_arg(arguments) {
            return ToolCallKind::ShellExec { command };
        }
        return ToolCallKind::Other;
    }

    if is_write_tool(&lower) {
        if let Some(path) = extract_path_arg(arguments) {
            return ToolCallKind::FileWrite {
                path,
                old_text: arguments
                    .get("old_text")
                    .or_else(|| arguments.get("old_string"))
                    .or_else(|| arguments.get("old_str"))
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                new_text: arguments
                    .get("new_text")
                    .or_else(|| arguments.get("new_string"))
                    .or_else(|| arguments.get("new_str"))
                    .or_else(|| arguments.get("content"))
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
            };
        }
        return ToolCallKind::Other;
    }

    if is_read_tool(&lower)
        && let Some(path) = extract_path_arg(arguments)
    {
        return ToolCallKind::FileRead { path };
    }

    ToolCallKind::Other
}

/// Returns `true` when `name` (already ASCII-lowercased) is a shell execution tool.
#[must_use]
pub fn is_shell_tool(name: &str) -> bool {
    matches!(
        name,
        "bash"
            | "sh"
            | "shell"
            | "exec"
            | "execute"
            | "run_command"
            | "run_shell_command"
            | "terminal"
            | "powershell"
            | "cmd"
    )
}

/// Returns `true` when `name` (already ASCII-lowercased) is a file write/edit tool.
#[must_use]
pub fn is_write_tool(name: &str) -> bool {
    matches!(
        name,
        "write"
            | "write_file"
            | "edit"
            | "edit_file"
            | "str_replace_editor"
            | "create_file"
            | "patch_file"
            | "replace_file_content"
    )
}

fn is_read_tool(name: &str) -> bool {
    matches!(
        name,
        "read" | "read_file" | "view_file" | "cat" | "open_file"
    )
}

fn extract_command_arg(args: &Value) -> Option<String> {
    for key in [
        "command",
        "cmd",
        "command_line",
        "CommandLine",
        "script",
        "input",
    ] {
        if let Some(s) = args.get(key).and_then(Value::as_str)
            && !s.trim().is_empty()
        {
            return Some(s.to_owned());
        }
    }
    None
}

fn strip_line_suffix(token: &str) -> &str {
    // Strip trailing `#L10` or `:10` / `:10:5` / `:10-25` while preserving Windows drive prefixes.
    let base = token.split_once('#').map_or(token, |(p, _)| p);
    let mut cur = base;
    while let Some((head, tail)) = cur.rsplit_once(':') {
        let is_range = tail.split_once('-').is_some_and(|(a, b)| {
            !a.is_empty()
                && !b.is_empty()
                && a.bytes().all(|c| c.is_ascii_digit())
                && b.bytes().all(|c| c.is_ascii_digit())
        });
        if !head.is_empty()
            && !tail.is_empty()
            && (tail.bytes().all(|c| c.is_ascii_digit()) || is_range)
        {
            cur = head;
        } else {
            break;
        }
    }
    cur
}

fn looks_like_source_path(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > 260 {
        return false;
    }
    if !(trimmed.contains('/') || trimmed.contains('\\')) {
        return false;
    }
    if trimmed.contains("://") {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    matches!(
        lower.rsplit_once('.').map(|(_, ext)| ext),
        Some(
            "rs" | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "py"
                | "go"
                | "java"
                | "kt"
                | "c"
                | "cc"
                | "cpp"
                | "h"
                | "hpp"
                | "cs"
                | "rb"
                | "php"
                | "swift"
        )
    )
}

fn extract_entry_file(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        let cleaned = strip_line_suffix(s.trim());
        return looks_like_source_path(cleaned).then(|| cleaned.to_owned());
    }
    let obj = val.as_object()?;
    for key in ["file_path", "file", "path", "source_file"] {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            let cleaned = strip_line_suffix(s.trim());
            if !cleaned.is_empty() {
                return Some(cleaned.to_owned());
            }
        }
    }
    None
}

fn extract_node_file(val: &Value, keys: &[&str]) -> Option<String> {
    let obj = val.as_object()?;
    for key in keys {
        if let Some(v) = obj.get(*key)
            && let Some(p) = extract_entry_file(v)
        {
            return Some(p);
        }
    }
    None
}

fn extract_path_arg(args: &Value) -> Option<String> {
    for key in [
        "path",
        "file_path",
        "Path",
        "filename",
        "target_file",
        "file",
    ] {
        if let Some(s) = args.get(key).and_then(Value::as_str)
            && !s.trim().is_empty()
        {
            return Some(s.to_owned());
        }
    }
    None
}

fn normalize_rel_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(last) = parts.last()
                    && *last != ".."
                {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let normalized = parts.join("/");
    if normalized.is_empty() && !replaced.trim_matches('/').is_empty() {
        return ".".to_owned();
    }
    if cfg!(windows) {
        normalized.to_ascii_lowercase()
    } else {
        normalized
    }
}

/// Checks whether `haystack` contains `needle` bounded on both sides by non-identifier chars.
fn contains_word_boundary(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(needle) {
        let start = offset + pos;
        let end = start + needle.len();
        let left_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident(c));
        let right_ok = haystack[end..].chars().next().is_none_or(|c| !is_ident(c));
        if left_ok && right_ok {
            return true;
        }
        offset = start + 1;
        while offset < haystack.len() && !haystack.is_char_boundary(offset) {
            offset += 1;
        }
    }
    false
}

fn is_search_shell_command(cmd: &str) -> bool {
    let first = cmd
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let base = first.rsplit(['/', '\\']).next().unwrap_or(&first);
    let base = base.strip_suffix(".exe").unwrap_or(base);
    matches!(
        base,
        "rg" | "grep" | "ag" | "fd" | "find" | "ls" | "dir" | "select-string" | "get-childitem"
    ) || (base == "git"
        && cmd
            .split_whitespace()
            .nth(1)
            .is_some_and(|sub| matches!(sub, "grep" | "ls-files" | "status" | "log" | "diff")))
}

/// Extracts public symbol names declared in `old_text` or `new_text` (Rust, TS/JS, Python).
fn touched_public_symbols(old_text: Option<&str>, new_text: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for text in [old_text, new_text].into_iter().flatten() {
        for line in text.lines() {
            let trimmed = line.trim();
            let rust_trimmed = trimmed
                .strip_prefix("pub(crate) ")
                .or_else(|| trimmed.strip_prefix("pub(super) "))
                .unwrap_or(trimmed);
            let rest = if rust_trimmed != trimmed {
                rust_trimmed
                    .strip_prefix("async fn ")
                    .or_else(|| rust_trimmed.strip_prefix("const fn "))
                    .or_else(|| rust_trimmed.strip_prefix("fn "))
                    .or_else(|| rust_trimmed.strip_prefix("struct "))
                    .or_else(|| rust_trimmed.strip_prefix("enum "))
                    .or_else(|| rust_trimmed.strip_prefix("trait "))
                    .or_else(|| rust_trimmed.strip_prefix("type "))
                    .or_else(|| rust_trimmed.strip_prefix("const "))
                    .or_else(|| rust_trimmed.strip_prefix("static "))
                    .or_else(|| rust_trimmed.strip_prefix("mod "))
            } else {
                trimmed
                    .strip_prefix("pub async fn ")
                    .or_else(|| trimmed.strip_prefix("pub const fn "))
                    .or_else(|| trimmed.strip_prefix("pub fn "))
                    .or_else(|| trimmed.strip_prefix("pub struct "))
                    .or_else(|| trimmed.strip_prefix("pub enum "))
                    .or_else(|| trimmed.strip_prefix("pub trait "))
                    .or_else(|| trimmed.strip_prefix("pub type "))
                    .or_else(|| trimmed.strip_prefix("pub const "))
                    .or_else(|| trimmed.strip_prefix("pub static "))
                    .or_else(|| trimmed.strip_prefix("pub mod "))
                    .or_else(|| trimmed.strip_prefix("export async function "))
                    .or_else(|| trimmed.strip_prefix("export function "))
                    .or_else(|| trimmed.strip_prefix("export class "))
                    .or_else(|| trimmed.strip_prefix("export interface "))
                    .or_else(|| trimmed.strip_prefix("export type "))
                    .or_else(|| trimmed.strip_prefix("export const "))
                    .or_else(|| line.strip_prefix("async def "))
                    .or_else(|| line.strip_prefix("def "))
                    .or_else(|| line.strip_prefix("class "))
            };
            if let Some(after) = rest {
                let name: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                // Skip private Python helpers prefixed with `_`.
                let is_py_private = (line.starts_with("def ")
                    || line.starts_with("async def ")
                    || line.starts_with("class "))
                    && name.starts_with('_');
                if !name.is_empty() && !is_py_private && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

/// Returns `true` when stripping whole-line comments and collapsing whitespace leaves `old` and `new` identical.
/// Bails out (`false`) if either snippet contains string/raw-string delimiters so multiline string edits
/// starting with `//` or `/*` never bypass GateGuard.
fn is_comment_or_whitespace_only_edit(path: &str, old: &str, new: &str) -> bool {
    if contains_multiline_string_marker(old) || contains_multiline_string_marker(new) {
        return false;
    }
    let hash_comments = {
        let lower = path.to_ascii_lowercase();
        lower.ends_with(".py")
            || lower.ends_with(".sh")
            || lower.ends_with(".bash")
            || lower.ends_with(".zsh")
            || lower.ends_with(".yaml")
            || lower.ends_with(".yml")
            || lower.ends_with(".toml")
            || lower.ends_with(".rb")
    };
    strip_comments_and_ws(old, hash_comments) == strip_comments_and_ws(new, hash_comments)
}

fn contains_multiline_string_marker(text: &str) -> bool {
    text.contains("r#\"")
        || text.contains("r\"")
        || text.contains("\"\"\"")
        || text.contains("'''")
        || text.contains('`')
        || text.contains('"')
}

fn strip_comments_and_ws(text: &str, hash_comments: bool) -> String {
    let mut out = String::new();
    let mut in_block = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if in_block {
            if trimmed.contains("*/") {
                in_block = false;
            }
            continue;
        }
        if trimmed.starts_with("/*") {
            if !trimmed.contains("*/") {
                in_block = true;
            }
            continue;
        }
        if trimmed.starts_with("//") || (hash_comments && trimmed.starts_with('#')) {
            continue;
        }
        for tok in trimmed.split_whitespace() {
            out.push_str(tok);
            out.push(' ');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::CapabilityGrant;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn sentinel_policy_enforces_exec_and_destructive_hard_block_through_gate() {
        let dir = tempdir().unwrap();
        let mut policy = SentinelPolicy::for_workspace(dir.path())
            .unwrap()
            .with_hard_block_destructive_shell(true);
        policy.add_grant(CapabilityGrant::ExecPrefix {
            prefix: "git".to_owned(),
        });
        policy.add_grant(CapabilityGrant::ExecPrefix {
            prefix: "git push --force".to_owned(),
        });

        let mut gate = ExecutionGate::stateless();
        assert!(matches!(
            gate.evaluate(
                "shell",
                &json!({"action": "exec", "command": "git status"}),
                Some(&policy)
            ),
            GateVerdict::Allow { .. }
        ));
        assert!(matches!(
            gate.evaluate(
                "bash",
                &json!({"command": "git push --force origin main"}),
                Some(&policy)
            ),
            GateVerdict::Deny {
                rule: "sentinel_exec_denied",
                ..
            }
        ));
    }

    #[test]
    fn gateguard_denies_first_touch_and_batch_denies_same_file_siblings() {
        let mut gate = ExecutionGate::new(GateConfig {
            gate_guard: true,
            ..GateConfig::default()
        });
        gate.begin_batch();

        // First edit to `src/engine.rs` without prior investigation -> first-touch denial.
        let v1 = gate.evaluate(
            "fs",
            &json!({"action": "edit", "path": "src/engine.rs", "old_text": "a()", "new_text": "b()"}),
            None,
        );
        assert!(matches!(
            v1,
            GateVerdict::Deny {
                rule: "gateguard_first_touch",
                ref reason
            } if reason.contains("code file")
        ));

        // Second edit to the same file in the same parallel batch -> batch-deny!
        let v2 = gate.evaluate(
            "fs",
            &json!({"action": "edit", "path": "src/engine.rs", "old_text": "c()", "new_text": "d()"}),
            None,
        );
        assert!(matches!(
            v2,
            GateVerdict::Deny {
                rule: "gateguard_batch_deny",
                ..
            }
        ));

        // Next batch after model has read the denial -> allowed.
        gate.begin_batch();
        let v3 = gate.evaluate(
            "fs",
            &json!({"action": "edit", "path": "src/engine.rs", "old_text": "a()", "new_text": "b()"}),
            None,
        );
        assert!(matches!(v3, GateVerdict::Allow { .. }));
    }

    #[test]
    fn gateguard_credits_completed_search_and_ignores_read_or_errors() {
        let mut gate = ExecutionGate::new(GateConfig {
            gate_guard: true,
            ..GateConfig::default()
        });

        // Failed search never counts.
        gate.record_completed_call(
            "fs",
            &json!({"action": "search", "path": "src", "query": "policy"}),
            false,
        );
        // Plain read never counts.
        gate.record_completed_call(
            "fs",
            &json!({"action": "read", "path": "src/policy.rs"}),
            true,
        );

        gate.begin_batch();
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/policy.rs", "old_text": "x", "new_text": "y"}),
                None
            ),
            GateVerdict::Deny {
                rule: "gateguard_first_touch",
                ..
            }
        ));

        // Completed search covering `src/router.rs` credits investigation -> passes on first touch!
        gate.record_completed_call(
            "fs",
            &json!({"action": "search", "path": "src", "query": "router"}),
            true,
        );
        gate.begin_batch();
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/router.rs", "old_text": "x", "new_text": "y"}),
                None
            ),
            GateVerdict::Allow { note: Some(ref n) } if n.contains("credited prior investigation")
        ));
    }

    #[test]
    fn gateguard_passes_comment_only_edits_without_marking_checked() {
        let mut gate = ExecutionGate::new(GateConfig {
            gate_guard: true,
            ..GateConfig::default()
        });
        gate.begin_batch();

        // Whitespace/comment-only edit passes with a note.
        let v1 = gate.evaluate(
            "fs",
            &json!({
                "action": "edit",
                "path": "src/lib.rs",
                "old_text": "fn run() {}",
                "new_text": "// doc comment\nfn run() {}"
            }),
            None,
        );
        assert!(matches!(
            v1,
            GateVerdict::Allow { note: Some(ref n) } if n.contains("comment/whitespace-only")
        ));

        // Subsequent real code edit is STILL gated because the file was not marked checked.
        let v2 = gate.evaluate(
            "fs",
            &json!({
                "action": "edit",
                "path": "src/lib.rs",
                "old_text": "fn run() {}",
                "new_text": "fn run() { panic!() }"
            }),
            None,
        );
        assert!(matches!(
            v2,
            GateVerdict::Deny {
                rule: "gateguard_first_touch",
                ..
            }
        ));
    }

    #[test]
    fn gateguard_honors_max_first_touch_denials_cap() {
        let mut gate = ExecutionGate::new(GateConfig {
            gate_guard: true,
            max_first_touch_denials: Some(1),
            ..GateConfig::default()
        });
        gate.begin_batch();
        assert!(matches!(
            gate.evaluate("write_file", &json!({"path": "a.rs"}), None),
            GateVerdict::Deny {
                rule: "gateguard_first_touch",
                ..
            }
        ));
        assert!(matches!(
            gate.evaluate("write_file", &json!({"path": "b.rs"}), None),
            GateVerdict::Allow { note: Some(ref n) } if n.contains("cap_allows")
        ));
    }

    #[test]
    fn target_class_distinguishes_instruction_test_config_prose_and_code() {
        assert_eq!(TargetClass::classify("RULES.md"), TargetClass::Instruction);
        assert_eq!(
            TargetClass::classify("skills/tdd/SKILL.md"),
            TargetClass::Instruction
        );
        assert_eq!(
            TargetClass::classify("tests/integration_test.rs"),
            TargetClass::Test
        );
        assert_eq!(TargetClass::classify("Cargo.toml"), TargetClass::Config);
        assert_eq!(TargetClass::classify("README.md"), TargetClass::Prose);
        assert_eq!(TargetClass::classify("src/engine.rs"), TargetClass::Code);
    }

    #[test]
    fn graph_backed_gateguard_requires_code_graph_for_public_symbol_edits() {
        let mut gate = ExecutionGate::new(GateConfig {
            gate_guard: true,
            batch_deny: true,
            max_first_touch_denials: None,
            code_graph_active: true,
        });

        // Plain text search alone is NOT sufficient when Code Graph is active and a public fn is edited.
        gate.record_completed_call(
            "fs",
            &json!({"action": "search", "path": "src", "query": "rates_for_model"}),
            true,
        );
        gate.begin_batch();
        let v1 = gate.evaluate(
            "fs",
            &json!({
                "action": "edit",
                "path": "src/domain.rs",
                "old_text": "pub fn rates_for_model(id: &str) -> f64",
                "new_text": "pub fn rates_for_model(id: &str, tier: Tier) -> f64"
            }),
            None,
        );
        assert!(matches!(
            v1,
            GateVerdict::Deny {
                rule: "gateguard_graph_impact",
                ref reason
            } if reason.contains("rates_for_model")
        ));

        // After running `mcp` `trace_path` on `rates_for_model`, a new file editing `parse_config`
        // or `rates_for_model` passes on first touch!
        gate.record_completed_call(
            "mcp",
            &json!({
                "tool": "trace_path",
                "arguments": {"function_name": "authorize_exec", "direction": "inbound"}
            }),
            true,
        );
        gate.begin_batch();
        let v2 = gate.evaluate(
            "fs",
            &json!({
                "action": "edit",
                "path": "src/policy.rs",
                "old_text": "pub fn authorize_exec(&self, cmd: &str)",
                "new_text": "pub fn authorize_exec(&self, cmd: &str, strict: bool)"
            }),
            None,
        );
        assert!(matches!(v2, GateVerdict::Allow { .. }));

        // Full-file write (`fs.write` with `content`) touching a public symbol is also gated,
        // and repeating the exact same edit without running Code Graph stays denied!
        gate.begin_batch();
        let w1 = gate.evaluate(
            "fs",
            &json!({
                "action": "write",
                "path": "src/new_api.rs",
                "content": "pub fn launch() {}\n"
            }),
            None,
        );
        assert!(matches!(
            w1,
            GateVerdict::Deny {
                rule: "gateguard_graph_impact",
                ..
            }
        ));
        gate.begin_batch();
        let w2 = gate.evaluate(
            "fs",
            &json!({
                "action": "write",
                "path": "src/new_api.rs",
                "content": "pub fn launch() {}\n"
            }),
            None,
        );
        assert!(matches!(
            w2,
            GateVerdict::Deny {
                rule: "gateguard_graph_impact",
                ..
            }
        ));
    }

    #[test]
    fn comment_filter_never_skips_rust_attributes_pointer_writes_or_urls() {
        assert!(!is_comment_or_whitespace_only_edit(
            "src/lib.rs",
            "#![forbid(unsafe_code)]",
            "#![allow(unsafe_code)]"
        ));
        assert!(!is_comment_or_whitespace_only_edit(
            "src/lib.rs",
            "*count = 1;",
            "*count = 999;"
        ));
        assert!(!is_comment_or_whitespace_only_edit(
            "src/lib.rs",
            r#"const U: &str = "https://good.test";"#,
            r#"const U: &str = "https://evil.test";"#
        ));
        assert!(!is_comment_or_whitespace_only_edit(
            "src/lib.rs",
            "let s = r#\"\n// old line\n\"#;",
            "let s = r#\"\n// new line\n\"#;"
        ));
    }

    #[test]
    fn word_boundary_path_norm_get_code_snippet_and_py_rust_symbols() {
        assert_eq!(
            normalize_rel_path("././src/../src/engine.rs"),
            "src/engine.rs"
        );
        assert!(!contains_word_boundary("validate", "id"));
        assert!(contains_word_boundary("fn id()", "id"));
        assert!(!contains_word_boundary("run_main", "main"));
        assert!(contains_word_boundary("src/main.rs", "main"));

        let syms = touched_public_symbols(
            Some(
                "pub const MAX: usize = 1;\npub static FLAG: bool = false;\npub mod inner;\npub(crate) fn helper() {}\ndef public_py():\n    pass\ndef _priv():\n    pass\n",
            ),
            None,
        );
        assert!(syms.contains(&"MAX".to_owned()));
        assert!(syms.contains(&"FLAG".to_owned()));
        assert!(syms.contains(&"inner".to_owned()));
        assert!(syms.contains(&"helper".to_owned()));
        assert!(syms.contains(&"public_py".to_owned()));
        assert!(!syms.contains(&"_priv".to_owned()));

        // `get_code_snippet` is recorded as a graph investigation, and `validate` does NOT credit `id`.
        let mut gate = ExecutionGate::new(GateConfig {
            gate_guard: true,
            code_graph_active: true,
            ..GateConfig::default()
        });
        gate.record_completed_call(
            "mcp",
            &json!({"tool": "trace_path", "arguments": {"function_name": "validate"}}),
            true,
        );
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/api.rs", "old_text": "pub fn id() {}", "new_text": "pub fn id() { 1 }"}),
                None,
            ),
            GateVerdict::Deny { rule: "gateguard_graph_impact", .. }
        ));
        // Batch-deny catches normalized alternate spelling of the same path.
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/../src/api.rs", "old_text": "a", "new_text": "b"}),
                None,
            ),
            GateVerdict::Deny { rule: "gateguard_batch_deny", .. }
        ));
        gate.begin_batch();
        gate.record_completed_call(
            "mcp",
            &json!({"tool": "get_code_snippet", "arguments": {"qualified_name": "api.id"}}),
            true,
        );
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/api.rs", "old_text": "pub fn id() {}", "new_text": "pub fn id() { 1 }"}),
                None,
            ),
            GateVerdict::Allow { .. }
        ));
    }

    #[test]
    fn graph_scoped_batch_deny_blocks_direct_neighbors_only_when_code_graph_active() {
        let json_output = json!({
            "root": { "file_path": "src/core.rs" },
            "callers": [
                { "file_path": "src/caller.rs", "depth": 1 },
                { "file_path": "src/transitive.rs", "depth": 2 }
            ],
            "callees": [
                { "file_path": "src/callee.rs", "depth": 1 }
            ]
        })
        .to_string();

        // When `code_graph_active` is true, denying `src/core.rs` batch-denies direct neighbors
        // (`caller.rs`, `callee.rs`) but NOT depth-2 (`transitive.rs`) or unrelated files.
        let mut gate = ExecutionGate::new(GateConfig {
            gate_guard: true,
            batch_deny: true,
            max_first_touch_denials: None,
            code_graph_active: true,
        });
        gate.record_completed_call_with_output(
            "mcp",
            &json!({"tool": "trace_path", "arguments": {"function_name": "run"}}),
            true,
            &json_output,
        );
        // Mark caller & callee as previously checked so only graph-scoped batch-deny can block them.
        gate.checked_paths
            .insert(normalize_rel_path("src/caller.rs"));
        gate.checked_paths
            .insert(normalize_rel_path("src/callee.rs"));
        gate.checked_paths
            .insert(normalize_rel_path("src/transitive.rs"));
        gate.checked_paths
            .insert(normalize_rel_path("src/unrelated.rs"));

        gate.begin_batch();
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/core.rs", "old_text": "a", "new_text": "b"}),
                None
            ),
            GateVerdict::Deny {
                rule: "gateguard_first_touch",
                ..
            }
        ));
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/caller.rs", "old_text": "a", "new_text": "b"}),
                None
            ),
            GateVerdict::Deny {
                rule: "gateguard_batch_deny",
                ref reason
            } if reason.contains("graph-scoped batch-deny") && reason.contains("core.rs")
        ));
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/callee.rs", "old_text": "a", "new_text": "b"}),
                None
            ),
            GateVerdict::Deny { rule: "gateguard_batch_deny", .. }
        ));
        // Direct-only: depth-2 and unrelated stay allowed.
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/transitive.rs", "old_text": "a", "new_text": "b"}),
                None
            ),
            GateVerdict::Allow { .. }
        ));
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/unrelated.rs", "old_text": "a", "new_text": "b"}),
                None
            ),
            GateVerdict::Allow { .. }
        ));

        // 1-hop non-transitive: A <-> B <-> C; denying A blocks B, NOT C.
        gate.record_graph_neighbors("src/caller.rs", "src/grandcaller.rs");
        gate.checked_paths
            .insert(normalize_rel_path("src/grandcaller.rs"));
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/grandcaller.rs", "old_text": "a", "new_text": "b"}),
                None
            ),
            GateVerdict::Allow { .. }
        ));

        // Next batch clears batch-deny state.
        gate.begin_batch();
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/caller.rs", "old_text": "a", "new_text": "b"}),
                None
            ),
            GateVerdict::Allow { .. }
        ));

        // Plain-text trace_path output also populates direct edges, and `code_graph_active = false`
        // disables graph-scoped batch-deny.
        let mut gate_off = ExecutionGate::new(GateConfig {
            gate_guard: true,
            batch_deny: true,
            max_first_touch_denials: None,
            code_graph_active: false,
        });
        gate_off.record_completed_call_with_output(
            "mcp",
            &json!({"tool": "trace_path", "arguments": {"function_name": "foo"}}),
            true,
            "foo at src/a.rs:10\n  called by bar at src/b.rs:25\n",
        );
        gate_off
            .checked_paths
            .insert(normalize_rel_path("src/b.rs"));
        gate_off.begin_batch();
        assert!(matches!(
            gate_off.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/a.rs", "old_text": "x", "new_text": "y"}),
                None
            ),
            GateVerdict::Deny {
                rule: "gateguard_first_touch",
                ..
            }
        ));
        assert!(matches!(
            gate_off.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/b.rs", "old_text": "x", "new_text": "y"}),
                None
            ),
            GateVerdict::Allow { .. }
        ));
    }

    #[test]
    fn trace_path_json_edges_nodes_and_line_ranges_stay_one_hop() {
        let edges_payload = json!({
            "root": { "file_path": "src/a.rs" },
            "edges": [
                { "from": "src/a.rs", "to": "src/b.rs" },
                { "from": "src/b.rs", "to": "src/c.rs" }
            ],
            "nodes": [
                { "file_path": "src/a.rs" },
                { "file_path": "src/b.rs" },
                { "file_path": "src/c.rs" }
            ]
        })
        .to_string();

        let mut gate = ExecutionGate::new(GateConfig {
            gate_guard: true,
            batch_deny: true,
            max_first_touch_denials: None,
            code_graph_active: true,
        });
        gate.record_completed_call_with_output(
            "mcp",
            &json!({"tool": "trace_path", "arguments": {"function_name": "a"}}),
            true,
            &edges_payload,
        );
        gate.checked_paths.insert(normalize_rel_path("src/b.rs"));
        gate.checked_paths.insert(normalize_rel_path("src/c.rs"));

        gate.begin_batch();
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/a.rs", "old_text": "x", "new_text": "y"}),
                None
            ),
            GateVerdict::Deny {
                rule: "gateguard_first_touch",
                ..
            }
        ));
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/b.rs", "old_text": "x", "new_text": "y"}),
                None
            ),
            GateVerdict::Deny {
                rule: "gateguard_batch_deny",
                ..
            }
        ));
        // `saw_edges` suppresses the `nodes` fallback, so 2-hop `c.rs` stays allowed.
        assert!(matches!(
            gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/c.rs", "old_text": "x", "new_text": "y"}),
                None
            ),
            GateVerdict::Allow { .. }
        ));

        // Plain-text line-range suffix (`src/range.rs:10-25`) is parsed cleanly.
        assert_eq!(strip_line_suffix("src/range.rs:10-25"), "src/range.rs");

        // Multi-hop plain-text trace stays strictly 1-hop (`a <-> b`, `b <-> c`, NOT `a <-> c`).
        let mut text_gate = ExecutionGate::new(GateConfig {
            gate_guard: true,
            batch_deny: true,
            max_first_touch_denials: None,
            code_graph_active: true,
        });
        text_gate.record_completed_call_with_output(
            "mcp",
            &json!({"tool": "trace_path", "arguments": {"function_name": "a"}}),
            true,
            "a at src/a.rs:10\n  called by b at src/b.rs:20\n    called by c at src/c.rs:30\n",
        );
        text_gate
            .checked_paths
            .insert(normalize_rel_path("src/b.rs"));
        text_gate
            .checked_paths
            .insert(normalize_rel_path("src/c.rs"));
        text_gate.begin_batch();
        assert!(matches!(
            text_gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/a.rs", "old_text": "x", "new_text": "y"}),
                None
            ),
            GateVerdict::Deny {
                rule: "gateguard_first_touch",
                ..
            }
        ));
        assert!(matches!(
            text_gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/b.rs", "old_text": "x", "new_text": "y"}),
                None
            ),
            GateVerdict::Deny {
                rule: "gateguard_batch_deny",
                ..
            }
        ));
        assert!(matches!(
            text_gate.evaluate(
                "fs",
                &json!({"action": "edit", "path": "src/c.rs", "old_text": "x", "new_text": "y"}),
                None
            ),
            GateVerdict::Allow { .. }
        ));
    }
}
