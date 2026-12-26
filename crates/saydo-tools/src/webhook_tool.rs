use crate::error::ToolError;
use crate::registry::{Tool, ToolFuture, ToolOutput};
use saydo_gemini::{ToolDescriptor, ToolSchema};
use saydo_sentinel::Sentinel;
pub use saydo_sentinel::hmac_sha256_hex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// Timeout for outbound webhook HTTP POST requests.
const WEBHOOK_TIMEOUT_SECS: u64 = 30;
/// Maximum response body characters returned to the model or test UI.
const MAX_REPLY_CHARS: usize = 8_000;
/// Maximum response body bytes buffered from an outbound webhook reply (64 KiB).
const MAX_REPLY_BYTES: usize = 64 * 1024;
/// Maximum JSON payload bytes allowed in a single outbound webhook call.
const MAX_PAYLOAD_BYTES: usize = 512 * 1024;
/// Standard header carrying Saydo's HMAC-SHA256 signature (`sha256=<hex>`).
pub const SIGNATURE_HEADER: &str = "X-Saydo-Signature-256";

/// Operator-configured outbound webhook target (Zapier Catch Hook, Make Custom Webhook,
/// n8n Webhook node, or any HTTP POST endpoint).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookConfig {
    /// Unique lowercase name the agent passes to `webhook.send`.
    pub name: String,
    /// Full `https://` (or `http://`) endpoint URL.
    pub url: String,
    /// Short description shown to agents in `webhook.list` so they know when to call it.
    #[serde(default)]
    pub description: String,
    /// Extra HTTP headers; values may hold `{{SECRET:handle}}` scoped to `http` and this host.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Optional `{{SECRET:handle}}` used to sign the request body with HMAC-SHA256 in
    /// `X-Saydo-Signature-256: sha256=<hex>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_secret: Option<String>,
}

impl WebhookConfig {
    /// Host of `url`, for the `HttpDomain` grant this webhook needs.
    #[must_use]
    pub fn http_host(&self) -> Option<String> {
        let url = reqwest::Url::parse(&self.url).ok()?;
        url.host_str().map(str::to_owned)
    }
}

/// Verifies a `sha256=<hex>` (or bare `<hex>`) HMAC-SHA256 signature in constant time.
#[must_use]
pub fn verify_hmac_sha256(key: &[u8], data: &[u8], header_value: &str) -> bool {
    let trimmed = header_value.trim();
    let provided = trimmed
        .strip_prefix("sha256=")
        .or_else(|| trimmed.strip_prefix("SHA256="))
        .unwrap_or(trimmed);
    let expected = hmac_sha256_hex(key, data);
    let (a, b) = (provided.to_ascii_lowercase(), expected);
    if a.len() != b.len() {
        return false;
    }
    a.bytes()
        .zip(b.bytes())
        .fold(0_u8, |diff, (x, y)| diff | (x ^ y))
        == 0
}

/// Outbound webhook tool (`list`, `send`): lets agents POST JSON payloads to
/// operator-configured Zapier, Make, n8n, or custom webhook endpoints under `Sentinel`.
#[derive(Debug, Clone)]
pub struct WebhookTool {
    webhooks: Vec<WebhookConfig>,
}

impl WebhookTool {
    /// Creates a `WebhookTool` for the operator-configured `webhooks`.
    #[must_use]
    pub fn new(webhooks: Vec<WebhookConfig>) -> Self {
        Self { webhooks }
    }

