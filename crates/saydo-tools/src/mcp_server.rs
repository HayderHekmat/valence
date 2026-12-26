//! Standalone MCP stdio server exposing a [`ToolRegistry`] over newline-delimited
//! JSON-RPC 2.0, plus ready-to-paste setup snippets for external MCP clients.

use crate::registry::ToolRegistry;
use saydo_gemini::ToolCall;
use saydo_sentinel::Sentinel;
use serde_json::{Value, json};
use std::io::{BufRead, Write};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// Lifecycle phase of an MCP `tools/call` audit event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpAuditPhase {
    /// Emitted before `registry.dispatch`; returning `Err` aborts execution (fail-closed).
    PreCall,
    /// Emitted after `registry.dispatch` with the scrubbed output or Sentinel refusal.
    PostCall,
}

/// Audit event emitted for every MCP `tools/call` dispatch so callers record calls,
/// results, and Sentinel refusals in the hash-chained `EventLedger`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolAudit {
    /// Whether this event is pre-execution or post-execution.
    pub phase: McpAuditPhase,
    /// JSON-RPC request / tool call identifier.
    pub call_id: String,
    /// Dispatched tool name.
    pub tool: String,
    /// `true` when Sentinel refused the call before execution (`PostCall`).
    pub denied: bool,
    /// `true` when the tool succeeded (`PostCall`).
    pub ok: bool,
    /// Scrubbed output or refusal summary (`PostCall`; empty for `PreCall`).
    pub output: String,
}

/// Ready-to-run or ready-to-paste configuration snippet for an external MCP client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpClientSnippet {
    /// Stable client identifier (e.g., `"claude-code"`, `"cursor"`).
    pub id: &'static str,
    /// Human-readable client name.
    pub name: &'static str,
    /// Short setup instruction telling the user where to run or paste `snippet`.
    pub instructions: String,
    /// Command line or JSON configuration block.
    pub snippet: String,
}

/// Target shell quoting syntax for CLI commands emitted by [`client_setup_snippets_for_shell`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SnippetShell {
    /// POSIX sh/bash/zsh double-quoted escaping.
    #[default]
    Posix,
    /// Windows PowerShell / pwsh single-quoted literal escaping.
    Powershell,
    /// Windows Command Prompt (`cmd.exe`) double-quoted escaping.
    Cmd,
}

