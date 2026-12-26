//! Provider catalog: validates keys and endpoints, probes live model lists, and filters
//! provider-specific response shapes behind one deep [`ProviderCatalog`] interface.

use crate::error::ProviderError;
use saydo_core::{ElementTier, Provider};
use serde::Serialize;
use serde_json::Value;
use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const LIST_TIMEOUT: Duration = Duration::from_secs(8);
const CHAT_TEST_TIMEOUT: Duration = Duration::from_secs(15);
const LOOPBACK_CONNECT_TIMEOUT: Duration = Duration::from_millis(400);

/// One model a provider offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListedModel {
    /// Exact id sent to the provider.
    pub id: String,
    /// Name shown in the menu.
    pub label: String,
}

/// Field-level update instruction returned by [`ProviderCatalog::validate_and_connect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldUpdate {
    /// Leave the stored value unchanged.
    Keep,
    /// Replace the stored value with the validated string.
    Set(String),
    /// Remove the stored value (resetting a local URL to its default, or forgetting an optional key).
    Clear,
}

/// Network locality classification of a provider endpoint URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointLocality {
    /// Link-local or cloud-metadata address (`169.254.0.0/16`, `fe80::/10`, `metadata.google.internal`).
    LinkLocal,
    /// Loopback host (`127.0.0.0/8`, `::1`, `localhost`).
    Loopback,
    /// Private LAN address (RFC1918, ULA `fc00::/7`, `host.docker.internal`, `*.local`).
    PrivateLan,
    /// Any routable public host.
    Public,
}

impl EndpointLocality {
    /// Whether traffic stays on this machine or private LAN (eligible for plain HTTP keys and `$0.00` pricing).
    #[must_use]
    pub const fn is_local(self) -> bool {
        matches!(self, Self::Loopback | Self::PrivateLan)
    }
}

fn classify_ip(ip: IpAddr) -> EndpointLocality {
    let canonical = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    };
    match canonical {
        IpAddr::V4(v4) if v4.is_link_local() || v4.is_unspecified() => EndpointLocality::LinkLocal,
        IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80 || v6.is_unspecified() => {
            EndpointLocality::LinkLocal
        }
        IpAddr::V4(v4) if v4.is_loopback() => EndpointLocality::Loopback,
        IpAddr::V6(v6) if v6.is_loopback() => EndpointLocality::Loopback,
        IpAddr::V4(v4) if v4.is_private() => EndpointLocality::PrivateLan,
        IpAddr::V6(v6) if (v6.segments()[0] & 0xfe00) == 0xfc00 => EndpointLocality::PrivateLan,
        _ => EndpointLocality::Public,
    }
}

fn classify_host(host: &str) -> EndpointLocality {
    let trimmed = host.trim().trim_matches(['[', ']']);
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return classify_ip(ip);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "metadata.google.internal" {
        EndpointLocality::LinkLocal
    } else if lower == "localhost" || lower.ends_with(".localhost") {
        EndpointLocality::Loopback
    } else if lower == "host.docker.internal" || lower.ends_with(".local") {
        EndpointLocality::PrivateLan
    } else {
        EndpointLocality::Public
    }
}

/// Classifies the host of `base_url`. Returns `None` if `base_url` is not a valid URL with a host.
#[must_use]
pub fn endpoint_locality(base_url: &str) -> Option<EndpointLocality> {
    let url = reqwest::Url::parse(base_url).ok()?;
    Some(classify_host(url.host_str()?))
}

/// Whether `base_url` resolves to a loopback or private-LAN host.
#[must_use]
pub fn is_local_endpoint(base_url: &str) -> bool {
    endpoint_locality(base_url).is_some_and(EndpointLocality::is_local)
}

/// Validates a single resolved `ip` for `hostname` against DNS-rebinding / SSRF rules.
///
/// Always rejects link-local, cloud-metadata, and unspecified addresses (including IPv4-mapped
/// IPv6 equivalents such as `::ffff:169.254.169.254`). For public hostnames (anything other than
/// `localhost`, `*.localhost`, `*.local`, `host.docker.internal`, or an IP literal), also rejects
/// loopback and private-LAN addresses so a rebinding domain cannot pivot to local services.
pub fn validate_resolved_ip(hostname: &str, ip: IpAddr) -> Result<(), String> {
    let host = hostname.trim().trim_matches(['[', ']']);
    let locality = classify_ip(ip);
    if locality == EndpointLocality::LinkLocal {
        return Err(format!(
            "refusing connection to forbidden link-local/unspecified address `{ip}` for `{host}`"
        ));
    }
    let explicit_local_or_ip = host.parse::<IpAddr>().is_ok() || classify_host(host).is_local();
    if !explicit_local_or_ip && locality.is_local() {
        return Err(format!(
            "DNS rebinding blocked: public hostname `{host}` resolved to local/private address `{ip}`"
        ));
    }
    Ok(())
}

/// Validates an IP-literal host before `reqwest` bypasses DNS resolution.
pub fn validate_endpoint_host(host: &str) -> Result<(), String> {
    let trimmed = host.trim().trim_matches(['[', ']']);
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        validate_resolved_ip(trimmed, ip)?;
    }
    Ok(())
}

#[derive(Clone)]
enum DnsBackend {
    System,
    Custom(Arc<dyn reqwest::dns::Resolve>),
}

/// `reqwest::dns::Resolve` implementation that validates every resolved IP at connect time,
/// eliminating TOCTOU windows between hostname checks and TCP connect.
#[derive(Clone)]
pub struct SafeDnsResolver {
    backend: DnsBackend,
}

impl std::fmt::Debug for SafeDnsResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.backend {
            DnsBackend::System => "system",
            DnsBackend::Custom(_) => "custom",
        };
        f.debug_struct("SafeDnsResolver")
            .field("backend", &kind)
            .finish()
    }
}

impl Default for SafeDnsResolver {
    fn default() -> Self {
        Self::system()
    }
}

impl SafeDnsResolver {
    /// Resolver backed by the system DNS lookup (`ToSocketAddrs` on a blocking worker).
    #[must_use]
    pub const fn system() -> Self {
        Self {
            backend: DnsBackend::System,
        }
    }

    /// Wraps a custom `reqwest::dns::Resolve` backend (for tests/simulators).
    #[must_use]
    pub fn wrap(inner: Arc<dyn reqwest::dns::Resolve>) -> Self {
        Self {
            backend: DnsBackend::Custom(inner),
        }
    }
}

impl reqwest::dns::Resolve for SafeDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let backend = self.backend.clone();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = match backend {
                DnsBackend::System => {
                    let lookup_host = host.clone();
                    tokio::task::spawn_blocking(move || {
                        (lookup_host.as_str(), 0)
                            .to_socket_addrs()
                            .map(Iterator::collect)
                    })
                    .await
                    .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?
                    .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?
                }
                DnsBackend::Custom(inner) => inner.resolve(name).await?.collect(),
            };
            if addrs.is_empty() {
                return Err(Box::new(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("DNS resolution returned no addresses for `{host}`"),
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            for addr in &addrs {
                if let Err(reason) = validate_resolved_ip(&host, addr.ip()) {
                    return Err(
                        Box::new(io::Error::new(io::ErrorKind::PermissionDenied, reason))
                            as Box<dyn std::error::Error + Send + Sync>,
                    );
                }
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Inputs for connecting or updating a provider via [`ProviderCatalog::validate_and_connect`].
#[derive(Debug, Clone, Copy)]
pub struct ConnectRequest<'a> {
    /// Provider to validate and connect.
    pub provider: Provider,
    /// Newly submitted API key, if any (trimmed and checked inside `validate_and_connect`).
    pub new_key: Option<&'a str>,
    /// Existing API key already held in memory, if any.
    pub existing_key: Option<&'a str>,
    /// Newly submitted base URL, if any (trimmed and normalized inside `validate_and_connect`).
    pub new_base_url: Option<&'a str>,
    /// Previously configured (or default) base URL, if any.
    pub previous_base_url: Option<&'a str>,
    /// Explicitly remove a stored optional key without clearing the address.
    pub clear_key: bool,
    /// Explicitly reset a saved custom URL back to the provider's default address.
    pub clear_base_url: bool,
}

/// Validated connection result returned by [`ProviderCatalog::validate_and_connect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedProvider {
    /// Update to apply to the in-memory API key.
    pub key: FieldUpdate,
    /// Update to apply to the folder's saved custom base URL.
    pub base_url: FieldUpdate,
    /// Live models returned during validation (reused without a second fetch).
    pub models: Vec<ListedModel>,
}

/// Result of a deliberate live connectivity check against one provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EndpointTestResult {
    /// True when the endpoint (and, for OpenAI-compatible hosts, its chat route) answered cleanly.
    pub ok: bool,
    /// Round-trip duration in milliseconds.
    pub latency_ms: u64,
    /// Number of models listed during the check.
    pub model_count: usize,
    /// Model ID verified on the chat endpoint, when a live chat probe ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tested_model: Option<String>,
    /// Short plain-language summary of what succeeded or failed.
    pub detail: String,
}

/// Typed outcome returned by [`ProviderCatalog::probe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// The provider answered with its available models.
    Connected(Vec<ListedModel>),
    /// Connect failure or timeout.
    Unreachable(String),
    /// Key rejected (`401`, or Gemini `400 API_KEY_INVALID`).
    AuthRejected,
    /// Authenticated request denied (`403`).
    AccessDenied,
    /// Unexpected HTTP status, redirect, or invalid/incomplete JSON body.
    BadResponse(String),
}