    fn webhook_names(&self) -> String {
        self.webhooks
            .iter()
            .map(|w| w.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl Tool for WebhookTool {
    fn descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            name: "webhook".to_owned(),
            summary: "Send JSON payloads to operator-configured outbound webhooks (Make, Zapier, n8n, custom).".to_owned(),
            actions: vec!["list".to_owned(), "send".to_owned()],
        }
    }

    fn schema(&self) -> ToolSchema {
        ToolSchema {
            name: "webhook".to_owned(),
            description: "Call operator-configured outbound webhooks (Zapier Catch Hooks, Make Custom Webhooks, n8n Webhook nodes, or custom HTTP POST endpoints). Use `list` to see configured webhook names and hosts, then `send` with a JSON `payload`. Blocked in read-only mode.".to_owned(),
            parameters: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["list", "send"] },
                    "webhook": { "type": "string", "description": "Configured webhook name (`send`)" },
                    "payload": { "type": "object", "description": "JSON object payload to POST (`send`)" }
                }
            }),
        }
    }

    fn execute<'a>(&'a self, args: Value, sentinel: &'a Sentinel) -> ToolFuture<'a> {
        Box::pin(async move {
            let invalid = |reason: String| ToolError::InvalidArgs {
                tool: "webhook".to_owned(),
                reason,
            };
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("missing string `action`".to_owned()))?;

            if action == "list" {
                if self.webhooks.is_empty() {
                    return Ok(ToolOutput::ok("no webhooks configured".to_owned()));
                }
                let lines: Vec<String> = self
                    .webhooks
                    .iter()
                    .map(|w| {
                        let host = w.http_host().unwrap_or_else(|| "invalid-url".to_owned());
                        let signed = if w.signing_secret.is_some() {
                            " [hmac-signed]"
                        } else {
                            ""
                        };
                        if w.description.trim().is_empty() {
                            format!("- {} ({host}){signed}", w.name)
                        } else {
                            format!("- {} ({host}){signed}: {}", w.name, w.description.trim())
                        }
                    })
                    .collect();
                return Ok(ToolOutput::ok(lines.join("\n")));
            }

            if action != "send" {
                return Err(invalid(format!("unsupported webhook action `{action}`")));
            }
            if sentinel.is_read_only() {
                return Ok(ToolOutput::err(
                    "read-only mode: sending outbound webhooks is disabled".to_owned(),
                ));
            }

            let name = args
                .get("webhook")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("missing string `webhook`".to_owned()))?;
            let config = self
                .webhooks
                .iter()
                .find(|w| w.name == name)
                .ok_or_else(|| {
                    invalid(format!(
                        "unknown webhook `{name}`; configured: {}",
                        self.webhook_names()
                    ))
                })?;

            let payload = args.get("payload").cloned().unwrap_or_else(|| json!({}));
            if !payload.is_object() {
                return Err(invalid("`payload` must be a JSON object".to_owned()));
            }

            match post_webhook(config, &payload, sentinel).await {
                Ok((status, body)) => Ok(ToolOutput {
                    ok: (200..300).contains(&status),
                    content: if body.is_empty() {
                        format!("webhook `{name}` returned HTTP {status}")
                    } else {
                        format!("webhook `{name}` returned HTTP {status}: {body}")
                    },
                    receipt: Some(json!({
                        "tool": "webhook",
                        "webhook": name,
                        "host": config.http_host(),
                        "status": status,
                    })),
                    images: Vec::new(),
                }),
                Err(reason) => Ok(ToolOutput::err(format!("webhook `{name}`: {reason}"))),
            }
        })
    }
}

/// Sends a standard test payload to `config` under `sentinel` rules.
pub async fn send_webhook_test(
    config: &WebhookConfig,
    sentinel: &Sentinel,
) -> Result<(u16, String), String> {
    let payload = json!({
        "event": "saydo.test",
        "webhook": config.name,
        "timestamp": chrono::Utc::now().to_rfc3339(),
    });
    post_webhook(config, &payload, sentinel).await
}

