use crate::types::{
    Message, ModelRequest, Role, SystemSteering, ThinkingLevel, ToolDescriptor, ToolSchema,
};
use chrono::{DateTime, Utc};
use saydo_core::{ElementTier, ModelChoice};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Minimum prefix threshold for Gemini 4 implicit KV caching.
pub const GEMINI4_MIN_CACHE_PREFIX_TOKENS: u64 = 4_096;
/// Minimum incremental delta tokens recommended for optimal implicit cache continuation.
pub const GEMINI4_MIN_DELTA_TOKENS: u64 = 2_050;
/// Skill pinned first in the eager `lean@1` kernel so cache guidance survives trimming.
const PINNED_LEAN_SKILL: &str = "gemini-4-cache";
/// Maximum skills eagerly loaded into `PrefixFrame` under `lean@1`.
pub const LEAN_MAX_EAGER_SKILLS: usize = 3;
/// Blocking token ceiling for `PrefixFrame` under `lean@1`.
pub const LEAN_TOKEN_BUDGET: u64 = 8_000;

/// Controls whether all eligible skills enter `PrefixFrame` or a budgeted eager kernel is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ContextProfile {
    /// Include every eligible skill in `PrefixFrame` (default, unchanged behavior).
    #[default]
    #[serde(rename = "full")]
    Full,
    /// `lean@1`: load at most 3 eager skills under a blocking 8,000-token prefix budget;
    /// remaining skills are routed on demand via keyword triggers.
    #[serde(rename = "lean@1")]
    Lean,
}

/// Keyword trigger rule mapping prompt terms to a deferred skill slug (from `skill-triggers.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillTriggerRule {
    /// Skill name to suggest loading on demand.
    pub skill: String,
    /// Case-insensitive substrings that activate this skill when present in a prompt.
    pub keywords: Vec<String>,
}

/// Telemetry emitted by `PrefixFrame::new_with_profile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextProfileReport {
    pub profile: ContextProfile,
    pub eager_skills: Vec<String>,
    pub deferred_skills: Vec<String>,
    pub estimated_prefix_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_tokens: Option<u64>,
    pub budget_exceeded: bool,
}

/// Matches a user prompt against trigger rules and returns sorted, deduplicated skill names
/// that are currently in `deferred_skills`.
#[must_use]
pub fn route_deferred_skills(
    prompt: &str,
    rules: &[SkillTriggerRule],
    deferred_skills: &[String],
) -> Vec<String> {
    if rules.is_empty() || deferred_skills.is_empty() {
        return Vec::new();
    }
    let prompt_lower = prompt.to_lowercase();
    let mut matched: Vec<String> = rules
        .iter()
        .filter(|rule| deferred_skills.iter().any(|d| d == &rule.skill))
        .filter(|rule| {
            rule.keywords.iter().any(|kw| {
                let needle = kw.trim().to_lowercase();
                !needle.is_empty() && prompt_lower.contains(&needle)
            })
        })
        .map(|rule| rule.skill.clone())
        .collect();
    matched.sort();
    matched.dedup();
    matched
}

/// Immutable leading prompt frame shared across turns and forked parallel workers.
/// Serialized in canonical sorted order so its SHA-256 `prefix_fingerprint` never drifts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefixFrame {
    /// Core constitutional rules and role contract.
    pub constitution: String,
    /// Sorted list of `(skill_name, summary)` digests loaded in the Cell.
    pub skills_digest: Vec<(String, String)>,
    /// Sorted Stage-1 compact tool descriptors.
    pub compact_tool_catalog: Vec<ToolDescriptor>,
    /// Deterministic SHA-256 hex digest of the canonical prefix content.
    pub fingerprint: String,
}

impl PrefixFrame {
    /// Builds a canonically sorted, fingerprinted `PrefixFrame`.
    #[must_use]
    pub fn new(
        constitution: impl Into<String>,
        skills_digest: Vec<(String, String)>,
        compact_tool_catalog: Vec<ToolDescriptor>,
    ) -> Self {
        Self::new_with_profile(
            constitution,
            skills_digest,
            compact_tool_catalog,
            ContextProfile::Full,
        )
        .0
    }

