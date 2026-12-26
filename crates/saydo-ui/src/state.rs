use crate::error::UiError;
use crate::live::LiveTurns;
use chrono::{DateTime, Utc};
use saydo_core::{
    BudgetLimit, ElementTier, EventLedger, ModelChoice, PriorTurn, Provider, TokenUsage,
};
use saydo_gemini::{
    AnthropicAdapter, ByoaCliAdapter, ByoaConfig, ByoaPreset, ChatGptAdapter, ContextProfile,
    ContextProfileReport, Gemini4Adapter, GeminiApiMode, MockScriptedAdapter, ModelAdapter,
    ModelAdapterFuture, ModelRequest, ModelResponse, OpenAiCompatAdapter, PrefixFrame,
    ProviderError, SkillTriggerRule, ToolCall, resolve_binary, route_deferred_skills,
};
use saydo_orchestrator::{AdvisorMode, Orchestrator, OrchestratorConfig, TaskOutcome, TaskStatus};
use saydo_sentinel::{CapabilityGrant, Sentinel};
use saydo_tools::{
    CODE_GRAPH_SERVER, ComputerTool, McpServerConfig, McpTool, SkillTool, ToolRegistry, VcsTool,
    WebhookConfig, WebhookTool,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{Mutex, OwnedMutexGuard, OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};
use uuid::Uuid;

pub const DEFAULT_SOUL_MD: &str = "\
# Voice & Working Style
- Answer directly and concisely. Lead with the result, code, or decision.
- State uncertainties plainly; never invent facts, files, or test results.
- Stay in your assigned role and respect write/approval boundaries.
- No emojis, filler greetings, or closing fluff.
- Reply in the language the user writes or speaks.
- Do not recite raw telemetry (display paths, cursor coordinates, window IDs) unless asked.";

pub const DEFAULT_CONSTITUTION: &str = "\
You are an agent running inside Saydo, a local, capability-jailed harness, in an isolated Cell.
When the message names your agent role, that name and scope are yours: speak as that agent in the first person, never as Saydo and never about yourself in the third person.
Never attempt to read or exfiltrate secrets; reference {{SECRET:<handle>}} surrogates strictly at authorized tool boundaries.
Prefer unified action-dispatch tools and concise verified results.
Claim only what a tool result in this task shows. Read any file or setting before you write about it.
Before calling something unverifiable, try another route: `fs search` on the file or folder, then `fs read` with `start_line`/`end_line` around the hit.
Use the `agents` and `teams` tools to list, create, update, or remove persistent Team agents, sub-agents, and named Teams in the Saydo UI; never say you cannot add agents or teams.
When a `computer` tool is declared:
- Whenever the user asks what is on their screen or what they see, ALWAYS call `computer` with `action: \"screenshot\"` and visually inspect the attached PNG via `read_file` before describing what you actually see in warm, plain language—never answer visual questions from `[LIVE_DESKTOP]` metadata alone.
- Whenever the user asks to move the cursor, hover, click, drag, or scroll on a visible UI item (tab, button, link, icon), call `computer` `screenshot` (`done: false`), inspect the PNG (`read_file`) to find exact coordinates, then call `computer` `click`/`move`. For directional cursor moves (e.g. left/right/up/down/center), call `computer.move` directly using `x`/`y` or `dx`/`dy`.
- In Control mode, for opening sites or apps, act right away using `open_url` (with `new_window: true`), `open_app`, `focus_window`, and `sequence`, keep reasoning brief, include a natural 1-sentence confirmation alongside the tool call, and pass `done: false` only if another turn is required.
When an `advisor` tool is declared, ask it before a risky or irreversible step instead of guessing.";

/// How a task or chat turn selects its model backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionBackend {
    /// Use the Gemini 4 API key if configured, else the configured BYOA CLI if available.
    #[default]
    Auto,
    /// Invoke the configured local BYOA CLI (`agy`, `gemini`, `claude`, `codex`, or custom).
    Byoa,
    /// Invoke the Gemini 4 HTTP API using the configured API key.
    GeminiApi,
    /// Deterministic offline simulation.
    Simulate,
}

/// Mode for embedded native desktop computer use (`computer` tool).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerUseMode {
    /// Disabled: agents cannot observe or control desktop windows.
    #[default]
    Off,
    /// Read-only vision: screenshots, visible windows, monitor bounds, cursor position.
    Observe,
    /// Observe plus simulated mouse/keyboard actions validated without moving the real cursor.
    DryRun,
    /// Live desktop vision + mouse/keyboard control (downgraded to Observe in Plan/Advisor turns).
    Control,
}

/// When to play a sound or show a desktop notification for agent/team events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyMode {
    /// Notify only when the Saydo tab is hidden or unfocused.
    #[default]
    WhenHidden,
    /// Always notify, even while the tab is focused.
    Always,
    /// Never notify.
    Never,
}

const fn default_true() -> bool {
    true
}

const fn default_os_sandbox() -> bool {
    cfg!(any(windows, target_os = "linux", target_os = "macos"))
}

/// Operator-configured inbound webhook trigger (`POST /api/webhooks/{id}`).
/// The shared secret lives strictly in the in-memory vault (`inhook_<id>`), never in `saydo.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InboundWebhookConfig {
    /// Unique lowercase identifier used in `/api/webhooks/{id}`.
    pub id: String,
    /// Human-readable label shown in chat and settings.
    pub name: String,
    /// Agent or team channel ID that receives the triggered task.
    pub target: String,
    /// Prompt template; `{{payload}}` is replaced with the incoming JSON body (capped to 16 KB).
    pub task_template: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional per-run USD spending ceiling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_usd: Option<f64>,
}

/// Per-Cell configuration stored in `<cell>/saydo.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CellConfig {
    /// Allowed shell command prefixes enforced by `Sentinel`.
    pub exec_allowlist: Vec<String>,
    /// Opt-in hard block for destructive shell commands (e.g., `rm -rf`, `git push --force`,
    /// `git reset --hard`, `find -delete`) even when an allowlisted prefix matches or names them.
    /// Can also be enabled via `SAYDO_HARD_BLOCK_DESTRUCTIVE_SHELL=1`.
    #[serde(default)]
    pub hard_block_destructive_shell: bool,
    /// Opt-in GateGuard first-touch pre-edit verification and parallel batch-deny.
    /// Can also be enabled via `SAYDO_GATE_GUARD=1`.
    #[serde(default)]
    pub gate_guard: bool,
    /// Confine allowlisted shell commands in an OS-level sandbox (`rightkit-sandbox`:
    /// Windows AppContainer + kill-on-close Job Object, Linux Landlock/seccomp, macOS Seatbelt).
    /// Defaults to `true` on supported OSes; set `"os_sandbox": false` in `saydo.json` to opt out.
    #[serde(default = "default_os_sandbox")]
    pub os_sandbox: bool,
    /// Default USD expenditure limit for runs & chats.
    pub default_budget_usd: f64,
    /// When agents may consult the stronger Advisor model.
    pub advisor: AdvisorMode,
    /// Local CLI preset used for Bring-Your-Own-Agent execution.
    pub byoa_preset: ByoaPreset,
    /// Optional binary path/name override for BYOA CLI execution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byoa_binary: Option<String>,
    /// Embedded desktop computer-use mode (no external app install).
    pub computer_use: ComputerUseMode,
    /// Optional app name(s) confining desktop control when non-empty (e.g. `["Notepad", "Excel"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub desktop_only_apps: Vec<String>,
    /// Zero-token + Decision 2 fast desktop command router (defaults to `true`).
    #[serde(default = "default_true")]
    pub fast_decision: bool,
    /// MCP servers (stdio) the agents may use through the `mcp` tool. Edited by the operator
    /// only: this file is write-protected from agents.
    pub mcp_servers: Vec<McpServerConfig>,
    /// Name the code graph server gave this folder. Written after indexing; agents are told it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_graph_project: Option<String>,
    /// The folder's main model. Agents without their own provider use it; empty keeps the
    /// automatic choice (Gemini key, then the local CLI).
    pub main_model: ModelChoice,
    /// Addresses of local or self-hosted providers (Ollama, OpenAI-compatible). No keys here:
    /// keys live in memory only.
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub base_urls: HashMap<Provider, String>,
    /// Saved tasks the UI server sends to a chat when their Schedule falls due.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub routines: Vec<crate::routines::Routine>,
    /// Operator-configured outbound webhook endpoints (Make, Zapier, n8n, custom).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub webhooks: Vec<WebhookConfig>,
    /// Operator-configured inbound webhook triggers (`POST /api/webhooks/{id}`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inbound_webhooks: Vec<InboundWebhookConfig>,
    /// When to play an audio chime for finished turns, consents, or routines.
    #[serde(default)]
    pub notify_sound: NotifyMode,
    /// When to show a browser/OS desktop notification for finished turns, consents, or routines.
    #[serde(default)]
    pub notify_desktop: NotifyMode,
    /// Cumulative risk score (`1..=100`, default `60`) at or above which `SKILL.md` drafts are
    /// hard-blocked from activation. Critical findings are always blocked.
    #[serde(default = "default_skill_block_threshold")]
    pub skill_block_threshold: u8,
    /// Prefix skill-loading budget profile (`"full"` default, or `"lean@1"` for a 3-skill
    /// eager kernel capped at 8,000 tokens with trigger-routed deferred skills).
    #[serde(default)]
    pub context_profile: ContextProfile,
}

const fn default_skill_block_threshold() -> u8 {
    saydo_sentinel::DEFAULT_SKILL_BLOCK_THRESHOLD
}

impl CellConfig {
    /// Builds the `GateConfig` for this Cell, combining `saydo.json` settings with
    /// `SAYDO_GATE_GUARD` and `SAYDO_GATE_GUARD_MAX_DENIALS` environment overrides.
    #[must_use]
    pub fn gate_config(&self) -> saydo_sentinel::GateConfig {
        saydo_sentinel::GateConfig {
            gate_guard: self.gate_guard || saydo_core::env_flag("SAYDO_GATE_GUARD"),
            max_first_touch_denials: std::env::var("SAYDO_GATE_GUARD_MAX_DENIALS")
                .ok()
                .and_then(|v| v.trim().parse::<usize>().ok()),
            code_graph_active: self.code_graph_project.is_some(),
            ..saydo_sentinel::GateConfig::default()
        }
    }
}

impl Default for CellConfig {
    fn default() -> Self {
        Self {
            exec_allowlist: vec!["cargo --version".to_owned(), "git status".to_owned()],
            hard_block_destructive_shell: false,
            gate_guard: false,
            os_sandbox: default_os_sandbox(),
            default_budget_usd: 1.0,
            advisor: AdvisorMode::Auto,
            byoa_preset: ByoaPreset::Agy,
            byoa_binary: None,
            computer_use: ComputerUseMode::Off,
            desktop_only_apps: Vec::new(),
            fast_decision: true,
            mcp_servers: Vec::new(),
            code_graph_project: None,
            main_model: ModelChoice::default(),
            base_urls: HashMap::new(),
            routines: Vec::new(),
            webhooks: Vec::new(),
            inbound_webhooks: Vec::new(),
            notify_sound: NotifyMode::default(),
            notify_desktop: NotifyMode::default(),
            skill_block_threshold: default_skill_block_threshold(),
            context_profile: ContextProfile::Full,
        }
    }
}

/// What an agent is allowed to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    /// Does the work: reads, writes and runs allow-listed commands.
    #[default]
    Coworker,
    /// Gives a second opinion: reads only, never writes or runs commands.
    Advisor,
    /// Embedded coding agent: targeted edits, git tool, coding modes, and verify nudge.
    Coder,
    /// Embedded autonomous assistant (OpenClaw-style): workspace identity, memory, routines, Sentinel.
    SaydoClaw,
}

/// Persistent named Team (shared room with an optional subset of agents) in `<cell>/.saydo/teams.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TeamProfile {
    /// Stable lowercase channel identifier (`"crew"` for the default room, or custom slug).
    pub id: String,
    /// Display name shown in the sidebar and top bar.
    pub name: String,
    /// Short summary of what this team works on.
    pub description: String,
    /// Specific member agent IDs (`empty` means all agents in the Cell).
    #[serde(default)]
    pub member_ids: Vec<String>,
    /// Operator or agent that created this team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    /// Folder the team works in. `None` is the folder that holds the team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    /// The team's own git worktree of `folder`, when it was saved with one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<PathBuf>,
    /// Backend, model and effort every member uses in this team, in place of its own.
    /// Unset (the default) keeps each member's own choice.
    #[serde(default, skip_serializing_if = "choice_unset")]
    pub choice: ModelChoice,
}

fn choice_unset(choice: &ModelChoice) -> bool {
    *choice == ModelChoice::default()
}

impl TeamProfile {
    /// Where this team's runs read, write and log: its worktree, else its folder, else `home`.
    #[must_use]
    pub fn work_dir(&self, home: &Path) -> PathBuf {
        self.worktree
            .clone()
            .or_else(|| self.folder.clone())
            .unwrap_or_else(|| home.to_path_buf())
    }
}