/// Sends `payload` as JSON POST to `config`, checking `Sentinel` host/secret grants and
/// scrubbing secrets from any reply or error text.
pub async fn post_webhook(
    config: &WebhookConfig,
    payload: &Value,
    sentinel: &Sentinel,
) -> Result<(u16, String), String> {
    let Some(host) = config.http_host() else {
        return Err("its `url` is not a valid address".to_owned());
    };
    let url = reqwest::Url::parse(&config.url).map_err(|_| "its `url` is not a valid address")?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("webhook URL must start with http:// or https://".to_owned());
    }
    saydo_gemini::validate_endpoint_host(&host)?;

    // Require an explicit HttpDomain grant and resolve any vaulted headers/signing key.
    sentinel
        .authorize_http_with_payload(&host, "")
        .map_err(|e| sentinel.scrub_observation(&e.to_string()))?;

    let body = serde_json::to_vec(payload).map_err(|e| format!("could not encode payload: {e}"))?;
    if body.len() > MAX_PAYLOAD_BYTES {
        return Err(format!(
            "payload exceeds {MAX_PAYLOAD_BYTES} bytes ({} bytes)",
            body.len()
        ));
    }

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(saydo_gemini::SafeDnsResolver::system()))
        .timeout(Duration::from_secs(WEBHOOK_TIMEOUT_SECS))
        .build()
        .map_err(|e| format!("could not build HTTP client: {e}"))?;

    let mut req = client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::USER_AGENT, "saydo-webhook/1.0");

    for (name, raw_val) in &config.headers {
        let resolved = sentinel
            .authorize_http_with_payload(&host, raw_val)
            .map_err(|e| sentinel.scrub_observation(&e.to_string()))?;
        req = req.header(name, resolved);
    }
    if let Some(raw_secret) = config.signing_secret.as_deref() {
        let secret = sentinel
            .authorize_http_with_payload(&host, raw_secret)
            .map_err(|e| sentinel.scrub_observation(&e.to_string()))?;
        let sig = hmac_sha256_hex(secret.as_bytes(), &body);
        req = req.header(SIGNATURE_HEADER, format!("sha256={sig}"));
    }

    let mut resp = req
        .body(body)
        .send()
        .await
        .map_err(|e| sentinel.scrub_observation(&e.to_string()))?;
    let status = resp.status().as_u16();
    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| sentinel.scrub_observation(&e.to_string()))?
    {
        let remaining = MAX_REPLY_BYTES.saturating_sub(bytes.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        bytes.extend_from_slice(&chunk[..take]);
        if take < chunk.len() {
            break;
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    let scrubbed = sentinel.scrub_observation(&text);
    let capped: String = scrubbed.chars().take(MAX_REPLY_CHARS).collect();
    Ok((status, capped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use saydo_sentinel::CapabilityGrant;
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn hmac_sha256_matches_rfc_4231_case_2() {
        // RFC 4231 Test Case 2: key = "Jefe", data = "what do ya want for nothing?"
        let mac = hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            mac,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert!(verify_hmac_sha256(
            b"Jefe",
            b"what do ya want for nothing?",
            &format!("sha256={mac}")
        ));
        assert!(!verify_hmac_sha256(
            b"Jefe",
            b"what do ya want for nothing?",
            "sha256=deadbeef"
        ));
    }

    #[tokio::test]
    async fn webhook_tool_sends_signed_json_and_scrubs_secrets_and_blocks_read_only() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0_u8; 4096];
            let n = sock.read(&mut buf).await.unwrap();
            let raw = String::from_utf8_lossy(&buf[..n]).into_owned();
            let body = r#"{"accepted":true,"echo":"hook-secret-value"}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(reply.as_bytes()).await.unwrap();
            raw
        });

        let dir = tempdir().unwrap();
        let mut sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        sentinel.grant(CapabilityGrant::HttpDomain {
            domain: "127.0.0.1".to_owned(),
        });
        sentinel.register_secret(
            "webhook_make_leads",
            "hook-secret-value",
            vec!["http".to_owned()],
            vec!["127.0.0.1".to_owned()],
        );

        let tool = WebhookTool::new(vec![WebhookConfig {
            name: "make-leads".to_owned(),
            url: format!("http://{addr}/hooks/catch/secret-path"),
            description: "Send qualified leads to Make".to_owned(),
            headers: BTreeMap::from([(
                "X-Hook-Token".to_owned(),
                "{{SECRET:webhook_make_leads}}".to_owned(),
            )]),
            signing_secret: Some("{{SECRET:webhook_make_leads}}".to_owned()),
        }]);

        // List hides the full secret URL path.
        let list = tool
            .execute(json!({"action": "list"}), &sentinel)
            .await
            .unwrap();
        assert!(list.ok);
        assert!(list.content.contains("make-leads"));
        assert!(!list.content.contains("secret-path"));

        // Read-only mode blocks send.
        let ro = sentinel.read_only();
        let blocked = tool
            .execute(
                json!({"action": "send", "webhook": "make-leads", "payload": {"lead": "ada"}}),
                &ro,
            )
            .await
            .unwrap();
        assert!(!blocked.ok);
        assert!(blocked.content.contains("read-only"));

        // Normal send resolves header, computes HMAC-SHA256, and scrubs echoed secrets.
        let sent = tool
            .execute(
                json!({"action": "send", "webhook": "make-leads", "payload": {"lead": "ada"}}),
                &sentinel,
            )
            .await
            .unwrap();
        assert!(sent.ok, "{}", sent.content);
        assert!(!sent.content.contains("hook-secret-value"));
        let received = server.await.unwrap();
        let lower = received.to_ascii_lowercase();
        assert!(lower.contains("x-hook-token: hook-secret-value"));
        let expected_sig = hmac_sha256_hex(b"hook-secret-value", br#"{"lead":"ada"}"#);
        assert!(lower.contains(&format!("x-saydo-signature-256: sha256={expected_sig}")));
    }

    #[tokio::test]
    async fn webhook_tool_denies_ungranted_host() {
        let dir = tempdir().unwrap();
        let sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        let tool = WebhookTool::new(vec![WebhookConfig {
            name: "zap".to_owned(),
            url: "https://hooks.zapier.com/hooks/catch/1/2".to_owned(),
            description: String::new(),
            headers: BTreeMap::new(),
            signing_secret: None,
        }]);
        let res = tool
            .execute(
                json!({"action": "send", "webhook": "zap", "payload": {"ok": true}}),
                &sentinel,
            )
            .await
            .unwrap();
        assert!(!res.ok);
        assert!(res.content.contains("not in HttpDomain grants"));
    }

    #[tokio::test]
    async fn webhook_tool_rejects_link_local_and_mapped_metadata_ips() {
        let dir = tempdir().unwrap();
        let mut sentinel = Sentinel::for_workspace(dir.path()).unwrap();
        sentinel.grant(CapabilityGrant::HttpDomain {
            domain: "169.254.169.254".to_owned(),
        });
        sentinel.grant(CapabilityGrant::HttpDomain {
            domain: "[::ffff:169.254.169.254]".to_owned(),
        });

        for url in [
            "http://169.254.169.254/latest/meta-data",
            "http://[::ffff:169.254.169.254]/latest/meta-data",
        ] {
            let cfg = WebhookConfig {
                name: "meta".to_owned(),
                url: url.to_owned(),
                description: String::new(),
                headers: BTreeMap::new(),
                signing_secret: None,
            };
            let err = post_webhook(&cfg, &json!({"ok": true}), &sentinel)
                .await
                .unwrap_err();
            assert!(
                err.contains("link-local/unspecified"),
                "expected metadata IP refusal for {url}, got: {err}"
            );
        }
    }
}
