#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

//! Built-in local Web UI control plane for Saydo:
//! Cell management, multi-agent chats (`#crew` + named agents), live SVG topology &
//! cache-physics visualization, Sentinel firewall configuration, Memory/Skills, and Ledger.

pub mod agent_tool;
pub mod doctor;
pub mod error;
pub mod library;
pub mod live;
pub mod proxy;
pub mod proxy_guard;
pub mod roam;
pub mod routines;
pub mod server;
pub mod state;
pub mod viz;

pub use agent_tool::{AgentsTool, TeamsTool};
pub use doctor::{
    CheckStatus, DoctorCheck, DoctorOptions, DoctorReport, HarnessAuditFinding, HarnessAuditReport,
    LocalFileEntry, PrivacyAudit, format_doctor_report, run_doctor, run_doctor_with_options,
};
pub use error::UiError;
pub use library::{
    AgentBlueprint, ApplyTemplateReq, ApplyTemplateResp, BundledSkill, ComposerPrefill,
    GoalBlueprint, LibraryTemplate, LibraryTemplateView, PluginBlueprint, RoutineBlueprint,
    SaveFromEntityReq, TeamBlueprint, TemplateKind, TemplateOrigin, TemplatePayload,
    WorkflowBlueprint, WorkflowRunPlan, WorkflowStep, apply_template, builtin_templates,
    default_library_path, delete_custom_template, import_templates, list_library_views,
    load_all_templates, load_custom_templates, template_from_agent, template_from_plugin,
    template_from_routine, template_from_team, upsert_custom_template,
};
pub use proxy::{
    ImportProposal, ProxyAuditEvent, ProxyConfig, ProxyState, parse_import_link, proxy_router,
    serve_proxy,
};
pub use proxy_guard::{
    FindingDirection, FindingSeverity, ProxyFinding, ProxyGuardConfig, ProxyMode,
    ResponseInspection, evaluate_tool_call, inspect_json_response, inspect_sse_response,
    scan_outbound_payload,
};
pub use roam::{BoardItem, BoardState, BoardTool, PluginManifest, PluginsTool};
pub use server::{AboutInfo, Access, about_info, build_router, build_router_with, serve};
pub use state::{
    AgentKind, AgentProfile, AnyAdapter, AppState, CellConfig, ChatMessage, ComputerUseMode,
    DetectedStack, ExecutionBackend, ProjectStackReport, RunHistoryEntry, SecretPublicInfo,
    TeamProfile, cell_tools, chat_memory, compute_prefix_frame, compute_prefix_frame_with_profile,
    default_teams, detect_project_stack, ensure_cell_initialized, load_agents, load_cell_config,
    load_skill_triggers, load_teams, routed_skills_hint, save_teams, team_members,
};
pub use viz::{
    ActorLane, CachePoint, GraphEdge, GraphNode, SwimlaneEvent, TierMetrics, VisualizationSnapshot,
};