fn escape_double_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_backslashes = 0usize;
    for ch in s.chars() {
        match ch {
            '\\' => pending_backslashes += 1,
            '\r' | '\n' => {}
            '"' | '$' | '`' => {
                for _ in 0..pending_backslashes * 2 {
                    out.push('\\');
                }
                pending_backslashes = 0;
                out.push('\\');
                out.push(ch);
            }
            _ => {
                for _ in 0..pending_backslashes {
                    out.push('\\');
                }
                pending_backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..pending_backslashes * 2 {
        out.push('\\');
    }
    out
}

fn quote_shell_arg(s: &str, shell: SnippetShell) -> String {
    match shell {
        SnippetShell::Posix => format!("\"{}\"", escape_double_quoted(s)),
        SnippetShell::Powershell => {
            let mut out = String::with_capacity(s.len() + 2);
            out.push('\'');
            for ch in s.chars() {
                match ch {
                    '\r' | '\n' => {}
                    // PowerShell treats curly single quotes as string delimiters too.
                    '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' => {
                        out.push(ch);
                        out.push(ch);
                    }
                    _ => out.push(ch),
                }
            }
            out.push('\'');
            out
        }
        SnippetShell::Cmd => {
            let mut out = String::with_capacity(s.len() + 2);
            out.push('"');
            for ch in s.chars() {
                match ch {
                    // cmd.exe toggles quote mode on every `"` (no backslash escape), so strip it.
                    // Interactive cmd.exe does not treat `%%` as an escape for `%`, so leave `%` as-is.
                    '\r' | '\n' | '"' => {}
                    _ => out.push(ch),
                }
            }
            let trailing_bs = out.len() - out.trim_end_matches('\\').len();
            out.extend(std::iter::repeat_n('\\', trailing_bs));
            out.push('"');
            out
        }
    }
}

/// Builds MCP client setup snippets pointing at `exe_path` serving workspace `cell_dir`
/// using POSIX double-quote escaping for CLI commands.
#[must_use]
pub fn client_setup_snippets(exe_path: &str, cell_dir: &str) -> Vec<McpClientSnippet> {
    client_setup_snippets_for_shell(exe_path, cell_dir, SnippetShell::Posix)
}

/// Builds MCP client setup snippets pointing at `exe_path` serving workspace `cell_dir`
/// with CLI commands quoted natively for `shell`.
#[must_use]
pub fn client_setup_snippets_for_shell(
    exe_path: &str,
    cell_dir: &str,
    shell: SnippetShell,
) -> Vec<McpClientSnippet> {
    let args = json!(["mcp", "serve", "--dir", cell_dir]);
    let exe_q = quote_shell_arg(exe_path, shell);
    let cell_q = quote_shell_arg(cell_dir, shell);
    let stdio_entry = json!({
        "command": exe_path,
        "args": args,
    });
    let mcp_servers_json = serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "saydo": stdio_entry,
        }
    }))
    .unwrap_or_default();
    let vscode_json = serde_json::to_string_pretty(&json!({
        "servers": {
            "saydo": {
                "type": "stdio",
                "command": exe_path,
                "args": args,
            }
        }
    }))
    .unwrap_or_default();
    let cli_hint = match shell {
        SnippetShell::Posix => "Run in your terminal (POSIX shell)",
        SnippetShell::Powershell => "Run in PowerShell",
        SnippetShell::Cmd => {
            "Run in cmd.exe (if a path contains %VAR%, use --shell powershell instead)"
        }
    };

    vec![
        McpClientSnippet {
            id: "claude-code",
            name: "Claude Code",
            instructions: format!("{cli_hint} to register Saydo for Claude Code:"),
            snippet: format!(
                "claude mcp add --scope user saydo -- {exe_q} mcp serve --dir {cell_q}"
            ),
        },
        McpClientSnippet {
            id: "codex",
            name: "Codex",
            instructions: format!("{cli_hint} to register Saydo for Codex:"),
            snippet: format!("codex mcp add saydo -- {exe_q} mcp serve --dir {cell_q}"),
        },
        McpClientSnippet {
            id: "cursor",
            name: "Cursor",
            instructions: "Merge into ~/.cursor/mcp.json:".to_owned(),
            snippet: mcp_servers_json.clone(),
        },
        McpClientSnippet {
            id: "claude-desktop",
            name: "Claude Desktop",
            instructions: "Merge into claude_desktop_config.json:".to_owned(),
            snippet: mcp_servers_json,
        },
        McpClientSnippet {
            id: "vscode",
            name: "VS Code",
            instructions: "Merge into .vscode/mcp.json:".to_owned(),
            snippet: vscode_json,
        },
    ]
}