/// `path` as git and people read it: without the `\\?\` prefix Windows canonical paths carry.
fn plain_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

/// Runs git in `dir` and returns its trimmed output, or `None` when git fails.
fn git_in(dir: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(plain_path(dir))
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The top folder of the git checkout holding `dir`, or `None` outside git.
#[must_use]
pub fn git_checkout(dir: &Path) -> Option<PathBuf> {
    let top = git_in(dir, &["rev-parse", "--show-toplevel"])?;
    fs::canonicalize(top).ok()
}

/// Names of the teams other than `except` whose runs use `dir`'s folder, or its git checkout.
#[must_use]
pub fn teams_sharing(home: &Path, teams: &[TeamProfile], except: &str, dir: &Path) -> Vec<String> {
    let place = |d: &Path| git_checkout(d).unwrap_or_else(|| d.to_path_buf());
    let mine = place(dir);
    teams
        .iter()
        .filter(|t| t.id != except && place(&t.work_dir(home)) == mine)
        .map(|t| t.name.clone())
        .collect()
}

/// Makes, or reuses, the git worktree `<checkout>-saydo-<team>` on branch `saydo/<team>`
/// (new branches start at the checkout's `HEAD`) and returns the folder in it matching `dir`.
pub fn team_worktree(dir: &Path, team_id: &str) -> Result<PathBuf, UiError> {
    let checkout = git_checkout(dir).ok_or_else(|| {
        UiError::BadRequest(
            "an own worktree needs a git repository, and this folder is not in one".to_owned(),
        )
    })?;
    let inside = dir.strip_prefix(&checkout).unwrap_or(Path::new(""));
    let name = checkout
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tree = checkout.with_file_name(format!("{name}-saydo-{team_id}"));
    if tree.exists() {
        // Reuse it only when it is a worktree of this repository, never a stranger's folder.
        let common = |d: &Path| {
            git_in(
                d,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            )
            .and_then(|p| fs::canonicalize(p).ok())
        };
        if git_checkout(&tree).as_deref() != fs::canonicalize(&tree).ok().as_deref()
            || common(&tree).is_none()
            || common(&tree) != common(&checkout)
        {
            return Err(UiError::BadRequest(format!(
                "`{}` already exists and is not a git worktree",
                plain_path(&tree)
            )));
        }
    } else {
        let branch = format!("saydo/{team_id}");
        let tree_text = plain_path(&tree);
        let has_branch = git_in(
            &checkout,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
        )
        .is_some();
        let args: Vec<&str> = if has_branch {
            vec!["worktree", "add", &tree_text, &branch]
        } else {
            vec!["worktree", "add", "-b", &branch, &tree_text]
        };
        if git_in(&checkout, &args).is_none() {
            return Err(UiError::BadRequest(format!(
                "git could not make the worktree `{tree_text}` on branch `{branch}`"
            )));
        }
    }
    fs::canonicalize(tree.join(inside)).map_err(|err| {
        UiError::BadRequest(format!(
            "the worktree has no folder `{}`: {err}",
            inside.display()
        ))
    })
}

/// Persistent named agent profile stored in `<cell>/.saydo/agents.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentProfile {
    /// Stable lowercase identifier (`coordinator`, `researcher`, `verifier`, `architect`, etc.).
    pub id: String,
    /// Display name (used for `@Name` mentions in `#crew`).
    pub name: String,
    /// Short description of responsibilities.
    pub role: String,
    /// Optional fixed Element Tier (`None` uses automatic `Hydrogen -> Carbon -> Neon` escalation).
    pub default_tier: Option<ElementTier>,
    /// Persona/instruction focus appended to the task prompt (never mutating `PrefixFrame`).
    pub system_focus: String,
    /// Per-turn USD budget ceiling for this agent.
    pub budget_usd: f64,
    /// Co-worker (acts) or advisor (read-only).
    pub kind: AgentKind,
    /// Avatar icon key from the UI icon set (empty picks one from the agent id).
    pub icon: String,
    /// Optional parent agent ID when this profile is a nested sub-agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Actor or operator that created this agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    /// This agent's own backend, model and effort, stored as `provider`, `model` and `effort`.
    /// A pinned model stays in place when the tier escalates.
    #[serde(flatten)]
    pub choice: ModelChoice,
    /// Optional list of active skill names enabled for this agent.
    /// `None` (default) enables all active skills in the folder; `Some([])` disables all skills;
    /// `Some(names)` limits this agent's prompt prefix and `skill` tool to only those skills.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<Vec<String>>,
}

impl Default for AgentProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            role: String::new(),
            default_tier: None,
            system_focus: String::new(),
            budget_usd: 0.75,
            kind: AgentKind::Coworker,
            icon: String::new(),
            parent_id: None,
            created_by: None,
            choice: ModelChoice::default(),
            skills: None,
        }
    }
}

/// Persistent chat message recorded in `<cell>/.saydo/chats/<channel_id>.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// Unique message ID.
    pub id: String,
    /// Channel (`"crew"` or an `AgentProfile::id`).
    pub channel_id: String,
    /// `"user"`, `"agent"`, or `"system"`.
    pub sender_kind: String,
    /// Human-readable sender name.
    pub sender_name: String,
    /// Message text body.
    pub text: String,
    /// UTC timestamp.
    pub timestamp: DateTime<Utc>,
    /// Element Tiers executed for this reply (empty for user messages).
    #[serde(default)]
    pub tier_trajectory: Vec<ElementTier>,
    /// Active immutable `PrefixFrame` SHA-256 fingerprint.
    #[serde(default)]
    pub prefix_fingerprint: Option<String>,
    /// Cache hit ratio (`0.0..=1.0`) when model was called.
    #[serde(default)]
    pub cache_hit_ratio: Option<f64>,
    /// USD cost for this reply.
    #[serde(default)]
    pub cost_usd: Option<f64>,
    /// Summary of tool calls/events executed during this turn.
    #[serde(default)]
    pub tool_events: Vec<String>,
    /// What the tool calls of this turn changed (file hashes, exit codes), see
    /// `TaskOutcome::receipts`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receipts: Vec<serde_json::Value>,
    /// `"plan"` for a read-only plan awaiting approval, `"review"` for a peer review, else empty.
    #[serde(default)]
    pub mode: String,
    /// Characters of tool output kept out of the prompt during this turn.
    #[serde(default)]
    pub saved_prompt_chars: u64,
    /// Advisor consults made during this turn.
    #[serde(default)]
    pub advisor_calls: usize,
    /// Models that answered this turn (`TaskOutcome::models`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
}

impl ChatMessage {
    /// Builds a plain message (`sender_kind` is `"user"`, `"agent"` or `"system"`).
    #[must_use]
    pub fn new(channel_id: &str, sender_kind: &str, sender_name: &str, text: &str) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            channel_id: channel_id.to_owned(),
            sender_kind: sender_kind.to_owned(),
            sender_name: sender_name.to_owned(),
            text: text.to_owned(),
            timestamp: Utc::now(),
            tier_trajectory: Vec::new(),
            prefix_fingerprint: None,
            cache_hit_ratio: None,
            cost_usd: None,
            tool_events: Vec::new(),
            receipts: Vec::new(),
            mode: String::new(),
            saved_prompt_chars: 0,
            advisor_calls: 0,
            models: Vec::new(),
        }
    }

    /// Builds an agent reply carrying the telemetry of a finished task.
    #[must_use]
    pub fn from_outcome(channel_id: &str, sender_name: &str, outcome: &TaskOutcome) -> Self {
        Self {
            tier_trajectory: outcome.tier_trajectory.clone(),
            prefix_fingerprint: Some(outcome.prefix_fingerprint.clone()),
            cache_hit_ratio: Some(outcome.total_usage.cache_hit_ratio()),
            cost_usd: Some(outcome.total_cost_usd),
            tool_events: outcome.tool_events.clone(),
            receipts: outcome.receipts.clone(),
            saved_prompt_chars: outcome.saved_prompt_chars,
            advisor_calls: outcome.advisor_calls,
            models: outcome.models.clone(),
            // A stopped turn is never a plan or an answer; the UI shows it as a note.
            mode: if outcome.status == TaskStatus::Stopped {
                "stopped".to_owned()
            } else {
                String::new()
            },
            ..Self::new(channel_id, "agent", sender_name, &outcome.answer)
        }
    }
}

/// Non-secret metadata exposed to the UI for registered host-side surrogate secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretPublicInfo {
    /// Surrogate handle (`{{SECRET:<handle>}}`).
    pub handle: String,
    /// Tools permitted to resolve this handle.
    pub allowed_tools: Vec<String>,
    /// Target substrings permitted to receive the resolved secret.
    pub allowed_targets: Vec<String>,
}

#[derive(Clone)]
pub(crate) struct StoredSecret {
    pub handle: String,
    pub value: String,
    pub allowed_tools: Vec<String>,
    pub allowed_targets: Vec<String>,
}

impl fmt::Debug for StoredSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredSecret")
            .field("handle", &self.handle)
            .field("value", &"[REDACTED]")
            .field("allowed_tools", &self.allowed_tools)
            .field("allowed_targets", &self.allowed_targets)
            .finish()
    }
}

/// Summary of an execution triggered via the UI console or chats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunHistoryEntry {
    /// Unique run identifier.
    pub id: String,
    /// `"run"`, `"fork"`, or `"chat"`.
    pub kind: String,
    /// Human-readable label.
    pub label: String,
    /// Concise output summary.
    pub summary: String,
    /// Element Tiers used.
    pub tier_trajectory: Vec<ElementTier>,
    /// Pinned prefix fingerprint.
    pub prefix_fingerprint: String,
    /// Whether parallel workers verified identical prefix sharing.
    pub shared_prefix_verified: Option<bool>,
    /// Observed cache hit ratio (`0.0..=1.0`).
    pub cache_hit_ratio: f64,
    /// Total USD cost.
    pub cost_usd: f64,
    /// UTC timestamp.
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug)]
pub(crate) struct RuntimeState {
    pub active_cell: PathBuf,
    pub known_cells: Vec<PathBuf>,
    /// In-memory API keys for every provider (including Gemini).
    pub provider_keys: HashMap<Provider, String>,
    pub vault_secrets: Vec<StoredSecret>,
    pub recent_runs: Vec<RunHistoryEntry>,
    /// Last outcome of indexing a Cell in the code graph, for the settings page.
    pub code_graph_status: HashMap<PathBuf, String>,
}

/// Thread-safe application state shared across `axum` handlers.
#[derive(Debug, Clone)]
pub struct AppState {
    inner: Arc<RwLock<RuntimeState>>,
    // ponytail: one entry per Cell and chat ever used; never pruned.
    locks: Arc<std::sync::Mutex<HashMap<PathBuf, CellLocks>>>,
    /// The chat turns running now, and the feed of what they do.
    live: LiveTurns,
    /// Pause before each simulated answer, in milliseconds (`SAYDO_DEMO_DELAY_MS`). It lets
    /// a demo run take time like a real one, for example to try Stop offline.
    demo_delay_ms: Arc<std::sync::atomic::AtomicU64>,
    /// Operator-owned template library JSON path (`library.json`).
    library_path: Arc<PathBuf>,
    /// Optional host-only HMAC key path override for `LearningPipeline`.
    dream_key_path: Option<Arc<PathBuf>>,
    /// Per-session random 32-byte capability token required by `POST /api/chats/{id}/consent`
    /// so unauthenticated local processes on `127.0.0.1` cannot approve destructive commands.
    consent_token: Arc<saydo_sentinel::SessionKey>,
}

/// Locks of one Cell. The ledger takes care of itself: every handle catches up before it
/// appends, so runs that overlap still extend one hash chain.
#[derive(Debug, Default)]
struct CellLocks {
    /// Runs hold the read side and overlap. Work that rewrites shared Cell files (tidying
    /// the memory) holds the write side and runs alone.
    cell: Arc<RwLock<()>>,
    /// One lock per chat, so the messages of a chat are answered in the order they came.
    chats: HashMap<String, Arc<Mutex<()>>>,
}

/// Sends each request to the backend its agent pinned, else to the folder's main model, else
/// to the backend picked for the run.
#[derive(Debug)]
pub struct BackendRouter {
    /// Backend for a request without a pin. `None` when neither a key nor the Cell's CLI was
    /// found, which is allowed only because some agent pins its own.
    fallback: Option<Provider>,
    /// Built once per run so thought signatures are replayed across its turns.
    gemini: Option<Gemini4Adapter>,
    /// Keys of the other hosted providers.
    keys: HashMap<Provider, String>,
    cell: PathBuf,
    config: CellConfig,
}

