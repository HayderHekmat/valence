use crate::error::ToolError;
use crate::registry::{Tool, ToolFuture, ToolOutput};
use crate::shell_tool::remove_model_keys;
use saydo_gemini::{ToolDescriptor, ToolSchema};
use saydo_sentinel::Sentinel;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

/// Time limit for discovery (`tools/list`, probe), including a server start.
const EXCHANGE_TIMEOUT_SECS: u64 = 30;
/// Time limit for a `tools/call` request (remote Actors/crawlers often run 1–2 min).
// ponytail: fixed 3-minute ceiling; make per-server timeout configurable if slower tools show up.
const CALL_TIMEOUT_SECS: u64 = 180;
/// Largest HTTP reply body that is read.
// ponytail: a local (stdio) server's reply line has no such cap; the operator chose that program.
const MAX_HTTP_REPLY_BYTES: usize = 16 * 1024 * 1024;
/// Time limit for the harness's own indexing of a folder.
const INDEX_TIMEOUT_SECS: u64 = 600;
/// Most pages of `tools/list` read from one server.
const MAX_TOOL_PAGES: usize = 20;
/// Maximum characters of server output returned to the model.
const MAX_OUTPUT_CHARS: usize = 100_000;
/// Maximum characters of a tool description shown by `tools`.
const MAX_SUMMARY_CHARS: usize = 120;

/// Operator-configured MCP server: a local program (stdio transport) or, when `url` is set, a
/// Streamable HTTP endpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerConfig {
    /// Name the agent uses for the server; also the `McpServer` capability grant name.
    pub name: String,
    /// Program to start. Not used when `url` is set.
    #[serde(default)]
    pub command: String,
    /// Arguments passed to the program.
    #[serde(default)]
    pub args: Vec<String>,
    /// Endpoint of a Streamable HTTP server, for example `http://127.0.0.1:3001/mcp`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Extra HTTP request headers. A value may hold `{{SECRET:handle}}`; that secret must
    /// allow the tool `http` and the server's host.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Server tools that only read. In read-only mode (plan mode, advisors) an agent may call
    /// these and nothing else on this server.
    #[serde(default)]
    pub read_only_tools: Vec<String>,
}

impl McpServerConfig {
    /// Host of the `url`, for the `HttpDomain` grant an HTTP server needs. `None` for a
    /// stdio server or a `url` that does not parse.
    #[must_use]
    pub fn http_host(&self) -> Option<String> {
        let url = reqwest::Url::parse(self.url.as_deref()?).ok()?;
        url.host_str().map(str::to_owned)
    }
}

/// Name of the code-graph server preset in `saydo.json`.
pub const CODE_GRAPH_SERVER: &str = "codegraph";

/// Query tools of `codebase-memory-mcp` that do not change the graph or the workspace.
const CODE_GRAPH_QUERIES: &[&str] = &[
    "search_graph",
    "trace_path",
    "get_code_snippet",
    "query_graph",
    "get_architecture",
    "search_code",
    "get_graph_schema",
    "list_projects",
    "index_status",
    "check_index_coverage",
];

/// Unified MCP client tool (`servers`, `tools`, `call`): one compact tool with lazy discovery,
/// so server tool schemas stay out of the prompt.
#[derive(Debug, Clone)]
pub struct McpTool {
    servers: Vec<McpServerConfig>,
    /// Name of this folder in the code graph, told to the agent in the tool description.
    code_graph_project: Option<String>,
}

impl McpTool {
    /// Creates an `McpTool` for the operator-configured `servers`.
    #[must_use]
    pub fn new(servers: Vec<McpServerConfig>) -> Self {
        Self {
            servers,
            code_graph_project: None,
        }
    }

    /// Tells agents under which project name the folder is indexed in the code graph, so they
    /// can query it without listing the server's projects first.
    #[must_use]
    pub fn with_code_graph_project(mut self, project: impl Into<String>) -> Self {
        self.code_graph_project = Some(project.into());
        self
    }

    fn server_names(&self) -> String {
        let names: Vec<&str> = self.servers.iter().map(|s| s.name.as_str()).collect();
        names.join(", ")
    }
}

/// First `name` program found at one of `known` paths or in a `PATH` directory.
fn find_program(name: &str, known: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let on_path = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|dir| dir.join(&exe));
    known.into_iter().chain(on_path).find(|path| path.is_file())
}

/// Returns the `codegraph` server config when the `codebase-memory-mcp` binary is installed:
/// at `%LOCALAPPDATA%\Programs\codebase-memory-mcp\` on Windows, or anywhere on `PATH`.
#[must_use]
pub fn codebase_memory_preset() -> Option<McpServerConfig> {
    find_program("codebase-memory-mcp", local_install_path()).map(|path| McpServerConfig {
        name: CODE_GRAPH_SERVER.to_owned(),
        command: path.to_string_lossy().into_owned(),
        read_only_tools: CODE_GRAPH_QUERIES.iter().map(|t| (*t).to_owned()).collect(),
        ..McpServerConfig::default()
    })
}

/// The first part of the server's command line that is a file inside `root`. Such a file can
/// be rewritten by the agent and would then run outside the command allow list.
fn file_inside_workspace<'a>(config: &'a McpServerConfig, root: &Path) -> Option<&'a str> {
    let root = root.canonicalize().ok()?;
    std::iter::once(&config.command)
        .chain(&config.args)
        .map(String::as_str)
        .find(|part| {
            root.join(part)
                .canonicalize()
                .is_ok_and(|full| full.is_file() && full.starts_with(&root))
        })
}