impl ProbeOutcome {
    /// Plain-language message for the settings page, or `None` when connected.
    #[must_use]
    pub fn problem(&self) -> Option<String> {
        match self {
            Self::Connected(_) => None,
            Self::Unreachable(msg) | Self::BadResponse(msg) => Some(msg.clone()),
            Self::AuthRejected => Some("The provider rejected this key.".to_owned()),
            Self::AccessDenied => {
                Some("The provider refused access (403). Check the key's permissions.".to_owned())
            }
        }
    }
}

/// Typed error returned by [`ProviderCatalog::validate_and_connect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    /// Caller input or endpoint policy violation (bad key shape, bad URL, SSRF, origin change).
    InvalidInput(String),
    /// Provider requires a key and none was supplied or already held.
    MissingKey,
    /// Provider rejected the key (`401`, or Gemini `400 API_KEY_INVALID`).
    AuthRejected,
    /// Provider refused access (`403`).
    AccessDenied,
    /// Connect failure when reaching the endpoint.
    Unreachable,
    /// Request timed out waiting for the endpoint.
    TimedOut,
    /// Unexpected HTTP status, redirect, or invalid/incomplete JSON body.
    BadResponse(String),
}

impl CatalogError {
    /// Plain-language message explaining what went wrong.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::InvalidInput(msg) | Self::BadResponse(msg) => msg.clone(),
            Self::MissingKey => "Add a key first.".to_owned(),
            Self::AuthRejected => "The provider rejected this key.".to_owned(),
            Self::AccessDenied => {
                "The provider refused access (403). Check the key's permissions.".to_owned()
            }
            Self::Unreachable => "Could not reach this address.".to_owned(),
            Self::TimedOut => "No answer within 8 seconds.".to_owned(),
        }
    }
}

/// Deep module owning URL normalization, SSRF validation, redirect-disabled HTTP client pooling,
/// auth probing, and provider-scoped model list parsing.
#[derive(Debug, Default, Clone)]
pub struct ProviderCatalog {
    #[cfg(test)]
    base_override: Option<String>,
}