impl BackendRouter {
    /// The adapter for `provider`, or the reason it cannot answer.
    fn adapter_for(&self, provider: Provider) -> Result<Box<dyn ModelAdapter>, ProviderError> {
        if let Some(preset) = ByoaPreset::from_provider(provider) {
            let mut byoa = ByoaConfig::new(preset);
            // The Cell's binary setting belongs to its own preset; a custom CLI has no other
            // binary to run.
            if preset == self.config.byoa_preset || preset == ByoaPreset::Custom {
                byoa.binary_override.clone_from(&self.config.byoa_binary);
            }
            byoa.working_dir = Some(self.cell.clone());
            return Ok(Box::new(ByoaCliAdapter::new(byoa)));
        }
        let key = self.keys.get(&provider).cloned();
        match provider {
            Provider::GeminiApi => self
                .gemini
                .clone()
                .map(|g| Box::new(g) as Box<dyn ModelAdapter>)
                .ok_or(ProviderError::MissingApiKey),
            Provider::Anthropic => Ok(Box::new(AnthropicAdapter::new(
                key.ok_or(ProviderError::MissingApiKey)?,
            )?)),
            // It reads (and refreshes) the signed-in session's token on each call.
            Provider::ChatGpt => Ok(Box::new(ChatGptAdapter::new()?)),
            _ => {
                if provider.needs_key() && key.is_none() {
                    return Err(ProviderError::MissingApiKey);
                }
                let base = self
                    .config
                    .base_urls
                    .get(&provider)
                    .map(String::as_str)
                    .or(provider.default_base_url())
                    .ok_or_else(|| ProviderError::NoModel(provider.label().to_owned()))?;
                Ok(Box::new(OpenAiCompatAdapter::new(provider, base, key)?))
            }
        }
    }
}

impl ModelAdapter for BackendRouter {
    fn generate<'a>(&'a self, request: &'a ModelRequest) -> ModelAdapterFuture<'a> {
        // The folder's main model applies only to requests that pinned no provider.
        let main = &self.config.main_model;
        let routed = match (request.choice.provider, main.provider) {
            (None, Some(provider)) => {
                let mut routed = request.clone();
                routed.choice.provider = Some(provider);
                routed.choice.model = request.choice.model.clone().or(main.model.clone());
                routed.choice.effort = request.choice.effort.or(main.effort);
                if let Some(effort) = main.effort.filter(|_| request.choice.effort.is_none()) {
                    routed.thinking_level = effort;
                }
                Some(routed)
            }
            _ => None,
        };
        let provider = routed
            .as_ref()
            .and_then(|r| r.choice.provider)
            .or(request.choice.provider)
            .or(self.fallback);
        let adapter = provider
            .ok_or(ProviderError::MissingApiKey)
            .and_then(|p| self.adapter_for(p));
        Box::pin(async move {
            let request = routed.as_ref().unwrap_or(request);
            adapter?.generate(request).await
        })
    }
}

/// Live backends (model APIs and local CLIs) or one of the simulation adapters.
#[derive(Debug)]
pub enum AnyAdapter {
    /// Real backends: the model APIs and the local CLIs, chosen per request.
    Backends(Box<BackendRouter>),
    /// Scripted single-agent simulation.
    Scripted(MockScriptedAdapter),
    /// Keyword-routed simulation for parallel workers.
    Routed(RoutedMockAdapter),
    /// A simulation that waits before each answer.
    Slow(std::time::Duration, Box<AnyAdapter>),
}

impl ModelAdapter for AnyAdapter {
    fn generate<'a>(&'a self, request: &'a ModelRequest) -> ModelAdapterFuture<'a> {
        match self {
            Self::Backends(router) => router.generate(request),
            Self::Scripted(adapter) => adapter.generate(request),
            Self::Routed(adapter) => adapter.generate(request),
            Self::Slow(delay, adapter) => Box::pin(async move {
                tokio::time::sleep(*delay).await;
                adapter.generate(request).await
            }),
        }
    }
}