/// Handles a single newline-delimited JSON-RPC 2.0 request line.
/// When `audit` is provided, every `tools/call` emits a scrubbed [`McpToolAudit`] record;
/// returning `Err` from `audit` fails closed with JSON-RPC error `-32000`.
///
/// Returns `None` for notifications such as `notifications/initialized`.
pub async fn handle_jsonrpc_line(
    line: &str,
    registry: &ToolRegistry,
    sentinel: &Sentinel,
    audit: Option<&mut (dyn FnMut(McpToolAudit) -> Result<(), String> + Send + '_)>,
) -> Option<String> {
    let mut gate = saydo_sentinel::ExecutionGate::stateless();
    handle_jsonrpc_line_with_gate(line, registry, sentinel, &mut gate, audit).await
}

/// Processes one newline-delimited JSON-RPC 2.0 request through a stateful `ExecutionGate`.
pub async fn handle_jsonrpc_line_with_gate(
    line: &str,
    registry: &ToolRegistry,
    sentinel: &Sentinel,
    gate: &mut saydo_sentinel::ExecutionGate,
    audit: Option<&mut (dyn FnMut(McpToolAudit) -> Result<(), String> + Send + '_)>,
) -> Option<String> {
    let request: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(err) => {
            return Some(jsonrpc_error(
                Value::Null,
                -32700,
                &format!("Parse error: {err}"),
            ));
        }
    };

    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = request.get("method").and_then(Value::as_str) else {
        return Some(jsonrpc_error(
            id,
            -32600,
            "Invalid Request: missing string method",
        ));
    };
    let params = request.get("params").cloned().unwrap_or(Value::Null);

    let reply = match method {
        "initialize" => jsonrpc_result(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "saydo",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        ),
        "notifications/initialized" => return None,
        "ping" => jsonrpc_result(id, json!({})),
        "tools/list" => {
            let tools: Vec<Value> = registry
                .all_schemas()
                .into_iter()
                .map(|schema| {
                    json!({
                        "name": schema.name,
                        "description": schema.description,
                        "inputSchema": schema.parameters,
                    })
                })
                .collect();
            jsonrpc_result(id, json!({ "tools": tools }))
        }
        "tools/call" => handle_tools_call(id, params, registry, sentinel, gate, audit).await,
        _ => jsonrpc_error(id, -32601, &format!("Method not found: {method}")),
    };

    Some(reply)
}

/// Serves newline-delimited JSON-RPC 2.0 MCP requests over stdin/stdout until EOF.
/// Fails closed with `Err` if the `audit` hook reports a ledger write failure.
pub async fn serve_stdio(
    registry: &ToolRegistry,
    sentinel: &Sentinel,
    audit: Option<&mut (dyn FnMut(McpToolAudit) -> Result<(), String> + Send + '_)>,
) -> std::io::Result<()> {
    let gate_guard = std::env::var("SAYDO_GATE_GUARD")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"));
    let gate_config = saydo_sentinel::GateConfig {
        gate_guard,
        ..saydo_sentinel::GateConfig::default()
    };
    serve_stdio_with_gate(registry, sentinel, gate_config, audit).await
}

/// As [`serve_stdio`], with an explicit `GateConfig` (loaded from `saydo.json` + env vars).
pub async fn serve_stdio_with_gate(
    registry: &ToolRegistry,
    sentinel: &Sentinel,
    gate_config: saydo_sentinel::GateConfig,
    mut audit: Option<&mut (dyn FnMut(McpToolAudit) -> Result<(), String> + Send + '_)>,
) -> std::io::Result<()> {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<std::io::Result<String>>(16);
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });

    let stdout = std::io::stdout();
    let mut gate = saydo_sentinel::ExecutionGate::new(gate_config);
    while let Some(line_res) = rx.recv().await {
        let line = line_res?;
        if line.trim().is_empty() {
            continue;
        }
        // Stdio serves one JSON-RPC request per line, so batch-deny does not trigger across
        // separate stdio requests until JSON-RPC batch arrays are supported.
        gate.begin_batch();
        let mut audit_failed: Option<String> = None;
        let has_audit = audit.is_some();
        let reply = {
            let mut wrapped = |ev: McpToolAudit| -> Result<(), String> {
                if let Some(cb) = audit.as_deref_mut()
                    && let Err(err) = cb(ev)
                {
                    audit_failed = Some(err.clone());
                    return Err(err);
                }
                Ok(())
            };
            handle_jsonrpc_line_with_gate(
                &line,
                registry,
                sentinel,
                &mut gate,
                has_audit.then_some(
                    &mut wrapped as &mut (dyn FnMut(McpToolAudit) -> Result<(), String> + Send),
                ),
            )
            .await
        };
        if let Some(reply) = reply {
            let mut out = stdout.lock();
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
        if let Some(err) = audit_failed {
            return Err(std::io::Error::other(format!(
                "MCP audit ledger write failed: {err}"
            )));
        }
    }
    Ok(())
}

async fn handle_tools_call(
    id: Value,
    params: Value,
    registry: &ToolRegistry,
    sentinel: &Sentinel,
    gate: &mut saydo_sentinel::ExecutionGate,
    audit: Option<&mut (dyn FnMut(McpToolAudit) -> Result<(), String> + Send + '_)>,
) -> String {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return jsonrpc_error(id, -32602, "Invalid params: missing tool name");
    };
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let call = ToolCall {
        id: match &id {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => "mcp".to_owned(),
        },
        name: name.to_owned(),
        arguments,
    };

    // Fail-closed pre-execution audit: verify ledger writability BEFORE running the tool.
    let mut audit = audit;
    if let Some(on_audit) = audit.as_deref_mut()
        && let Err(err) = on_audit(McpToolAudit {
            phase: McpAuditPhase::PreCall,
            call_id: call.id.clone(),
            tool: call.name.clone(),
            denied: false,
            ok: false,
            output: String::new(),
        })
    {
        return jsonrpc_error(id, -32000, &format!("Audit ledger write failed: {err}"));
    }

    let (text, is_error, denied) =
        match gate.evaluate(&call.name, &call.arguments, Some(sentinel.policy())) {
            saydo_sentinel::GateVerdict::Deny { reason, .. } => {
                (sentinel.scrub_observation(&reason), true, true)
            }
            saydo_sentinel::GateVerdict::NeedsConsent { what, command } => (
                sentinel.scrub_observation(&format!(
                    "destructive shell command `{what}` requires explicit consent: `{command}`"
                )),
                true,
                true,
            ),
            saydo_sentinel::GateVerdict::Allow { .. } => {
                match registry.dispatch(&call, sentinel).await {
                    Ok(result) => {
                        gate.record_completed_call_with_output(
                            &call.name,
                            &call.arguments,
                            result.ok,
                            &result.output,
                        );
                        (
                            sentinel.scrub_observation(&result.output),
                            !result.ok,
                            false,
                        )
                    }
                    Err(crate::error::ToolError::Sentinel(err)) => {
                        (sentinel.scrub_observation(&err.to_string()), true, true)
                    }
                    Err(err) => (sentinel.scrub_observation(&err.to_string()), true, false),
                }
            }
        };

    if let Some(on_audit) = audit
        && let Err(err) = on_audit(McpToolAudit {
            phase: McpAuditPhase::PostCall,
            call_id: call.id,
            tool: call.name,
            denied,
            ok: !is_error,
            output: text.clone(),
        })
    {
        return jsonrpc_error(id, -32000, &format!("Audit ledger write failed: {err}"));
    }

    jsonrpc_result(
        id,
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": is_error,
        }),
    )
}