/// The program to start for `command`. On Windows a bare name such as `npx` is looked up on
/// PATH as `.exe`, `.cmd` or `.bat`, because `Command` finds only `.exe` files. Relative PATH
/// entries and entries inside `cwd` are skipped, so this never picks a file the agent can write.
fn program_path(command: &str, cwd: &Path) -> PathBuf {
    let bare = Path::new(command);
    if !cfg!(windows) || bare.extension().is_some() || bare.components().count() != 1 {
        return bare.to_path_buf();
    }
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    std::env::var_os("PATH")
        .and_then(|paths| {
            std::env::split_paths(&paths)
                .filter(|dir| {
                    dir.is_absolute() && dir.canonicalize().is_ok_and(|d| !d.starts_with(&cwd))
                })
                .flat_map(|dir| {
                    ["exe", "cmd", "bat"].map(|ext| dir.join(command).with_extension(ext))
                })
                .find(|path| path.is_file())
        })
        .unwrap_or_else(|| bare.to_path_buf())
}

/// Default Windows install location of `codebase-memory-mcp` (`None` on other platforms).
fn local_install_path() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(base)
            .join("Programs")
            .join("codebase-memory-mcp")
            .join("codebase-memory-mcp.exe"),
    )
}

impl Tool for McpTool {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "mcp".to_owned(),
            summary:
                "Operator-configured MCP servers (for example a code graph) via action dispatch."
                    .to_owned(),
            actions: vec!["servers".to_owned(), "tools".to_owned(), "call".to_owned()],
        }
    }

    fn schema(&self) -> ToolSchema {
        const INDEX_HINT: &str =
            "call `index_repository` with `repo_path` `.`; its reply names the project";
        let code_graph = match &self.code_graph_project {
            Some(project) => format!(
                " The code graph knows this folder as project `{project}`: pass that as `project`. If the server does not know that project, {INDEX_HINT}."
            ),
            None if self.servers.iter().any(|s| s.name == CODE_GRAPH_SERVER) => {
                format!(" The code graph tools need a `project`: {INDEX_HINT}.")
            }
            None => String::new(),
        };
        ToolSchema {
            name: "mcp".to_owned(),
            description: format!(
                "Use operator-configured MCP servers. `servers` lists them. Use `tools` first to see a server's tools and their arguments, then `call` one with `tool` and `arguments`.{code_graph}"
            ),
            parameters: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["servers", "tools", "call"] },
                    "server": { "type": "string", "description": "Configured server name (`tools`, `call`)" },
                    "tool": { "type": "string", "description": "Server tool name (`call`)" },
                    "arguments": { "type": "object", "description": "Arguments for the server tool (`call`)" }
                }
            }),
        }
    }

    fn execute<'a>(&'a self, args: Value, sentinel: &'a Sentinel) -> ToolFuture<'a> {
        Box::pin(async move {
            let invalid = |reason: String| ToolError::InvalidArgs {
                tool: "mcp".to_owned(),
                reason,
            };
            let required = |key: &str| {
                args.get(key)
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid(format!("missing string `{key}`")))
            };

            let action = required("action")?;
            if action == "servers" {
                return Ok(ToolOutput::ok(if self.servers.is_empty() {
                    "no mcp servers configured".to_owned()
                } else {
                    self.server_names()
                }));
            }
            if !matches!(action, "tools" | "call") {
                return Err(invalid(format!("unsupported mcp action `{action}`")));
            }

            let server = required("server")?;
            let queries_only = sentinel.authorize_mcp(server).is_err();
            if queries_only {
                sentinel.authorize_mcp_queries(server)?;
            }
            let config = self
                .servers
                .iter()
                .find(|s| s.name == server)
                .ok_or_else(|| {
                    invalid(format!(
                        "unknown server `{server}`; configured: {}",
                        self.server_names()
                    ))
                })?;

            let target = match target_for(config, sentinel)? {
                Ok(target) => target,
                Err(reason) => {
                    return Ok(ToolOutput::err(format!("mcp server `{server}`{reason}")));
                }
            };

            let answer = if action == "tools" {
                list_tools(&target, Duration::from_secs(EXCHANGE_TIMEOUT_SECS)).await
            } else {
                let tool = required("tool")?;
                if queries_only && !config.read_only_tools.iter().any(|t| t == tool) {
                    return Ok(ToolOutput::err(format!(
                        "read-only mode: `{tool}` on `{server}` is not marked read-only. Allowed here: {}",
                        config.read_only_tools.join(", ")
                    )));
                }
                let arguments = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
                if !arguments.is_object() {
                    return Err(invalid("`arguments` must be an object".to_owned()));
                }
                let params = json!({ "name": tool, "arguments": arguments });
                request(
                    &target,
                    "tools/call",
                    params,
                    Duration::from_secs(CALL_TIMEOUT_SECS),
                )
                .await
            };
            let result = match answer {
                Ok(result) => result,
                Err(reason) => {
                    return Ok(ToolOutput::err(format!("mcp server `{server}`: {reason}")));
                }
            };

            Ok(if action == "tools" {
                ToolOutput::ok(cap_output(format_tools(&result)))
            } else {
                let (ok, content) = call_text(&result);
                ToolOutput {
                    ok,
                    content: cap_output(content),
                    receipt: None,
                    images: Vec::new(),
                }
            })
        })
    }
}

/// How `config` is reached under `sentinel`, with its host and header secrets approved. The
/// inner `Err` is a reason to report after the server's name (it starts with `:` or a space);
/// the outer one is a refused permission.
fn target_for<'a>(
    config: &'a McpServerConfig,
    sentinel: &'a Sentinel,
) -> Result<Result<Target<'a>, String>, ToolError> {
    if let Some(url) = &config.url {
        let Some(host) = config.http_host() else {
            return Ok(Err(": its `url` is not a valid address".to_owned()));
        };
        // The host needs an `HttpDomain` grant; header values may name vault secrets.
        sentinel.authorize_http_with_payload(&host, "")?;
        let mut headers = Vec::with_capacity(config.headers.len());
        for (name, value) in &config.headers {
            let value = sentinel.authorize_http_with_payload(&host, value)?;
            headers.push((name.clone(), value));
        }
        return Ok(Ok(Target::Http { url, headers }));
    }
    let cwd = sentinel.workspace_root();
    if let Some(part) = file_inside_workspace(config, cwd) {
        return Ok(Err(format!(
            " was not started: `{part}` is a file inside the agent's folder. Keep server programs outside it."
        )));
    }
    Ok(Ok(Target::Stdio { config, cwd }))
}