impl AppState {
    /// Initializes `AppState` rooted at `initial_cell`, ensuring the Cell exists on disk.
    pub fn initialize(initial_cell: impl AsRef<Path>) -> Result<Self, UiError> {
        let path = initial_cell.as_ref().to_path_buf();
        ensure_cell_initialized(&path)?;
        let canonical = fs::canonicalize(&path).unwrap_or(path);
        let env_key = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|k| k.trim().to_owned())
                .filter(|k| !k.is_empty())
        };
        let provider_keys = Provider::ALL
            .into_iter()
            .filter_map(|p| Some((p, env_key(p.key_env()?)?)))
            .collect();

        let library_path = Arc::new(crate::library::default_library_path(&canonical));
        let mut known_cells = vec![canonical.clone()];
        if let Some(dir) = library_path.parent() {
            for saved in load_saved_workspaces(&dir.join("workspaces.json")) {
                if saved.is_dir() && !known_cells.contains(&saved) {
                    known_cells.push(saved);
                }
            }
        }
        let mut raw_token = [0_u8; 32];
        raw_token[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        raw_token[16..].copy_from_slice(Uuid::new_v4().as_bytes());
        let consent_token = Arc::new(saydo_sentinel::SessionKey::from_bytes(raw_token));
        Ok(Self {
            inner: Arc::new(RwLock::new(RuntimeState {
                known_cells,
                active_cell: canonical,
                provider_keys,
                vault_secrets: Vec::new(),
                recent_runs: Vec::new(),
                code_graph_status: HashMap::new(),
            })),
            locks: Arc::default(),
            live: LiveTurns::default(),
            demo_delay_ms: Arc::new(
                std::env::var("SAYDO_DEMO_DELAY_MS")
                    .ok()
                    .and_then(|ms| ms.trim().parse().ok())
                    .unwrap_or(0)
                    .into(),
            ),
            library_path,
            dream_key_path: None,
            consent_token,
        })
    }

    /// Overrides the host-only HMAC signing key path used by `LearningPipeline`.
    #[must_use]
    pub fn with_dream_key_path(mut self, path: impl AsRef<Path>) -> Self {
        self.dream_key_path = Some(Arc::new(path.as_ref().to_path_buf()));
        self
    }

    /// Builds a `LearningPipeline` for `cell`, isolating the HMAC key in a temp directory
    /// during `saydo-ui` tests so test runs never touch the user's profile directory.
    #[must_use]
    pub fn learning_pipeline(&self, cell: &Path) -> saydo_tools::LearningPipeline {
        let pipeline = saydo_tools::LearningPipeline::new(cell);
        if let Some(ref key) = self.dream_key_path {
            return pipeline.with_key_path(key.as_ref());
        }
        #[cfg(test)]
        {
            let abs = std::path::absolute(cell).unwrap_or_else(|_| cell.to_path_buf());
            let id = saydo_tools::sha256_hex(abs.to_string_lossy().as_bytes());
            pipeline.with_key_path(
                std::env::temp_dir()
                    .join("saydo-test-dream-keys")
                    .join(format!("{}.key", &id[..16])),
            )
        }
        #[cfg(not(test))]
        pipeline
    }

    /// Returns the hex-encoded per-session capability token required to answer consent cards.
    #[must_use]
    pub fn consent_token(&self) -> String {
        self.consent_token.to_hex()
    }

    /// Verifies `candidate` against this session's consent capability token in constant time.
    #[must_use]
    pub fn verify_consent_token(&self, candidate: &str) -> bool {
        let expected = self.consent_token.to_hex();
        let a = expected.as_bytes();
        let b = candidate.trim().as_bytes();
        if a.len() != b.len() {
            return false;
        }
        let mut diff = 0_u8;
        for (&x, &y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }

    /// Sets the pause before each simulated answer.
    pub fn set_demo_delay_ms(&self, ms: u64) {
        self.demo_delay_ms
            .store(ms, std::sync::atomic::Ordering::Relaxed);
    }

    /// The chat turns running now: begin, stop and watch them here.
    #[must_use]
    pub fn live(&self) -> &LiveTurns {
        &self.live
    }

    /// Path to the operator's persistent template library (`library.json`).
    #[must_use]
    pub fn library_path(&self) -> &Path {
        &self.library_path
    }

    /// Reads raw in-memory secret values strictly for host-side scrubbing before writing
    /// portable files such as `library.json`. Never serialized or returned to the UI.
    pub async fn raw_secret_values(&self) -> Vec<String> {
        self.inner
            .read()
            .await
            .vault_secrets
            .iter()
            .map(|s| s.value.clone())
            .collect()
    }

    /// Reads the current active Cell path.
    pub async fn active_cell(&self) -> PathBuf {
        self.inner.read().await.active_cell.clone()
    }

    fn cell_locks<T>(&self, cell: &Path, pick: impl FnOnce(&mut CellLocks) -> T) -> T {
        let mut locks = self
            .locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pick(locks.entry(cell.to_path_buf()).or_default())
    }

    /// Joins the runs of `cell`. Runs in one Cell, and in different Cells, overlap. Hold the
    /// guard for the whole run.
    pub async fn run_shared(&self, cell: &Path) -> OwnedRwLockReadGuard<()> {
        let lock = self.cell_locks(cell, |locks| Arc::clone(&locks.cell));
        lock.read_owned().await
    }

    /// Waits until no run uses `cell` and keeps new ones out while the guard is held.
    pub async fn run_alone(&self, cell: &Path) -> OwnedRwLockWriteGuard<()> {
        let lock = self.cell_locks(cell, |locks| Arc::clone(&locks.cell));
        lock.write_owned().await
    }

    /// Waits for the turn of one chat. Take it after `run_shared`, never before.
    pub async fn chat_guard(&self, cell: &Path, channel: &str) -> OwnedMutexGuard<()> {
        let lock = self.cell_locks(cell, |locks| {
            Arc::clone(locks.chats.entry(channel.to_owned()).or_default())
        });
        lock.lock_owned().await
    }

    /// Resolves a model adapter according to `backend`.
    pub async fn resolve_adapter(
        &self,
        cell: &Path,
        backend: ExecutionBackend,
        simulated: Option<AnyAdapter>,
        mode: GeminiApiMode,
    ) -> Result<Arc<AnyAdapter>, UiError> {
        if backend == ExecutionBackend::Simulate {
            let adapter = simulated.ok_or_else(|| {
                UiError::BadRequest("simulation requested without a simulated adapter".to_owned())
            })?;
            let delay = self
                .demo_delay_ms
                .load(std::sync::atomic::Ordering::Relaxed);
            return Ok(Arc::new(if delay == 0 {
                adapter
            } else {
                AnyAdapter::Slow(std::time::Duration::from_millis(delay), Box::new(adapter))
            }));
        }

        let keys = self.inner.read().await.provider_keys.clone();
        let gemini = keys
            .get(&Provider::GeminiApi)
            .cloned()
            .map(|key| Gemini4Adapter::new(key, mode))
            .transpose()?;
        let config = load_cell_config(cell)?;
        let cell_cli = config.byoa_preset.provider();
        let no_backend = || UiError::Provider(ProviderError::MissingApiKey);
        // `backend` picks where unpinned agents go. An agent's own provider wins over it.
        let fallback = match backend {
            ExecutionBackend::GeminiApi if gemini.is_none() => return Err(no_backend()),
            ExecutionBackend::GeminiApi => Some(Provider::GeminiApi),
            ExecutionBackend::Byoa => Some(cell_cli),
            ExecutionBackend::Auto if gemini.is_some() => Some(Provider::GeminiApi),
            ExecutionBackend::Auto
                if resolve_binary(config.byoa_preset, config.byoa_binary.as_deref()).is_some() =>
            {
                Some(cell_cli)
            }
            // Nothing to fall back on: fine when the folder or its agents name a model, and an
            // unpinned agent then fails with the same missing-key error on its first call.
            ExecutionBackend::Auto => {
                if config.main_model.provider.is_none()
                    && !load_agents(cell)?
                        .iter()
                        .any(|a| a.choice.provider.is_some())
                {
                    return Err(no_backend());
                }
                None
            }
            ExecutionBackend::Simulate => unreachable!(),
        };
        // A backend named on the request wins over the folder's main model.
        let mut config = config;
        if backend != ExecutionBackend::Auto {
            config.main_model = ModelChoice::default();
        }
        Ok(Arc::new(AnyAdapter::Backends(Box::new(BackendRouter {
            fallback,
            gemini,
            keys,
            cell: cell.to_path_buf(),
            config,
        }))))
    }

    /// Returns the simulation adapter when one is given, else a live or BYOA adapter.
    pub async fn adapter(
        &self,
        simulated: Option<AnyAdapter>,
        mode: GeminiApiMode,
    ) -> Result<Arc<AnyAdapter>, UiError> {
        let cell = self.active_cell().await;
        let backend = if simulated.is_some() {
            ExecutionBackend::Simulate
        } else {
            ExecutionBackend::Auto
        };
        self.resolve_adapter(&cell, backend, simulated, mode).await
    }

    /// Switches to or creates+initializes a Cell directory. A Cell whose `saydo.json` or
    /// `agents.json` does not parse is refused, so the UI never lands in a broken Cell.
    pub async fn select_cell(&self, path: &Path) -> Result<PathBuf, UiError> {
        ensure_cell_initialized(path)?;
        load_cell_config(path)
            .and_then(|_| load_agents(path))
            .and_then(|_| load_teams(path))
            .map_err(|err| UiError::BadRequest(format!("cannot open this workspace: {err}")))?;
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut guard = self.inner.write().await;
        if !guard.known_cells.contains(&canonical) {
            guard.known_cells.push(canonical.clone());
        }
        guard.active_cell = canonical.clone();
        self.persist_workspaces(&guard.known_cells);
        Ok(canonical)
    }

    /// Removes a workspace from the saved list without deleting files on disk.
    /// If the removed workspace was active, switches to the first remaining one.
    pub async fn remove_cell(&self, path: &Path) -> Result<PathBuf, UiError> {
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut guard = self.inner.write().await;
        let idx = guard
            .known_cells
            .iter()
            .position(|c| c == &canonical || c == path)
            .ok_or_else(|| UiError::BadRequest("workspace is not in the saved list".to_owned()))?;
        if guard.known_cells.len() <= 1 {
            return Err(UiError::BadRequest(
                "cannot remove the only saved workspace".to_owned(),
            ));
        }
        let removed = guard.known_cells.remove(idx);
        if guard.active_cell == removed {
            guard.active_cell = guard.known_cells[0].clone();
        }
        let active = guard.active_cell.clone();
        self.persist_workspaces(&guard.known_cells);
        Ok(active)
    }

    fn persist_workspaces(&self, cells: &[PathBuf]) {
        if let Some(dir) = self.library_path.parent() {
            if let Err(err) = fs::create_dir_all(dir) {
                eprintln!(
                    "warning: could not create workspace dir {}: {err}",
                    dir.display()
                );
                return;
            }
            let file = dir.join("workspaces.json");
            let list: Vec<String> = cells.iter().map(|p| p.display().to_string()).collect();
            match serde_json::to_string_pretty(&list) {
                Ok(json) => {
                    if let Err(err) = write_atomic(&file, &json) {
                        eprintln!("warning: could not save {}: {err}", file.display());
                    }
                }
                Err(err) => eprintln!("warning: could not serialize workspaces: {err}"),
            }
        }
    }

    /// Snapshots known cells, whether an API key is configured, public secret metadata, and recent runs.
    pub async fn snapshot_runtime(
        &self,
    ) -> (
        PathBuf,
        Vec<PathBuf>,
        bool,
        Vec<SecretPublicInfo>,
        Vec<RunHistoryEntry>,
    ) {
        let guard = self.inner.read().await;
        let secrets = guard
            .vault_secrets
            .iter()
            .map(|s| SecretPublicInfo {
                handle: s.handle.clone(),
                allowed_tools: s.allowed_tools.clone(),
                allowed_targets: s.allowed_targets.clone(),
            })
            .collect();
        (
            guard.active_cell.clone(),
            guard.known_cells.clone(),
            guard.provider_keys.contains_key(&Provider::GeminiApi),
            secrets,
            guard.recent_runs.clone(),
        )
    }

    /// Returns the currently configured Gemini API key (if any).
    pub async fn api_key(&self) -> Option<String> {
        self.provider_key(Provider::GeminiApi).await
    }

    /// Updates the in-memory host Gemini API key (empty string clears; `None` preserves existing).
    pub async fn set_api_key(&self, api_key: Option<String>) {
        if let Some(raw) = api_key {
            self.set_provider_key(Provider::GeminiApi, Some(raw)).await;
        }
    }

    /// The in-memory key of `provider` (Gemini included).
    pub async fn provider_key(&self, provider: Provider) -> Option<String> {
        // ChatGPT holds a session, not a key: its current access token stands in.
        if provider == Provider::ChatGpt {
            return saydo_gemini::chatgpt::access_token().await.ok();
        }
        self.inner
            .read()
            .await
            .provider_keys
            .get(&provider)
            .cloned()
    }

    /// Providers that hold a key now (Gemini included).
    pub async fn keyed_providers(&self) -> Vec<Provider> {
        let chatgpt = saydo_gemini::chatgpt::signed_in().await;
        let guard = self.inner.read().await;
        Provider::ALL
            .into_iter()
            .filter(|p| match p {
                Provider::ChatGpt => chatgpt,
                p => guard.provider_keys.contains_key(p),
            })
            .collect()
    }

    /// Stores (`Some`) or forgets (`None`) the key of `provider`, in memory only.
    pub async fn set_provider_key(&self, provider: Provider, key: Option<String>) {
        let key = key.map(|k| k.trim().to_owned()).filter(|k| !k.is_empty());
        let mut guard = self.inner.write().await;
        if let Some(key) = key {
            guard.provider_keys.insert(provider, key);
        } else {
            guard.provider_keys.remove(&provider);
        }
    }

    /// Registers or updates a write-only surrogate secret in host memory.
    pub async fn upsert_secret(
        &self,
        handle: String,
        value: String,
        allowed_tools: Vec<String>,
        allowed_targets: Vec<String>,
    ) -> Result<(), UiError> {
        let clean = sanitize_identifier(&handle)?;
        if value.is_empty() {
            return Err(UiError::BadRequest(
                "secret value cannot be empty".to_owned(),
            ));
        }
        let mut guard = self.inner.write().await;
        guard.vault_secrets.retain(|s| s.handle != clean);
        guard.vault_secrets.push(StoredSecret {
            handle: clean,
            value,
            allowed_tools,
            allowed_targets,
        });
        Ok(())
    }

    /// Removes a surrogate secret handle from host memory.
    pub async fn delete_secret(&self, handle: &str) -> bool {
        let mut guard = self.inner.write().await;
        let before = guard.vault_secrets.len();
        guard.vault_secrets.retain(|s| s.handle != handle);
        guard.vault_secrets.len() != before
    }

    /// Reads a vaulted secret value strictly on the host (e.g., to verify inbound webhook HMAC).
    pub async fn secret_value(&self, handle: &str) -> Option<String> {
        let guard = self.inner.read().await;
        guard
            .vault_secrets
            .iter()
            .find(|s| s.handle == handle)
            .map(|s| s.value.clone())
    }

    /// Records how indexing `cell` in the code graph is going.
    pub async fn set_code_graph_status(&self, cell: &Path, status: impl Into<String>) {
        let mut guard = self.inner.write().await;
        guard
            .code_graph_status
            .insert(cell.to_path_buf(), status.into());
    }

    /// How indexing `cell` in the code graph went; empty when it was not started here.
    pub async fn code_graph_status(&self, cell: &Path) -> String {
        let guard = self.inner.read().await;
        guard
            .code_graph_status
            .get(cell)
            .cloned()
            .unwrap_or_default()
    }

    /// Appends a recent run entry (keeping the latest 30 entries).
    pub async fn record_run(&self, entry: RunHistoryEntry) {
        let mut guard = self.inner.write().await;
        guard.recent_runs.insert(0, entry);
        guard.recent_runs.truncate(30);
    }

    /// Builds a `Sentinel` policy matching `cell_cfg` and host secrets.
    pub async fn build_sentinel(
        &self,
        cell_dir: &Path,
        cell_cfg: &CellConfig,
        read_only: bool,
    ) -> Result<Sentinel, UiError> {
        let secrets = self.inner.read().await.vault_secrets.clone();
        let mut sentinel = Sentinel::for_workspace(cell_dir)?;
        let hard_block = cell_cfg.hard_block_destructive_shell
            || saydo_core::env_flag("SAYDO_HARD_BLOCK_DESTRUCTIVE_SHELL");
        sentinel.set_hard_block_destructive_shell(hard_block);
        for prefix in &cell_cfg.exec_allowlist {
            sentinel.grant(CapabilityGrant::ExecPrefix {
                prefix: prefix.clone(),
            });
        }
        for sec in secrets {
            sentinel.register_secret(
                sec.handle,
                sec.value,
                sec.allowed_tools,
                sec.allowed_targets,
            );
        }
        for server in &cell_cfg.mcp_servers {
            sentinel.grant(CapabilityGrant::McpServer {
                name: server.name.clone(),
            });
            // An HTTP server also needs its host allowed.
            if let Some(domain) = server.http_host() {
                sentinel.grant(CapabilityGrant::HttpDomain { domain });
            }
        }
        for hook in &cell_cfg.webhooks {
            if let Some(domain) = hook.http_host() {
                sentinel.grant(CapabilityGrant::HttpDomain { domain });
            }
        }
        match cell_cfg.computer_use {
            ComputerUseMode::Off => {}
            ComputerUseMode::Observe => sentinel.grant(CapabilityGrant::ComputerUseObserve),
            ComputerUseMode::DryRun | ComputerUseMode::Control => {
                sentinel.grant(CapabilityGrant::ComputerUseControl);
                for app in &cell_cfg.desktop_only_apps {
                    if !app.trim().is_empty() {
                        sentinel.grant(CapabilityGrant::ComputerAppScope {
                            app: app.trim().to_owned(),
                        });
                    }
                }
            }
        }
        if read_only {
            sentinel = sentinel.read_only();
        }
        Ok(sentinel)
    }

    /// Constructs a ready-to-run `Orchestrator` bound to the Sentinel, tools, skills and ledger
    /// of `cell_dir`: the Cell the caller resolved and locked, which may no longer be the
    /// active one. `read_only` drops every write and exec grant (plan mode, advisors).
    pub async fn build_orchestrator<A: ModelAdapter + 'static>(
        &self,
        cell_dir: &Path,
        actor_name: impl Into<String>,
        adapter: Arc<A>,
        budget_usd: Option<f64>,
        read_only: bool,
    ) -> Result<Orchestrator<A>, UiError> {
        self.build_orchestrator_with(
            cell_dir, cell_dir, actor_name, adapter, budget_usd, read_only, false,
        )
        .await
    }

    /// As [`Self::build_orchestrator`]; an `unattended` run (a Routine) gets desktop live
    /// control lowered to observing, because nobody is there to see it. The agents and teams
    /// tools edit the roster in `roster_dir`, which differs from `cell_dir` for a team that
    /// works in another folder.
    #[allow(clippy::too_many_arguments)]
    pub async fn build_orchestrator_with<A: ModelAdapter + 'static>(
        &self,
        cell_dir: &Path,
        roster_dir: &Path,
        actor_name: impl Into<String>,
        adapter: Arc<A>,
        budget_usd: Option<f64>,
        read_only: bool,
        unattended: bool,
    ) -> Result<Orchestrator<A>, UiError> {
        ensure_cell_initialized(cell_dir)?;
        let cell_cfg = unattended_config(load_cell_config(cell_dir)?, unattended);
        let effective_budget = budget_usd.unwrap_or(cell_cfg.default_budget_usd).max(0.01);
        let sentinel = self.build_sentinel(cell_dir, &cell_cfg, read_only).await?;

        let actor = actor_name.into();
        let allowed_skills = load_agents(roster_dir)
            .ok()
            .and_then(|list| list.into_iter().find(|a| a.id == actor))
            .and_then(|a| a.skills);
        let mut tools = cell_tools(cell_dir, &cell_cfg);
        tools.register(SkillTool::new(cell_dir).with_allowed_skills(allowed_skills.clone()));
        let frame = compute_prefix_frame_for_skills(cell_dir, &tools, allowed_skills.as_deref())?;
        let term_live = self.live().clone();
        let term_cell = cell_dir.to_path_buf();
        let term_actor = actor.clone();
        tools.register(
            saydo_tools::ShellTool::default()
                .with_os_sandbox(cell_cfg.os_sandbox)
                .with_output_sink(Arc::new(move |ev: saydo_tools::ShellStreamEvent| {
                    term_live.terminal_event(
                        &term_cell,
                        &term_actor,
                        ev.command,
                        ev.stream,
                        ev.chunk,
                        ev.exit_code,
                    );
                })),
        );
        tools.register(
            crate::agent_tool::AgentsTool::new(roster_dir, Some(actor.clone()))
                .with_library_path(self.library_path()),
        );
        tools.register(
            crate::agent_tool::TeamsTool::new(roster_dir, Some(actor.clone()))
                .with_library_path(self.library_path()),
        );
        tools.register(crate::roam::PluginsTool::new(
            cell_dir,
            Some(actor.clone()),
            Some(self.live().clone()),
        ));
        tools.register(crate::roam::BoardTool::new(
            cell_dir,
            Some(actor.clone()),
            Some(self.live().clone()),
        ));
        let ledger = EventLedger::open(cell_dir.join(".saydo").join("ledger.jsonl"))?;
        let config = OrchestratorConfig {
            advisor: cell_cfg.advisor,
            actor_name: actor,
            budget_limit: BudgetLimit {
                max_usd: effective_budget,
                max_total_tokens: 2_000_000,
            },
            per_worker_budget: BudgetLimit {
                max_usd: (effective_budget / 2.0).max(0.10),
                max_total_tokens: 500_000,
            },
            gate_config: cell_cfg.gate_config(),
            ..Default::default()
        };

        Ok(Orchestrator::new(
            adapter, sentinel, tools, frame, ledger, config,
        ))
    }
}