    /// Builds a canonically sorted, fingerprinted `PrefixFrame` under `profile`, returning
    /// which skills stayed eager vs. were deferred to meet `lean@1` caps and token budget.
    #[must_use]
    pub fn new_with_profile(
        constitution: impl Into<String>,
        mut skills_digest: Vec<(String, String)>,
        mut compact_tool_catalog: Vec<ToolDescriptor>,
        profile: ContextProfile,
    ) -> (Self, ContextProfileReport) {
        let constitution_str = constitution.into();
        skills_digest.sort();
        compact_tool_catalog.sort();

        let (mut eager_kept, mut deferred, budget_tokens) = match profile {
            ContextProfile::Full => (skills_digest, Vec::new(), None),
            ContextProfile::Lean => {
                // Keep `PINNED_LEAN_SKILL` first during budget trimming, then sort canonically.
                skills_digest.sort_by(|a, b| {
                    let a_unpinned = a.0 != PINNED_LEAN_SKILL;
                    let b_unpinned = b.0 != PINNED_LEAN_SKILL;
                    a_unpinned.cmp(&b_unpinned).then_with(|| a.cmp(b))
                });
                let split = skills_digest.len().min(LEAN_MAX_EAGER_SKILLS);
                let rest = skills_digest.split_off(split);
                let deferred_names = rest.into_iter().map(|(name, _)| name).collect();
                (skills_digest, deferred_names, Some(LEAN_TOKEN_BUDGET))
            }
        };

        if let Some(budget) = budget_tokens {
            // Blocking token budget: demote trailing (lowest-priority unpinned) eager skills first.
            while !eager_kept.is_empty()
                && estimate_tokens(&render_canonical_prefix(
                    &constitution_str,
                    &eager_kept,
                    &compact_tool_catalog,
                )) > budget
            {
                if let Some((name, _)) = eager_kept.pop() {
                    deferred.push(name);
                }
            }
            eager_kept.sort();
        }
        let canonical_text =
            render_canonical_prefix(&constitution_str, &eager_kept, &compact_tool_catalog);
        let estimated_prefix_tokens = estimate_tokens(&canonical_text);
        deferred.sort();
        let budget_exceeded = budget_tokens.is_some_and(|b| estimated_prefix_tokens > b);
        let fingerprint = sha256_hex(canonical_text.as_bytes());
        let report = ContextProfileReport {
            profile,
            eager_skills: eager_kept.iter().map(|(name, _)| name.clone()).collect(),
            deferred_skills: deferred,
            estimated_prefix_tokens,
            budget_tokens,
            budget_exceeded,
        };

        (
            Self {
                constitution: constitution_str,
                skills_digest: eager_kept,
                compact_tool_catalog,
                fingerprint,
            },
            report,
        )
    }

    /// Renders the exact deterministic system prompt string hashed by `fingerprint`.
    #[must_use]
    pub fn render_system_prefix(&self) -> String {
        render_canonical_prefix(
            &self.constitution,
            &self.skills_digest,
            &self.compact_tool_catalog,
        )
    }
}

fn render_canonical_prefix(
    constitution: &str,
    skills_digest: &[(String, String)],
    compact_tool_catalog: &[ToolDescriptor],
) -> String {
    let mut out = String::new();
    out.push_str("[SAYDO_CONSTITUTION]\n");
    out.push_str(constitution.trim());
    out.push_str("\n\n[SKILLS_CATALOG]\n");
    if skills_digest.is_empty() {
        out.push_str("(none)\n");
    } else {
        for (name, summary) in skills_digest {
            out.push_str("- ");
            out.push_str(name);
            out.push_str(": ");
            out.push_str(summary);
            out.push('\n');
        }
    }
    out.push_str("\n[TOOLS_STAGE1_INDEX]\n");
    for tool in compact_tool_catalog {
        out.push_str("- ");
        out.push_str(&tool.name);
        out.push_str(" (actions: ");
        out.push_str(&tool.actions.join(", "));
        out.push_str("): ");
        out.push_str(&tool.summary);
        out.push('\n');
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Volatile per-turn telemetry placed strictly in the trailing message suffix
/// so timestamps and changing budgets never invalidate the leading KV cache.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VolatileSuffix {
    /// Current wall-clock timestamp.
    pub timestamp: DateTime<Utc>,
    /// Remaining budget in USD.
    pub budget_remaining_usd: f64,
    /// Active Gemini 4 Element Tier.
    pub active_tier: ElementTier,
}

/// Cache-physics advisory emitted by `PrefixCompiler`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheAdvisory {
    /// Estimated token count of the immutable prefix (`~chars/4`).
    pub estimated_prefix_tokens: u64,
    /// Estimated token count of the latest turn delta.
    pub estimated_delta_tokens: u64,
    /// Whether the prefix crosses Gemini 4's 4,096-token implicit cache threshold.
    pub prefix_meets_threshold: bool,
    /// Human-readable advisory note.
    pub note: String,
}