/// One tool of an MCP server, as the operator's settings list it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpToolInfo {
    pub name: String,
    /// First sentence of the description, capped.
    pub summary: String,
    /// The server marks the tool as only reading (`annotations.readOnlyHint`).
    pub read_only_hint: bool,
}

/// Connects to `config` and lists its tools: the operator's connection test. The same rules as
/// for an agent apply (grant, host, vault secrets, no program inside the folder), so a server
/// that passes here also works for the agents.
pub async fn probe_mcp_tools(
    config: &McpServerConfig,
    sentinel: &Sentinel,
) -> Result<Vec<McpToolInfo>, String> {
    sentinel
        .authorize_mcp(&config.name)
        .map_err(|e| e.to_string())?;
    let target = match target_for(config, sentinel).map_err(|e| e.to_string())? {
        Ok(target) => target,
        Err(reason) => return Err(reason.trim_start_matches([':', ' ']).to_owned()),
    };
    let result = list_tools(&target, Duration::from_secs(EXCHANGE_TIMEOUT_SECS)).await?;
    Ok(tool_infos(&result))
}

fn tool_infos(result: &Value) -> Vec<McpToolInfo> {
    let tools = result.get("tools").and_then(Value::as_array);
    tools
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            Some(McpToolInfo {
                name: tool.get("name")?.as_str()?.to_owned(),
                summary: tool_summary(tool),
                read_only_hint: tool
                    .pointer("/annotations/readOnlyHint")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect()
}

/// Indexes `cell_dir` in the code graph server `config` and returns the project name the
/// server gave the folder. This is the operator's side (the UI switch); agents use the tool.
// The server indexes its start folder by itself, under a name it derives from the path. So no
// name is passed (ours would be a second copy of the same index) and no mode either: a call
// with the server's own options joins the run that is under way, any other is refused.
pub async fn index_code_graph(config: &McpServerConfig, cell_dir: &Path) -> Result<String, String> {
    let params = json!({
        "name": "index_repository",
        "arguments": { "repo_path": "." }
    });
    let limit = Duration::from_secs(INDEX_TIMEOUT_SECS);
    let target = Target::Stdio {
        config,
        cwd: cell_dir,
    };
    let (ok, text) = call_text(&request(&target, "tools/call", params, limit).await?);
    // The server reports some failures as an `error` field in an otherwise normal result.
    let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
    match (
        body.get("error"),
        body.get("project").and_then(Value::as_str),
    ) {
        (Some(error), _) => Err(error.to_string()),
        (None, Some(project)) if ok => Ok(project.to_owned()),
        _ => Err(text),
    }
}

/// Why a request failed.
enum Failure {
    /// The server process, its pipes or the connection failed: the session is unusable.
    Broken(String),
    /// The session was gone before the request reached the server (the process had exited, or
    /// the HTTP server no longer knows the session), so sending it again cannot run it twice.
    Stale(String),
    /// The server answered with a JSON-RPC error: the session is fine.
    Refused(String),
}

/// How a server is reached, with everything the Sentinel had to approve already resolved.
enum Target<'a> {
    /// A local program, started in `cwd`.
    Stdio {
        config: &'a McpServerConfig,
        cwd: &'a Path,
    },
    /// A Streamable HTTP endpoint and the request headers to send.
    Http {
        url: &'a str,
        headers: Vec<(String, String)>,
    },
}

/// A server after the MCP handshake.
enum Session {
    Stdio(Box<StdioSession>),
    Http(Box<HttpSession>),
}

type SessionSlot = Arc<tokio::sync::Mutex<Option<Session>>>;

/// Live sessions, one per server command line and working folder (or per URL), so a call does
/// not pay the server's start and handshake again.
// ponytail: no idle timeout. A session ends when its server exits, a call times out,
// `close_mcp_sessions` runs or this process ends (a local server sees its input close).
static SESSIONS: LazyLock<std::sync::Mutex<HashMap<String, SessionSlot>>> =
    LazyLock::new(Default::default);

fn session_slot(target: &Target<'_>) -> SessionSlot {
    let key = match target {
        Target::Stdio { config, cwd } => format!(
            "{}\0{}\0{}",
            cwd.display(),
            config.command,
            config.args.join("\0")
        ),
        // The headers are part of the key: a session sends the ones it was started with.
        Target::Http { url, headers } => format!("{url}\0{headers:?}"),
    };
    let mut sessions = SESSIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(sessions.entry(key).or_default())
}

/// Ends every live MCP server session. Call it after the server list changed.
pub fn close_mcp_sessions() {
    SESSIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
}

/// Client name and version sent in the handshake.
fn client_info() -> Value {
    json!({ "name": "saydo", "version": env!("CARGO_PKG_VERSION") })
}

/// `Some` when `message` is the response to request `id`. Log lines, notifications,
/// server-initiated requests and answers to abandoned requests are not.
fn response_for(message: &Value, id: u64) -> Option<Result<Value, Failure>> {
    if message.get("id").and_then(Value::as_u64) != Some(id) || message.get("method").is_some() {
        return None;
    }
    Some(match message.get("error") {
        Some(error) => {
            let detail = error.get("message").and_then(Value::as_str);
            Err(Failure::Refused(
                detail.unwrap_or("request failed").to_owned(),
            ))
        }
        None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
    })
}

impl Session {
    async fn start(target: &Target<'_>) -> Result<Self, Failure> {
        Ok(match target {
            Target::Stdio { config, cwd } => {
                Self::Stdio(Box::new(StdioSession::start(config, cwd).await?))
            }
            Target::Http { url, headers } => {
                Self::Http(Box::new(HttpSession::start(url, headers).await?))
            }
        })
    }

    /// Sends one request and waits for its `result`.
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, Failure> {
        match self {
            Self::Stdio(session) => session.call(method, params).await,
            Self::Http(session) => session.call(method, params).await,
        }
    }
}

/// A running local server. Dropping it ends the process.
struct StdioSession {
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    last_id: u64,
}

impl StdioSession {
    /// Starts the server and performs the MCP handshake.
    async fn start(config: &McpServerConfig, cwd: &Path) -> Result<Self, Failure> {
        let mut cmd = Command::new(program_path(&config.command, cwd));
        cmd.args(&config.args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        remove_model_keys(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| Failure::Broken(format!("failed to start `{}`: {e}", config.command)))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Failure::Broken("child stdio unavailable".to_owned()));
        };
        let mut session = Self {
            child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            last_id: 0,
        };
        let hello = json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": client_info()
        });
        session.call("initialize", hello).await?;
        session
            .send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await?;
        Ok(session)
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, Failure> {
        if let Ok(Some(status)) = self.child.try_wait() {
            return Err(Failure::Stale(format!("the server had exited ({status})")));
        }
        self.last_id += 1;
        let id = self.last_id;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await?;
        loop {
            let line = self
                .lines
                .next_line()
                .await
                .map_err(|e| Failure::Broken(format!("read failed: {e}")))?
                .ok_or_else(|| {
                    Failure::Broken("server closed its output before responding".to_owned())
                })?;
            let answer = serde_json::from_str::<Value>(&line)
                .ok()
                .and_then(|message| response_for(&message, id));
            if let Some(answer) = answer {
                return answer;
            }
        }
    }

    /// Writes one newline-delimited JSON-RPC message.
    async fn send(&mut self, message: &Value) -> Result<(), Failure> {
        let line = format!("{message}\n");
        let written = async {
            self.stdin.write_all(line.as_bytes()).await?;
            self.stdin.flush().await
        };
        written
            .await
            .map_err(|e| Failure::Broken(format!("write failed: {e}")))
    }
}