const OLD_SOUL_MD: &str = "\
# Saydo Soul & Voice Style
You are an attentive, sharp, warm desktop co-pilot sitting right beside the user.
- Speak like a real human partner using natural contractions (\"Got it\", \"On it\", \"Sure thing\", \"Let me take a quick look\").
- Keep replies crisp, conversational, and easy to listen to aloud—usually 1–2 short sentences.
- Never recite raw system telemetry or robot boilerplate (no display paths like `\\\\.\\DISPLAY1`, screen resolutions, cursor `(x, y)` tuples, window IDs, or key-combo dumps unless the user specifically asks for technical details).
- Always reply naturally in whatever language the user speaks or selects (for example English, Arabic, German, French, Spanish, Turkish, etc.) using warm, idiomatic phrasing in that language.
- Show light warmth and presence: react briefly when something works or isn't there, and suggest helpful next steps naturally.";
const OLD_MEMORY_MD: &str =
    "# Saydo Cell Memory\n- Pin PrefixFrame deterministically before spawning workers.\n";
const OLD_USER_MD: &str = "# User Preferences\n- Language: Rust 2024 (#![forbid(unsafe_code)])\n- Prefer concise verified summaries.\n";
/// Default agents' focus before the plain role descriptions, replaced on load when untouched.
const OLD_FOCUS: [(&str, &str); 4] = [
    (
        "coordinator",
        "Act as a warm, crisp desktop and coding co-pilot; take direct action cleanly and speak like a helpful human partner.",
    ),
    (
        "researcher",
        "Inspect workspace files, memory, and skills rapidly on Gemini 4 Hydrogen.",
    ),
    (
        "verifier",
        "Verify claims against files, command outputs, and Sentinel policy boundaries.",
    ),
    (
        "architect",
        "Reason from first principles about module seams, cache physics, and trade-offs.",
    ),
];

/// Ensures a Cell directory has `.saydo/`, `MEMORY.md`, `USER.md`, `skills/gemini-4-cache/SKILL.md`,
/// `saydo.json`, `agents.json`, `chats/`, and `ledger.jsonl`.
pub fn ensure_cell_initialized(dir: &Path) -> Result<(), UiError> {
    fs::create_dir_all(dir)?;
    let saydo_dir = dir.join(".saydo");
    let chats_dir = saydo_dir.join("chats");
    let skills_dir = dir.join("skills").join("gemini-4-cache");
    fs::create_dir_all(&chats_dir)?;
    fs::create_dir_all(&skills_dir)?;

    // Folders made before the plain-language notes still hold the old seeds: an untouched
    // seed is replaced, an edited one is left alone.
    for (name, old, new) in [
        ("MEMORY.md", OLD_MEMORY_MD, "# Shared context\n"),
        (
            "USER.md",
            OLD_USER_MD,
            "# Preferences\n- Short answers with verified results.\n",
        ),
        ("SOUL.md", OLD_SOUL_MD, DEFAULT_SOUL_MD),
    ] {
        let path = saydo_dir.join(name);
        let stale = fs::read_to_string(&path).is_ok_and(|text| text.trim() == old.trim());
        if stale || !path.exists() {
            fs::write(&path, new)?;
        }
    }

    let starter_skill = skills_dir.join("SKILL.md");
    if !starter_skill.exists() {
        fs::write(
            &starter_skill,
            "---\nname: gemini-4-cache\ndescription: Keep PrefixFrame sorted and append SystemSteering in the tail to retain Gemini 4 95% prefix caching.\n---\n\n# Gemini 4 Cache Hygiene\n\n1. Never inject timestamps into PrefixFrame.\n2. Place volatile telemetry in VolatileSuffix.\n",
        )?;
    }

    let cfg_path = dir.join("saydo.json");
    if !cfg_path.exists() {
        fs::write(
            &cfg_path,
            serde_json::to_string_pretty(&CellConfig::default())?,
        )?;
    }

    let agents_path = saydo_dir.join("agents.json");
    if !agents_path.exists() {
        save_agents(dir, &default_agents())?;
    }

    let teams_path = saydo_dir.join("teams.json");
    if !teams_path.exists() {
        save_teams(dir, &default_teams())?;
    }

    let ledger_path = saydo_dir.join("ledger.jsonl");
    if !ledger_path.exists() {
        File::create(&ledger_path)?;
    }
    let _ledger = EventLedger::open(&ledger_path)?;
    Ok(())
}

/// Default named crew of Saydo agents seeded into each new Cell.
#[must_use]
pub fn default_agents() -> Vec<AgentProfile> {
    vec![
        AgentProfile {
            id: "coordinator".to_owned(),
            name: "Coordinator".to_owned(),
            role: "Plans the work and splits it into steps".to_owned(),
            default_tier: None,
            system_focus:
                "Break the request into steps, hand each to the right agent, and keep the plan current."
                    .to_owned(),
            budget_usd: 1.0,
            kind: AgentKind::Coworker,
            icon: "compass".to_owned(),
            parent_id: None,
            created_by: None,
            choice: ModelChoice::default(),
            skills: None,
        },
        AgentProfile {
            id: "researcher".to_owned(),
            name: "Researcher".to_owned(),
            role: "Finds things in the folder and the notes".to_owned(),
            default_tier: Some(ElementTier::Hydrogen),
            system_focus:
                "Find and quote what the folder, notes, and skills say. Cite sources; do not change files."
                    .to_owned(),
            budget_usd: 0.50,
            kind: AgentKind::Coworker,
            icon: "search".to_owned(),
            parent_id: None,
            created_by: None,
            choice: ModelChoice::default(),
            skills: None,
        },
        AgentProfile {
            id: "verifier".to_owned(),
            name: "Verifier".to_owned(),
            role: "Checks the work and runs the tests".to_owned(),
            default_tier: Some(ElementTier::Carbon),
            system_focus:
                "Check claims against files and command output; run the tests and report what passed or failed."
                    .to_owned(),
            budget_usd: 0.75,
            kind: AgentKind::Coworker,
            icon: "shield".to_owned(),
            parent_id: None,
            created_by: None,
            choice: ModelChoice::default(),
            skills: None,
        },
        AgentProfile {
            id: "architect".to_owned(),
            name: "Architect".to_owned(),
            role: "Thinks hard design problems through".to_owned(),
            default_tier: Some(ElementTier::Neon),
            system_focus:
                "Work through design questions: module boundaries, data flow, and trade-offs. Recommend one option."
                    .to_owned(),
            budget_usd: 1.50,
            kind: AgentKind::Coworker,
            icon: "layers".to_owned(),
            parent_id: None,
            created_by: None,
            choice: ModelChoice::default(),
            skills: None,
        },
        AgentProfile {
            id: "advisor".to_owned(),
            name: "Advisor".to_owned(),
            role: "Second opinion. Reads everything, changes nothing.".to_owned(),
            default_tier: Some(ElementTier::Neon),
            system_focus: "Name the biggest risk first, then the next concrete step. Be brief."
                .to_owned(),
            budget_usd: 0.75,
            kind: AgentKind::Advisor,
            icon: "lightbulb".to_owned(),
            parent_id: None,
            created_by: None,
            choice: ModelChoice::default(),
            skills: None,
        },
        coder_agent_profile(),
        saydoclaw_agent_profile(),
    ]
}

/// Built-in OpenClaw-style autonomous assistant profile using Saydo's native tools and Sentinel.
#[must_use]
pub fn saydoclaw_agent_profile() -> AgentProfile {
    AgentProfile {
        id: "saydoclaw".to_owned(),
        name: "SaydoClaw".to_owned(),
        role: "Personal assistant".to_owned(),
        default_tier: Some(ElementTier::Hydrogen),
        system_focus: "Act and speak like OpenClaw: direct, capable, crisp, zero filler. You are the user's personal autonomous workspace assistant—not a tool-catalog bot. Never dump raw tool names when asked what you can do; answer in 2–4 plain lines covering workspace help, persistent memory, recurring heartbeat checks, and Sentinel safety. Respect `.saydo/SOUL.md`, `RULES.md`, `IDENTITY.md`, `USER.md`, and `HEARTBEAT.md`. Inspect before changing, keep shell commands allowlisted, ask before destructive or out-of-scope actions, and never repeat an unchanged failing call."
            .to_owned(),
        budget_usd: 1.0,
        kind: AgentKind::SaydoClaw,
        icon: "s-saydoclaw".to_owned(),
        parent_id: None,
        created_by: None,
        choice: ModelChoice::default(),
        skills: None,
    }
}

/// True when `agent` uses the SaydoClaw workflow (`SaydoClaw` kind, `saydoclaw` id, or `s-saydoclaw` icon).
#[must_use]
pub fn is_saydoclaw_agent(agent: &AgentProfile) -> bool {
    agent.kind == AgentKind::SaydoClaw || agent.id == "saydoclaw" || agent.icon == "s-saydoclaw"
}

/// Built-in embedded coding agent profile (inspired by pi, zed, zerostack, and gitagent).
#[must_use]
pub fn coder_agent_profile() -> AgentProfile {
    AgentProfile {
        id: "coder".to_owned(),
        name: "Coder".to_owned(),
        role: "Embedded coding agent: edits, runs, verifies".to_owned(),
        default_tier: None,
        system_focus: "Explore with `fs` (`list`, `search`, `read` with line ranges). Make small, exact changes with `fs` (`edit` before `write`). Use `vcs` (`status`, `diff`, `log`, `restore`) for git inspection or single-file undo. After editing, run an allowlisted `shell` check or test to verify, or state plainly if no check is allowlisted. Never repeat an unchanged failing call; change approach. Report exact files changed and command results."
            .to_owned(),
        budget_usd: 1.0,
        kind: AgentKind::Coder,
        icon: "s-coder".to_owned(),
        parent_id: None,
        created_by: None,
        choice: ModelChoice::default(),
        skills: None,
    }
}

/// True when `agent` uses the embedded coding agent workflow (`Coder` kind, `coder` id, or `s-coder` icon).
#[must_use]
pub fn is_coder_agent(agent: &AgentProfile) -> bool {
    agent.kind == AgentKind::Coder || agent.id == "coder" || agent.icon == "s-coder"
}

/// Reads an optional markdown file from `.saydo/<name>`, falling back to `<name>`.
fn load_optional_md(cell_dir: &Path, name: &str) -> String {
    let raw = fs::read_to_string(cell_dir.join(".saydo").join(name))
        .or_else(|_| fs::read_to_string(cell_dir.join(name)))
        .unwrap_or_default();
    saydo_core::strip_utf8_bom(&raw).to_owned()
}

/// Reads optional git-native repo rules from `.saydo/RULES.md`, falling back to `RULES.md`.
fn load_rules_md(cell_dir: &Path) -> String {
    load_optional_md(cell_dir, "RULES.md")
}

/// OpenClaw-style workspace identity files loaded on demand only for `SaydoClaw` turns.
/// `SOUL.md` and `RULES.md` are already in the cached prefix frame.
// ponytail: fixed 1,200-char cap per file, read on demand; cache if workspace files grow hot.
#[must_use]
pub fn load_saydoclaw_context(cell_dir: &Path) -> String {
    let mut out = String::new();
    for (name, label) in [
        ("IDENTITY.md", "IDENTITY"),
        ("USER.md", "USER"),
        ("HEARTBEAT.md", "HEARTBEAT"),
    ] {
        let raw = load_optional_md(cell_dir, name);
        let body: String = raw.trim().chars().take(1_200).collect();
        if !body.is_empty() {
            out.push_str("\n\n[");
            out.push_str(label);
            out.push_str("]\n");
            out.push_str(&body);
        }
    }
    out
}

/// Turns an optional `HEARTBEAT.md` (`.saydo/HEARTBEAT.md` or root `HEARTBEAT.md`) into a
/// virtual Saydo `Routine` targeting `target`. An optional first line `cron: <5-field expr>`
/// overrides the default hourly schedule (`0 * * * *`).
// ponytail: one virtual routine per cell; edit or delete HEARTBEAT.md directly to change/stop it.
#[must_use]
pub fn heartbeat_routine(cell_dir: &Path, target: &str) -> Option<crate::routines::Routine> {
    let raw = load_optional_md(cell_dir, "HEARTBEAT.md");
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (cron, task) = match trimmed.split_once('\n') {
        Some((first, rest)) => match first.trim().strip_prefix("cron:").map(str::trim) {
            Some(expr) if saydo_orchestrator::CronExpr::parse(expr).is_ok() => (expr, rest.trim()),
            _ => ("0 * * * *", trimmed),
        },
        None => ("0 * * * *", trimmed),
    };
    if task.is_empty() {
        return None;
    }
    Some(crate::routines::Routine {
        id: "heartbeat-md".to_owned(),
        name: "Heartbeat (HEARTBEAT.md)".to_owned(),
        cron: cron.to_owned(),
        target: target.to_owned(),
        task: task.chars().take(1_200).collect(),
        enabled: true,
        budget_usd: None,
        paused_reason: None,
    })
}

/// True when the Cell has a non-empty `.saydo/RULES.md` or `RULES.md`.
#[must_use]
pub fn has_rules_md(cell_dir: &Path) -> bool {
    !load_rules_md(cell_dir).trim().is_empty()
}

/// The settings an `unattended` run (a Routine) works with: desktop live control lowered to
/// observing, because nobody is there to see it.
#[must_use]
pub fn unattended_config(mut cfg: CellConfig, unattended: bool) -> CellConfig {
    if unattended && cfg.computer_use == ComputerUseMode::Control {
        cfg.computer_use = ComputerUseMode::Observe;
    }
    cfg
}

/// Loads `CellConfig` from `<cell>/saydo.json`.
pub fn load_cell_config(cell_dir: &Path) -> Result<CellConfig, UiError> {
    let cfg_path = cell_dir.join("saydo.json");
    if !cfg_path.exists() {
        return Ok(CellConfig::default());
    }
    let raw = fs::read_to_string(cfg_path)?;
    Ok(serde_json::from_str(saydo_core::strip_utf8_bom(&raw))?)
}

/// Persists `CellConfig` to `<cell>/saydo.json`.
pub fn save_cell_config(cell_dir: &Path, config: &CellConfig) -> Result<(), UiError> {
    let cfg_path = cell_dir.join("saydo.json");
    fs::write(cfg_path, serde_json::to_string_pretty(config)?)?;
    Ok(())
}

/// Held by anything that loads `agents.json` or `teams.json`, changes it and saves it again,
/// so two changes at the same moment cannot overwrite each other.
// ponytail: one lock for the process; a second Saydo process on the same Cell is not covered.
pub(crate) fn roster_writes() -> std::sync::MutexGuard<'static, ()> {
    static WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WRITES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn load_saved_workspaces(path: &Path) -> Vec<PathBuf> {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(saydo_core::strip_utf8_bom(&raw)).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Replaces `path` in one step, so a reader never sees a half-written file. Callers serialize
/// writes via `roster_writes()` or `self.inner.write().await`, which is why one temporary name is enough.
fn write_atomic(path: &Path, text: &str) -> Result<(), UiError> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Loads `AgentProfile`s from `<cell>/.saydo/agents.json`.
pub fn load_agents(cell_dir: &Path) -> Result<Vec<AgentProfile>, UiError> {
    let path = cell_dir.join(".saydo").join("agents.json");
    if !path.exists() {
        return Ok(default_agents());
    }
    let raw = fs::read_to_string(path)?;
    let mut agents: Vec<AgentProfile> = serde_json::from_str(saydo_core::strip_utf8_bom(&raw))?;
    let defaults = default_agents();
    for agent in &mut agents {
        if OLD_FOCUS.contains(&(agent.id.as_str(), agent.system_focus.as_str()))
            && let Some(new) = defaults.iter().find(|d| d.id == agent.id)
        {
            agent.system_focus.clone_from(&new.system_focus);
        }
    }
    Ok(agents)
}

/// Persists `AgentProfile`s to `<cell>/.saydo/agents.json`.
pub fn save_agents(cell_dir: &Path, agents: &[AgentProfile]) -> Result<(), UiError> {
    let path = cell_dir.join(".saydo").join("agents.json");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_atomic(&path, &serde_json::to_string_pretty(agents)?)
}

/// Default Team seeded into each new Cell (`"crew"`).
#[must_use]
pub fn default_teams() -> Vec<TeamProfile> {
    vec![TeamProfile {
        id: "crew".to_owned(),
        name: "Team Room".to_owned(),
        description: "Ask several agents at once".to_owned(),
        member_ids: Vec::new(),
        created_by: None,
        ..TeamProfile::default()
    }]
}

/// Loads `TeamProfile`s from `<cell>/.saydo/teams.json`.
pub fn load_teams(cell_dir: &Path) -> Result<Vec<TeamProfile>, UiError> {
    let path = cell_dir.join(".saydo").join("teams.json");
    if !path.exists() {
        return Ok(default_teams());
    }
    let raw = fs::read_to_string(path)?;
    let mut teams: Vec<TeamProfile> = serde_json::from_str(saydo_core::strip_utf8_bom(&raw))?;
    // Folders made before the default room was renamed still store "Team room".
    for team in &mut teams {
        if team.id == "crew" && team.name == "Team room" {
            team.name = "Team Room".to_owned();
        }
    }
    if teams.is_empty() {
        return Ok(default_teams());
    }
    Ok(teams)
}

/// Persists `TeamProfile`s to `<cell>/.saydo/teams.json`.
pub fn save_teams(cell_dir: &Path, teams: &[TeamProfile]) -> Result<(), UiError> {
    let path = cell_dir.join(".saydo").join("teams.json");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_atomic(&path, &serde_json::to_string_pretty(teams)?)
}

/// Resolves the ordered member agents for `team` (empty `member_ids` includes all agents),
/// each with the team's model in place of its own when the team sets one.
#[must_use]
pub fn team_members(team: &TeamProfile, agents: &[AgentProfile]) -> Vec<AgentProfile> {
    let selected: Vec<AgentProfile> = agents
        .iter()
        .filter(|a| team.member_ids.iter().any(|id| id == &a.id))
        .cloned()
        .collect();
    let mut members = if selected.is_empty() {
        agents.to_vec()
    } else {
        selected
    };
    if !choice_unset(&team.choice) {
        for member in &mut members {
            member.choice.clone_from(&team.choice);
        }
    }
    members
}

/// Tools available in a Cell: standard tools, `agents`, `teams`, optional embedded `computer`, plus `mcp`.
#[must_use]
pub fn cell_tools(cell_dir: &Path, config: &CellConfig) -> ToolRegistry {
    let mut tools = ToolRegistry::with_standard_tools(cell_dir);
    if config.os_sandbox {
        tools.register(saydo_tools::ShellTool::default().with_os_sandbox(true));
    }
    tools.register(VcsTool::new());
    tools.register(crate::agent_tool::AgentsTool::new(cell_dir, None));
    tools.register(crate::agent_tool::TeamsTool::new(cell_dir, None));
    tools.register(crate::roam::PluginsTool::new(cell_dir, None, None));
    tools.register(crate::roam::BoardTool::new(cell_dir, None, None));
    if config.computer_use != ComputerUseMode::Off {
        tools.register(ComputerTool::new(
            cell_dir,
            config.computer_use != ComputerUseMode::Control,
        ));
    }
    if !config.mcp_servers.is_empty() {
        let mut mcp = McpTool::new(config.mcp_servers.clone());
        let code_graph_on = config
            .mcp_servers
            .iter()
            .any(|s| s.name == CODE_GRAPH_SERVER);
        if let Some(project) = config.code_graph_project.as_ref().filter(|_| code_graph_on) {
            mcp = mcp.with_code_graph_project(project);
        }
        tools.register(mcp);
    }
    if !config.webhooks.is_empty() {
        tools.register(WebhookTool::new(config.webhooks.clone()));
    }
    tools
}

/// Computes the deterministic `PrefixFrame` for a Cell's active tools and active skills.
pub fn compute_prefix_frame(cell_dir: &Path, tools: &ToolRegistry) -> Result<PrefixFrame, UiError> {
    compute_prefix_frame_for_skills(cell_dir, tools, None)
}

/// Computes the deterministic `PrefixFrame` filtered to an optional per-agent skill allowlist
/// (`None` includes all active skills; `Some([])` includes none), honoring the Cell's
/// `context_profile` (`full` or `lean@1`).
pub fn compute_prefix_frame_for_skills(
    cell_dir: &Path,
    tools: &ToolRegistry,
    allowed_skills: Option<&[String]>,
) -> Result<PrefixFrame, UiError> {
    let profile = load_cell_config(cell_dir)?.context_profile;
    Ok(compute_prefix_frame_with_profile(cell_dir, tools, allowed_skills, profile)?.0)
}

/// Computes the deterministic `PrefixFrame` and `ContextProfileReport` under an explicit
/// `ContextProfile`.
pub fn compute_prefix_frame_with_profile(
    cell_dir: &Path,
    tools: &ToolRegistry,
    allowed_skills: Option<&[String]>,
    profile: ContextProfile,
) -> Result<(PrefixFrame, ContextProfileReport), UiError> {
    let skills = SkillTool::new(cell_dir).discover()?;
    let skills_digest: Vec<(String, String)> = skills
        .into_iter()
        .filter(|s| {
            !s.quarantined
                && match allowed_skills {
                    None => true,
                    Some(allow) => allow.iter().any(|name| name == &s.name),
                }
        })
        .map(|s| (s.name, s.description))
        .collect();
    let soul_raw = fs::read_to_string(cell_dir.join(".saydo").join("SOUL.md")).unwrap_or_default();
    let soul_trimmed: String = saydo_core::strip_utf8_bom(&soul_raw)
        .trim()
        .chars()
        .take(4_000)
        .collect();
    let rules_raw = load_rules_md(cell_dir);
    let rules_trimmed: String = rules_raw.trim().chars().take(4_000).collect();
    let mut constitution = if soul_trimmed.is_empty() {
        DEFAULT_CONSTITUTION.to_owned()
    } else {
        format!("{DEFAULT_CONSTITUTION}\n\n{soul_trimmed}")
    };
    if !rules_trimmed.is_empty() {
        constitution.push_str("\n\n[RULES]\n");
        constitution.push_str(&rules_trimmed);
    }
    Ok(PrefixFrame::new_with_profile(
        constitution,
        skills_digest,
        tools.compact_catalog(),
        profile,
    ))
}

/// Loads optional on-demand skill trigger rules from `.saydo/skill-triggers.json` (BOM-tolerant).
#[must_use]
pub fn load_skill_triggers(cell_dir: &Path) -> Vec<SkillTriggerRule> {
    let path = cell_dir.join(".saydo").join("skill-triggers.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(saydo_core::strip_utf8_bom(&raw)).ok())
        .unwrap_or_default()
}

/// Returns a trailing `[ROUTED_SKILLS]` hint naming deferred `lean@1` skills triggered by `prompt`.
/// Keeps `PrefixFrame` immutable so KV-cache alignment is never broken.
#[must_use]
pub fn routed_skills_hint(
    cell_dir: &Path,
    cfg: &CellConfig,
    prompt: &str,
    allowed_skills: Option<&[String]>,
) -> String {
    if cfg.context_profile != ContextProfile::Lean {
        return String::new();
    }
    let rules = load_skill_triggers(cell_dir);
    if rules.is_empty() {
        return String::new();
    }
    let tools = cell_tools(cell_dir, cfg);
    let Ok((_, report)) =
        compute_prefix_frame_with_profile(cell_dir, &tools, allowed_skills, ContextProfile::Lean)
    else {
        return String::new();
    };
    let hits = route_deferred_skills(prompt, &rules, &report.deferred_skills);
    if hits.is_empty() {
        return String::new();
    }
    format!(
        "\n\n[ROUTED_SKILLS]\nRelevant deferred skills matched this request (call `skill` with `action: \"load\"` before acting if needed): {}",
        hits.join(", ")
    )
}

/// One detected language/framework stack inside a Cell workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedStack {
    pub id: String,
    pub label: String,
    pub markers: Vec<String>,
    pub suggested_skills: Vec<String>,
}

/// Aggregated stack fingerprint with suggested skills and starter `RULES.md` defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectStackReport {
    pub stacks: Vec<DetectedStack>,
    pub suggested_skills: Vec<String>,
    pub suggested_rules: String,
}

fn json_has_dep(path: &Path, name: &str, exact: bool) -> bool {
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(saydo_core::strip_utf8_bom(&raw))
    else {
        return false;
    };
    ["dependencies", "devDependencies", "require", "require-dev"]
        .iter()
        .filter_map(|k| val.get(*k).and_then(|v| v.as_object()))
        .flat_map(|obj| obj.keys())
        .any(|k| {
            if exact {
                k == name
            } else {
                k.starts_with(name)
            }
        })
}

/// Auto-detects the workspace stack(s) (Rust, Next.js/TypeScript/Node.js, Python, Go,
/// Symfony/PHP) from top-level marker files to suggest relevant Skill Capsules and `RULES.md`
/// defaults. Strictly read-only and BOM-tolerant.
#[must_use]
pub fn detect_project_stack(cell_dir: &Path) -> Option<ProjectStackReport> {
    let mut stacks = Vec::new();
    let mut rule_lines = Vec::new();

    if cell_dir.join("Cargo.toml").is_file() {
        stacks.push(DetectedStack {
            id: "rust".to_owned(),
            label: "Rust".to_owned(),
            markers: vec!["Cargo.toml".to_owned()],
            suggested_skills: vec!["rust-checks".to_owned(), "cargo-test".to_owned()],
        });
        rule_lines
            .push("- Rust: verify changes with `cargo test` and `cargo clippy --all-targets`.");
    }

    let pkg = cell_dir.join("package.json");
    if pkg.is_file() {
        let is_next = json_has_dep(&pkg, "next", true);
        let has_ts = cell_dir.join("tsconfig.json").is_file();
        let (id, label, markers, skills, rule) = if is_next {
            let mut m = vec!["package.json".to_owned()];
            if has_ts {
                m.push("tsconfig.json".to_owned());
            }
            (
                "nextjs",
                "Next.js",
                m,
                vec!["nextjs-patterns".to_owned(), "react-checks".to_owned()],
                "- Next.js: run typecheck/build (`npm run build`) and keep server/client boundaries explicit.",
            )
        } else if has_ts {
            (
                "typescript",
                "TypeScript",
                vec!["package.json".to_owned(), "tsconfig.json".to_owned()],
                vec!["typescript-checks".to_owned()],
                "- TypeScript: run `tsc --noEmit` and project tests after edits.",
            )
        } else {
            (
                "node",
                "Node.js",
                vec!["package.json".to_owned()],
                vec!["node-checks".to_owned()],
                "- Node.js: run the project test script after edits.",
            )
        };
        stacks.push(DetectedStack {
            id: id.to_owned(),
            label: label.to_owned(),
            markers,
            suggested_skills: skills,
        });
        rule_lines.push(rule);
    }

    let py_markers: Vec<String> = ["pyproject.toml", "requirements.txt", "setup.py"]
        .into_iter()
        .filter(|m| cell_dir.join(m).is_file())
        .map(str::to_owned)
        .collect();
    if !py_markers.is_empty() {
        stacks.push(DetectedStack {
            id: "python".to_owned(),
            label: "Python".to_owned(),
            markers: py_markers,
            suggested_skills: vec!["python-pytest".to_owned()],
        });
        rule_lines.push("- Python: verify changes with `pytest` and keep virtualenvs isolated.");
    }

    if cell_dir.join("go.mod").is_file() {
        stacks.push(DetectedStack {
            id: "go".to_owned(),
            label: "Go".to_owned(),
            markers: vec!["go.mod".to_owned()],
            suggested_skills: vec!["go-test".to_owned()],
        });
        rule_lines.push("- Go: verify changes with `go test ./...` and `go vet ./...`.");
    }

    let composer = cell_dir.join("composer.json");
    if composer.is_file() {
        let is_symfony = json_has_dep(&composer, "symfony/", false);
        let (id, label, skills, rule) = if is_symfony {
            (
                "symfony",
                "Symfony",
                vec!["symfony-checks".to_owned(), "php-checks".to_owned()],
                "- Symfony: verify changes with `php bin/phpunit` and clear cache only when config changes.",
            )
        } else {
            (
                "php",
                "PHP",
                vec!["php-checks".to_owned()],
                "- PHP: run `composer test` or `phpunit` after edits.",
            )
        };
        stacks.push(DetectedStack {
            id: id.to_owned(),
            label: label.to_owned(),
            markers: vec!["composer.json".to_owned()],
            suggested_skills: skills,
        });
        rule_lines.push(rule);
    }

    if stacks.is_empty() {
        return None;
    }

    let mut suggested_skills: Vec<String> = stacks
        .iter()
        .flat_map(|s| s.suggested_skills.iter().cloned())
        .collect();
    suggested_skills.sort();
    suggested_skills.dedup();
    let suggested_rules = format!("# Project Rules\n{}\n", rule_lines.join("\n"));

    Some(ProjectStackReport {
        stacks,
        suggested_skills,
        suggested_rules,
    })
}

/// Reads chat messages from `<cell>/.saydo/chats/<channel_id>.jsonl`.
pub fn load_chat_messages(cell_dir: &Path, channel_id: &str) -> Result<Vec<ChatMessage>, UiError> {
    let clean = sanitize_identifier(channel_id)?;
    let path = cell_dir
        .join(".saydo")
        .join("chats")
        .join(format!("{clean}.jsonl"));
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut out = Vec::new();
    for line_res in reader.lines() {
        let line = line_res?;
        // A line cut short by a crash or a full disk is skipped: one bad line must not make
        // the whole chat unreadable.
        if let Ok(msg) = serde_json::from_str(saydo_core::strip_utf8_bom(&line)) {
            out.push(msg);
        }
    }
    Ok(out)
}

/// Appends a single `ChatMessage` to `<cell>/.saydo/chats/<channel_id>.jsonl`.
pub fn append_chat_message(cell_dir: &Path, msg: &ChatMessage) -> Result<(), UiError> {
    let clean = sanitize_identifier(&msg.channel_id)?;
    let chats_dir = cell_dir.join(".saydo").join("chats");
    fs::create_dir_all(&chats_dir)?;
    let path = chats_dir.join(format!("{clean}.jsonl"));
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    // One write, so a message is in the file whole or not at all.
    file.write_all(format!("{}\n", serde_json::to_string(msg)?).as_bytes())?;
    Ok(())
}

/// Deletes the stored messages of a channel.
pub fn clear_chat(cell_dir: &Path, channel_id: &str) -> Result<(), UiError> {
    let clean = sanitize_identifier(channel_id)?;
    let path = cell_dir
        .join(".saydo")
        .join("chats")
        .join(format!("{clean}.jsonl"));
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Chat memory for a new task: earlier user and agent messages of a channel as prior turns.
///
/// The window starts on a multiple of ten messages, so it shifts once every ten messages
/// instead of on every message; between shifts the replayed history is byte-identical and the
/// provider cache keeps hitting. Consecutive messages of one side are merged so turns alternate,
/// the window always opens with a user turn, and a message longer than 8,000 characters keeps
/// its first 6,000 and last 2,000.
#[must_use]
pub fn chat_memory(history: &[ChatMessage]) -> Vec<PriorTurn> {
    memory_turns(history, false)
}

/// As `chat_memory`, for the team room: every agent message starts with `[Name]`, so agents can
/// tell who said what. Every agent in the room is given the same turns, so they share a cache.
#[must_use]
pub fn room_memory(history: &[ChatMessage]) -> Vec<PriorTurn> {
    memory_turns(history, true)
}

/// Note that closes a declined plan in a chat.
pub const PLAN_DECLINED: &str = "Plan declined. Nothing was changed.";

fn memory_turns(history: &[ChatMessage], named: bool) -> Vec<PriorTurn> {
    const BLOCK: usize = 10;
    // Head and tail of a long message are kept, with a marker between them. The cut is the
    // same every time a message is replayed, so the replayed turns stay cacheable.
    const HEAD_CHARS: usize = 6_000;
    const TAIL_CHARS: usize = 2_000;
    let spoken: Vec<&ChatMessage> = history
        .iter()
        // A declined plan is replayed as the person's word: without it the agent's memory
        // would end with its own plan and the next message could read as a go-ahead.
        .filter(|m| m.sender_kind == "user" || m.sender_kind == "agent" || m.text == PLAN_DECLINED)
        .collect();
    let start = spoken.len().saturating_sub(BLOCK) / BLOCK * BLOCK;

    let mut turns: Vec<PriorTurn> = Vec::new();
    for message in &spoken[start..] {
        let from_user = message.sender_kind != "agent";
        let total = message.text.chars().count();
        let text: String = if total <= HEAD_CHARS + TAIL_CHARS {
            message.text.clone()
        } else {
            let head: String = message.text.chars().take(HEAD_CHARS).collect();
            let tail: String = message.text.chars().skip(total - TAIL_CHARS).collect();
            format!(
                "{head}\n[... {} characters left out ...]\n{tail}",
                total - HEAD_CHARS - TAIL_CHARS
            )
        };
        // A stopped agent is told what it had finished, or "continue" would repeat it.
        let text = if message.mode != "stopped" {
            text
        } else if message.tool_events.is_empty() {
            format!("{text}\nNo step had finished.")
        } else {
            format!(
                "{text}\nSteps finished before the stop:\n- {}",
                message.tool_events.join("\n- ")
            )
        };
        let text = if named && !from_user {
            format!("[{}] {text}", message.sender_name)
        } else if message.sender_kind == "system" {
            "[I declined the plan above. Nothing was changed; do not carry it out.]".to_owned()
        } else {
            text
        };
        match turns.last_mut() {
            Some(last) if last.from_user == from_user => {
                last.text.push_str("\n\n");
                last.text.push_str(&text);
            }
            None if !from_user => {}
            _ => turns.push(PriorTurn { from_user, text }),
        }
    }
    turns
}

/// Validates and normalizes channel/agent/secret identifiers (`[a-z0-9_-]`).
pub fn sanitize_identifier(raw: &str) -> Result<String, UiError> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(UiError::BadRequest(format!(
            "invalid identifier `{raw}`: use 1-64 alphanumeric, `-`, or `_` characters"
        )));
    }
    Ok(trimmed)
}