impl ProviderCatalog {
    /// Creates a catalog talking to each provider's configured or default endpoint.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            #[cfg(test)]
            base_override: None,
        }
    }

    #[cfg(test)]
    fn with_base_override(url: impl Into<String>) -> Self {
        Self {
            base_override: Some(url.into()),
        }
    }

    fn resolve_base<'a>(
        &'a self,
        provider: Provider,
        explicit: Option<&'a str>,
    ) -> Option<&'a str> {
        #[cfg(test)]
        if explicit.is_none()
            && let Some(ref url) = self.base_override
        {
            return Some(url.as_str());
        }
        explicit.or_else(|| provider.default_base_url())
    }

    /// Validates user input, endpoint safety, origin-change secret binding, and live auth/models
    /// in a single call. Kilo Code's `/profile` probe runs here.
    pub async fn validate_and_connect(
        &self,
        req: ConnectRequest<'_>,
    ) -> Result<ConnectedProvider, CatalogError> {
        let provider = req.provider;
        if provider.is_cli() {
            return Err(CatalogError::InvalidInput(
                "A local CLI uses its own sign-in; run it once in a terminal.".to_owned(),
            ));
        }
        if provider == Provider::ChatGpt {
            return Err(CatalogError::InvalidInput(
                "ChatGPT takes no key: use Continue with ChatGPT.".to_owned(),
            ));
        }
        let trimmed_new_key = req.new_key.map(str::trim).filter(|k| !k.is_empty());
        let (key_update, effective_key): (FieldUpdate, Option<String>) =
            if let Some(key) = trimmed_new_key {
                if !provider.accepts_key() {
                    return Err(CatalogError::InvalidInput(format!(
                        "{} does not take an API key.",
                        provider.label()
                    )));
                }
                let plausible = key.len() >= 8
                    && key.len() <= 512
                    && key.bytes().all(|b| (0x21..=0x7e).contains(&b));
                if !plausible {
                    return Err(CatalogError::InvalidInput(
                        "That doesn't look like an API key. Paste only the key.".to_owned(),
                    ));
                }
                (FieldUpdate::Set(key.to_owned()), Some(key.to_owned()))
            } else if req.clear_key {
                if provider.needs_key() {
                    return Err(CatalogError::InvalidInput(format!(
                        "{} requires an API key.",
                        provider.label()
                    )));
                }
                (FieldUpdate::Clear, None)
            } else {
                let held = req
                    .existing_key
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .map(str::to_owned);
                (FieldUpdate::Keep, held)
            };
        let raw_url = req.new_base_url.map(str::trim).filter(|s| !s.is_empty());
        let url_update = if let Some(url) = raw_url {
            if !provider.accepts_base_url() {
                return Err(CatalogError::InvalidInput(format!(
                    "{} uses a fixed address.",
                    provider.label()
                )));
            }
            FieldUpdate::Set(normalize_base_url(url).map_err(CatalogError::InvalidInput)?)
        } else if req.clear_base_url {
            if !provider.accepts_base_url() {
                return Err(CatalogError::InvalidInput(format!(
                    "{} uses a fixed address.",
                    provider.label()
                )));
            }
            if provider == Provider::Compatible {
                return Err(CatalogError::InvalidInput(
                    "Enter the base URL of the endpoint.".to_owned(),
                ));
            }
            FieldUpdate::Clear
        } else if provider == Provider::Compatible && req.previous_base_url.is_none() {
            return Err(CatalogError::InvalidInput(
                "Enter the base URL of the endpoint.".to_owned(),
            ));
        } else {
            FieldUpdate::Keep
        };
        let target = match &url_update {
            FieldUpdate::Set(u) => Some(u.as_str()),
            FieldUpdate::Clear => self.resolve_base(provider, None),
            FieldUpdate::Keep => self.resolve_base(provider, req.previous_base_url),
        }
        .ok_or_else(|| {
            CatalogError::InvalidInput("No address set for this provider.".to_owned())
        })?;
        if matches!(key_update, FieldUpdate::Keep)
            && effective_key.is_some()
            && let Some(old) = req.previous_base_url
            && endpoint_origin(old) != endpoint_origin(target)
        {
            return Err(CatalogError::InvalidInput(
                "The address points to another host now. Enter the API key again.".to_owned(),
            ));
        }
        if provider.needs_key() && effective_key.is_none() {
            return Err(CatalogError::MissingKey);
        }
        check_endpoint(target, effective_key.is_some()).map_err(CatalogError::InvalidInput)?;
        let models = self
            .fetch_models(provider, effective_key.as_deref(), target, true)
            .await?;
        Ok(ConnectedProvider {
            key: key_update,
            base_url: url_update,
            models,
        })
    }

    /// Probes a provider's live model list without running connect-only auth checks (such as Kilo
    /// Code's `/profile` call). Gemini returns its three tiers without a network call when a key
    /// is present.
    pub async fn probe(
        &self,
        provider: Provider,
        api_key: Option<&str>,
        base_url: Option<&str>,
    ) -> ProbeOutcome {
        let key = api_key.map(str::trim).filter(|k| !k.is_empty());
        if provider == Provider::GeminiApi {
            return if key.is_some() {
                ProbeOutcome::Connected(gemini_tier_models())
            } else {
                ProbeOutcome::AuthRejected
            };
        }
        let Some(base) = self.resolve_base(provider, base_url) else {
            return ProbeOutcome::BadResponse("No address set for this provider.".to_owned());
        };
        match self.fetch_models(provider, key, base, false).await {
            Ok(models) => ProbeOutcome::Connected(models),
            Err(CatalogError::TimedOut) => {
                ProbeOutcome::Unreachable("No answer within 8 seconds.".to_owned())
            }
            Err(CatalogError::Unreachable) => {
                ProbeOutcome::Unreachable("Could not reach this address.".to_owned())
            }
            Err(CatalogError::AuthRejected) => ProbeOutcome::AuthRejected,
            Err(CatalogError::AccessDenied) => ProbeOutcome::AccessDenied,
            Err(CatalogError::MissingKey) => {
                ProbeOutcome::BadResponse("Add a key first.".to_owned())
            }
            Err(CatalogError::InvalidInput(msg) | CatalogError::BadResponse(msg)) => {
                ProbeOutcome::BadResponse(msg)
            }
        }
    }

    /// Deliberately tests connectivity against `provider`. For OpenAI-compatible endpoints (where
    /// `GET /models` may be public even without valid auth), follows up with a minimal streaming
    /// `POST /chat/completions` probe so `401`/`403`/`404` and hung backends are caught upfront.
    pub async fn test_endpoint(
        &self,
        provider: Provider,
        api_key: Option<&str>,
        base_url: Option<&str>,
        preferred_model: Option<&str>,
    ) -> EndpointTestResult {
        let started = std::time::Instant::now();
        let elapsed = || started.elapsed().as_millis() as u64;
        let models = match self.probe(provider, api_key, base_url).await {
            ProbeOutcome::Connected(models) => models,
            other => {
                return EndpointTestResult {
                    ok: false,
                    latency_ms: elapsed(),
                    model_count: 0,
                    tested_model: None,
                    detail: other
                        .problem()
                        .unwrap_or_else(|| "Not connected.".to_owned()),
                };
            }
        };
        let model_count = models.len();
        let models_word = if model_count == 1 { "model" } else { "models" };
        if matches!(
            provider,
            Provider::GeminiApi | Provider::Anthropic | Provider::ChatGpt
        ) {
            let ms = elapsed();
            return EndpointTestResult {
                ok: true,
                latency_ms: ms,
                model_count,
                tested_model: None,
                detail: format!("Connected ({model_count} {models_word}, {ms} ms)."),
            };
        }
        let Some(base) = self.resolve_base(provider, base_url) else {
            return EndpointTestResult {
                ok: false,
                latency_ms: elapsed(),
                model_count,
                tested_model: None,
                detail: "No address set for this provider.".to_owned(),
            };
        };
        let base = base.trim_end_matches('/');
        let key = api_key.filter(|k| !k.trim().is_empty());
        if let Err(msg) = check_endpoint(base, key.is_some()) {
            return EndpointTestResult {
                ok: false,
                latency_ms: elapsed(),
                model_count,
                tested_model: None,
                detail: msg,
            };
        }
        let Some(model) = preferred_model
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .or_else(|| models.first().map(|m| m.id.as_str()))
        else {
            let ms = elapsed();
            return EndpointTestResult {
                ok: true,
                latency_ms: ms,
                model_count,
                tested_model: None,
                detail: format!("Endpoint reachable ({ms} ms), but no chat models were listed."),
            };
        };
        let client = match chat_test_client() {
            Ok(client) => client,
            Err(err) => {
                return EndpointTestResult {
                    ok: false,
                    latency_ms: elapsed(),
                    model_count,
                    tested_model: None,
                    detail: format!("Could not build HTTP client: {err}"),
                };
            }
        };
        let mut payload = serde_json::json!({
            "model": model,
            "messages": [{"role": "user", "content": "OK"}],
            "stream": true,
        });
        if provider == Provider::OpenAi && saydo_core::openai_takes_effort(model) {
            payload["max_completion_tokens"] = serde_json::json!(1);
        } else {
            payload["max_tokens"] = serde_json::json!(1);
        }
        let mut call = client
            .post(format!("{base}/chat/completions"))
            .header("Accept", "text/event-stream")
            .json(&payload);
        if let Some(key) = key {
            call = call.bearer_auth(key);
        }
        let mut resp = match call.send().await {
            Ok(resp) => resp,
            Err(err) => {
                let detail = if err.is_timeout() {
                    format!("Model list loaded, but {model} did not answer within 15 seconds.")
                } else {
                    format!("Chat endpoint error: {}", ProviderError::from(err))
                };
                return EndpointTestResult {
                    ok: false,
                    latency_ms: elapsed(),
                    model_count,
                    tested_model: Some(model.to_owned()),
                    detail,
                };
            }
        };
        let status = resp.status().as_u16();
        let fail_detail = match status {
            200..=299 => None,
            401 => Some("Chat endpoint rejected the key (401).".to_owned()),
            403 => Some("Chat endpoint refused access (403). Check key permissions.".to_owned()),
            404 => Some(format!(
                "Model {model} was not found on the chat endpoint (404)."
            )),
            429 => Some(
                "Rate limited by provider (429). Key is valid; wait a moment and retry.".to_owned(),
            ),
            other => Some(format!("Chat endpoint answered HTTP {other}.")),
        };
        if let Some(detail) = fail_detail {
            return EndpointTestResult {
                ok: false,
                latency_ms: elapsed(),
                model_count,
                tested_model: Some(model.to_owned()),
                detail,
            };
        }
        match resp.chunk().await {
            Ok(_) => {
                let ms = elapsed();
                EndpointTestResult {
                    ok: true,
                    latency_ms: ms,
                    model_count,
                    tested_model: Some(model.to_owned()),
                    detail: format!(
                        "Connected · {model} answered in {ms} ms ({model_count} {models_word})."
                    ),
                }
            }
            Err(err) => {
                let detail = if err.is_timeout() {
                    format!("Model list loaded, but {model} did not answer within 15 seconds.")
                } else {
                    format!("Chat endpoint error: {}", ProviderError::from(err))
                };
                EndpointTestResult {
                    ok: false,
                    latency_ms: elapsed(),
                    model_count,
                    tested_model: Some(model.to_owned()),
                    detail,
                }
            }
        }
    }

    async fn fetch_models(
        &self,
        provider: Provider,
        api_key: Option<&str>,
        base_url: &str,
        verify_auth: bool,
    ) -> Result<Vec<ListedModel>, CatalogError> {
        let base = base_url.trim_end_matches('/');
        let key = api_key.filter(|k| !k.trim().is_empty());
        if provider.needs_key() && key.is_none() {
            return Err(CatalogError::MissingKey);
        }
        let client = http_client(matches!(
            endpoint_locality(base),
            Some(EndpointLocality::Loopback)
        ))?;
        if verify_auth
            && provider == Provider::KiloCode
            && let Some(key) = key
            && self.should_probe_kilo_profile(base)
        {
            probe_kilo_profile(client, base, key).await?;
        }
        let mut call = match provider {
            Provider::GeminiApi => client.get(format!("{base}/models?pageSize=1")),
            Provider::Anthropic => client
                .get(format!("{base}/models?limit=100"))
                .header("anthropic-version", crate::anthropic::API_VERSION),
            _ => client.get(format!("{base}/models")),
        };
        call = match (provider, key) {
            (Provider::GeminiApi, Some(key)) => call.header("x-goog-api-key", key),
            (Provider::Anthropic, Some(key)) => call.header("x-api-key", key),
            (_, Some(key)) => call.bearer_auth(key),
            (_, None) => call,
        };
        let resp = call.send().await.map_err(map_http_error)?;
        let status = resp.status().as_u16();
        let raw = resp.text().await.map_err(map_http_error)?;
        // Google answers a bad key with 400 `API_KEY_INVALID`; preserve 401 vs 403 otherwise.
        if status == 401
            || (provider == Provider::GeminiApi && status == 400 && raw.contains("API_KEY_INVALID"))
        {
            return Err(CatalogError::AuthRejected);
        }
        if status == 403 {
            return Err(CatalogError::AccessDenied);
        }
        if !(200..300).contains(&status) {
            return Err(CatalogError::BadResponse(format!(
                "The provider answered {status}."
            )));
        }
        if provider == Provider::GeminiApi {
            return Ok(gemini_tier_models());
        }
        let body: Value = serde_json::from_str(&raw)
            .map_err(|err| CatalogError::BadResponse(format!("Invalid model list JSON: {err}")))?;
        parse_model_list(provider, &body)
    }

    fn should_probe_kilo_profile(&self, base: &str) -> bool {
        #[cfg(test)]
        if self.base_override.is_some() {
            return true;
        }
        Provider::KiloCode
            .default_base_url()
            .is_some_and(|u| base.eq_ignore_ascii_case(u))
    }
}