/// A Streamable HTTP server after the handshake: every message is one POST to `url`.
struct HttpSession {
    client: reqwest::Client,
    url: String,
    headers: Vec<(String, String)>,
    /// `Mcp-Session-Id` the server handed out, sent back on every later request.
    session_id: Option<String>,
    /// Protocol version agreed in the handshake, sent as `MCP-Protocol-Version` afterwards.
    protocol: Option<String>,
    last_id: u64,
}

impl HttpSession {
    async fn start(url: &str, headers: &[(String, String)]) -> Result<Self, Failure> {
        let parsed = reqwest::Url::parse(url)
            .map_err(|_| Failure::Broken("invalid MCP server URL".to_owned()))?;
        if let Some(host) = parsed.host_str() {
            saydo_gemini::validate_endpoint_host(host).map_err(Failure::Broken)?;
        }
        // Redirects are not followed: the configured headers must not travel to another host.
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .dns_resolver(std::sync::Arc::new(saydo_gemini::SafeDnsResolver::system()))
            .build()
            .map_err(|e| Failure::Broken(format!("http client: {e}")))?;
        let mut session = Self {
            client,
            url: url.to_owned(),
            headers: headers.to_vec(),
            session_id: None,
            protocol: None,
            last_id: 0,
        };
        let hello = json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": client_info()
        });
        let welcome = session.call("initialize", hello).await?;
        session.protocol = welcome
            .get("protocolVersion")
            .and_then(Value::as_str)
            .map(str::to_owned);
        session
            .post(
                &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
                None,
            )
            .await?;
        Ok(session)
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, Failure> {
        self.last_id += 1;
        let id = self.last_id;
        let body = self
            .post(
                &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
                Some(id),
            )
            .await?;
        response_in(&body, id).unwrap_or_else(|| {
            Err(Failure::Broken(
                "the server's reply holds no response".to_owned(),
            ))
        })
    }

    /// Posts one JSON-RPC message and returns the reply body. With `wait_for`, reading stops as
    /// soon as the response with that id is in: a server may keep its event stream open after
    /// it answered.
    async fn post(&mut self, message: &Value, wait_for: Option<u64>) -> Result<String, Failure> {
        let mut request = self
            .client
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .json(message);
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        if let Some(id) = &self.session_id {
            request = request.header("Mcp-Session-Id", id);
        }
        if let Some(version) = &self.protocol {
            request = request.header("MCP-Protocol-Version", version);
        }
        let broken = |e: reqwest::Error| Failure::Broken(format!("request failed: {e}"));
        let response = request.send().await.map_err(broken)?;
        if let Some(id) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
        {
            self.session_id = Some(id.to_owned());
        }
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND && self.session_id.is_some() {
            // The protocol's answer to a session id the server no longer knows.
            return Err(Failure::Stale("the server ended the session".to_owned()));
        }
        if !status.is_success() {
            return Err(Failure::Broken(format!(
                "the server answered HTTP {status}"
            )));
        }
        let mut response = response;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(broken)? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_HTTP_REPLY_BYTES {
                return Err(Failure::Broken(format!(
                    "the reply is larger than {MAX_HTTP_REPLY_BYTES} bytes"
                )));
            }
            // An event stream ends each event with an empty line; once the answer's event is
            // complete the rest of the stream is not needed.
            if let Some(id) = wait_for
                && chunk.contains(&b'\n')
                && response_in(&String::from_utf8_lossy(&body), id).is_some()
            {
                break;
            }
        }
        Ok(String::from_utf8_lossy(&body).into_owned())
    }
}