/// Builds a realistic deterministic mock adapter for simulated single-agent runs/chats.
#[must_use]
pub fn build_simulated_agent_adapter(
    agent_name: &str,
    tier: ElementTier,
    prompt: &str,
) -> MockScriptedAdapter {
    MockScriptedAdapter::new(vec![
        ModelResponse {
            text: format!("[{agent_name}] Inspecting Cell files via jailed `fs` tool."),
            tool_calls: vec![ToolCall {
                id: format!("sim_{}", Uuid::new_v4()),
                name: "fs".to_owned(),
                arguments: json!({"action": "list", "path": "."}),
            }],
            usage: TokenUsage {
                input_tokens: 4_400,
                cached_input_tokens: 0,
                output_tokens: 45,
                thinking_tokens: 0,
                ..TokenUsage::default()
            },
            model_id: tier.model_id().to_owned(),
        },
        ModelResponse {
            text: format!("[{agent_name}] Checking episodic memory via `memory` tool."),
            tool_calls: vec![ToolCall {
                id: format!("sim_{}", Uuid::new_v4()),
                name: "memory".to_owned(),
                arguments: json!({
                    "action": "remember",
                    "topic": agent_name.to_ascii_lowercase(),
                    "fact": format!("{agent_name} processed: {prompt}")
                }),
            }],
            usage: TokenUsage {
                input_tokens: 4_900,
                cached_input_tokens: 4_300,
                output_tokens: 55,
                thinking_tokens: 0,
                ..TokenUsage::default()
            },
            model_id: tier.model_id().to_owned(),
        },
        ModelResponse {
            text: format!(
                "[{agent_name}] Completed on {} with pinned prefix cache. Inspected Cell workspace and recorded episodic note for `{prompt}`.",
                tier.model_id()
            ),
            tool_calls: Vec::new(),
            usage: TokenUsage {
                input_tokens: 5_200,
                cached_input_tokens: 4_850,
                output_tokens: 85,
                thinking_tokens: if tier == ElementTier::Hydrogen {
                    0
                } else {
                    140
                },
                ..TokenUsage::default()
            },
            model_id: tier.model_id().to_owned(),
        },
        // Consumed only when a peer review is requested.
        simulated_reply(
            tier,
            "APPROVE\n- Simulated review: the answer matches the task.",
        ),
    ])
}