/// Output of `PrefixCompiler::compile`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledPrompt {
    /// Fingerprint of the immutable `PrefixFrame`.
    pub prefix_fingerprint: String,
    /// Cache-physics telemetry for logging and optimization.
    pub cache_advisory: CacheAdvisory,
    /// Ready-to-send `ModelRequest`.
    pub request: ModelRequest,
}

/// Compiles prompts according to Gemini 4 Cache Physics:
/// `PrefixFrame (immutable)` + `Turns` + `Append-Only SystemSteering` + `VolatileSuffix (tail)`.
#[derive(Debug, Clone)]
pub struct PrefixCompiler {
    frame: PrefixFrame,
}

impl PrefixCompiler {
    /// Creates a compiler bound to an immutable `PrefixFrame`.
    #[must_use]
    pub fn new(frame: PrefixFrame) -> Self {
        Self { frame }
    }

    /// Exposes the immutable `PrefixFrame`.
    #[must_use]
    pub fn frame(&self) -> &PrefixFrame {
        &self.frame
    }

    /// Compiles a turn without ever mutating `PrefixFrame` or `prefix_fingerprint`.
    #[must_use]
    pub fn compile(
        &self,
        tier: ElementTier,
        thinking_level: ThinkingLevel,
        turns: &[Message],
        steering: &[SystemSteering],
        hydrated_tools: Vec<ToolSchema>,
        volatile: &VolatileSuffix,
    ) -> CompiledPrompt {
        let system_prefix = self.frame.render_system_prefix();
        let mut messages = Vec::with_capacity(turns.len() + steering.len() + 1);
        messages.extend(turns.iter().cloned());

        for steer in steering {
            messages.push(Message::text(
                Role::User,
                format!(
                    "[SYSTEM_STEERING reason={}] {}",
                    steer.reason, steer.directive
                ),
            ));
        }

        messages.push(Message::text(
            Role::User,
            format!(
                "[RUNTIME_TAIL tier={} budget_remaining_usd={:.4} timestamp={}]",
                volatile.active_tier,
                volatile.budget_remaining_usd,
                volatile.timestamp.to_rfc3339()
            ),
        ));

        let estimated_prefix_tokens = estimate_tokens(&system_prefix);
        let delta_chars: usize = messages.last().map_or(0, |m| m.text.len())
            + steering.iter().map(|s| s.directive.len()).sum::<usize>();
        let estimated_delta_tokens = (delta_chars as u64).div_ceil(4);
        let prefix_meets_threshold = estimated_prefix_tokens >= GEMINI4_MIN_CACHE_PREFIX_TOKENS;

        let note = if !prefix_meets_threshold {
            format!(
                "Prefix ~{estimated_prefix_tokens} tok (< {GEMINI4_MIN_CACHE_PREFIX_TOKENS}); implicit caching activates once prefix + early turns cross 4096 tok."
            )
        } else if estimated_delta_tokens < GEMINI4_MIN_DELTA_TOKENS {
            format!(
                "Prefix pinned ({estimated_prefix_tokens} tok); trailing delta ~{estimated_delta_tokens} tok (< {GEMINI4_MIN_DELTA_TOKENS} soft floor)."
            )
        } else {
            format!(
                "Optimal cache alignment: prefix {estimated_prefix_tokens} tok, delta {estimated_delta_tokens} tok."
            )
        };

        CompiledPrompt {
            prefix_fingerprint: self.frame.fingerprint.clone(),
            cache_advisory: CacheAdvisory {
                estimated_prefix_tokens,
                estimated_delta_tokens,
                prefix_meets_threshold,
                note,
            },
            request: ModelRequest {
                tier,
                thinking_level,
                system_prefix,
                prefix_fingerprint: self.frame.fingerprint.clone(),
                messages,
                hydrated_tools,
                tools_disabled: false,
                choice: ModelChoice::default(),
            },
        }
    }
}