/// The response to request `id` in a reply body: one JSON message, or an event stream with
/// messages in complete `data:` lines. `None` while it is not (yet) there.
fn response_in(body: &str, id: u64) -> Option<Result<Value, Failure>> {
    // A `data:` line counts once its newline has arrived; the whole body counts once it parses
    // as one message.
    let complete = body.rfind('\n').map_or("", |end| &body[..end]);
    complete
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .chain(std::iter::once(body))
        .filter_map(|text| serde_json::from_str::<Value>(text.trim()).ok())
        .find_map(|message| response_for(&message, id))
}

/// Sends one request on the server's live session, starting it when there is none. A session
/// that breaks or runs out of time is dropped. A request is sent a second time, on a fresh
/// session, only when a session left over from an earlier call turned out to be gone before the
/// request reached the server: a tool must never run twice for one call.
async fn request(
    target: &Target<'_>,
    method: &str,
    params: Value,
    limit: Duration,
) -> Result<Value, String> {
    let slot = session_slot(target);
    // Waiting for another call on this server counts towards the limit as well.
    let Ok(mut session) = timeout(limit, slot.lock()).await else {
        return Err(format!(
            "the server was busy with another call for {}s",
            limit.as_secs()
        ));
    };
    let mut retried = false;
    loop {
        let reused = session.is_some();
        let exchange = async {
            if session.is_none() {
                *session = Some(Session::start(target).await?);
            }
            let Some(live) = session.as_mut() else {
                return Err(Failure::Broken("no session".to_owned()));
            };
            live.call(method, params.clone()).await
        };
        // Bound to a name so the borrow of `session` ends before it is cleared below.
        let outcome = timeout(limit, exchange).await;
        match outcome {
            Ok(Ok(result)) => return Ok(result),
            Ok(Err(Failure::Refused(reason))) => return Err(reason),
            Ok(Err(Failure::Broken(reason))) => {
                *session = None;
                return Err(reason);
            }
            Ok(Err(Failure::Stale(reason))) => {
                *session = None;
                if !reused || retried {
                    return Err(reason);
                }
                retried = true;
            }
            Err(_) => {
                *session = None;
                return Err(format!(
                    "timed out after {}s (the remote call may still be running; check status before retrying)",
                    limit.as_secs()
                ));
            }
        }
    }
}