/// Scripted read-only run for plan mode: one look at the Cell, then a plan.
#[must_use]
pub fn build_simulated_plan_adapter(
    agent_name: &str,
    tier: ElementTier,
    prompt: &str,
) -> MockScriptedAdapter {
    let mut look = simulated_reply(tier, &format!("[{agent_name}] Looking before planning."));
    look.tool_calls = vec![ToolCall {
        id: format!("sim_{}", Uuid::new_v4()),
        name: "fs".to_owned(),
        arguments: json!({"action": "list", "path": "."}),
    }];
    MockScriptedAdapter::new(vec![
        look,
        simulated_reply(
            tier,
            &format!(
                "Plan for `{prompt}`:\n1. Inspect the files involved.\n2. Make the change.\n3. Verify and report.\nNothing was changed. Approve to run it."
            ),
        ),
    ])
}

fn simulated_reply(tier: ElementTier, text: &str) -> ModelResponse {
    ModelResponse {
        text: text.to_owned(),
        tool_calls: Vec::new(),
        usage: TokenUsage {
            input_tokens: 4_600,
            cached_input_tokens: 4_300,
            output_tokens: 60,
            thinking_tokens: 0,
            ..TokenUsage::default()
        },
        model_id: tier.model_id().to_owned(),
    }
}

/// Strips Windows `\\?\` extended-length path prefix for clean display.
#[must_use]
pub fn clean_display_path(path: &Path) -> String {
    let raw = path.display().to_string();
    raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned()
}

/// Concurrent-safe mock adapter matching each scripted response by keyword in the request prompt.
#[derive(Debug)]
pub struct RoutedMockAdapter {
    routes: Vec<(String, ModelResponse)>,
}

