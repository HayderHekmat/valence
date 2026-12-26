#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use anyhow::{Context, Result, bail};
use chrono::Utc;
use clap::{Parser, Subcommand, ValueEnum};
use saydo_core::{
    BudgetLimit, ElementTier, EventKind, EventLedger, ModelChoice, TaskSpec, ThinkingLevel,
    TokenUsage,
};
use saydo_gemini::{
    ByoaCliAdapter, ByoaConfig, ByoaPreset, Gemini4Adapter, GeminiApiMode, MockScriptedAdapter,
    ModelAdapter, ModelResponse, ToolCall, resolve_binary,
};
use saydo_orchestrator::{
    CronExpr, HeartbeatScheduler, HeartbeatTask, Orchestrator, OrchestratorConfig,
    build_antigravity_sidecar,
};
use saydo_sentinel::{CapabilityGrant, Sentinel};
use saydo_tools::{LearningPipeline, MemoryTool, SkillTool};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Parser)]
#[command(
    name = "saydo",
    version,
    about = "Native Rust Gemini 4 agent harness, UI control plane, and Tri-Element Orchestrator"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Launch the interactive Saydo Web UI (default when no subcommand is passed).
    Ui {
        /// Keep running in the background with no console window: start the server, open the
        /// browser and return. Stop it with Quit in the UI. The server log goes to
        /// `.saydo/saydo.log` in the Cell.
        #[arg(long)]
        background: bool,
        /// Host interface to bind.
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// TCP port to listen on.
        #[arg(long, default_value_t = 8787)]
        port: u16,
        /// Initial Cell directory (created automatically if missing).
        #[arg(long, default_value = "./saydo-cell")]
        dir: PathBuf,
        /// Do not automatically open the system browser on startup.
        #[arg(long)]
        no_open: bool,
    },
    /// Initialize a Saydo Cell (.saydo/, MEMORY.md, USER.md, starter SKILL.md, saydo.json).
    Init {
        /// Target directory for the Cell (defaults to current directory).
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Execute a task through the Tri-Element Orchestrator.
    Run {
        /// Task prompt to execute.
        prompt: String,
        /// Cell directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Starting Element Tier override.
        #[arg(long, value_enum, default_value_t = TierArg::Auto)]
        tier: TierArg,
        /// Hard USD budget limit (default: `default_budget_usd` from the Cell's saydo.json).
        #[arg(long)]
        budget_usd: Option<f64>,
        /// Use deterministic offline simulation instead of live Gemini 4 API calls.
        #[arg(long)]
        simulate: bool,
        /// Gemini 4 API endpoint mode.
        #[arg(long, value_enum, default_value_t = ApiArg::Interactions)]
        api: ApiArg,
        /// Route through a local agent CLI (e.g., `agy` for Google AI Pro) instead of an API key.
        #[arg(long, value_enum)]
        byoa: Option<ByoaArg>,
        /// Custom local CLI binary path or command name (implies `--byoa custom` if `--byoa` omitted).
        #[arg(long)]
        byoa_bin: Option<String>,
        /// Exact model id to use instead of the tier's model. It stays when the tier escalates.
        #[arg(long)]
        model: Option<String>,
        /// Fixed reasoning effort (low, medium, high, extra) instead of the tier's.
        #[arg(long, value_parser = parse_effort)]
        effort: Option<ThinkingLevel>,
    },
    /// Fork parallel Hydrogen workers sharing an identical pinned prefix fingerprint.
    Fork {
        /// Prompts for each concurrent worker.
        #[arg(required = true)]
        prompts: Vec<String>,
        /// Cell directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Hard USD budget limit (default: `default_budget_usd` from the Cell's saydo.json).
        #[arg(long)]
        budget_usd: Option<f64>,
        /// Use deterministic offline simulation instead of live Gemini 4 API calls.
        #[arg(long)]
        simulate: bool,
        /// Gemini 4 API endpoint mode.
        #[arg(long, value_enum, default_value_t = ApiArg::Interactions)]
        api: ApiArg,
        /// Route through a local agent CLI (e.g., `agy` for Google AI Pro) instead of an API key.
        #[arg(long, value_enum)]
        byoa: Option<ByoaArg>,
        /// Custom local CLI binary path or command name (implies `--byoa custom` if `--byoa` omitted).
        #[arg(long)]
        byoa_bin: Option<String>,
    },
    /// Inspect, verify, or export the SHA-256 hash-chained EventLedger.
    Ledger {
        #[command(subcommand)]
        action: LedgerAction,
    },
    /// Run offline episodic Dreaming consolidation (promotes facts, drafts quarantined skills).
    Dream {
        /// Cell directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// Run a zero-idle Heartbeat tick or export a least-privilege Antigravity sidecar blueprint.
    Heartbeat {
        /// Cell directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Run one schedule evaluation tick right now (simulated offline if --simulate).
        #[arg(long)]
        once: bool,
        /// Use simulated adapter when executing due heartbeat tasks.
        #[arg(long)]
        simulate: bool,
        /// Export an Antigravity /automation sidecar JSON blueprint to stdout (never auto-enabled).
        #[arg(long)]
        export_sidecar: Option<String>,
        /// IANA timezone for exported sidecar (e.g., Europe/Berlin).
        #[arg(long, default_value = "UTC")]
        tz: String,
        /// 5-field cron expression for heartbeat/sidecar export.
        #[arg(long, default_value = "0 9 * * *")]
        cron: String,
        /// Prompt for heartbeat/sidecar export.
        #[arg(
            long,
            default_value = "Verify Saydo ledger integrity and consolidate episodic memory."
        )]
        prompt: String,
    },
    /// List the built-in skill templates, or install one into the Cell as an active skill.
    Template {
        /// Template to install (omit to list them).
        slug: Option<String>,
        /// Cell directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// Scan `SKILL.md` capsules for prompt injection, RCE, exfiltration, and tampering.
    Skill {
        #[command(subcommand)]
        action: SkillAction,
    },
    /// Browse, apply, export, or import Library templates (agents, teams, goals, workflows).
    Library {
        #[command(subcommand)]
        action: LibraryAction,
    },
    /// Show Cell health, ledger status, skills count, and memory summary.
    Status {
        /// Cell directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// Run the embedded loopback safety/DLP/budget proxy for external coding agents.
    Proxy {
        /// Upstream model API base URL (e.g., https://api.anthropic.com or https://api.openai.com).
        #[arg(long, default_value = "https://api.anthropic.com")]
        upstream: String,
        /// Loopback host interface to bind (defaults to 127.0.0.1).
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// TCP port to listen on.
        #[arg(long, default_value_t = 8788)]
        port: u16,
        /// Enforcement mode: `block` (default) or `log` (inspect & alert only).
        #[arg(long, value_enum, default_value_t = ProxyModeArg::Block)]
        mode: ProxyModeArg,
        /// Optional Cell directory (attaches EventLedger and workspace SentinelPolicy when present).
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Hard USD budget ceiling for this proxy session.
        #[arg(long, default_value_t = 10.0)]
        budget_usd: f64,
        /// Hard total-token ceiling for this proxy session.
        #[arg(long, default_value_t = 2_000_000)]
        budget_tokens: u64,
        /// Hard outbound byte ceiling for this proxy session (default 32 MiB).
        #[arg(long, default_value_t = saydo_sentinel::DEFAULT_EGRESS_BYTES)]
        max_egress_bytes: u64,
        /// Hard outbound request count ceiling for this proxy session (default 1024).
        #[arg(long, default_value_t = saydo_sentinel::DEFAULT_EGRESS_REQUESTS)]
        max_egress_requests: u64,
        /// Optional strict single-endpoint hostname pin (e.g. `api.anthropic.com`).
        #[arg(long)]
        pin_host: Option<String>,
        /// Additional case-insensitive outbound keywords to flag/block (repeatable).
        #[arg(long = "block-keyword")]
        block_keywords: Vec<String>,
        /// Tool names to unconditionally flag/block in inbound model responses (repeatable).
        #[arg(long = "block-tool")]
        block_tools: Vec<String>,
        /// Rule IDs to excuse for this session, e.g. `persistence.background_spawn` (repeatable).
        #[arg(long = "allow-rule")]
        allow_rules: Vec<String>,
        /// Optional JSONL file path to append structured proxy audit events.
        #[arg(long)]
        log_jsonl: Option<PathBuf>,
        /// Zero-config companion shield for Claude Code / Codex / Cursor:
        /// forces `block` mode, attaches workspace `SentinelPolicy` (defaulting to `.`),
        /// and enables `hard_block_destructive_shell`.
        #[arg(long)]
        shield: bool,
    },
    /// Run the boot-time "Denial Canary" self-test inside the OS sandbox (outside read, outside write, network egress).
    Canary {
        /// Cell directory to test OS sandbox confinement against.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Per-probe timeout in seconds.
        #[arg(long, default_value_t = 10)]
        timeout_secs: u64,
    },
    /// Run environment, sandbox, desktop, and optional privacy/harness diagnostics.
    Doctor {
        /// Cell directory to inspect.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Print every local Cell file size and every configured remote endpoint.
        #[arg(long)]
        privacy: bool,
        /// Audit external harness configs (`.claude/`, `.cursor/`, `.mcp.json`, skills, hooks).
        #[arg(long)]
        harness_audit: bool,
        /// Emit machine-readable JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Show Saydo version, platform, license, and how the version number works.
    About {
        /// Emit machine-readable JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Expose Sentinel-gated Saydo tools to external agents over stdio MCP, or print client setup snippets.
    Mcp {
        #[command(subcommand)]
        action: McpAction,
    },
    /// Internal privilege-separated tools worker speaking newline-delimited `CoreToToolsFrame`
    /// -> `ToolsToCoreFrame` over stdin/stdout with zero API keys or SecretVault in memory.
    #[command(name = "__privsep-tools", hide = true)]
    PrivsepTools {
        /// Jailed workspace directory.
        #[arg(long)]
        dir: PathBuf,
        /// Session identifier bound to all `SignedToolCall` capabilities.
        #[arg(long)]
        session_id: String,
    },
}

#[derive(Debug, Subcommand)]
enum McpAction {
    /// Serve Sentinel-gated Saydo tools over newline-delimited JSON-RPC 2.0 on stdin/stdout.
    Serve {
        /// Jailed Cell workspace directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Enable read-only desktop observation (`computer` tool in observe mode).
        #[arg(long)]
        desktop_observe: bool,
        /// Enable live desktop control (`computer` tool; still subject to Sentinel deny/hold rules).
        #[arg(long)]
        desktop_control: bool,
        /// Optional app name to confine desktop control to (repeatable).
        #[arg(long = "only-app")]
        only_apps: Vec<String>,
    },
    /// Print ready-to-run or paste MCP client setup snippets (`claude-code`, `codex`, `cursor`, `claude-desktop`, `vscode`, or omit for all).
    Setup {
        /// Optional client id (`claude-code`, `codex`, `cursor`, `claude-desktop`, `vscode`).
        client: Option<String>,
        /// Cell directory to embed in generated snippets.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Target shell syntax for CLI snippets (defaults to `powershell` on Windows, `posix` elsewhere).
        #[arg(long, value_enum)]
        shell: Option<ShellArg>,
    },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum ShellArg {
    Posix,
    Powershell,
    Cmd,
}

#[derive(Debug, Subcommand)]
enum LedgerAction {
    /// Verify SHA-256 hash-chain integrity across all recorded ledger entries.
    Verify {
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// Print recorded ledger entries.
    Show {
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// Export verified task trajectories to ShareGPT JSONL format.
    ExportSharegpt {
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        #[arg(long, default_value = "trajectory.jsonl")]
        out: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum LibraryAction {
    /// List ready-made and saved templates in the Library.
    List {
        /// Optional filter: agent, team, goal, or workflow.
        #[arg(long)]
        kind: Option<String>,
        /// Cell directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// Apply a Library template to a Cell.
    Apply {
        /// Template ID to apply.
        id: String,
        /// Cell directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Optional custom display name when adding an agent or team.
        #[arg(long)]
        name: Option<String>,
        /// Also add the template's schedule (or a default weekday schedule) paused in saydo.json.
        #[arg(long)]
        routine: bool,
    },
    /// Export one Library template as JSON to stdout.
    Export {
        /// Template ID to export.
        id: String,
        /// Cell directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// Import one template JSON object, array, or `{ "templates": [...] }` file into the Library.
    Import {
        /// Path to the JSON file to import.
        file: PathBuf,
        /// Cell directory.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum SkillAction {
    /// Run the built-in static security scanner on a `SKILL.md` file or directory of skills.
    Scan {
        /// Path to a `SKILL.md` file, a skills directory, or a Cell directory.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Cumulative risk score (`1..=100`) at or above which a skill is blocked.
        #[arg(long, default_value_t = saydo_sentinel::DEFAULT_SKILL_BLOCK_THRESHOLD)]
        threshold: u8,
        /// Emit machine-readable JSON output.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ProxyModeArg {
    Block,
    Log,
}

impl From<ProxyModeArg> for saydo_ui::ProxyMode {
    fn from(value: ProxyModeArg) -> Self {
        match value {
            ProxyModeArg::Block => Self::Block,
            ProxyModeArg::Log => Self::LogOnly,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TierArg {
    Auto,
    Hydrogen,
    Carbon,
    Neon,
}

impl TierArg {
    const fn to_option(self) -> Option<ElementTier> {
        match self {
            Self::Auto => None,
            Self::Hydrogen => Some(ElementTier::Hydrogen),
            Self::Carbon => Some(ElementTier::Carbon),
            Self::Neon => Some(ElementTier::Neon),
        }
    }
}

fn parse_effort(raw: &str) -> Result<ThinkingLevel, String> {
    serde_json::from_value(json!(raw.to_ascii_lowercase()))
        .map_err(|_| "expected low, medium, high or extra".to_owned())
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ApiArg {
    Interactions,
    GenerateContent,
}

impl From<ApiArg> for GeminiApiMode {
    fn from(value: ApiArg) -> Self {
        match value {
            ApiArg::Interactions => Self::Interactions,
            ApiArg::GenerateContent => Self::GenerateContent,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ByoaArg {
    Agy,
    GeminiCli,
    ClaudeCode,
    CodexCli,
    Hermes,
    #[value(name = "openclaw")]
    OpenClaw,
    Custom,
}

impl From<ByoaArg> for ByoaPreset {
    fn from(value: ByoaArg) -> Self {
        match value {
            ByoaArg::Agy => Self::Agy,
            ByoaArg::GeminiCli => Self::GeminiCli,
            ByoaArg::ClaudeCode => Self::ClaudeCode,
            ByoaArg::CodexCli => Self::CodexCli,
            ByoaArg::Hermes => Self::Hermes,
            ByoaArg::OpenClaw => Self::OpenClaw,
            ByoaArg::Custom => Self::Custom,
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                // xcap logs an ERROR for every window whose process Windows will not let it
                // read (system and elevated processes). The window is still listed, only its
                // app name is missing, so those lines are noise. RUST_LOG=xcap=error shows them.
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn,xcap=off")),
        )
        .init();

    let cli = Cli::parse();
    match cli.command {
        // A double-clicked saydo.exe: no console window left open.
        None => cmd_ui_background("127.0.0.1", 8787, &PathBuf::from("./saydo-cell"), false),
        Some(Commands::Ui {
            background: true,
            host,
            port,
            dir,
            no_open,
        }) => cmd_ui_background(&host, port, &dir, no_open),
        Some(Commands::Ui {
            background: false,
            host,
            port,
            dir,
            no_open,
        }) => cmd_ui(&host, port, dir, no_open).await,
        Some(Commands::Init { dir }) => cmd_init(&dir),
        Some(Commands::Run {
            prompt,
            dir,
            tier,
            budget_usd,
            simulate,
            api,
            byoa,
            byoa_bin,
            model,
            effort,
        }) => {
            let pins = ModelChoice {
                provider: None,
                model,
                effort,
            };
            cmd_run(
                &dir,
                &prompt,
                tier,
                budget_usd,
                simulate,
                api.into(),
                byoa.map(Into::into),
                byoa_bin,
                pins.validated().map_err(anyhow::Error::msg)?,
            )
            .await
        }
        Some(Commands::Fork {
            prompts,
            dir,
            budget_usd,
            simulate,
            api,
            byoa,
            byoa_bin,
        }) => {
            cmd_fork(
                &dir,
                prompts,
                budget_usd,
                simulate,
                api.into(),
                byoa.map(Into::into),
                byoa_bin,
            )
            .await
        }
        Some(Commands::Ledger { action }) => cmd_ledger(action),
        Some(Commands::Dream { dir }) => cmd_dream(&dir),
        Some(Commands::Heartbeat {
            dir,
            once,
            simulate,
            export_sidecar,
            tz,
            cron,
            prompt,
        }) => cmd_heartbeat(&dir, once, simulate, export_sidecar, &tz, &cron, &prompt).await,
        Some(Commands::Template { slug, dir }) => cmd_template(slug.as_deref(), &dir),
        Some(Commands::Skill { action }) => cmd_skill(action),
        Some(Commands::Library { action }) => cmd_library(action),
        Some(Commands::Status { dir }) => cmd_status(&dir),
        Some(Commands::Proxy {
            upstream,
            host,
            port,
            mode,
            dir,
            budget_usd,
            budget_tokens,
            max_egress_bytes,
            max_egress_requests,
            pin_host,
            block_keywords,
            block_tools,
            allow_rules,
            log_jsonl,
            shield,
        }) => {
            cmd_proxy(
                &upstream,
                &host,
                port,
                if shield {
                    saydo_ui::ProxyMode::Block
                } else {
                    mode.into()
                },
                dir.as_deref(),
                budget_usd,
                budget_tokens,
                max_egress_bytes,
                max_egress_requests,
                pin_host,
                block_keywords,
                block_tools,
                allow_rules,
                log_jsonl,
                shield,
            )
            .await
        }
        Some(Commands::Canary { dir, timeout_secs }) => cmd_canary(&dir, timeout_secs).await,
        Some(Commands::Doctor {
            dir,
            privacy,
            harness_audit,
            json,
        }) => cmd_doctor(&dir, privacy, harness_audit, json).await,
        Some(Commands::About { json }) => cmd_about(json),
        Some(Commands::Mcp { action }) => match action {
            McpAction::Serve {
                dir,
                desktop_observe,
                desktop_control,
                only_apps,
            } => cmd_mcp_serve(&dir, desktop_observe, desktop_control, &only_apps).await,
            McpAction::Setup { client, dir, shell } => {
                cmd_mcp_setup(client.as_deref(), &dir, shell)
            }
        },
        Some(Commands::PrivsepTools { dir, session_id }) => {
            cmd_privsep_tools(&dir, &session_id).await
        }
    }
}

fn format_about_text(info: &saydo_ui::AboutInfo) -> String {
    format!(
        "{name} v{version}\nPlatform: {os}/{arch}\nLicense: {license}\nRepository: {repo}\nReleases: {releases}\n\nVersioning ({scheme}):\n{summary}\n",
        name = info.name,
        version = info.version,
        os = info.os,
        arch = info.arch,
        license = info.license,
        repo = info.repository,
        releases = info.releases_url,
        scheme = info.version_scheme,
        summary = info.version_summary,
    )
}

fn cmd_about(as_json: bool) -> Result<()> {
    let info = saydo_ui::about_info();
    if as_json {
        println!("{}", serde_json::to_string_pretty(&info)?);
    } else {
        print!("{}", format_about_text(&info));
    }
    Ok(())
}

async fn cmd_doctor(dir: &Path, privacy: bool, harness_audit: bool, as_json: bool) -> Result<()> {
    let report = saydo_ui::run_doctor_with_options(
        dir,
        saydo_ui::DoctorOptions {
            privacy,
            harness_audit,
        },
    )
    .await;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", saydo_ui::format_doctor_report(&report));
    }
    if report
        .checks
        .iter()
        .any(|c| c.status == saydo_ui::CheckStatus::Fail)
    {
        bail!("doctor reported one or more failing checks");
    }
    Ok(())
}

async fn cmd_mcp_serve(
    dir: &Path,
    desktop_observe: bool,
    desktop_control: bool,
    only_apps: &[String],
) -> Result<()> {
    let workspace = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let cell_cfg = saydo_ui::load_cell_config(&workspace).unwrap_or_default();
    let mut sentinel = Sentinel::for_workspace(&workspace)
        .context("failed to initialize workspace-jailed Sentinel")?;
    sentinel.set_hard_block_destructive_shell(
        cell_cfg.hard_block_destructive_shell
            || saydo_core::env_flag("SAYDO_HARD_BLOCK_DESTRUCTIVE_SHELL"),
    );
    for prefix in &cell_cfg.exec_allowlist {
        sentinel.grant(CapabilityGrant::ExecPrefix {
            prefix: prefix.clone(),
        });
    }
    let gate_config = cell_cfg.gate_config();
    let mut registry = saydo_tools::ToolRegistry::with_standard_tools(&workspace);
    if desktop_control {
        sentinel.grant(CapabilityGrant::ComputerUseControl);
        registry.register(saydo_tools::ComputerTool::new(&workspace, false));
    } else if desktop_observe {
        sentinel.grant(CapabilityGrant::ComputerUseObserve);
        registry.register(saydo_tools::ComputerTool::new(&workspace, true));
    }
    for app in only_apps {
        if !app.trim().is_empty() {
            sentinel.grant(CapabilityGrant::ComputerAppScope {
                app: app.trim().to_owned(),
            });
        }
    }
    let ledger_path = workspace.join(".saydo").join("ledger.jsonl");
    if let Some(parent) = ledger_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut ledger = EventLedger::open(&ledger_path).with_context(|| {
        format!(
            "failed to open MCP audit ledger at {}",
            ledger_path.display()
        )
    })?;
    let mut audit = |ev: saydo_tools::McpToolAudit| -> std::result::Result<(), String> {
        match ev.phase {
            saydo_tools::McpAuditPhase::PreCall => {
                // Neutral pre-call entry verifies ledger writability before tool dispatch
                // without marking a call authorized before Sentinel evaluates it.
                ledger
                    .append(
                        "mcp-client",
                        None,
                        EventKind::TaskStarted,
                        json!({ "call_id": ev.call_id, "tool": ev.tool, "source": "mcp_serve" }),
                    )
                    .map_err(|e| e.to_string())?;
            }
            saydo_tools::McpAuditPhase::PostCall => {
                if ev.denied {
                    ledger
                        .append(
                            "mcp-client",
                            None,
                            EventKind::ToolDenied,
                            json!({
                                "call_id": ev.call_id,
                                "tool": ev.tool,
                                "reason": ev.output,
                            }),
                        )
                        .map_err(|e| e.to_string())?;
                } else {
                    ledger
                        .append(
                            "mcp-client",
                            None,
                            EventKind::ToolAuthorized,
                            json!({ "call_id": ev.call_id, "tool": ev.tool }),
                        )
                        .map_err(|e| e.to_string())?;
                    ledger
                        .append(
                            "mcp-client",
                            None,
                            EventKind::ToolExecuted,
                            json!({
                                "call_id": ev.call_id,
                                "tool": ev.tool,
                                "ok": ev.ok,
                                "output": ev.output,
                            }),
                        )
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    };
    saydo_tools::serve_stdio_with_gate(&registry, &sentinel, gate_config, Some(&mut audit))
        .await
        .context("MCP stdio server error")
}

fn resolve_snippet_shell(shell: Option<ShellArg>) -> saydo_tools::SnippetShell {
    match shell {
        Some(ShellArg::Posix) => saydo_tools::SnippetShell::Posix,
        Some(ShellArg::Powershell) => saydo_tools::SnippetShell::Powershell,
        Some(ShellArg::Cmd) => saydo_tools::SnippetShell::Cmd,
        None if cfg!(windows) => saydo_tools::SnippetShell::Powershell,
        None => saydo_tools::SnippetShell::Posix,
    }
}

fn cmd_mcp_setup(client: Option<&str>, dir: &Path, shell: Option<ShellArg>) -> Result<()> {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "saydo".to_owned());
    let cell = fs::canonicalize(dir)
        .unwrap_or_else(|_| dir.to_path_buf())
        .display()
        .to_string();
    let target_shell = resolve_snippet_shell(shell);
    let snippets = saydo_tools::client_setup_snippets_for_shell(&exe, &cell, target_shell);
    let selected: Vec<&saydo_tools::McpClientSnippet> = if let Some(target) = client {
        let needle = target.trim().to_ascii_lowercase();
        let Some(found) = snippets.iter().find(|s| s.id == needle) else {
            let valid: Vec<&str> = snippets.iter().map(|s| s.id).collect();
            bail!(
                "unknown MCP client `{target}`; expected one of: {}",
                valid.join(", ")
            );
        };
        vec![found]
    } else {
        snippets.iter().collect()
    };
    for s in selected {
        println!(
            "=== {} ({}) ===\n{}\n{}\n",
            s.name, s.id, s.instructions, s.snippet
        );
    }
    Ok(())
}

async fn cmd_privsep_tools(dir: &Path, session_id: &str) -> Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

    let workspace = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let sentinel = Sentinel::for_workspace(&workspace)
        .context("failed to initialize workspace-jailed Sentinel")?;
    let mut registry = saydo_tools::ToolRegistry::with_standard_tools(&workspace);
    // Explicitly enforce OS-level sandbox confinement on the privsep tools worker.
    registry.register(saydo_tools::ShellTool::default().with_os_sandbox(true));
    let ledger_path = workspace.join(".saydo").join("ledger.jsonl");
    let mut ledger = EventLedger::open(&ledger_path).ok();

    let mut reader = tokio::io::BufReader::new(tokio::io::stdin());
    let mut stdout = tokio::io::stdout();

    // Line 1 of stdin carries the ephemeral 32-byte hex SessionKey (never passed via argv/env).
    let mut key_line = String::new();
    let n = reader
        .read_line(&mut key_line)
        .await
        .context("failed to read privsep session key from stdin")?;
    if n == 0 {
        bail!("missing privsep session key on stdin");
    }
    let key_res = saydo_sentinel::SessionKey::from_hex(&key_line);
    // Wipe raw hex key buffer from heap immediately after parsing.
    let mut key_bytes = key_line.into_bytes();
    key_bytes.fill(0);
    std::hint::black_box(&key_bytes);
    let key = key_res.context("invalid privsep session key")?;
    let mut verifier = saydo_sentinel::CommandVerifier::new(session_id, key);

    let mut line = String::new();
    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .await
            .context("failed to read privsep frame")?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<saydo_sentinel::CoreToToolsFrame>(trimmed) {
            Ok(frame) => {
                let seq = frame.capability.seq;
                let tool_name = frame.capability.tool_name.clone();
                // Verify HMAC + SHA-256 directly over `frame.args_canonical` BEFORE parsing JSON
                // so whitespace/key-order cannot cause false rejections.
                match verifier.verify_and_consume(
                    &frame.capability,
                    &tool_name,
                    &frame.args_canonical,
                ) {
                    Ok(()) => {
                        match serde_json::from_str::<serde_json::Value>(&frame.args_canonical) {
                            Ok(arguments) => {
                                let call = ToolCall {
                                    id: format!("privsep-{seq}"),
                                    name: tool_name.clone(),
                                    arguments,
                                };
                                match registry.dispatch_with_receipt(&call, &sentinel).await {
                                    Ok((res, receipt)) => {
                                        if let Some(l) = &mut ledger {
                                            let _ = l.append(
                                                "privsep-tools",
                                                None,
                                                EventKind::ToolAuthorized,
                                                json!({ "tool": tool_name, "seq": seq }),
                                            );
                                            let _ = l.append(
                                                "privsep-tools",
                                                None,
                                                EventKind::ToolExecuted,
                                                json!({
                                                    "tool": tool_name,
                                                    "seq": seq,
                                                    "ok": res.ok,
                                                    "receipt": receipt,
                                                }),
                                            );
                                        }
                                        saydo_sentinel::ToolsToCoreFrame {
                                            seq,
                                            ok: res.ok,
                                            output: res.output,
                                        }
                                    }
                                    Err(err) => {
                                        let msg = sentinel.scrub_observation(&err.to_string());
                                        if let Some(l) = &mut ledger {
                                            let _ = l.append(
                                            "privsep-tools",
                                            None,
                                            EventKind::ToolDenied,
                                            json!({ "tool": tool_name, "seq": seq, "reason": msg }),
                                        );
                                        }
                                        saydo_sentinel::ToolsToCoreFrame {
                                            seq,
                                            ok: false,
                                            output: msg,
                                        }
                                    }
                                }
                            }
                            Err(err) => saydo_sentinel::ToolsToCoreFrame {
                                seq,
                                ok: false,
                                output: format!("invalid args_canonical JSON: {err}"),
                            },
                        }
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        if let Some(l) = &mut ledger {
                            let _ = l.append(
                                "privsep-tools",
                                None,
                                EventKind::ToolDenied,
                                json!({ "tool": tool_name, "seq": seq, "reason": msg }),
                            );
                        }
                        saydo_sentinel::ToolsToCoreFrame {
                            seq,
                            ok: false,
                            output: msg,
                        }
                    }
                }
            }
            Err(err) => saydo_sentinel::ToolsToCoreFrame {
                seq: 0,
                ok: false,
                output: format!("invalid CoreToToolsFrame JSON: {err}"),
            },
        };
        let mut encoded = serde_json::to_string(&response)?;
        encoded.push('\n');
        stdout.write_all(encoded.as_bytes()).await?;
        stdout.flush().await?;
    }
    Ok(())
}

async fn cmd_canary(dir: &Path, timeout_secs: u64) -> Result<()> {
    let workspace = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let report = saydo_tools::run_denial_canary(&workspace, timeout_secs)
        .await
        .context("denial canary execution failed")?;

    println!(
        "Denial Canary ({} ms): {}",
        report.elapsed_ms,
        if report.passed { "PASS" } else { "FAIL" }
    );
    for probe in &report.probes {
        let mark = if probe.denied { "DENIED" } else { "FAILED" };
        println!(
            "  [{mark}] {} ({} ms) — {}",
            probe.name, probe.elapsed_ms, probe.detail
        );
    }
    if !report.passed {
        bail!("OS sandbox denial canary failed: one or more escape probes were not denied");
    }
    Ok(())
}

/// The address to open: `saydo.localhost` for a loopback bind (browsers send it to this machine
/// without DNS), else the bind host. Port 80 is left out.
fn browser_url(host: &str, port: u16) -> String {
    let loopback = host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    let name = if loopback { "saydo.localhost" } else { host };
    if port == 80 {
        format!("http://{name}/")
    } else {
        format!("http://{name}:{port}/")
    }
}

#[allow(clippy::too_many_arguments)]
async fn cmd_proxy(
    upstream: &str,
    host: &str,
    port: u16,
    mode: saydo_ui::ProxyMode,
    dir: Option<&Path>,
    budget_usd: f64,
    budget_tokens: u64,
    max_egress_bytes: u64,
    max_egress_requests: u64,
    pin_host: Option<String>,
    block_keywords: Vec<String>,
    block_tools: Vec<String>,
    allow_rules: Vec<String>,
    log_jsonl: Option<PathBuf>,
    shield: bool,
) -> Result<()> {
    let is_loopback = host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if !is_loopback {
        bail!(
            "refusing to bind proxy to non-loopback host `{host}`; use 127.0.0.1, ::1, or localhost"
        );
    }
    if !(upstream.starts_with("http://") || upstream.starts_with("https://")) {
        bail!("upstream URL must start with http:// or https:// (got `{upstream}`)");
    }

    let mut guard = match mode {
        saydo_ui::ProxyMode::Block => saydo_ui::ProxyGuardConfig::strict(),
        saydo_ui::ProxyMode::LogOnly => saydo_ui::ProxyGuardConfig::log_only(),
    };
    guard.blocked_keywords = block_keywords;
    guard.blocked_tools = block_tools;
    guard.allowed_rules = allow_rules;

    let effective_dir = dir.or_else(|| shield.then_some(Path::new(".")));
    let mut ledger = None;
    if let Some(cell_dir) = effective_dir {
        guard.sentinel_policy = build_proxy_guard_policy(cell_dir, shield)?;
        let ledger_path = cell_dir.join(".saydo").join("ledger.jsonl");
        let should_open_ledger = dir.is_some() || ledger_path.parent().is_some_and(Path::is_dir);
        if should_open_ledger {
            if let Some(parent) = ledger_path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
            ledger =
                Some(EventLedger::open(&ledger_path).with_context(|| {
                    format!("failed to open ledger at {}", ledger_path.display())
                })?);
        } else {
            eprintln!(
                "Note: no `.saydo/` directory found in `{}`; running proxy without creating a ledger (pass `--dir` to enable ledger logging).",
                cell_dir.display()
            );
        }
    }

    let mut cfg = saydo_ui::ProxyConfig::new(
        upstream,
        BudgetLimit {
            max_usd: budget_usd,
            max_total_tokens: budget_tokens,
        },
    );
    cfg.guard = guard;
    cfg.egress_quota = saydo_sentinel::EgressQuota::new(max_egress_bytes, max_egress_requests);
    cfg.pinned_host = pin_host;
    cfg.log_jsonl = log_jsonl;

    let mut state = saydo_ui::ProxyState::new(cfg, saydo_sentinel::SecretVault::new())
        .context("failed to initialize proxy HTTP client")?;
    if let Some(l) = ledger {
        state = state.with_ledger(l);
    }

    let listen_url = format!("http://{host}:{port}");
    println!("Saydo Proxy running at {listen_url}");
    println!("Upstream             : {upstream}");
    println!(
        "Mode                 : {}",
        match mode {
            saydo_ui::ProxyMode::Block => "block (DLP + tool-call guard active)",
            saydo_ui::ProxyMode::LogOnly => "log-only (inspect & alert)",
        }
    );
    println!("Health / Events      : {listen_url}/health  |  {listen_url}/events");
    println!("Point agents here    :");
    println!("  ANTHROPIC_BASE_URL={listen_url}");
    println!("  OPENAI_BASE_URL={listen_url}/v1");
    println!("  GEMINI_API_BASE_URL={listen_url}");
    println!("Press Ctrl+C to stop.");

    saydo_ui::serve_proxy(host, port, state).await?;
    Ok(())
}

async fn cmd_ui(host: &str, port: u16, dir: PathBuf, no_open: bool) -> Result<()> {
    saydo_ui::ensure_cell_initialized(&dir)?;
    let url = browser_url(host, port);
    println!("Saydo UI running at {url}");
    println!("Active Cell          : {}", dir.display());
    println!("Press Ctrl+C to stop.");

    if !no_open {
        open_browser(&url);
    }

    saydo_ui::serve(host, port, dir).await?;
    Ok(())
}

/// Starts `saydo ui` as a separate process with no console window, waits until it answers,
/// opens the browser and returns, so the window this was started from can close.
fn cmd_ui_background(host: &str, port: u16, dir: &Path, no_open: bool) -> Result<()> {
    if let Err(e) = start_in_background(host, port, dir, no_open) {
        // Started by a double-click, the window closes on exit: keep the error readable.
        eprintln!("Saydo could not start: {e:#}\nPress Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
        std::process::exit(1);
    }
    Ok(())
}

fn start_in_background(host: &str, port: u16, dir: &Path, no_open: bool) -> Result<()> {
    let url = browser_url(host, port);
    if answers(host, port) {
        println!("Saydo is already running at {url}");
        if !no_open {
            open_browser(&url);
        }
        return Ok(());
    }
    let dir = std::path::absolute(dir)?;
    saydo_ui::ensure_cell_initialized(&dir)?;
    let log_path = dir.join(".saydo").join("saydo.log");
    let log = fs::File::create(&log_path)
        .with_context(|| format!("cannot write {}", log_path.display()))?;
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .args([
            "ui",
            "--no-open",
            "--host",
            host,
            "--port",
            &port.to_string(),
            "--dir",
        ])
        .arg(&dir)
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: a console with no window, so the CLIs and shells the server starts
        // share it instead of each opening one.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().context("cannot start the Saydo server")?;
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(30) {
        if answers(host, port) {
            println!("Saydo is running at {url}. Quit it from the menu in the browser.");
            if !no_open {
                open_browser(&url);
            }
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            let tail = fs::read_to_string(&log_path).unwrap_or_default();
            bail!(
                "the server stopped ({status}). Its log, {}:\n{}",
                log_path.display(),
                tail.trim()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    bail!(
        "the server did not answer at {url} within 30 seconds; see {}",
        log_path.display()
    )
}

/// Whether something accepts connections at `host:port`.
fn answers(host: &str, port: u16) -> bool {
    use std::net::ToSocketAddrs;
    (host, port).to_socket_addrs().is_ok_and(|mut addrs| {
        addrs.any(|addr| {
            std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(300))
                .is_ok()
        })
    })
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

fn cmd_init(dir: &Path) -> Result<()> {
    saydo_ui::ensure_cell_initialized(dir)
        .with_context(|| format!("failed to initialize {}", dir.display()))?;
    println!("Initialized Saydo Cell at {}", dir.display());
    Ok(())
}

fn cmd_template(slug: Option<&str>, dir: &Path) -> Result<()> {
    let Some(slug) = slug else {
        for (name, text) in saydo_tools::SKILL_TEMPLATES {
            let description = text
                .lines()
                .find_map(|line| line.strip_prefix("description:"))
                .unwrap_or_default();
            println!("{name:<18}{}", description.trim());
        }
        return Ok(());
    };
    let Some(text) = saydo_tools::skill_template(slug) else {
        bail!("no skill template named `{slug}`; run `saydo template` to list them");
    };
    let skill_dir = dir.join("skills").join(slug);
    fs::create_dir_all(&skill_dir)?;
    fs::write(skill_dir.join("SKILL.md"), text)?;
    println!("Installed skill `{slug}` into {}", skill_dir.display());
    Ok(())
}

fn cmd_skill(action: SkillAction) -> Result<()> {
    match action {
        SkillAction::Scan {
            path,
            threshold,
            json: as_json,
        } => {
            let threshold = threshold.clamp(1, 100);
            let mut targets = Vec::new();
            if path.is_file() {
                targets.push(path);
            } else if path.is_dir() {
                let skills_subdir = path.join("skills");
                let root = if skills_subdir.is_dir() {
                    skills_subdir
                } else {
                    path
                };
                collect_skill_md_files(&root, &mut targets)?;
                targets.sort();
            } else {
                bail!("path `{}` does not exist", path.display());
            }

            if targets.is_empty() {
                if as_json {
                    println!("[]");
                } else {
                    println!("No SKILL.md files found.");
                }
                return Ok(());
            }

            let mut results = Vec::new();
            let mut any_blocked = false;
            for file in targets {
                let report = saydo_sentinel::scan_skill_file_with_threshold(&file, threshold)
                    .with_context(|| format!("failed to scan {}", file.display()))?;
                if report.is_blocked() {
                    any_blocked = true;
                }
                results.push((file, report));
            }

            if as_json {
                let payload: Vec<serde_json::Value> = results
                    .iter()
                    .map(|(file, report)| {
                        json!({
                            "path": file.display().to_string(),
                            "risk_score": report.risk_score,
                            "block_threshold": report.block_threshold,
                            "verdict": report.verdict,
                            "findings": report.findings,
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                for (file, report) in &results {
                    println!(
                        "{} — {} (threshold {}/100)",
                        file.display(),
                        report.summary(),
                        report.block_threshold
                    );
                    for finding in &report.findings {
                        println!(
                            "  [{:?}] L{} {} ({}): {}",
                            finding.severity,
                            finding.line,
                            finding.rule_id,
                            finding.category,
                            finding.message
                        );
                    }
                }
            }

            if any_blocked {
                bail!("one or more skills were blocked by the security scanner");
            }
            Ok(())
        }
    }
}

fn collect_skill_md_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_skill_md_files(&path, out)?;
        } else if path.file_name().and_then(|n| n.to_str()) == Some("SKILL.md") {
            out.push(path);
        }
    }
    Ok(())
}

fn cmd_library(action: LibraryAction) -> Result<()> {
    match action {
        LibraryAction::List { kind, dir } => {
            let lib = saydo_ui::default_library_path(&dir);
            let want = kind
                .as_deref()
                .map(|k| k.trim().to_ascii_lowercase())
                .filter(|k| !k.is_empty());
            if let Some(ref k) = want
                && !matches!(k.as_str(), "agent" | "team" | "goal" | "workflow")
            {
                bail!("invalid kind `{k}`; expected agent, team, goal, or workflow");
            }
            for tpl in saydo_ui::load_all_templates(&lib)? {
                let t_kind = tpl.payload.kind().as_str();
                if want.as_deref().is_some_and(|k| k != t_kind) {
                    continue;
                }
                let origin = match tpl.origin {
                    saydo_ui::TemplateOrigin::BuiltIn => "built-in",
                    saydo_ui::TemplateOrigin::Custom => "saved",
                };
                println!("{:<28} {:<9} {:<8} {}", tpl.id, t_kind, origin, tpl.title);
            }
            Ok(())
        }
        LibraryAction::Apply {
            id,
            dir,
            name,
            routine,
        } => {
            saydo_ui::ensure_cell_initialized(&dir)?;
            let lib = saydo_ui::default_library_path(&dir);
            let res = saydo_ui::apply_template(
                &dir,
                &lib,
                &id,
                saydo_ui::ApplyTemplateReq {
                    name,
                    install_routine: routine,
                },
            )?;
            println!("{}", res.message);
            if !res.installed_skills.is_empty() {
                println!("Installed skills : {}", res.installed_skills.join(", "));
            }
            if !res.drafted_skills.is_empty() {
                println!(
                    "Drafted skills   : {} (review in Settings, Skills)",
                    res.drafted_skills.join(", ")
                );
            }
            if let Some(rt_id) = &res.installed_routine_id {
                println!("Paused routine   : {rt_id}");
            }
            if let Some(composer) = &res.composer {
                println!("\n{}", composer.prompt);
            }
            if let Some(wf) = &res.workflow {
                println!("\n{}", wf.compiled_prompt);
            }
            Ok(())
        }
        LibraryAction::Export { id, dir } => {
            let lib = saydo_ui::default_library_path(&dir);
            let tpl = saydo_ui::load_all_templates(&lib)?
                .into_iter()
                .find(|t| t.id == id)
                .with_context(|| format!("library template `{id}` not found"))?;
            println!("{}", serde_json::to_string_pretty(&tpl)?);
            Ok(())
        }
        LibraryAction::Import { file, dir } => {
            let lib = saydo_ui::default_library_path(&dir);
            let raw = fs::read_to_string(&file)
                .with_context(|| format!("cannot read {}", file.display()))?;
            let value: serde_json::Value =
                serde_json::from_str(saydo_core::strip_utf8_bom(&raw))
                    .with_context(|| format!("invalid JSON in {}", file.display()))?;
            let imported = saydo_ui::import_templates(&lib, value, &[])?;
            for tpl in imported {
                println!("Imported `{}` ({})", tpl.id, tpl.payload.kind().as_str());
            }
            Ok(())
        }
    }
}

fn build_byoa_adapter(dir: &Path, preset: ByoaPreset, byoa_bin: Option<String>) -> ByoaCliAdapter {
    let mut cfg = ByoaConfig::new(preset);
    cfg.binary_override = byoa_bin;
    cfg.working_dir = Some(dir.to_path_buf());
    ByoaCliAdapter::new(cfg)
}

fn with_routed_skills(dir: &Path, prompt: &str) -> String {
    let Ok(cfg) = saydo_ui::load_cell_config(dir) else {
        return prompt.to_owned();
    };
    let hint = saydo_ui::routed_skills_hint(dir, &cfg, prompt, None);
    format!("{prompt}{hint}")
}

#[allow(clippy::too_many_arguments)]
async fn cmd_run(
    dir: &Path,
    prompt: &str,
    tier: TierArg,
    budget_usd: Option<f64>,
    simulate: bool,
    api_mode: GeminiApiMode,
    byoa: Option<ByoaPreset>,
    byoa_bin: Option<String>,
    choice: ModelChoice,
) -> Result<()> {
    let mut task = TaskSpec::new(
        format!("task-{}", Uuid::new_v4()),
        with_routed_skills(dir, prompt),
    );
    task.initial_tier = tier.to_option();
    task.choice = choice;

    if simulate {
        let adapter = Arc::new(build_simulated_run_adapter(prompt));
        let mut orch = build_orchestrator(dir, adapter, budget_usd)?;
        let outcome = orch.run_task(&task).await?;
        print_outcome(&outcome, true);
        return Ok(());
    }

    if let Some(preset) = byoa.or_else(|| byoa_bin.as_ref().map(|_| ByoaPreset::Custom)) {
        let adapter = Arc::new(build_byoa_adapter(dir, preset, byoa_bin));
        let mut orch = build_orchestrator(dir, adapter, budget_usd)?;
        let outcome = orch.run_task(&task).await?;
        print_outcome(&outcome, false);
        return Ok(());
    }

    match Gemini4Adapter::from_env(api_mode) {
        Ok(live) => {
            let adapter = Arc::new(live);
            let mut orch = build_orchestrator(dir, adapter, budget_usd)?;
            let outcome = orch.run_task(&task).await?;
            print_outcome(&outcome, false);
            Ok(())
        }
        Err(api_err) => {
            let cfg = saydo_ui::load_cell_config(dir).unwrap_or_default();
            if resolve_binary(cfg.byoa_preset, cfg.byoa_binary.as_deref()).is_some() {
                let adapter = Arc::new(build_byoa_adapter(dir, cfg.byoa_preset, cfg.byoa_binary));
                let mut orch = build_orchestrator(dir, adapter, budget_usd)?;
                let outcome = orch.run_task(&task).await?;
                print_outcome(&outcome, false);
                Ok(())
            } else {
                Err(api_err.into())
            }
        }
    }
}

async fn cmd_fork(
    dir: &Path,
    prompts: Vec<String>,
    budget_usd: Option<f64>,
    simulate: bool,
    api_mode: GeminiApiMode,
    byoa: Option<ByoaPreset>,
    byoa_bin: Option<String>,
) -> Result<()> {
    let subtasks: Vec<TaskSpec> = prompts
        .iter()
        .enumerate()
        .map(|(i, p)| TaskSpec::new(format!("sub-{}", i + 1), with_routed_skills(dir, p)))
        .collect();

    if simulate {
        // Workers run at the same time: match each scripted reply to its prompt, not to the
        // order the requests happen to arrive in.
        let items: Vec<(String, ElementTier, String)> = prompts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                (
                    format!("worker-{}", i + 1),
                    ElementTier::Hydrogen,
                    p.clone(),
                )
            })
            .collect();
        let adapter = Arc::new(saydo_ui::state::build_simulated_fork_adapter(&items));
        let mut orch = build_orchestrator(dir, adapter, budget_usd)?;
        let report = orch.fork_workers("fork-root", subtasks).await?;
        print_fork_report(&report, true);
        return Ok(());
    }

    if let Some(preset) = byoa.or_else(|| byoa_bin.as_ref().map(|_| ByoaPreset::Custom)) {
        let adapter = Arc::new(build_byoa_adapter(dir, preset, byoa_bin));
        let mut orch = build_orchestrator(dir, adapter, budget_usd)?;
        let report = orch.fork_workers("fork-root", subtasks).await?;
        print_fork_report(&report, false);
        return Ok(());
    }

    match Gemini4Adapter::from_env(api_mode) {
        Ok(live) => {
            let adapter = Arc::new(live);
            let mut orch = build_orchestrator(dir, adapter, budget_usd)?;
            let report = orch.fork_workers("fork-root", subtasks).await?;
            print_fork_report(&report, false);
            Ok(())
        }
        Err(api_err) => {
            let cfg = saydo_ui::load_cell_config(dir).unwrap_or_default();
            if resolve_binary(cfg.byoa_preset, cfg.byoa_binary.as_deref()).is_some() {
                let adapter = Arc::new(build_byoa_adapter(dir, cfg.byoa_preset, cfg.byoa_binary));
                let mut orch = build_orchestrator(dir, adapter, budget_usd)?;
                let report = orch.fork_workers("fork-root", subtasks).await?;
                print_fork_report(&report, false);
                Ok(())
            } else {
                Err(api_err.into())
            }
        }
    }
}

fn cmd_ledger(action: LedgerAction) -> Result<()> {
    match action {
        LedgerAction::Verify { dir } => {
            let ledger = EventLedger::open(dir.join(".saydo").join("ledger.jsonl"))?;
            let count = ledger.verify_chain()?;
            println!("Ledger OK: {count} hash-chained entries verified.");
        }
        LedgerAction::Show { dir } => {
            let ledger = EventLedger::open(dir.join(".saydo").join("ledger.jsonl"))?;
            for entry in ledger.entries() {
                println!(
                    "#{:<3} {} [{:?}] actor={} hash={}..",
                    entry.seq,
                    entry.timestamp.to_rfc3339(),
                    entry.kind,
                    entry.actor,
                    &entry.hash[..12.min(entry.hash.len())]
                );
            }
        }
        LedgerAction::ExportSharegpt { dir, out } => {
            let ledger = EventLedger::open(dir.join(".saydo").join("ledger.jsonl"))?;
            let count = ledger.export_sharegpt(&out)?;
            println!(
                "Exported {count} ShareGPT trajectories to {}",
                out.display()
            );
        }
    }
    Ok(())
}

fn cmd_dream(dir: &Path) -> Result<()> {
    let report = LearningPipeline::new(dir).consolidate()?;
    let mut ledger = EventLedger::open(dir.join(".saydo").join("ledger.jsonl"))?;
    ledger.append(
        "dream-cycle",
        ledger.last_seq(),
        EventKind::MemoryConsolidated,
        serde_json::to_value(&report)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

async fn cmd_heartbeat(
    dir: &Path,
    once: bool,
    simulate: bool,
    export_sidecar: Option<String>,
    tz: &str,
    cron: &str,
    prompt: &str,
) -> Result<()> {
    // Validate cron syntax eagerly in all modes.
    let parsed_cron = CronExpr::parse(cron)?;

    if let Some(display_name) = export_sidecar {
        let bp = build_antigravity_sidecar(
            display_name,
            tz,
            parsed_cron.as_str(),
            prompt,
            vec![
                "command(saydo ledger verify)".to_owned(),
                "command(saydo dream)".to_owned(),
            ],
        );
        println!("{}", serde_json::to_string_pretty(&bp)?);
        return Ok(());
    }

    if !once {
        bail!("pass --once to evaluate a heartbeat tick or --export-sidecar <name> to export JSON");
    }

    let mut scheduler = HeartbeatScheduler::new();
    scheduler.add_task(HeartbeatTask {
        id: "cell-check".to_owned(),
        name: "Cell Check".to_owned(),
        cron: parsed_cron,
        prompt: prompt.to_owned(),
        last_run_minute: None,
    });

    let now = Utc::now();
    if simulate {
        let adapter = Arc::new(MockScriptedAdapter::new(vec![ModelResponse {
            text: "Heartbeat check complete.".to_owned(),
            tool_calls: Vec::new(),
            usage: TokenUsage {
                input_tokens: 4_300,
                cached_input_tokens: 4_100,
                output_tokens: 30,
                thinking_tokens: 0,
                ..TokenUsage::default()
            },
            model_id: ElementTier::Hydrogen.model_id().to_owned(),
        }]));
        let mut orch = build_orchestrator(dir, adapter, Some(0.25))?;
        let report = scheduler.tick(now, &mut orch).await?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    let adapter = Arc::new(Gemini4Adapter::from_env(GeminiApiMode::Interactions)?);
    let mut orch = build_orchestrator(dir, adapter, Some(0.25))?;
    let report = scheduler.tick(now, &mut orch).await?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn cmd_status(dir: &Path) -> Result<()> {
    let ledger = EventLedger::open(dir.join(".saydo").join("ledger.jsonl"))?;
    let verified_count = ledger.verify_chain()?;
    let skills = SkillTool::new(dir).discover()?;
    let active_skills = skills.iter().filter(|s| !s.quarantined).count();
    let draft_skills = skills.iter().filter(|s| s.quarantined).count();
    let memory_hits = MemoryTool::new(dir).recall("")?;

    println!("Saydo Cell Status ({})", dir.display());
    println!("  Ledger entries : {verified_count} (SHA-256 chain verified)");
    println!("  Skills         : {active_skills} active, {draft_skills} quarantined drafts");
    println!("  Memory items   : {}", memory_hits.len());
    Ok(())
}

fn build_orchestrator<A: ModelAdapter + 'static>(
    dir: &Path,
    adapter: Arc<A>,
    budget_usd: Option<f64>,
) -> Result<Orchestrator<A>> {
    if !dir.join(".saydo").exists() {
        cmd_init(dir)?;
    }
    let cell_cfg = saydo_ui::load_cell_config(dir)
        .with_context(|| format!("invalid {}", dir.join("saydo.json").display()))?;

    let mut sentinel = Sentinel::for_workspace(dir)?;
    let hard_block = cell_cfg.hard_block_destructive_shell
        || saydo_core::env_flag("SAYDO_HARD_BLOCK_DESTRUCTIVE_SHELL");
    sentinel.set_hard_block_destructive_shell(hard_block);
    for prefix in &cell_cfg.exec_allowlist {
        sentinel.grant(CapabilityGrant::ExecPrefix {
            prefix: prefix.clone(),
        });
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

    let tools = saydo_ui::cell_tools(dir, &cell_cfg);
    let frame = saydo_ui::compute_prefix_frame(dir, &tools)?;
    let ledger = EventLedger::open(dir.join(".saydo").join("ledger.jsonl"))?;
    let config = OrchestratorConfig {
        advisor: cell_cfg.advisor,
        budget_limit: BudgetLimit {
            max_usd: budget_usd.unwrap_or(cell_cfg.default_budget_usd).max(0.01),
            max_total_tokens: 2_000_000,
        },
        gate_config: cell_cfg.gate_config(),
        ..Default::default()
    };

    Ok(Orchestrator::new(
        adapter, sentinel, tools, frame, ledger, config,
    ))
}

fn build_simulated_run_adapter(prompt: &str) -> MockScriptedAdapter {
    MockScriptedAdapter::new(vec![
        ModelResponse {
            text: "Listing workspace files via jailed `fs` tool.".to_owned(),
            tool_calls: vec![ToolCall {
                id: "sim_1".to_owned(),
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
            model_id: ElementTier::Hydrogen.model_id().to_owned(),
        },
        ModelResponse {
            text: "Recording concise episodic note via `memory` tool.".to_owned(),
            tool_calls: vec![ToolCall {
                id: "sim_2".to_owned(),
                name: "memory".to_owned(),
                arguments: json!({
                    "action": "remember",
                    "topic": "workspace",
                    "fact": format!("Executed Saydo run for: {prompt}")
                }),
            }],
            usage: TokenUsage {
                input_tokens: 4_900,
                cached_input_tokens: 4_300,
                output_tokens: 55,
                thinking_tokens: 0,
                ..TokenUsage::default()
            },
            model_id: ElementTier::Hydrogen.model_id().to_owned(),
        },
        ModelResponse {
            text: format!(
                "Simulated Saydo run complete for `{prompt}`. Workspace inspected and episodic memory updated with pinned prefix cache."
            ),
            tool_calls: Vec::new(),
            usage: TokenUsage {
                input_tokens: 5_200,
                cached_input_tokens: 4_800,
                output_tokens: 80,
                thinking_tokens: 0,
                ..TokenUsage::default()
            },
            model_id: ElementTier::Hydrogen.model_id().to_owned(),
        },
    ])
}

fn print_outcome(outcome: &saydo_orchestrator::TaskOutcome, simulated: bool) {
    let mode = if simulated { "SIMULATED" } else { "LIVE" };
    let tiers: Vec<&str> = outcome
        .tier_trajectory
        .iter()
        .map(|t| t.model_id())
        .collect();
    println!("=== Saydo Run ({mode}) ===");
    println!("Task ID           : {}", outcome.task_id);
    println!(
        "Prefix Fingerprint: {}",
        outcome.prefix_fingerprint.get(..16).unwrap_or_default()
    );
    println!("Status            : {:?}", outcome.status);
    println!("Tier Trajectory   : {}", tiers.join(" -> "));
    println!(
        "Cache Hit Ratio   : {:.1}% ({}/{})",
        outcome.total_usage.cache_hit_ratio() * 100.0,
        outcome.total_usage.cached_input_tokens,
        outcome.total_usage.input_tokens
    );
    println!("Estimated Cost    : ${:.6}", outcome.total_cost_usd);
    println!("Advisor Consults  : {}", outcome.advisor_calls);
    println!(
        "Prompt Chars Saved: {} (tool output clipped or dropped)",
        outcome.saved_prompt_chars
    );
    if let Some(seq) = outcome.last_ledger_seq {
        println!("Ledger Seq        : #{seq}");
    }
    println!("\n{}", outcome.answer);
}

fn print_fork_report(report: &saydo_orchestrator::ForkReport, simulated: bool) {
    let mode = if simulated { "SIMULATED" } else { "LIVE" };
    println!("=== Saydo Parallel Fork ({mode}) ===");
    println!("Parent Task       : {}", report.parent_task_id);
    println!(
        "Parent Fingerprint: {}",
        report
            .parent_prefix_fingerprint
            .get(..16)
            .unwrap_or_default()
    );
    println!("Shared KV Verified: {}", report.shared_prefix_verified);
    println!("Workers           : {}", report.worker_outcomes.len());
    println!("Combined Cost     : ${:.6}", report.combined_cost_usd);
    for w in &report.worker_outcomes {
        println!(
            "  - [{}] fp={}.. | {}",
            w.task_id,
            w.prefix_fingerprint.get(..12).unwrap_or_default(),
            w.answer
        );
    }
}

/// Builds the `SentinelPolicy` attached to `saydo proxy`.
/// - When `<cell_dir>/saydo.json` exists, parses it strictly and enforces its `exec_allowlist`
///   and `hard_block_destructive_shell` (also honoring `SAYDO_HARD_BLOCK_DESTRUCTIVE_SHELL` or `shield`).
/// - When `--shield` runs in a repo with no `saydo.json`, enforces workspace path jailing and
///   hard-blocks destructive shell commands while permitting normal non-destructive coding commands.
fn build_proxy_guard_policy(
    cell_dir: &Path,
    shield: bool,
) -> Result<Option<saydo_sentinel::SentinelPolicy>> {
    let mut policy =
        saydo_sentinel::SentinelPolicy::for_workspace(cell_dir).with_context(|| {
            format!(
                "failed to initialize Sentinel policy for {}",
                cell_dir.display()
            )
        })?;
    let env_hard_block = saydo_core::env_flag("SAYDO_HARD_BLOCK_DESTRUCTIVE_SHELL");
    let config_path = cell_dir.join("saydo.json");
    if config_path.is_file() {
        let cell_cfg = saydo_ui::load_cell_config(cell_dir)
            .with_context(|| format!("invalid {}", config_path.display()))?;
        for prefix in cell_cfg.exec_allowlist {
            policy.add_grant(CapabilityGrant::ExecPrefix { prefix });
        }
        if cell_cfg.hard_block_destructive_shell || env_hard_block || shield {
            policy.set_hard_block_destructive_shell(true);
        }
    } else if shield {
        policy.set_allow_non_destructive_exec(true);
        if env_hard_block {
            policy.set_hard_block_destructive_shell(true);
        }
    }
    Ok(Some(policy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shield_allows_safe_commands_without_saydo_json_and_enforces_allowlist_with_it() {
        let dir = tempfile::tempdir().unwrap();

        // 1. Zero-config repo (no saydo.json): safe coding commands pass, destructive ones are hard-blocked.
        let zero_cfg = build_proxy_guard_policy(dir.path(), true).unwrap().unwrap();
        assert!(zero_cfg.authorize_exec("cargo test").is_ok());
        assert!(zero_cfg.authorize_exec("git diff").is_ok());
        assert!(matches!(
            zero_cfg.authorize_exec("git push --force origin main"),
            Err(saydo_sentinel::SentinelError::CapabilityDenied { .. })
        ));
        assert!(matches!(
            zero_cfg.authorize_exec("rm -rf ./target"),
            Err(saydo_sentinel::SentinelError::CapabilityDenied { .. })
        ));

        // 2. Repo with saydo.json: strict exec_allowlist + hard_block_destructive_shell apply.
        fs::write(
            dir.path().join("saydo.json"),
            r#"{"exec_allowlist":["git status","git push --force"]}"#,
        )
        .unwrap();
        let with_cfg = build_proxy_guard_policy(dir.path(), true).unwrap().unwrap();
        assert!(with_cfg.authorize_exec("git status").is_ok());
        assert!(with_cfg.authorize_exec("cargo test").is_err());
        assert!(matches!(
            with_cfg.authorize_exec("git push --force origin main"),
            Err(saydo_sentinel::SentinelError::CapabilityDenied { .. })
        ));

        // 3. Corrupt saydo.json fails explicitly instead of silently swallowing the parse error.
        fs::write(dir.path().join("saydo.json"), "{invalid json").unwrap();
        assert!(build_proxy_guard_policy(dir.path(), true).is_err());
    }

    #[test]
    fn mcp_setup_shell_flag_parses_and_defaults_by_platform() {
        for (arg, expected) in [
            ("posix", saydo_tools::SnippetShell::Posix),
            ("powershell", saydo_tools::SnippetShell::Powershell),
            ("cmd", saydo_tools::SnippetShell::Cmd),
        ] {
            let cli = Cli::try_parse_from(["saydo", "mcp", "setup", "--shell", arg]).unwrap();
            let Some(Commands::Mcp {
                action: McpAction::Setup { shell, .. },
            }) = cli.command
            else {
                panic!("expected mcp setup command");
            };
            assert_eq!(resolve_snippet_shell(shell), expected);
        }

        let cli_default = Cli::try_parse_from(["saydo", "mcp", "setup"]).unwrap();
        let Some(Commands::Mcp {
            action: McpAction::Setup { shell, .. },
        }) = cli_default.command
        else {
            panic!("expected mcp setup command");
        };
        let expected_default = if cfg!(windows) {
            saydo_tools::SnippetShell::Powershell
        } else {
            saydo_tools::SnippetShell::Posix
        };
        assert_eq!(resolve_snippet_shell(shell), expected_default);
    }

    #[test]
    fn about_command_parses_and_explains_version() {
        let cli = Cli::try_parse_from(["saydo", "about"]).unwrap();
        assert!(matches!(cli.command, Some(Commands::About { json: false })));

        let cli_json = Cli::try_parse_from(["saydo", "about", "--json"]).unwrap();
        assert!(matches!(
            cli_json.command,
            Some(Commands::About { json: true })
        ));

        let info = saydo_ui::about_info();
        let rendered = format_about_text(&info);
        assert!(rendered.contains(&format!("Saydo v{}", env!("CARGO_PKG_VERSION"))));
        assert!(rendered.contains(info.version_scheme));
        assert!(rendered.contains(info.version_summary));
    }
}