fn map_http_error(err: reqwest::Error) -> CatalogError {
    if err.is_timeout() {
        CatalogError::TimedOut
    } else if err.is_connect() {
        CatalogError::Unreachable
    } else {
        CatalogError::BadResponse(err.to_string().chars().take(200).collect())
    }
}

fn gemini_tier_models() -> Vec<ListedModel> {
    [
        ElementTier::Hydrogen,
        ElementTier::Carbon,
        ElementTier::Neon,
    ]
    .into_iter()
    .map(|tier| ListedModel {
        id: tier.model_id().to_owned(),
        label: tier.model_id().to_owned(),
    })
    .collect()
}

/// Shared redirect-disabled HTTP clients so opening the model menu reuses TLS pools and redirects
/// cannot bypass `check_endpoint`.
fn http_client(loopback: bool) -> Result<&'static reqwest::Client, CatalogError> {
    static STANDARD: OnceLock<reqwest::Client> = OnceLock::new();
    static LOOPBACK: OnceLock<reqwest::Client> = OnceLock::new();
    let slot = if loopback { &LOOPBACK } else { &STANDARD };
    if let Some(client) = slot.get() {
        return Ok(client);
    }
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(SafeDnsResolver::system()))
        .timeout(LIST_TIMEOUT);
    if loopback {
        builder = builder.connect_timeout(LOOPBACK_CONNECT_TIMEOUT);
    }
    let built = builder.build().map_err(map_http_error)?;
    Ok(slot.get_or_init(|| built))
}

fn chat_test_client() -> Result<&'static reqwest::Client, reqwest::Error> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let built = reqwest::Client::builder()
        .user_agent(concat!("saydo/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(SafeDnsResolver::system()))
        .connect_timeout(CHAT_TEST_TIMEOUT)
        .read_timeout(CHAT_TEST_TIMEOUT)
        .timeout(CHAT_TEST_TIMEOUT)
        .build()?;
    Ok(CLIENT.get_or_init(|| built))
}

/// Cleans a pasted OpenAI-compatible address: drops a trailing slash and a pasted endpoint
/// (`/chat/completions`, `/models`, ...) and adds `/v1` when no version segment is present.
fn normalize_base_url(input: &str) -> Result<String, String> {
    let mut url = reqwest::Url::parse(input.trim())
        .map_err(|_| "Base URL must be an absolute HTTP(S) URL".to_owned())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Base URL must use http or https".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Base URL must not contain credentials".to_owned());
    }
    url.set_query(None);
    url.set_fragment(None);
    let mut path = url.path().trim_end_matches('/').to_owned();
    for suffix in [
        "/chat/completions",
        "/completions",
        "/responses",
        "/models",
        "/embeddings",
    ] {
        if let Some(stripped) = path.strip_suffix(suffix) {
            path = stripped.trim_end_matches('/').to_owned();
            break;
        }
    }
    let versioned = path.split('/').any(|segment| {
        segment.len() > 1
            && segment.starts_with('v')
            && segment[1..].starts_with(|c: char| c.is_ascii_digit())
            && segment[1..]
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .chars()
                .all(|c| c.is_ascii_lowercase())
    });
    if !versioned {
        path.push_str("/v1");
    }
    url.set_path(&path);
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// Origin `(scheme, host, port)` used to prevent forwarding a kept key to a different endpoint.
fn endpoint_origin(base_url: &str) -> Option<(String, String, Option<u16>)> {
    let parsed = reqwest::Url::parse(base_url).ok()?;
    Some((
        parsed.scheme().to_ascii_lowercase(),
        parsed.host_str()?.to_ascii_lowercase(),
        parsed.port_or_known_default(),
    ))
}

/// Refuses cloud-metadata and link-local hosts, and a key sent over plain HTTP to a host that
/// is not on this machine or the private network.
fn check_endpoint(base_url: &str, sends_key: bool) -> Result<(), String> {
    let url = reqwest::Url::parse(base_url).map_err(|_| "Base URL is not valid".to_owned())?;
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    match endpoint_locality(base_url) {
        None => Err("Base URL is not valid".to_owned()),
        Some(EndpointLocality::LinkLocal) => {
            Err(format!("{host} is a link-local or cloud metadata address"))
        }
        Some(EndpointLocality::Public) if sends_key && url.scheme() == "http" => {
            Err(format!("Use https to send a key to {host}"))
        }
        Some(_) => Ok(()),
    }
}

/// PKCE `S256` challenge of `verifier`: its SHA-256 in base64url without padding (RFC 7636).
#[must_use]
pub fn pkce_challenge(verifier: &str) -> String {
    use sha2::{Digest, Sha256};
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bits: Vec<u8> = Sha256::digest(verifier.as_bytes())
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |i| (byte >> i) & 1))
        .collect();
    bits.chunks(6)
        .map(|six| {
            let index = six.iter().fold(0, |acc, bit| (acc << 1) | bit) << (6 - six.len());
            char::from(ABC[usize::from(index)])
        })
        .collect()
}

/// OpenRouter's sign-in page. After the user agrees it sends the browser to `callback` with
/// `code` and `state`; `openrouter_key_from_code` turns the code into a key.
#[must_use]
pub fn openrouter_sign_in_url(callback: &str, challenge: &str, state: &str) -> String {
    reqwest::Url::parse_with_params(
        "https://openrouter.ai/auth",
        [
            ("callback_url", callback),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
            ("key_label", "Saydo"),
            // Saydo keeps the key in memory only, so each restart signs in again and makes a new
            // key: let old ones lapse. The user can change this on the consent page.
            ("expiration", "30-days"),
            ("state", state),
        ],
    )
    .map(String::from)
    .unwrap_or_default()
}

/// Exchanges an OpenRouter sign-in code for the user's API key.
pub async fn openrouter_key_from_code(code: &str, verifier: &str) -> Result<String, ProviderError> {
    let resp = reqwest::Client::builder()
        .timeout(LIST_TIMEOUT)
        .build()?
        .post("https://openrouter.ai/api/v1/auth/keys")
        .json(&serde_json::json!({
            "code": code,
            "code_verifier": verifier,
            "code_challenge_method": "S256",
        }))
        .send()
        .await?;
    let status = resp.status().as_u16();
    let raw = resp.text().await?;
    if !(200..300).contains(&status) {
        return Err(ProviderError::ApiStatus { status, body: raw });
    }
    serde_json::from_str::<Value>(&raw)?["key"]
        .as_str()
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| ProviderError::Decode("OpenRouter sent no key".to_owned()))
}

async fn probe_kilo_profile(
    client: &reqwest::Client,
    base: &str,
    key: &str,
) -> Result<(), CatalogError> {
    let auth_resp = client
        .get(format!("{base}/profile"))
        .bearer_auth(key)
        .send()
        .await
        .map_err(map_http_error)?;
    let auth_status = auth_resp.status().as_u16();
    let auth_body = auth_resp.text().await.map_err(map_http_error)?;
    if kilo_profile_check_ok(auth_status, &auth_body) {
        return Ok(());
    }
    match auth_status {
        401 => Err(CatalogError::AuthRejected),
        403 => Err(CatalogError::AccessDenied),
        status => Err(CatalogError::BadResponse(format!(
            "The provider answered {status}."
        ))),
    }
}