fn jsonrpc_result(id: Value, result: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
    .to_string()
}

fn jsonrpc_error(id: Value, code: i64, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs_tool::FsTool;
    use tempfile::tempdir;

    fn fs_registry() -> ToolRegistry {
        let mut reg = ToolRegistry::new();
        reg.register(FsTool::new());
        reg
    }

    #[tokio::test]
    async fn initialize_ping_and_notification() {
        let dir = tempdir().unwrap();
        let sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        let reg = fs_registry();

        let init_reply = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            &reg,
            &sentinel,
            None,
        )
        .await
        .unwrap();
        let init: Value = serde_json::from_str(&init_reply).unwrap();
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(init["result"]["serverInfo"]["name"], "saydo");
        assert!(init["result"]["capabilities"]["tools"].is_object());

        let notif = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            &reg,
            &sentinel,
            None,
        )
        .await;
        assert!(notif.is_none());

        let ping_reply = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
            &reg,
            &sentinel,
            None,
        )
        .await
        .unwrap();
        let ping: Value = serde_json::from_str(&ping_reply).unwrap();
        assert_eq!(ping["result"], json!({}));
    }

    #[tokio::test]
    async fn tools_list_and_tools_call_dispatch_fs_scrub_and_audit() {
        let dir = tempdir().unwrap();
        let mut sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        sentinel.register_secret("api_key", "super-secret-value", vec![], vec![]);
        std::fs::write(dir.path().join("note.txt"), "token=super-secret-value").unwrap();

        let reg = fs_registry();
        let list_reply = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":"list-1","method":"tools/list"}"#,
            &reg,
            &sentinel,
            None,
        )
        .await
        .unwrap();
        let list: Value = serde_json::from_str(&list_reply).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "fs");
        assert!(tools[0]["description"].is_string());
        assert!(tools[0]["inputSchema"].is_object());

        let mut events = Vec::new();
        let mut recorder = |ev: McpToolAudit| -> Result<(), String> {
            events.push(ev);
            Ok(())
        };
        let call_reply = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":"call-1","method":"tools/call","params":{"name":"fs","arguments":{"action":"read","path":"note.txt"}}}"#,
            &reg,
            &sentinel,
            Some(&mut recorder),
        )
        .await
        .unwrap();
        let call: Value = serde_json::from_str(&call_reply).unwrap();
        assert_eq!(call["result"]["isError"], false);
        let text = call["result"]["content"][0]["text"].as_str().unwrap();
        assert!(!text.contains("super-secret-value"));
        assert!(text.contains("[REDACTED:api_key]"));

        // Escaping the workspace triggers a Sentinel refusal and is audited as denied.
        let denied_reply = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":"call-2","method":"tools/call","params":{"name":"fs","arguments":{"action":"read","path":"../escape.txt"}}}"#,
            &reg,
            &sentinel,
            Some(&mut recorder),
        )
        .await
        .unwrap();
        let denied: Value = serde_json::from_str(&denied_reply).unwrap();
        assert_eq!(denied["result"]["isError"], true);
        drop(recorder);

        let post_events: Vec<&McpToolAudit> = events
            .iter()
            .filter(|e| e.phase == McpAuditPhase::PostCall)
            .collect();
        assert_eq!(post_events.len(), 2);
        assert!(post_events[0].ok && !post_events[0].denied && post_events[0].tool == "fs");
        assert!(post_events[1].denied && !post_events[1].ok && post_events[1].tool == "fs");

        // Pre-execution audit failure must abort BEFORE running a mutating tool.
        let mut failing_audit =
            |_ev: McpToolAudit| -> Result<(), String> { Err("disk full".into()) };
        let fail_reply = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":"call-3","method":"tools/call","params":{"name":"fs","arguments":{"action":"write","path":"should-not-exist.txt","content":"boom"}}}"#,
            &reg,
            &sentinel,
            Some(&mut failing_audit),
        )
        .await
        .unwrap();
        let fail_val: Value = serde_json::from_str(&fail_reply).unwrap();
        assert_eq!(fail_val["error"]["code"], -32000);
        assert!(!dir.path().join("should-not-exist.txt").exists());
    }

    #[tokio::test]
    async fn unknown_method_returns_32601() {
        let dir = tempdir().unwrap();
        let sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        let reg = fs_registry();

        let reply = handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/missing"}"#,
            &reg,
            &sentinel,
            None,
        )
        .await
        .unwrap();
        let err: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(err["id"], 9);
        assert_eq!(err["error"]["code"], -32601);
    }

    #[test]
    fn client_setup_snippets_contain_expected_clients_and_valid_json() {
        let exe = r"C:\Users\dev\bin\saydo.exe";
        let cell = r"C:\Users\dev\workspace";
        let snippets = client_setup_snippets(exe, cell);

        let ids: Vec<&str> = snippets.iter().map(|s| s.id).collect();
        assert_eq!(
            ids,
            vec!["claude-code", "codex", "cursor", "claude-desktop", "vscode"]
        );

        assert!(
            snippets[0]
                .snippet
                .contains("claude mcp add --scope user saydo")
        );
        assert!(snippets[1].snippet.contains("codex mcp add saydo"));

        let cursor: Value = serde_json::from_str(&snippets[2].snippet).unwrap();
        assert_eq!(cursor["mcpServers"]["saydo"]["command"], exe);
        assert_eq!(cursor["mcpServers"]["saydo"]["args"][3], cell);

        let desktop: Value = serde_json::from_str(&snippets[3].snippet).unwrap();
        assert_eq!(desktop["mcpServers"]["saydo"]["command"], exe);

        let vscode: Value = serde_json::from_str(&snippets[4].snippet).unwrap();
        assert_eq!(vscode["servers"]["saydo"]["command"], exe);
        assert_eq!(vscode["servers"]["saydo"]["args"][3], cell);

        // Shell metacharacters are escaped in CLI snippets without altering normal Windows backslashes.
        let tricky = client_setup_snippets(r"/opt/saydo$1/bin/saydo", r#"/tmp/`dir` "test""#);
        assert!(tricky[0].snippet.contains(r#""/opt/saydo\$1/bin/saydo""#));
        assert!(tricky[0].snippet.contains(r#""/tmp/\`dir\` \"test\"""#));
        assert!(tricky[1].snippet.contains(r#""/opt/saydo\$1/bin/saydo""#));

        // Trailing backslashes, backslashes before metacharacters, and newlines cannot break quotes.
        let edge = client_setup_snippets("C:\\Users\\me\\cell\\", "foo\\\"$(id)\nbar\rbaz");
        assert!(edge[0].snippet.contains(r#""C:\Users\me\cell\\""#));
        assert!(edge[0].snippet.contains(r#""foo\\\"\$(id)barbaz""#));
        assert!(!edge[0].snippet.contains('\n'));
        assert!(!edge[0].snippet.contains('\r'));
    }

    #[test]
    fn client_setup_snippets_for_shell_handles_powershell_and_cmd() {
        let exe = r"C:\Program Files\Saydo $1\saydo.exe";
        let cell = "C:\\Users\\O'Brien\\my \"dir\" `x` %TMP%\\\nline2";

        let ps = client_setup_snippets_for_shell(exe, cell, SnippetShell::Powershell);
        assert!(ps[0].snippet.contains(&format!(
            "-- '{exe}' mcp serve --dir 'C:\\Users\\O''Brien\\my \"dir\" `x` %TMP%\\line2'"
        )));
        assert!(ps[1].snippet.contains(&format!("-- '{exe}' mcp serve")));

        // PowerShell Unicode curly single quotes are also doubled to prevent breakout.
        let curly = "C:\\Users\\foo\u{2019}; calc; #";
        let ps_curly = client_setup_snippets_for_shell(exe, curly, SnippetShell::Powershell);
        assert!(
            ps_curly[0]
                .snippet
                .contains("--dir 'C:\\Users\\foo\u{2019}\u{2019}; calc; #'")
        );

        let cmd = client_setup_snippets_for_shell(exe, cell, SnippetShell::Cmd);
        assert!(cmd[0].snippet.contains(
            r#"-- "C:\Program Files\Saydo $1\saydo.exe" mcp serve --dir "C:\Users\O'Brien\my dir `x` %TMP%\line2""#
        ));
        assert!(cmd[0].instructions.contains("--shell powershell"));
        assert!(!cmd[0].snippet.contains('\n'));
        // Embedded `"` cannot break out of cmd.exe quotes to execute `&calc`.
        let injection =
            client_setup_snippets_for_shell(exe, r#"C:\dir\a "b&calc" c"#, SnippetShell::Cmd);
        assert!(
            injection[0]
                .snippet
                .contains(r#"--dir "C:\dir\a b&calc c""#)
        );
        // True trailing backslash before closing quote is doubled for CRT argv parsing.
        let trailing = client_setup_snippets_for_shell(exe, r"C:\dir\", SnippetShell::Cmd);
        assert!(trailing[0].snippet.contains(r#"--dir "C:\dir\\""#));

        // JSON snippets remain identical valid JSON regardless of shell.
        let cursor: Value = serde_json::from_str(&ps[2].snippet).unwrap();
        assert_eq!(cursor["mcpServers"]["saydo"]["command"], exe);
    }

    #[tokio::test]
    async fn mcp_server_execution_gate_blocks_first_touch_and_credits_search() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("lib.rs"), "pub fn alpha() {}\n").unwrap();
        let sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        let reg = ToolRegistry::with_standard_tools(dir.path());
        let mut gate = saydo_sentinel::ExecutionGate::new(saydo_sentinel::GateConfig {
            gate_guard: true,
            ..saydo_sentinel::GateConfig::default()
        });

        // 1. Search first -> credited by ExecutionGate.
        gate.begin_batch();
        let search_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "fs",
                "arguments": {"action": "search", "path": ".", "query": "lib.rs"}
            }
        })
        .to_string();
        let search_reply =
            handle_jsonrpc_line_with_gate(&search_req, &reg, &sentinel, &mut gate, None)
                .await
                .unwrap();
        let search_val: Value = serde_json::from_str(&search_reply).unwrap();
        assert_eq!(search_val["result"]["isError"], false);

        // 2. Edit `lib.rs` -> passes on first touch because search was credited.
        gate.begin_batch();
        let edit_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "fs",
                "arguments": {
                    "action": "edit",
                    "path": "lib.rs",
                    "old_text": "alpha",
                    "new_text": "beta"
                }
            }
        })
        .to_string();
        let edit_reply = handle_jsonrpc_line_with_gate(&edit_req, &reg, &sentinel, &mut gate, None)
            .await
            .unwrap();
        let edit_val: Value = serde_json::from_str(&edit_reply).unwrap();
        assert_eq!(edit_val["result"]["isError"], false);

        // 3. Edit unsearched `other.rs` -> denied by GateGuard first-touch.
        std::fs::write(dir.path().join("other.rs"), "pub fn x() {}\n").unwrap();
        gate.begin_batch();
        let other_req = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "fs",
                "arguments": {
                    "action": "edit",
                    "path": "other.rs",
                    "old_text": "x",
                    "new_text": "y"
                }
            }
        })
        .to_string();
        let other_reply =
            handle_jsonrpc_line_with_gate(&other_req, &reg, &sentinel, &mut gate, None)
                .await
                .unwrap();
        let other_val: Value = serde_json::from_str(&other_reply).unwrap();
        assert_eq!(other_val["result"]["isError"], true);
        assert!(
            other_val["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("GateGuard first-touch")
        );
    }
}