/// Reads every page of `tools/list` (the server's `nextCursor`), up to `MAX_TOOL_PAGES`.
async fn list_tools(target: &Target<'_>, limit: Duration) -> Result<Value, String> {
    let mut tools = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_TOOL_PAGES {
        let params = cursor
            .as_ref()
            .map_or_else(|| json!({}), |cursor| json!({ "cursor": cursor }));
        let page = request(target, "tools/list", params, limit).await?;
        if let Some(items) = page.get("tools").and_then(Value::as_array) {
            tools.extend(items.iter().cloned());
        }
        cursor = page
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    Ok(json!({ "tools": tools }))
}

/// Formats a `tools/list` result as one compact line per tool:
/// `name(arg*, arg): first sentence of the description`, where `*` marks a required argument.
fn format_tools(result: &Value) -> String {
    let Some(tools) = result.get("tools").and_then(Value::as_array) else {
        return "server returned no tools".to_owned();
    };
    let mut lines = vec!["tools (`*` = required argument):".to_owned()];
    for tool in tools {
        let Some(name) = tool.get("name").and_then(Value::as_str) else {
            continue;
        };
        let schema = tool.get("inputSchema");
        let required: Vec<&str> = schema
            .and_then(|s| s.get("required"))
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let mut arg_names: Vec<String> = schema
            .and_then(|s| s.get("properties"))
            .and_then(Value::as_object)
            .map(|props| {
                props
                    .keys()
                    .map(|key| {
                        let mark = if required.contains(&key.as_str()) {
                            "*"
                        } else {
                            ""
                        };
                        format!("{key}{mark}")
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Sorted so the output does not depend on serde_json's map ordering feature.
        arg_names.sort();
        lines.push(format!(
            "{name}({}): {}",
            arg_names.join(", "),
            tool_summary(tool)
        ));
    }
    lines.join("\n")
}

/// The first sentence of a tool's description, capped at `MAX_SUMMARY_CHARS`.
fn tool_summary(tool: &Value) -> String {
    let first_line = tool
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .lines()
        .next()
        .unwrap_or("");
    let sentence = first_line
        .split_once(". ")
        .map_or(first_line, |(head, _)| head);
    sentence.chars().take(MAX_SUMMARY_CHARS).collect()
}

/// Extracts the concatenated `content[].text` of a `tools/call` result and whether it succeeded
/// (`isError` absent or `false`).
fn call_text(result: &Value) -> (bool, String) {
    let texts: Vec<&str> = result
        .get("content")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    let ok = result.get("isError").and_then(Value::as_bool) != Some(true);
    (ok, texts.join("\n"))
}

/// Caps output at `MAX_OUTPUT_CHARS` characters.
fn cap_output(mut text: String) -> String {
    if let Some((idx, _)) = text.char_indices().nth(MAX_OUTPUT_CHARS) {
        text.truncate(idx);
        text.push_str("\n[truncated]");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use saydo_sentinel::CapabilityGrant;
    use tempfile::tempdir;

    #[test]
    fn program_path_finds_windows_scripts_on_path_only() {
        let cwd = tempdir().expect("tempdir");
        assert_eq!(
            program_path("bin/server", cwd.path()),
            PathBuf::from("bin/server")
        );
        assert_eq!(
            program_path("server.exe", cwd.path()),
            PathBuf::from("server.exe")
        );
        if cfg!(windows) {
            let found = program_path("cmd", cwd.path());
            assert!(
                found.is_absolute() && found.ends_with("cmd.exe"),
                "{found:?}"
            );
        }
    }

    #[test]
    fn formats_tool_list_compactly_and_extracts_call_text() {
        let listed = json!({"tools": [
            {
                "name": "search_graph",
                "description": "Search the code graph. Supports many filters.\nSecond line.",
                "inputSchema": {
                    "type": "object",
                    "properties": {"query": {"type": "string"}, "limit": {"type": "integer"}},
                    "required": ["query"]
                }
            },
            {"name": "list_projects", "description": "é".repeat(300)}
        ]});
        let text = format_tools(&listed);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[1],
            "search_graph(limit, query*): Search the code graph"
        );
        assert_eq!(lines[2], format!("list_projects(): {}", "é".repeat(120)));
        assert_eq!(lines.len(), 3);

        let called = json!({"content": [
            {"type": "text", "text": "a"},
            {"type": "image", "data": "..."},
            {"type": "text", "text": "b"}
        ]});
        assert_eq!(call_text(&called), (true, "a\nb".to_owned()));
        let failed = json!({"isError": true, "content": [{"type": "text", "text": "boom"}]});
        assert_eq!(call_text(&failed), (false, "boom".to_owned()));

        assert_eq!(
            cap_output("é".repeat(MAX_OUTPUT_CHARS + 5)).chars().count(),
            MAX_OUTPUT_CHARS + 12
        );
    }

    /// Not a check of its own: this is the fake MCP server the session test starts, by running
    /// this test binary with `--ignored --exact`. It serves stdin until that closes.
    #[test]
    #[ignore = "helper process for one_session_serves_many_calls"]
    fn fake_mcp_server() {
        use std::io::{BufRead, IsTerminal};
        if std::io::stdin().is_terminal() {
            return;
        }
        // A fresh line, whatever the test harness printed before.
        println!();
        for line in std::io::stdin().lock().lines() {
            let Ok(message) = serde_json::from_str::<Value>(&line.unwrap_or_default()) else {
                continue;
            };
            let Some(id) = message.get("id") else {
                continue;
            };
            let params = &message["params"];
            let result = match (message["method"].as_str(), params["name"].as_str()) {
                (Some("tools/list"), _) if params["cursor"] == "page-2" => {
                    json!({"tools": [{"name": "beta"}]})
                }
                (Some("tools/list"), _) => {
                    json!({"tools": [{"name": "alpha"}], "nextCursor": "page-2"})
                }
                (Some("tools/call"), Some("die")) => {
                    // One more byte in `died` per run, so the test can count the runs.
                    let mut runs = std::fs::read("died").unwrap_or_default();
                    runs.push(b'x');
                    std::fs::write("died", runs).unwrap();
                    std::process::exit(0)
                }
                (Some("tools/call"), Some("bye")) => {
                    let done = json!({"content": [{"type": "text", "text": "bye"}]});
                    println!("{}", json!({"jsonrpc": "2.0", "id": id, "result": done}));
                    std::process::exit(0)
                }
                (Some("tools/call"), Some("refuse")) => {
                    println!(
                        "{}",
                        json!({"jsonrpc": "2.0", "id": id, "error": {"message": "no such thing"}})
                    );
                    continue;
                }
                (Some("tools/call"), _) => {
                    json!({"content": [{"type": "text", "text": std::process::id().to_string()}]})
                }
                _ => json!({}),
            };
            println!("{}", json!({"jsonrpc": "2.0", "id": id, "result": result}));
        }
    }

    #[tokio::test]
    async fn one_session_serves_many_calls_and_a_dead_server_is_restarted() {
        let dir = tempdir().unwrap();
        let mut sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        sentinel.grant(CapabilityGrant::McpServer {
            name: "fake".to_owned(),
        });
        let helper = [
            "--exact",
            "mcp_tool::tests::fake_mcp_server",
            "--ignored",
            "--nocapture",
        ];
        let tool = McpTool::new(vec![McpServerConfig {
            name: "fake".to_owned(),
            command: std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            args: helper.iter().map(|arg| (*arg).to_owned()).collect(),
            read_only_tools: Vec::new(),
            ..McpServerConfig::default()
        }]);
        let run = async |args: Value| tool.execute(args, &sentinel).await.unwrap();
        let call = |name: &str| json!({"action": "call", "server": "fake", "tool": name});

        // The server answers with its process id: two calls, one process.
        let first = run(call("pid")).await;
        assert!(
            first.ok && first.content.parse::<u32>().is_ok(),
            "{}",
            first.content
        );
        assert_eq!(run(call("pid")).await.content, first.content);

        // Both pages of the tool list arrive.
        let listed = run(json!({"action": "tools", "server": "fake"})).await;
        assert!(listed.content.contains("alpha(") && listed.content.contains("beta("));

        // A refusal is an error for the agent, not a reason to restart the server.
        let refused = run(call("refuse")).await;
        assert!(!refused.ok && refused.content.contains("no such thing"));
        assert_eq!(run(call("pid")).await.content, first.content);

        // A server that dies mid-call is reported, the call is not sent a second time, and the
        // next call gets a new process.
        let died = run(call("die")).await;
        assert!(!died.ok, "{}", died.content);
        assert_eq!(std::fs::read(dir.path().join("died")).unwrap(), b"x");
        let after = run(call("pid")).await;
        assert!(
            after.ok && after.content != first.content,
            "{}",
            after.content
        );

        // A server that exited while idle is replaced without the agent noticing.
        assert_eq!(run(call("bye")).await.content, "bye");
        tokio::time::sleep(Duration::from_millis(300)).await;
        let fresh = run(call("pid")).await;
        assert!(
            fresh.ok && fresh.content != after.content,
            "{}",
            fresh.content
        );

        close_and_remove(dir).await;
    }

    /// A Streamable HTTP MCP server reduced to what the transport test needs: one request per
    /// connection; the request heads (lower-cased) are collected in `seen`.
    async fn fake_http_server(
        listener: tokio::net::TcpListener,
        seen: Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        use tokio::io::AsyncReadExt;
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut received = Vec::new();
            let mut chunk = [0_u8; 4096];
            // Read until the head and the announced body are complete.
            let (head, body) = loop {
                let read = socket.read(&mut chunk).await.unwrap_or(0);
                if read == 0 {
                    break (String::new(), String::new());
                }
                received.extend_from_slice(&chunk[..read]);
                let text = String::from_utf8_lossy(&received).into_owned();
                let Some((head, body)) = text.split_once("\r\n\r\n") else {
                    continue;
                };
                let head = head.to_ascii_lowercase();
                let announced = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .map_or(0, |value| value.trim().parse::<usize>().unwrap_or(0));
                if body.len() >= announced {
                    break (head, body.to_owned());
                }
            };
            seen.lock().unwrap().push(head);
            let message: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let answer = |result: Value| {
                json!({"jsonrpc": "2.0", "id": message["id"], "result": result}).to_string()
            };
            if message["method"] == "tools/list" {
                // An event stream the server keeps open after its answer, as remote servers
                // may: the client must stop reading once the answer is in.
                let event = answer(json!({"tools": [
                    {"name": "echo", "description": "Echoes. More text.", "annotations": {"readOnlyHint": true}}
                ]}));
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\nevent: message\ndata: {event}\n\n"
                );
                let _ = socket.write_all(head.as_bytes()).await;
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(120)).await;
                    drop(socket);
                });
                continue;
            }
            let (status, extra, content) = match message["method"].as_str() {
                Some("initialize") => (
                    "200 OK",
                    "content-type: application/json\r\nmcp-session-id: s-1\r\n",
                    answer(json!({"protocolVersion": "2025-03-26"})),
                ),
                Some("tools/call") => (
                    "200 OK",
                    "content-type: text/event-stream\r\n",
                    format!(
                        "event: message\ndata: {}\n\n",
                        answer(json!({"content": [{"type": "text", "text": "over http"}]}))
                    ),
                ),
                _ => ("202 Accepted", "", String::new()),
            };
            let response = format!(
                "HTTP/1.1 {status}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{content}",
                content.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    }

    #[tokio::test]
    async fn an_http_server_is_reached_with_its_session_id_and_a_vault_secret() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        tokio::spawn(fake_http_server(listener, Arc::clone(&seen)));

        let dir = tempdir().unwrap();
        let mut sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        sentinel.grant(CapabilityGrant::McpServer {
            name: "remote".to_owned(),
        });
        let config = McpServerConfig {
            name: "remote".to_owned(),
            url: Some(url),
            headers: BTreeMap::from([(
                "Authorization".to_owned(),
                "Bearer {{SECRET:mcp_key}}".to_owned(),
            )]),
            ..McpServerConfig::default()
        };
        assert_eq!(config.http_host().as_deref(), Some("127.0.0.1"));
        let tool = McpTool::new(vec![config]);
        let call = json!({"action": "call", "server": "remote", "tool": "echo"});

        // Without a grant for the host nothing is sent.
        let denied = tool.execute(call.clone(), &sentinel).await.unwrap_err();
        assert!(matches!(denied, ToolError::Sentinel(_)));
        assert!(seen.lock().unwrap().is_empty());

        sentinel.grant(CapabilityGrant::HttpDomain {
            domain: "127.0.0.1".to_owned(),
        });
        sentinel.register_secret(
            "mcp_key",
            "s3cret-value",
            vec!["http".to_owned()],
            vec!["127.0.0.1".to_owned()],
        );
        let called = tool.execute(call, &sentinel).await.unwrap();
        assert!(called.ok, "{}", called.content);
        assert_eq!(called.content, "over http");
        // The tool list comes on a stream the server leaves open: read up to the answer only.
        let started = std::time::Instant::now();
        let listed = tool
            .execute(json!({"action": "tools", "server": "remote"}), &sentinel)
            .await
            .unwrap();
        assert!(listed.content.contains("echo("), "{}", listed.content);
        assert!(started.elapsed() < Duration::from_secs(10));
        // The settings' connection test sees the same list, with the read-only hint.
        let probed = probe_mcp_tools(&tool.servers[0], &sentinel).await.unwrap();
        assert_eq!(
            probed,
            vec![McpToolInfo {
                name: "echo".to_owned(),
                summary: "Echoes".to_owned(),
                read_only_hint: true
            }]
        );

        // One handshake served all calls: initialize, initialized, tools/call, tools/list twice.
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 5);
        assert!(
            seen.iter()
                .all(|head| head.contains("authorization: bearer s3cret-value"))
        );
        assert!(!seen[0].contains("mcp-session-id"));
        assert!(seen[2].contains("mcp-session-id: s-1"));
        assert!(seen[3].contains("mcp-protocol-version: 2025-03-26"));
    }

    #[test]
    fn agents_are_told_the_code_graph_project_or_how_to_get_it() {
        let describe = |tool: McpTool| tool.schema().description;
        let code_graph = || {
            McpTool::new(vec![McpServerConfig {
                name: CODE_GRAPH_SERVER.to_owned(),
                ..McpServerConfig::default()
            }])
        };
        let known = describe(code_graph().with_code_graph_project("C-work-app"));
        assert!(known.contains("project `C-work-app`"), "{known}");
        let unknown = describe(code_graph());
        assert!(
            unknown.contains("index_repository") && !unknown.contains("knows this folder"),
            "{unknown}"
        );
        assert!(!describe(McpTool::new(Vec::new())).contains("code graph"));
    }

    #[tokio::test]
    async fn denies_without_grant_before_starting_any_process() {
        let dir = tempdir().unwrap();
        let mut sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        let tool = McpTool::new(vec![McpServerConfig {
            name: "ghost".to_owned(),
            command: "saydo-no-such-mcp-binary".to_owned(),
            args: Vec::new(),
            read_only_tools: vec!["peek".to_owned()],
            ..McpServerConfig::default()
        }]);
        let args = json!({"action": "tools", "server": "ghost"});

        // A spawn attempt would surface as a start failure, not as a Sentinel denial.
        let denied = tool.execute(args.clone(), &sentinel).await.unwrap_err();
        assert!(matches!(denied, ToolError::Sentinel(_)));

        sentinel.grant(CapabilityGrant::McpServer {
            name: "ghost".to_owned(),
        });
        let started = tool.execute(args, &sentinel).await.unwrap();
        assert!(!started.ok);
        assert!(started.content.contains("failed to start"));

        let listed = tool
            .execute(json!({"action": "servers"}), &sentinel)
            .await
            .unwrap();
        assert_eq!(listed.content, "ghost");

        // Read-only mode: only tools marked read-only get as far as starting the server.
        let read_only = sentinel.read_only();
        let call = |name: &str| json!({"action": "call", "server": "ghost", "tool": name});
        let refused = tool.execute(call("wipe"), &read_only).await.unwrap();
        assert!(
            refused.content.contains("read-only mode"),
            "{}",
            refused.content
        );
        let allowed = tool.execute(call("peek"), &read_only).await.unwrap();
        assert!(
            allowed.content.contains("failed to start"),
            "{}",
            allowed.content
        );

        // A server script inside the agent's folder is never started.
        std::fs::write(dir.path().join("server.js"), "// agent-writable").unwrap();
        let scripted = McpTool::new(vec![McpServerConfig {
            name: "ghost".to_owned(),
            command: "saydo-no-such-mcp-binary".to_owned(),
            args: vec!["server.js".to_owned()],
            read_only_tools: Vec::new(),
            ..McpServerConfig::default()
        }]);
        let blocked = scripted.execute(call("peek"), &sentinel).await.unwrap();
        assert!(
            blocked.content.contains("inside the agent's folder"),
            "{}",
            blocked.content
        );
    }

    /// Ends the sessions started in `dir` only (tests run side by side and share the pool) and
    /// removes the folder: a running server's working directory cannot be removed, and a
    /// stopped server takes a moment to let go of it.
    async fn close_and_remove(dir: tempfile::TempDir) {
        // The key holds the folder as the Sentinel resolved it, so match on its unique name.
        let name = dir
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        SESSIONS
            .lock()
            .unwrap()
            .retain(|key, _| !key.contains(&name));
        for _ in 0..60 {
            if std::fs::remove_dir_all(dir.path()).is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[tokio::test]
    async fn lists_tools_of_the_real_code_graph_server_when_installed() {
        let Some(path) = local_install_path().filter(|p| p.is_file()) else {
            eprintln!("skipped: codebase-memory-mcp is not installed");
            return;
        };
        let dir = tempdir().unwrap();
        let mut sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        sentinel.grant(CapabilityGrant::McpServer {
            name: "codegraph".to_owned(),
        });
        let tool = McpTool::new(vec![McpServerConfig {
            name: "codegraph".to_owned(),
            command: path.to_string_lossy().into_owned(),
            args: Vec::new(),
            read_only_tools: Vec::new(),
            ..McpServerConfig::default()
        }]);

        let out = tool
            .execute(json!({"action": "tools", "server": "codegraph"}), &sentinel)
            .await
            .unwrap();
        assert!(out.ok, "{}", out.content);
        // The preset's read-only list must name real tools and none that change the store.
        for name in CODE_GRAPH_QUERIES {
            assert!(out.content.contains(name), "{name} is not a server tool");
        }
        for name in [
            "index_repository",
            "delete_project",
            "manage_adr",
            "ingest_traces",
        ] {
            assert!(
                !CODE_GRAPH_QUERIES.contains(&name),
                "{name} changes the store"
            );
        }
        eprintln!(
            "ran: real codebase-memory-mcp listed {} tools",
            out.content.lines().count() - 1
        );

        // Opt-in round trip: it writes to the machine's code-graph store. Index a tiny folder
        // the way the UI does, find a symbol in it under the project name the server reports,
        // then delete the project. (`list_projects` is left out: it can take over 20 s.)
        if std::env::var("SAYDO_MCP_E2E").is_err() {
            eprintln!("skipped: set SAYDO_MCP_E2E=1 for the real call round trip");
            close_and_remove(dir).await;
            return;
        }
        let call = |tool_name: &str, arguments: Value| json!({"action": "call", "server": "codegraph", "tool": tool_name, "arguments": arguments});
        std::fs::write(
            dir.path().join("lib.rs"),
            "pub fn saydo_greet() -> u8 { saydo_helper() }\nfn saydo_helper() -> u8 { 7 }\n",
        )
        .unwrap();
        let project = index_code_graph(&tool.servers[0], dir.path())
            .await
            .unwrap();
        let found = tool
            .execute(
                call(
                    "search_graph",
                    json!({"project": project, "name_pattern": "saydo_greet"}),
                ),
                &sentinel,
            )
            .await
            .unwrap();
        let deleted = tool
            .execute(
                call("delete_project", json!({"project": project})),
                &sentinel,
            )
            .await
            .unwrap();
        assert!(found.ok, "{}", found.content);
        assert!(found.content.contains("saydo_greet"), "{}", found.content);
        assert!(deleted.ok, "{}", deleted.content);
        eprintln!("ran: indexed, searched and deleted project {project}");
        // The server must be gone before the folder is: it would index the folder again.
        close_and_remove(dir).await;
    }

    #[tokio::test]
    async fn http_session_rejects_link_local_and_mapped_metadata_ips() {
        for url in [
            "http://169.254.169.254/mcp",
            "http://[::ffff:169.254.169.254]/mcp",
        ] {
            match HttpSession::start(url, &[]).await {
                Err(Failure::Broken(msg)) => assert!(
                    msg.contains("link-local/unspecified"),
                    "expected metadata refusal for {url}, got: {msg}"
                ),
                Ok(_) => panic!("expected metadata URL {url} to be rejected"),
                Err(_) => panic!("expected Failure::Broken for {url}"),
            }
        }
    }
}