fn estimate_tokens(text: &str) -> u64 {
    (text.len() as u64).div_ceil(4)
}

/// Result of checking a request's leading prefix against the previous turn in a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixDrift {
    /// Fingerprint of the current request's leading prefix (`system` + `tools`).
    pub fingerprint: String,
    /// Previous fingerprint when the session had a prior turn with a different prefix.
    pub drifted_from: Option<String>,
}

/// Tracks per-session leading prefix fingerprints to flag silent KV-cache busts.
// ponytail: single Mutex map; fine for local proxy sessions, bound/evict if long-running with many IDs.
#[derive(Debug, Default)]
pub struct PrefixDriftGuard {
    last: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl PrefixDriftGuard {
    /// Creates an empty drift tracker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Computes a deterministic SHA-256 fingerprint for `prefix_bytes` and reports drift
    /// if `session` previously sent a different leading prefix.
    pub fn check(&self, session: &str, prefix_bytes: &[u8]) -> PrefixDrift {
        let fingerprint = sha256_hex(prefix_bytes);
        let mut map = self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let drifted_from = map
            .insert(session.to_owned(), fingerprint.clone())
            .filter(|prev| prev != &fingerprint);
        PrefixDrift {
            fingerprint,
            drifted_from,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_fingerprint_remains_identical_across_turns_steering_and_volatile_suffix() {
        let frame = PrefixFrame::new(
            "You are Saydo.",
            vec![
                ("zeta".to_owned(), "last".to_owned()),
                ("alpha".to_owned(), "first".to_owned()),
            ],
            vec![ToolDescriptor {
                name: "fs".to_owned(),
                summary: "Jailed filesystem".to_owned(),
                actions: vec!["read".to_owned(), "write".to_owned()],
            }],
        );
        let compiler = PrefixCompiler::new(frame.clone());

        let turn1 = compiler.compile(
            ElementTier::Hydrogen,
            ThinkingLevel::Medium,
            &[Message::text(Role::User, "Hello")],
            &[],
            Vec::new(),
            &VolatileSuffix {
                timestamp: Utc::now(),
                budget_remaining_usd: 2.0,
                active_tier: ElementTier::Hydrogen,
            },
        );

        let turn2 = compiler.compile(
            ElementTier::Neon,
            ThinkingLevel::High,
            &[
                Message::text(Role::User, "Hello"),
                Message::text(Role::Model, "Inspecting..."),
            ],
            &[SystemSteering {
                reason: "tier_escalation".to_owned(),
                directive: "Switch to deep root-cause analysis.".to_owned(),
            }],
            Vec::new(),
            &VolatileSuffix {
                timestamp: Utc::now(),
                budget_remaining_usd: 1.42,
                active_tier: ElementTier::Neon,
            },
        );

        assert_eq!(turn1.prefix_fingerprint, frame.fingerprint);
        assert_eq!(turn2.prefix_fingerprint, turn1.prefix_fingerprint);
        assert_eq!(turn1.request.system_prefix, turn2.request.system_prefix);
        assert!(
            turn2
                .request
                .messages
                .iter()
                .any(|m| m.text.contains("SYSTEM_STEERING"))
        );
    }

    #[test]
    fn prefix_drift_guard_detects_changed_leading_prefix_per_session() {
        let guard = PrefixDriftGuard::new();
        let a1 = guard.check("s1", br#"{"system":"stable"}"#);
        let a2 = guard.check("s1", br#"{"system":"stable"}"#);
        let b1 = guard.check("s2", br#"{"system":"other"}"#);
        let a3 = guard.check("s1", br#"{"system":"stable 2026-12-22"}"#);

        assert_eq!(a1.drifted_from, None);
        assert_eq!(a2.drifted_from, None);
        assert_eq!(a2.fingerprint, a1.fingerprint);
        assert_eq!(b1.drifted_from, None);
        assert_eq!(a3.drifted_from, Some(a1.fingerprint));
    }

    #[test]
    fn lean_profile_caps_eager_kernel_enforces_budget_and_routes_deferred_skills() {
        let skills = vec![
            ("alpha".to_owned(), "First skill".to_owned()),
            ("beta".to_owned(), "Second skill".to_owned()),
            ("gamma".to_owned(), "Third skill".to_owned()),
            ("gemini-4-cache".to_owned(), "Cache hygiene".to_owned()),
            ("rust-testing".to_owned(), "Cargo test guide".to_owned()),
        ];

        let (full_frame, full_report) = PrefixFrame::new_with_profile(
            "Rules.",
            skills.clone(),
            Vec::new(),
            ContextProfile::Full,
        );
        assert_eq!(full_frame.skills_digest.len(), 5);
        assert!(full_report.deferred_skills.is_empty());
        assert_eq!(full_report.budget_tokens, None);

        let (lean_frame, lean_report) =
            PrefixFrame::new_with_profile("Rules.", skills, Vec::new(), ContextProfile::Lean);
        assert_eq!(lean_frame.skills_digest.len(), LEAN_MAX_EAGER_SKILLS);
        assert!(
            lean_report
                .eager_skills
                .contains(&"gemini-4-cache".to_owned())
        );
        assert_eq!(lean_report.deferred_skills, vec!["gamma", "rust-testing"]);
        assert_eq!(lean_report.budget_tokens, Some(LEAN_TOKEN_BUDGET));
        assert!(!lean_report.budget_exceeded);

        let rules = vec![
            SkillTriggerRule {
                skill: "rust-testing".to_owned(),
                keywords: vec!["cargo".to_owned(), "clippy".to_owned()],
            },
            SkillTriggerRule {
                skill: "alpha".to_owned(),
                keywords: vec!["alpha".to_owned()],
            },
        ];
        // Already-eager `alpha` is not routed; deferred `rust-testing` matches `Cargo`.
        assert_eq!(
            route_deferred_skills(
                "Run Cargo checks for alpha",
                &rules,
                &lean_report.deferred_skills
            ),
            vec!["rust-testing"]
        );

        // Blocking budget demotes oversized skill descriptions out of the eager kernel.
        let huge = "x".repeat((LEAN_TOKEN_BUDGET as usize) * 4);
        let (trimmed, trimmed_report) = PrefixFrame::new_with_profile(
            "Small rules.",
            vec![("huge-skill".to_owned(), huge)],
            Vec::new(),
            ContextProfile::Lean,
        );
        assert!(trimmed.skills_digest.is_empty());
        assert_eq!(trimmed_report.deferred_skills, vec!["huge-skill"]);
        assert!(!trimmed_report.budget_exceeded);

        // Pinned `gemini-4-cache` must survive trimming when an earlier-sorting skill is oversized.
        let oversized = "x".repeat((LEAN_TOKEN_BUDGET as usize) * 4);
        let (pin_frame, pin_report) = PrefixFrame::new_with_profile(
            "Small rules.",
            vec![
                ("alpha".to_owned(), "Keep me too.".to_owned()),
                ("beta".to_owned(), oversized),
                (PINNED_LEAN_SKILL.to_owned(), "Cache hygiene".to_owned()),
            ],
            Vec::new(),
            ContextProfile::Lean,
        );
        assert_eq!(pin_report.eager_skills, vec!["alpha", PINNED_LEAN_SKILL]);
        assert_eq!(pin_report.deferred_skills, vec!["beta"]);
        assert!(!pin_report.budget_exceeded);
        assert_eq!(
            pin_frame
                .skills_digest
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", PINNED_LEAN_SKILL]
        );
    }
}