fn kilo_profile_check_ok(status: u16, body: &str) -> bool {
    let Ok(json) = serde_json::from_str::<Value>(body) else {
        return false;
    };
    if (200..300).contains(&status) {
        return json.is_object();
    }
    if status == 403 {
        let code = json["error"]
            .as_str()
            .or_else(|| json.pointer("/error/code").and_then(Value::as_str));
        return code == Some("insufficient_scope");
    }
    false
}

/// Reads `{ data: [{ id, display_name | name }] }` (or ChatGPT's `{ models: [...] }`), dropping
/// provider-specific non-chat or unsupported entries.
fn parse_model_list(provider: Provider, body: &Value) -> Result<Vec<ListedModel>, CatalogError> {
    const NOT_CHAT: [&str; 10] = [
        "embedding",
        "tts",
        "whisper",
        "dall-e",
        "moderation",
        "image",
        "audio",
        "realtime",
        "transcribe",
        "search",
    ];
    // ChatGPT plan models come as `{ models: [{ slug, display_name, visibility }] }`.
    let items = body["data"]
        .as_array()
        .or_else(|| body["models"].as_array())
        .ok_or_else(|| CatalogError::BadResponse("model list has no `data` array".to_owned()))?;
    Ok(items
        .iter()
        .filter(|m| {
            provider != Provider::ChatGpt || m["visibility"].as_str().is_none_or(|v| v == "list")
        })
        .filter_map(|m| {
            let id = m["id"].as_str().or_else(|| m["slug"].as_str())?.to_owned();
            if provider == Provider::OpenAi && NOT_CHAT.iter().any(|word| id.contains(word)) {
                return None;
            }
            if provider == Provider::NvidiaNim {
                let lower = id.to_ascii_lowercase();
                if [
                    "embed",
                    "rerank",
                    "nvclip",
                    "guard",
                    "detector",
                    "pii",
                    "translate",
                ]
                .iter()
                .any(|word| lower.contains(word))
                {
                    return None;
                }
            }
            if provider == Provider::OpenCode {
                if m["type"].as_str().is_some_and(|kind| kind != "chat") {
                    return None;
                }
                if m.pointer("/capabilities/tools/supported")
                    .and_then(Value::as_bool)
                    == Some(false)
                {
                    return None;
                }
                if m["api"].is_object()
                    && !matches!(
                        m.pointer("/api/chat-completions"),
                        Some(v) if !v.is_null() && v.as_bool() != Some(false)
                    )
                {
                    return None;
                }
            }
            if provider == Provider::KiloCode
                && let Some(params) = m["supported_parameters"].as_array()
                && !params.iter().any(|p| p.as_str() == Some("tools"))
            {
                return None;
            }
            let label = m["display_name"]
                .as_str()
                .or_else(|| m["name"].as_str())
                .unwrap_or(&id)
                .to_owned();
            Some(ListedModel { id, label })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    type RouteReply = (String, String, String);

    struct TestServer {
        base_url: String,
        hits: Arc<std::sync::Mutex<HashMap<String, usize>>>,
    }

    impl TestServer {
        async fn start(routes: Vec<(&str, RouteReply)>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let table: HashMap<String, RouteReply> = routes
                .into_iter()
                .map(|(path, reply)| (path.to_owned(), reply))
                .collect();
            let hits = Arc::new(std::sync::Mutex::new(HashMap::new()));
            let hits_bg = hits.clone();
            tokio::spawn(async move {
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else {
                        break;
                    };
                    let table = table.clone();
                    let hits = hits_bg.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let n = sock.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let raw_path = req
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let path = raw_path.split('?').next().unwrap_or(raw_path).to_owned();
                        *hits.lock().unwrap().entry(path.clone()).or_default() += 1;
                        let (status, extra_headers, body) = table
                            .get(raw_path)
                            .or_else(|| table.get(&path))
                            .cloned()
                            .unwrap_or_else(|| {
                                (
                                    "404 Not Found".to_owned(),
                                    String::new(),
                                    r#"{"error":"not_found"}"#.to_owned(),
                                )
                            });
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra_headers}Connection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    });
                }
            });
            Self {
                base_url: format!("http://{addr}/v1"),
                hits,
            }
        }

        fn hit_count(&self, path: &str) -> usize {
            self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
        }
    }

    fn json_reply(status: &str, body: &Value) -> RouteReply {
        (
            status.to_owned(),
            "Content-Type: application/json\r\n".to_owned(),
            body.to_string(),
        )
    }

    async fn start_header_capture_server(
        body: Value,
    ) -> (String, Arc<AtomicUsize>, Arc<std::sync::Mutex<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let last_req = Arc::new(std::sync::Mutex::new(String::new()));
        let hits_bg = hits.clone();
        let last_req_bg = last_req.clone();
        let payload = body.to_string();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let payload = payload.clone();
                let hits = hits_bg.clone();
                let last_req = last_req_bg.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    *last_req.lock().unwrap() = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                    hits.fetch_add(1, Ordering::SeqCst);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://{addr}/v1"), hits, last_req)
    }

    #[test]
    fn pkce_challenge_and_sign_in_url() {
        // RFC 7636 appendix B.
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let url = openrouter_sign_in_url("http://localhost:5123/callback", "abc", "s&1");
        assert!(url.starts_with(
            "https://openrouter.ai/auth?callback_url=http%3A%2F%2Flocalhost%3A5123%2Fcallback&"
        ));
        assert!(url.contains("code_challenge=abc&code_challenge_method=S256&"));
        assert!(url.ends_with("&expiration=30-days&state=s%261"));
    }

    #[tokio::test]
    async fn validate_and_connect_normalizes_urls_enforces_ssrf_and_guards_origin_change() {
        let server = TestServer::start(vec![(
            "/v1/models",
            json_reply("200 OK", &json!({"data": [{"id": "m1"}]})),
        )])
        .await;
        let versioned = TestServer::start(vec![
            (
                "/v1/openai/models",
                json_reply("200 OK", &json!({"data": [{"id": "m-deep"}]})),
            ),
            (
                "/api/v2beta/models",
                json_reply("200 OK", &json!({"data": [{"id": "m-beta"}]})),
            ),
        ])
        .await;
        let other = TestServer::start(vec![]).await;
        let catalog = ProviderCatalog::new();

        // Trailing slash (missing /v1) and pasted endpoint suffixes normalize cleanly.
        let bare = server.base_url.strip_suffix("/v1").unwrap().to_owned() + "/";
        let res = catalog
            .validate_and_connect(ConnectRequest {
                provider: Provider::Compatible,
                new_key: None,
                existing_key: None,
                new_base_url: Some(&bare),
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            })
            .await
            .unwrap();
        assert_eq!(res.base_url, FieldUpdate::Set(server.base_url.clone()));

        let pasted = format!("{}/chat/completions", server.base_url);
        let res = catalog
            .validate_and_connect(ConnectRequest {
                provider: Provider::Compatible,
                new_key: None,
                existing_key: None,
                new_base_url: Some(&pasted),
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            })
            .await
            .unwrap();
        assert_eq!(res.base_url, FieldUpdate::Set(server.base_url.clone()));

        let deep_base = versioned.base_url.strip_suffix("/v1").unwrap();
        let res = catalog
            .validate_and_connect(ConnectRequest {
                provider: Provider::Compatible,
                new_key: None,
                existing_key: None,
                new_base_url: Some(&format!("{deep_base}/v1/openai/models")),
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            })
            .await
            .unwrap();
        assert_eq!(
            res.base_url,
            FieldUpdate::Set(format!("{deep_base}/v1/openai"))
        );

        let res = catalog
            .validate_and_connect(ConnectRequest {
                provider: Provider::Compatible,
                new_key: None,
                existing_key: None,
                new_base_url: Some(&format!("{deep_base}/api/v2beta?x=1")),
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            })
            .await
            .unwrap();
        assert_eq!(
            res.base_url,
            FieldUpdate::Set(format!("{deep_base}/api/v2beta"))
        );

        // Invalid URLs and SSRF / cleartext public-host keys are rejected before any request.
        for (url, key) in [
            ("ftp://x.example", None),
            ("https://u:p@x.example", None),
            ("localhost:11434", None),
            ("http://169.254.169.254/v1", None),
            ("http://[fe80::1]/v1", None),
            ("http://gateway.example/v1", Some("sk-12345678")), // gitleaks:allow (fake test value)
        ] {
            let err = catalog
                .validate_and_connect(ConnectRequest {
                    provider: Provider::Compatible,
                    new_key: key,
                    existing_key: None,
                    new_base_url: Some(url),
                    previous_base_url: None,
                    clear_key: false,
                    clear_base_url: false,
                })
                .await
                .unwrap_err();
            assert!(
                matches!(err, CatalogError::InvalidInput(_)),
                "expected InvalidInput for {url}: {err:?}"
            );
        }

        // Origin-change secret guard refuses reusing a held key against a different origin.
        let err = catalog
            .validate_and_connect(ConnectRequest {
                provider: Provider::LmStudio,
                new_key: None,
                existing_key: Some("sk-12345678"), // gitleaks:allow (fake test value)
                new_base_url: Some(&other.base_url),
                previous_base_url: Some(&server.base_url),
                clear_key: false,
                clear_base_url: false,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, CatalogError::InvalidInput(_)), "{err:?}");

        // Rejects CLI, ChatGPT, key on Ollama, URL on DeepSeek, missing Compatible URL, bad key.
        for req in [
            ConnectRequest {
                provider: Provider::ClaudeCode,
                new_key: None,
                existing_key: None,
                new_base_url: None,
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            },
            ConnectRequest {
                provider: Provider::ChatGpt,
                new_key: Some("sk-12345678"), // gitleaks:allow (fake test value)
                existing_key: None,
                new_base_url: None,
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            },
            ConnectRequest {
                provider: Provider::Ollama,
                new_key: Some("sk-12345678"), // gitleaks:allow (fake test value)
                existing_key: None,
                new_base_url: Some(&server.base_url),
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            },
            ConnectRequest {
                provider: Provider::DeepSeek,
                new_key: Some("sk-12345678"), // gitleaks:allow (fake test value)
                existing_key: None,
                new_base_url: Some(&server.base_url),
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            },
            ConnectRequest {
                provider: Provider::Compatible,
                new_key: None,
                existing_key: None,
                new_base_url: None,
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            },
            ConnectRequest {
                provider: Provider::Anthropic,
                new_key: Some("paste here please"),
                existing_key: None,
                new_base_url: None,
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            },
        ] {
            let err = catalog.validate_and_connect(req).await.unwrap_err();
            assert!(
                matches!(err, CatalogError::InvalidInput(_)),
                "expected InvalidInput for {:?}: {err:?}",
                req.provider
            );
        }
    }

    #[tokio::test]
    async fn clear_key_and_clear_base_url_update_independently_and_locality_classifies_hosts() {
        assert_eq!(
            endpoint_locality("http://127.0.0.1:11434/v1"),
            Some(EndpointLocality::Loopback)
        );
        assert_eq!(
            endpoint_locality("http://[::1]:1234/v1"),
            Some(EndpointLocality::Loopback)
        );
        assert_eq!(
            endpoint_locality("http://localhost:8080/v1"),
            Some(EndpointLocality::Loopback)
        );
        assert_eq!(
            endpoint_locality("http://192.168.1.9:8000/v1"),
            Some(EndpointLocality::PrivateLan)
        );
        assert_eq!(
            endpoint_locality("http://10.0.0.5:8000/v1"),
            Some(EndpointLocality::PrivateLan)
        );
        assert_eq!(
            endpoint_locality("http://[fd00::1]:8000/v1"),
            Some(EndpointLocality::PrivateLan)
        );
        assert_eq!(
            endpoint_locality("http://studio.local/v1"),
            Some(EndpointLocality::PrivateLan)
        );
        assert_eq!(
            endpoint_locality("http://host.docker.internal:11434/v1"),
            Some(EndpointLocality::PrivateLan)
        );
        assert_eq!(
            endpoint_locality("http://169.254.169.254/v1"),
            Some(EndpointLocality::LinkLocal)
        );
        assert_eq!(
            endpoint_locality("http://[fe80::1]/v1"),
            Some(EndpointLocality::LinkLocal)
        );
        assert_eq!(
            endpoint_locality("http://metadata.google.internal/v1"),
            Some(EndpointLocality::LinkLocal)
        );
        assert_eq!(
            endpoint_locality("https://api.openai.com/v1"),
            Some(EndpointLocality::Public)
        );
        assert!(is_local_endpoint("http://127.0.0.1:1234/v1"));
        assert!(is_local_endpoint("http://192.168.1.9:8000/v1"));
        assert!(!is_local_endpoint("https://api.openai.com/v1"));
        assert!(!is_local_endpoint("http://169.254.169.254/v1"));

        let (base, _hits, last_req) =
            start_header_capture_server(json!({"data": [{"id": "m1"}]})).await;
        let catalog = ProviderCatalog::new();
        let res = catalog
            .validate_and_connect(ConnectRequest {
                provider: Provider::Compatible,
                new_key: None,
                existing_key: Some("sk-old-123456"), // gitleaks:allow (fake test value)
                new_base_url: None,
                previous_base_url: Some(&base),
                clear_key: true,
                clear_base_url: false,
            })
            .await
            .unwrap();
        assert_eq!(res.key, FieldUpdate::Clear);
        assert_eq!(res.base_url, FieldUpdate::Keep);
        assert!(!last_req.lock().unwrap().contains("authorization:"));

        for req in [
            ConnectRequest {
                provider: Provider::OpenAi,
                new_key: None,
                existing_key: Some("sk-old-123456"), // gitleaks:allow (fake test value)
                new_base_url: None,
                previous_base_url: None,
                clear_key: true,
                clear_base_url: false,
            },
            ConnectRequest {
                provider: Provider::Compatible,
                new_key: None,
                existing_key: None,
                new_base_url: None,
                previous_base_url: Some(&base),
                clear_key: false,
                clear_base_url: true,
            },
            ConnectRequest {
                provider: Provider::DeepSeek,
                new_key: None,
                existing_key: Some("sk-old-123456"), // gitleaks:allow (fake test value)
                new_base_url: None,
                previous_base_url: None,
                clear_key: false,
                clear_base_url: true,
            },
        ] {
            assert!(matches!(
                catalog.validate_and_connect(req).await,
                Err(CatalogError::InvalidInput(_))
            ));
        }

        let lm_override = ProviderCatalog::with_base_override(&base);
        let other = TestServer::start(vec![]).await;
        let err = lm_override
            .validate_and_connect(ConnectRequest {
                provider: Provider::LmStudio,
                new_key: None,
                existing_key: Some("sk-old-123456"), // gitleaks:allow (fake test value)
                new_base_url: None,
                previous_base_url: Some(&other.base_url),
                clear_key: false,
                clear_base_url: true,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, CatalogError::InvalidInput(_)));

        let ok = lm_override
            .validate_and_connect(ConnectRequest {
                provider: Provider::LmStudio,
                new_key: None,
                existing_key: Some("sk-old-123456"), // gitleaks:allow (fake test value)
                new_base_url: None,
                previous_base_url: Some(&other.base_url),
                clear_key: true,
                clear_base_url: true,
            })
            .await
            .unwrap();
        assert_eq!(ok.key, FieldUpdate::Clear);
        assert_eq!(ok.base_url, FieldUpdate::Clear);
    }

    #[tokio::test]
    async fn kilo_connect_checks_profile_and_probe_skips_profile() {
        let kilo_models = json!({"data": [
            {
                "id": "kilo-auto/efficient",
                "name": "Auto Efficient",
                "supported_parameters": ["max_tokens", "tools", "reasoning"]
            },
            {
                "id": "no-tools-model",
                "name": "No Tools",
                "supported_parameters": ["max_tokens", "temperature"]
            },
            {
                "id": "mock/no-params",
                "name": "Mock Model"
            }
        ]});

        // 200 JSON profile -> connect succeeds, filters non-tool model, checks /profile once.
        let ok_server = TestServer::start(vec![
            ("/v1/profile", json_reply("200 OK", &json!({}))),
            ("/v1/models", json_reply("200 OK", &kilo_models)),
        ])
        .await;
        let ok_catalog = ProviderCatalog::with_base_override(&ok_server.base_url);
        let connected = ok_catalog
            .validate_and_connect(ConnectRequest {
                provider: Provider::KiloCode,
                new_key: Some("sk-kilo-123456"), // gitleaks:allow (fake test value)
                existing_key: None,
                new_base_url: None,
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            })
            .await
            .unwrap();
        let ids: Vec<&str> = connected.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["kilo-auto/efficient", "mock/no-params"]);
        assert_eq!(ok_server.hit_count("/v1/profile"), 1);

        // Inference-only tokens returning 403 insufficient_scope (string or nested object) pass.
        for scope_body in [
            json!({"error": "insufficient_scope"}),
            json!({"error": {"code": "insufficient_scope"}}),
        ] {
            let server = TestServer::start(vec![
                ("/v1/profile", json_reply("403 Forbidden", &scope_body)),
                ("/v1/models", json_reply("200 OK", &kilo_models)),
            ])
            .await;
            let cat = ProviderCatalog::with_base_override(&server.base_url);
            assert!(
                cat.validate_and_connect(ConnectRequest {
                    provider: Provider::KiloCode,
                    new_key: Some("sk-kilo-infer"), // gitleaks:allow (fake test value)
                    existing_key: None,
                    new_base_url: None,
                    previous_base_url: None,
                    clear_key: false,
                    clear_base_url: false,
                })
                .await
                .is_ok()
            );
        }

        // Captive-portal HTML on 200 fails as BadResponse.
        let html_server = TestServer::start(vec![(
            "/v1/profile",
            (
                "200 OK".to_owned(),
                "Content-Type: text/html\r\n".to_owned(),
                "<html>login</html>".to_owned(),
            ),
        )])
        .await;
        let err = ProviderCatalog::with_base_override(&html_server.base_url)
            .validate_and_connect(ConnectRequest {
                provider: Provider::KiloCode,
                new_key: Some("sk-kilo-123456"), // gitleaks:allow (fake test value)
                existing_key: None,
                new_base_url: None,
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, CatalogError::BadResponse(_)), "{err:?}");

        // Substring mention or forbidden 403 fails as AccessDenied; 401 fails as AuthRejected.
        for body in [
            json!({"message": "not an insufficient_scope error"}),
            json!({"error": "forbidden"}),
        ] {
            let server =
                TestServer::start(vec![("/v1/profile", json_reply("403 Forbidden", &body))]).await;
            let err = ProviderCatalog::with_base_override(&server.base_url)
                .validate_and_connect(ConnectRequest {
                    provider: Provider::KiloCode,
                    new_key: Some("sk-kilo-123456"), // gitleaks:allow (fake test value)
                    existing_key: None,
                    new_base_url: None,
                    previous_base_url: None,
                    clear_key: false,
                    clear_base_url: false,
                })
                .await
                .unwrap_err();
            assert_eq!(err, CatalogError::AccessDenied);
        }

        let unauth_server = TestServer::start(vec![(
            "/v1/profile",
            json_reply("401 Unauthorized", &json!({"error": "invalid_token"})),
        )])
        .await;
        let err = ProviderCatalog::with_base_override(&unauth_server.base_url)
            .validate_and_connect(ConnectRequest {
                provider: Provider::KiloCode,
                new_key: Some("sk-kilo-bad"), // gitleaks:allow (fake test value)
                existing_key: None,
                new_base_url: None,
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            })
            .await
            .unwrap_err();
        assert_eq!(err, CatalogError::AuthRejected);

        // Routine probe skips /profile completely (1 round-trip).
        let probe_server = TestServer::start(vec![
            ("/v1/profile", json_reply("200 OK", &json!({}))),
            ("/v1/models", json_reply("200 OK", &kilo_models)),
        ])
        .await;
        let outcome = ProviderCatalog::with_base_override(&probe_server.base_url)
            .probe(Provider::KiloCode, Some("sk-kilo-valid"), None) // gitleaks:allow (fake test value)
            .await;
        assert!(matches!(outcome, ProbeOutcome::Connected(_)), "{outcome:?}");
        assert_eq!(probe_server.hit_count("/v1/profile"), 0);
        assert_eq!(probe_server.hit_count("/v1/models"), 1);
    }

    #[tokio::test]
    async fn probe_filters_provider_model_lists_and_enforces_http_safety() {
        // ChatGPT: `{ models: [{ slug, display_name, visibility }] }`.
        let chatgpt = TestServer::start(vec![(
            "/v1/models",
            json_reply(
                "200 OK",
                &json!({"models": [
                    {"slug": "gpt-6.1-sol", "display_name": "GPT-6.1 Sol", "visibility": "list"},
                    {"slug": "internal", "display_name": "Hidden", "visibility": "hide"},
                ]}),
            ),
        )])
        .await;
        match ProviderCatalog::with_base_override(&chatgpt.base_url)
            .probe(Provider::ChatGpt, Some("tok-123456"), None)
            .await
        {
            ProbeOutcome::Connected(models) => {
                assert_eq!(models.len(), 1);
                assert_eq!(
                    (models[0].id.as_str(), models[0].label.as_str()),
                    ("gpt-6.1-sol", "GPT-6.1 Sol")
                );
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        // OpenAI drops non-chat models.
        let openai = TestServer::start(vec![(
            "/v1/models",
            json_reply(
                "200 OK",
                &json!({"data": [
                    {"id": "gpt-x"},
                    {"id": "text-embedding-3"},
                    {"id": "whisper-1"},
                ]}),
            ),
        )])
        .await;
        match ProviderCatalog::with_base_override(&openai.base_url)
            .probe(Provider::OpenAi, Some("sk-openai-1234"), None) // gitleaks:allow (fake test value)
            .await
        {
            ProbeOutcome::Connected(models) => {
                let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
                assert_eq!(ids, ["gpt-x"]);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        // Anthropic reads display_name and sends x-api-key + anthropic-version.
        let (anthropic_base, _hits, anthropic_req) = start_header_capture_server(
            json!({"data": [{"id": "claude-haiku-5-5", "display_name": "Claude Haiku 5.5"}]}),
        )
        .await;
        match ProviderCatalog::with_base_override(&anthropic_base)
            .probe(Provider::Anthropic, Some("sk-ant-123456"), None) // gitleaks:allow (fake test value)
            .await
        {
            ProbeOutcome::Connected(models) => {
                assert_eq!(models[0].label, "Claude Haiku 5.5");
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        let req_text = anthropic_req.lock().unwrap().clone();
        assert!(req_text.contains("x-api-key: sk-ant-123456"), "{req_text}"); // gitleaks:allow (fake test value)
        assert!(
            req_text.contains(&format!(
                "anthropic-version: {}",
                crate::anthropic::API_VERSION.to_lowercase()
            )),
            "{req_text}"
        );

        // OpenRouter does not drop non-ChatGPT `visibility: "public"`.
        let openrouter = TestServer::start(vec![(
            "/v1/models",
            json_reply(
                "200 OK",
                &json!({"data": [{"id": "vendor/m", "visibility": "public"}]}),
            ),
        )])
        .await;
        match ProviderCatalog::with_base_override(&openrouter.base_url)
            .probe(Provider::OpenRouter, Some("sk-or-123456"), None) // gitleaks:allow (fake test value)
            .await
        {
            ProbeOutcome::Connected(models) => {
                assert_eq!(models.len(), 1);
                assert_eq!(models[0].id, "vendor/m");
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        // OpenCode keeps only chat-completions tool-capable chat models and drops null/false.
        let opencode = TestServer::start(vec![(
            "/v1/models",
            json_reply(
                "200 OK",
                &json!({"data": [
                    {
                        "id": "big-pickle",
                        "name": "Big Pickle",
                        "type": "chat",
                        "capabilities": {"tools": {"supported": true}},
                        "api": {"chat-completions": {"base_url": "https://opencode.ai/inference/openai/v1"}}
                    },
                    {
                        "id": "claude-fable-5",
                        "name": "Claude Fable 5",
                        "type": "chat",
                        "capabilities": {"tools": {"supported": true}},
                        "api": {"messages": {"base_url": "https://opencode.ai/inference/anthropic/v1"}}
                    },
                    {
                        "id": "gpt-5",
                        "name": "GPT-5",
                        "type": "chat",
                        "capabilities": {"tools": {"supported": true}},
                        "api": {"responses": {}}
                    },
                    {
                        "id": "no-tools",
                        "name": "No Tools",
                        "type": "chat",
                        "capabilities": {"tools": {"supported": false}},
                        "api": {"chat-completions": {}}
                    },
                    {
                        "id": "null-api",
                        "name": "Null API",
                        "type": "chat",
                        "capabilities": {"tools": {"supported": true}},
                        "api": {"chat-completions": null}
                    },
                    {
                        "id": "false-api",
                        "name": "False API",
                        "type": "chat",
                        "capabilities": {"tools": {"supported": true}},
                        "api": {"chat-completions": false}
                    },
                    {
                        "id": "video-gen",
                        "name": "Video",
                        "type": "video",
                        "api": {"videos": {}}
                    }
                ]}),
            ),
        )])
        .await;
        match ProviderCatalog::with_base_override(&opencode.base_url)
            .probe(Provider::OpenCode, Some("sk-oc-123456"), None) // gitleaks:allow (fake test value)
            .await
        {
            ProbeOutcome::Connected(models) => {
                assert_eq!(models.len(), 1);
                assert_eq!(models[0].id, "big-pickle");
                assert_eq!(models[0].label, "Big Pickle");
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        // GeminiApi: connect maps 400 API_KEY_INVALID -> AuthRejected, 200 -> 3 tiers;
        // probe returns 3 tiers with zero HTTP hits.
        let gemini_bad = TestServer::start(vec![(
            "/v1/models",
            json_reply(
                "400 Bad Request",
                &json!({"error": {"status": "API_KEY_INVALID"}}),
            ),
        )])
        .await;
        let err = ProviderCatalog::with_base_override(&gemini_bad.base_url)
            .validate_and_connect(ConnectRequest {
                provider: Provider::GeminiApi,
                new_key: Some("AIza-bad-key"), // gitleaks:allow (fake test value)
                existing_key: None,
                new_base_url: None,
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            })
            .await
            .unwrap_err();
        assert_eq!(err, CatalogError::AuthRejected);

        let gemini_ok =
            TestServer::start(vec![("/v1/models", json_reply("200 OK", &json!({})))]).await;
        let gemini_cat = ProviderCatalog::with_base_override(&gemini_ok.base_url);
        let connected = gemini_cat
            .validate_and_connect(ConnectRequest {
                provider: Provider::GeminiApi,
                new_key: Some("AIza-good-key"), // gitleaks:allow (fake test value)
                existing_key: None,
                new_base_url: None,
                previous_base_url: None,
                clear_key: false,
                clear_base_url: false,
            })
            .await
            .unwrap();
        assert_eq!(connected.models.len(), 3);
        assert_eq!(gemini_ok.hit_count("/v1/models"), 1);

        let probed = gemini_cat
            .probe(Provider::GeminiApi, Some("AIza-good-key"), None) // gitleaks:allow (fake test value)
            .await;
        assert!(matches!(probed, ProbeOutcome::Connected(m) if m.len() == 3));
        assert_eq!(gemini_ok.hit_count("/v1/models"), 1);

        // Redirect 302 is not followed and surfaces as BadResponse.
        let target = TestServer::start(vec![(
            "/v1/models",
            json_reply("200 OK", &json!({"data": [{"id": "secret"}]})),
        )])
        .await;
        let redir = TestServer::start(vec![(
            "/v1/models",
            (
                "302 Found".to_owned(),
                format!("Location: {}/models\r\n", target.base_url),
                String::new(),
            ),
        )])
        .await;
        let outcome = ProviderCatalog::new()
            .probe(Provider::Compatible, None, Some(&redir.base_url))
            .await;
        assert!(
            matches!(outcome, ProbeOutcome::BadResponse(_)),
            "{outcome:?}"
        );
        assert_eq!(target.hit_count("/v1/models"), 0);

        // 403 -> AccessDenied, 401 -> AuthRejected, empty `{}` -> BadResponse.
        let forbidden = TestServer::start(vec![(
            "/v1/models",
            json_reply("403 Forbidden", &json!({"error": "forbidden"})),
        )])
        .await;
        assert_eq!(
            ProviderCatalog::new()
                .probe(Provider::Compatible, Some("k"), Some(&forbidden.base_url))
                .await,
            ProbeOutcome::AccessDenied
        );

        let unauth = TestServer::start(vec![(
            "/v1/models",
            json_reply("401 Unauthorized", &json!({"error": "invalid"})),
        )])
        .await;
        assert_eq!(
            ProviderCatalog::new()
                .probe(Provider::Compatible, Some("k"), Some(&unauth.base_url))
                .await,
            ProbeOutcome::AuthRejected
        );

        let empty = TestServer::start(vec![("/v1/models", json_reply("200 OK", &json!({})))]).await;
        let outcome = ProviderCatalog::new()
            .probe(Provider::Compatible, None, Some(&empty.base_url))
            .await;
        assert!(
            matches!(outcome, ProbeOutcome::BadResponse(_)),
            "{outcome:?}"
        );
    }

    #[tokio::test]
    async fn nvidia_nim_filters_non_chat_models() {
        let server = TestServer::start(vec![(
            "/v1/models",
            json_reply(
                "200 OK",
                &json!({
                    "data": [
                        {"id": "nvidia/nemotron-3.5-lightning-30b-a3b"},
                        {"id": "moonshotai/kimi-k3.1-pro"},
                        {"id": "nvidia/embed-qa-4"},
                        {"id": "nvidia/llama-3.2-nemoretriever-1b-vlm-embed-v1"},
                        {"id": "nvidia/nvclip"},
                        {"id": "nvidia/llama-3.1-nemoguard-8b-topic-control"},
                        {"id": "nvidia/llama-3.1-nemotron-safety-guard-8b-v3"},
                        {"id": "nvidia/ai-synthetic-video-detector"},
                        {"id": "fastino/gliner2-pii"},
                        {"id": "nvidia/riva-translate-4b-instruct-v2"},
                        {"id": "nvidia/rerank-qa-4"}
                    ]
                }),
            ),
        )])
        .await;
        let catalog = ProviderCatalog {
            base_override: Some(server.base_url.clone()),
        };
        let ProbeOutcome::Connected(models) = catalog
            .probe(Provider::NvidiaNim, Some("nvapi-test"), None)
            .await
        // gitleaks:allow (fake test value)
        else {
            panic!("expected Connected outcome");
        };
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "nvidia/nemotron-3.5-lightning-30b-a3b",
                "moonshotai/kimi-k3.1-pro"
            ]
        );
    }

    #[tokio::test]
    async fn test_endpoint_verifies_chat_route_and_catches_401() {
        let models_ok = json_reply("200 OK", &json!({"data": [{"id": "demo-chat"}]}));
        let unauth_server = TestServer::start(vec![
            ("/v1/models", models_ok.clone()),
            (
                "/v1/chat/completions",
                json_reply("401 Unauthorized", &json!({"error": "Unauthorized access"})),
            ),
        ])
        .await;
        let res = ProviderCatalog::new()
            .test_endpoint(
                Provider::Compatible,
                None,
                Some(&unauth_server.base_url),
                None,
            )
            .await;
        assert!(!res.ok, "{res:?}");
        assert!(res.detail.contains("401"), "{res:?}");
        assert_eq!(res.tested_model.as_deref(), Some("demo-chat"));

        let ok_server = TestServer::start(vec![
            ("/v1/models", models_ok),
            (
                "/v1/chat/completions",
                (
                    "200 OK".to_owned(),
                    "Content-Type: text/event-stream\r\n".to_owned(),
                    "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"}}]}\n\ndata: [DONE]\n\n"
                        .to_owned(),
                ),
            ),
        ])
        .await;
        let res = ProviderCatalog::new()
            .test_endpoint(
                Provider::Compatible,
                Some("sk-test"), // gitleaks:allow (fake test value)
                Some(&ok_server.base_url),
                Some("demo-chat"),
            )
            .await;
        assert!(res.ok, "{res:?}");
        assert_eq!(res.tested_model.as_deref(), Some("demo-chat"));
        assert_eq!(res.model_count, 1);
    }
}