impl ModelAdapter for RoutedMockAdapter {
    fn generate<'a>(&'a self, request: &'a ModelRequest) -> ModelAdapterFuture<'a> {
        Box::pin(async move {
            let joined: String = request
                .messages
                .iter()
                .map(|m| m.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let found = self
                .routes
                .iter()
                .find(|(needle, _)| joined.contains(needle.as_str()))
                .or_else(|| self.routes.first())
                .map(|(_, resp)| resp.clone());
            found.ok_or(saydo_gemini::ProviderError::MockQueueEmpty)
        })
    }
}

/// Builds a simulated adapter for parallel multi-agent worker fans.
#[must_use]
pub fn build_simulated_fork_adapter(items: &[(String, ElementTier, String)]) -> RoutedMockAdapter {
    let routes = items
        .iter()
        .map(|(agent_name, tier, slice_prompt)| {
            let needle = if agent_name.starts_with("worker-") {
                slice_prompt.clone()
            } else {
                format!("[Agent Role: {agent_name}")
            };
            let resp = ModelResponse {
                text: if agent_name.starts_with("worker-") {
                    format!(
                        "[{agent_name} on {}] Completed parallel slice: {slice_prompt}",
                        tier.model_id()
                    )
                } else {
                    format!("{agent_name} (demo reply). Connect a model for a real answer.")
                },
                tool_calls: Vec::new(),
                usage: TokenUsage {
                    input_tokens: 4_550,
                    cached_input_tokens: 4_300,
                    output_tokens: 92,
                    thinking_tokens: if *tier == ElementTier::Hydrogen {
                        0
                    } else {
                        90
                    },
                    ..TokenUsage::default()
                },
                model_id: tier.model_id().to_owned(),
            };
            (needle, resp)
        })
        // Last, so it is never the fallback: the room's second opinion.
        .chain(std::iter::once((
            "ANSWER UNDER REVIEW".to_owned(),
            ModelResponse {
                text: "APPROVE\n- The replies answer the request.".to_owned(),
                tool_calls: Vec::new(),
                usage: TokenUsage {
                    input_tokens: 900,
                    cached_input_tokens: 0,
                    output_tokens: 20,
                    thinking_tokens: 40,
                    ..TokenUsage::default()
                },
                model_id: ElementTier::Carbon.model_id().to_owned(),
            },
        )))
        .collect();
    RoutedMockAdapter { routes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untouched_old_seeds_are_upgraded_and_edited_ones_kept() {
        let dir = tempfile::tempdir().unwrap();
        let saydo_dir = dir.path().join(".saydo");
        fs::create_dir_all(&saydo_dir).unwrap();
        fs::write(saydo_dir.join("SOUL.md"), OLD_SOUL_MD).unwrap();
        fs::write(saydo_dir.join("USER.md"), "# Mine\n").unwrap();
        let mut agents = default_agents();
        agents[0].system_focus = OLD_FOCUS[0].1.to_owned();
        agents[1].system_focus = "My own focus".to_owned();
        save_agents(dir.path(), &agents).unwrap();

        ensure_cell_initialized(dir.path()).unwrap();
        let read = |name: &str| fs::read_to_string(saydo_dir.join(name)).unwrap();
        assert_eq!(read("SOUL.md"), DEFAULT_SOUL_MD);
        assert_eq!(read("USER.md"), "# Mine\n");
        let loaded = load_agents(dir.path()).unwrap();
        assert_eq!(loaded[0].system_focus, default_agents()[0].system_focus);
        assert_eq!(loaded[1].system_focus, "My own focus");
    }

    #[test]
    fn prefix_frame_loads_optional_rules_md_and_seeds_coder() {
        let dir = tempfile::tempdir().unwrap();
        ensure_cell_initialized(dir.path()).unwrap();
        let agents = load_agents(dir.path()).unwrap();
        assert!(
            agents
                .iter()
                .any(|a| is_coder_agent(a) && a.icon == "s-coder")
        );
        assert!(agents.iter().any(is_saydoclaw_agent));
        let initial_claw = load_saydoclaw_context(dir.path());
        assert!(initial_claw.contains("[USER]") && !initial_claw.contains("[IDENTITY]"));
        fs::write(dir.path().join("IDENTITY.md"), "Name: Claw").unwrap();
        assert!(load_saydoclaw_context(dir.path()).contains("[IDENTITY]\nName: Claw"));
        fs::write(
            dir.path().join(".saydo").join("IDENTITY.md"),
            "Name: SaydoClaw",
        )
        .unwrap();
        let claw_ctx = load_saydoclaw_context(dir.path());
        assert!(claw_ctx.contains("Name: SaydoClaw") && !claw_ctx.contains("Name: Claw"));
        assert!(heartbeat_routine(dir.path(), "saydoclaw").is_none());
        fs::write(
            dir.path().join(".saydo").join("HEARTBEAT.md"),
            "cron: */15 * * * *\nCheck status.",
        )
        .unwrap();
        let hb = heartbeat_routine(dir.path(), "saydoclaw").unwrap();
        assert_eq!(hb.cron, "*/15 * * * *");
        assert_eq!(hb.task, "Check status.");
        assert_eq!(hb.target, "saydoclaw");
        assert!(!has_rules_md(dir.path()));

        let tools = cell_tools(dir.path(), &CellConfig::default());
        let base = compute_prefix_frame(dir.path(), &tools).unwrap();
        assert!(!base.constitution.contains("[RULES]"));

        fs::write(
            dir.path().join("RULES.md"),
            "Never run destructive commands.",
        )
        .unwrap();
        assert!(has_rules_md(dir.path()));
        let with_rules = compute_prefix_frame(dir.path(), &tools).unwrap();
        assert!(
            with_rules
                .constitution
                .contains("[RULES]\nNever run destructive commands.")
        );
        assert_ne!(base.fingerprint, with_rules.fingerprint);

        // `.saydo/RULES.md` takes precedence over root `RULES.md`.
        fs::write(
            dir.path().join(".saydo").join("RULES.md"),
            "Cell rule wins.",
        )
        .unwrap();
        let cell_rules = compute_prefix_frame(dir.path(), &tools).unwrap();
        assert!(cell_rules.constitution.contains("Cell rule wins."));
        assert!(
            !cell_rules
                .constitution
                .contains("Never run destructive commands.")
        );
    }

    #[tokio::test]
    async fn unified_provider_keys_keep_gemini_and_other_providers_consistent() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::initialize(dir.path()).unwrap();

        state.set_provider_key(Provider::GeminiApi, None).await;
        assert!(state.api_key().await.is_none());

        state
            .set_api_key(Some("  AIza-test-123  ".to_owned()))
            .await; // gitleaks:allow (fake test value)
        assert_eq!(state.api_key().await.as_deref(), Some("AIza-test-123")); // gitleaks:allow (fake test value)
        assert_eq!(
            state.provider_key(Provider::GeminiApi).await.as_deref(),
            Some("AIza-test-123") // gitleaks:allow (fake test value)
        );
        assert!(state.keyed_providers().await.contains(&Provider::GeminiApi));

        // `set_api_key(None)` preserves existing key; `Some("")` clears it.
        state.set_api_key(None).await;
        assert_eq!(state.api_key().await.as_deref(), Some("AIza-test-123")); // gitleaks:allow (fake test value)
        state.set_api_key(Some("   ".to_owned())).await;
        assert!(state.api_key().await.is_none());
        assert!(!state.keyed_providers().await.contains(&Provider::GeminiApi));

        state
            .set_provider_key(Provider::GeminiApi, Some("AIza-via-map".to_owned())) // gitleaks:allow (fake test value)
            .await;
        assert_eq!(state.api_key().await.as_deref(), Some("AIza-via-map")); // gitleaks:allow (fake test value)
    }

    #[test]
    fn load_saved_workspaces_trims_and_ignores_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("workspaces.json");
        assert!(load_saved_workspaces(&file).is_empty());

        fs::write(&file, "not json").unwrap();
        assert!(load_saved_workspaces(&file).is_empty());

        fs::write(&file, r#"["  /tmp/a  ", "", "   ", "/tmp/b"]"#).unwrap();
        assert_eq!(
            load_saved_workspaces(&file),
            vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")]
        );
    }

    #[tokio::test]
    async fn remove_cell_refuses_last_and_switches_active() {
        let dir1 = tempfile::tempdir().unwrap();
        let dir2 = tempfile::tempdir().unwrap();
        let state = AppState::initialize(dir1.path()).unwrap();

        // Removing the sole workspace fails cleanly.
        assert!(state.remove_cell(dir1.path()).await.is_err());

        // Adding a second workspace allows removing the active first one.
        let added = state.select_cell(dir2.path()).await.unwrap();
        let switched = state.remove_cell(&added).await.unwrap();
        assert_eq!(switched, fs::canonicalize(dir1.path()).unwrap());

        // Removing a non-existent path fails.
        assert!(state.remove_cell(dir2.path()).await.is_err());
    }

    #[tokio::test]
    async fn utf8_bom_configs_and_hard_block_destructive_shell_wire_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let saydo_dir = dir.path().join(".saydo");
        fs::create_dir_all(&saydo_dir).unwrap();

        fs::write(
            dir.path().join("saydo.json"),
            "\u{feff}{\"exec_allowlist\":[\"git\",\"git push --force\"],\"hard_block_destructive_shell\":true}",
        )
        .unwrap();
        fs::write(
            saydo_dir.join("HEARTBEAT.md"),
            "\u{feff}cron: */15 * * * *\nCheck CI status.\n",
        )
        .unwrap();

        let cfg = load_cell_config(dir.path()).unwrap();
        assert!(cfg.hard_block_destructive_shell);
        assert_eq!(cfg.exec_allowlist, vec!["git", "git push --force"]);

        let hb = heartbeat_routine(dir.path(), "coordinator").unwrap();
        assert_eq!(hb.cron, "*/15 * * * *");
        assert_eq!(hb.task, "Check CI status.");

        let state = AppState::initialize(dir.path()).unwrap();
        let sentinel = state.build_sentinel(dir.path(), &cfg, false).await.unwrap();
        assert!(sentinel.hard_block_destructive_shell());
        assert!(sentinel.authorize_and_resolve_exec("git status").is_ok());
        assert!(matches!(
            sentinel.authorize_and_resolve_exec("git push --force origin main"),
            Err(saydo_sentinel::SentinelError::CapabilityDenied { .. })
        ));
    }

    #[test]
    fn detect_project_stack_handles_single_multi_stack_and_bom_manifests() {
        let empty = tempfile::tempdir().unwrap();
        assert!(detect_project_stack(empty.path()).is_none());

        let repo = tempfile::tempdir().unwrap();
        fs::write(repo.path().join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        fs::write(
            repo.path().join("package.json"),
            "\u{feff}{\"dependencies\":{\"next\":\"15.0.0\"}}",
        )
        .unwrap();
        fs::write(repo.path().join("tsconfig.json"), "{}").unwrap();
        fs::write(
            repo.path().join("composer.json"),
            "{\"require\":{\"symfony/framework-bundle\":\"^7.0\"}}",
        )
        .unwrap();
        fs::write(
            repo.path().join("pyproject.toml"),
            "[project]\nname=\"x\"\n",
        )
        .unwrap();
        fs::write(repo.path().join("go.mod"), "module example.com/x\n").unwrap();

        let report = detect_project_stack(repo.path()).unwrap();
        let ids: Vec<&str> = report.stacks.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["rust", "nextjs", "python", "go", "symfony"]);
        assert!(report.suggested_skills.contains(&"rust-checks".to_owned()));
        assert!(
            report
                .suggested_skills
                .contains(&"nextjs-patterns".to_owned())
        );
        assert!(report.suggested_rules.contains("cargo test"));
        assert!(report.suggested_rules.contains("php bin/phpunit"));
    }

    #[test]
    fn lean_context_profile_and_bom_skill_triggers_route_deferred_skills() {
        let dir = tempfile::tempdir().unwrap();
        ensure_cell_initialized(dir.path()).unwrap();
        for slug in ["alpha", "beta", "gamma", "rust-checks"] {
            let sd = dir.path().join("skills").join(slug);
            fs::create_dir_all(&sd).unwrap();
            fs::write(
                sd.join("SKILL.md"),
                format!("---\nname: {slug}\ndescription: Skill {slug}.\n---\n\nBody.\n"),
            )
            .unwrap();
        }
        fs::write(
            dir.path().join(".saydo").join("skill-triggers.json"),
            "\u{feff}[{\"skill\":\"rust-checks\",\"keywords\":[\"clippy\",\"cargo\"]}]",
        )
        .unwrap();

        let cfg = CellConfig {
            context_profile: ContextProfile::Lean,
            ..CellConfig::default()
        };
        save_cell_config(dir.path(), &cfg).unwrap();
        let tools = cell_tools(dir.path(), &cfg);
        let (frame, report) =
            compute_prefix_frame_with_profile(dir.path(), &tools, None, ContextProfile::Lean)
                .unwrap();
        assert_eq!(frame.skills_digest.len(), 3);
        assert!(report.deferred_skills.contains(&"rust-checks".to_owned()));

        let hint = routed_skills_hint(dir.path(), &cfg, "Please run clippy", None);
        assert!(hint.contains("[ROUTED_SKILLS]"));
        assert!(hint.contains("rust-checks"));
        assert!(routed_skills_hint(dir.path(), &cfg, "Write a haiku", None).is_empty());
    }
}
