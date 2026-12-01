use std::fmt::{Display, Formatter};

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

/// Supported local usage sources that `llmusage` can ingest.
#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash, ValueEnum,
)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// OpenAI Codex local rollout/session artifacts.
    Codex,
    /// Claude Code local project JSONL artifacts.
    Claude,
    /// OpenCode local SQLite usage database.
    Opencode,
    /// Google Antigravity usage source: hook-era history plus the CLI
    /// `conversations/*.db` passive parser.
    Antigravity,
    /// Google Antigravity IDE local `conversations/*.db` artifacts.
    #[value(name = "antigravity_ide")]
    AntigravityIde,
    /// Google Antigravity App local `conversations/*.db` artifacts.
    #[value(name = "antigravity_app")]
    AntigravityApp,
    /// Kimi Code local `wire.jsonl` session artifacts.
    #[value(name = "kimi_code")]
    KimiCode,
    /// Pi local agent session JSONL artifacts.
    #[value(name = "pi")]
    Pi,
    /// Oh My Pi local agent session JSONL artifacts.
    #[value(name = "omp")]
    Omp,
    /// Cindy local Pi-format session JSONL under the official app profile.
    #[value(name = "cindy")]
    Cindy,
    /// Grok Build local session sidecars.
    #[value(name = "grok")]
    Grok,
    /// Z.ai ZCode CLI local SQLite `model_usage` database.
    #[value(name = "zcode")]
    Zcode,
    /// DeepSeek Harness (dsh) local `session.jsonl.zstd` artifacts.
    #[value(name = "deepseek_harness")]
    DeepseekHarness,
}

impl SourceKind {
    /// Returns the stable lowercase identifier stored in SQLite and JSON payloads.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Opencode => "opencode",
            Self::Antigravity => "antigravity",
            Self::AntigravityIde => "antigravity_ide",
            Self::AntigravityApp => "antigravity_app",
            Self::KimiCode => "kimi_code",
            Self::Pi => "pi",
            Self::Omp => "omp",
            Self::Cindy => "cindy",
            Self::Grok => "grok",
            Self::Zcode => "zcode",
            Self::DeepseekHarness => "deepseek_harness",
        }
    }

    pub(crate) const fn is_antigravity(self) -> bool {
        matches!(
            self,
            Self::Antigravity | Self::AntigravityIde | Self::AntigravityApp
        )
    }

    /// Parses the lowercase identifier produced by [`Self::as_str`].
    pub fn parse_id(value: &str) -> Option<Self> {
        crate::domain::source_descriptor::parse_source_id(value)
    }
}

impl Display for SourceKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub(crate) const MAX_PARSE_ISSUE_SAMPLES: usize = 8;
pub(crate) const MAX_PATH_HASH_CHARS: usize = 128;
pub(crate) const MAX_PARSE_ISSUE_REASON_CHARS: usize = 64;

/// Classification for a bounded, privacy-safe parse issue.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ParseIssueKind {
    Malformed,
    Oversized,
    Skipped,
    AccountingAnomaly,
}

impl ParseIssueKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::Oversized => "oversized",
            Self::Skipped => "skipped",
            Self::AccountingAnomaly => "accounting_anomaly",
        }
    }
}

impl Display for ParseIssueKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Bounded diagnostic sample that never contains raw source content or paths.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParseIssueSample {
    pub source: SourceKind,
    pub path_hash: String,
    pub offset: u64,
    pub kind: ParseIssueKind,
    /// Closed-set short code such as `zcode_unfinished:error:invalid_request`.
    /// Empty when the sample is located only by kind and offset.
    #[serde(default)]
    pub reason: String,
}

impl ParseIssueSample {
    /// Privacy-safe CLI sample line: kind, optional reason, JSONL byte offset
    /// or ZCode timestamp, and optional basename. Never includes `path_hash`,
    /// OpenCode row ids, or record text.
    pub fn cli_line(&self, basename: Option<&str>) -> String {
        let mut line = self.kind.to_string();
        if !self.reason.is_empty() {
            line.push(' ');
            line.push_str(&sanitize_parse_issue_reason(&self.reason));
        }
        if self.offset > 0 && self.source != SourceKind::Opencode {
            line.push_str(if self.source == SourceKind::Zcode {
                " timestamp_ms="
            } else {
                " @"
            });
            line.push_str(&self.offset.to_string());
        }
        if let Some(name) = basename.filter(|name| !name.is_empty()) {
            line.push(' ');
            let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
            line.extend(name.chars().filter(|ch| !ch.is_control()).take(255));
        } else {
            line.push_str(" [location unavailable]");
        }
        line
    }
}

fn sanitize_parse_issue_reason(reason: &str) -> String {
    reason
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | ':' | '-'))
        .take(MAX_PARSE_ISSUE_REASON_CHARS)
        .collect()
}

/// Aggregate parse-issue diagnostics for one source sync.
///
/// `total()` is the fault count (malformed + oversized). Skipped rows and
/// accounting anomalies are informational and must not be treated as parse
/// failures.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParseIssues {
    pub malformed_lines: u64,
    pub oversized_lines: u64,
    #[serde(default)]
    pub skipped_lines: u64,
    #[serde(default)]
    pub accounting_anomaly_lines: u64,
    pub samples: Vec<ParseIssueSample>,
}

impl ParseIssues {
    pub fn total(&self) -> u64 {
        self.malformed_lines.saturating_add(self.oversized_lines)
    }

    pub fn informational_total(&self) -> u64 {
        self.skipped_lines
            .saturating_add(self.accounting_anomaly_lines)
    }

    #[cfg(test)]
    pub(crate) fn sample_summary(&self) -> String {
        let total = self.total().saturating_add(self.informational_total());
        let shown = self.samples.len().min(MAX_PARSE_ISSUE_SAMPLES);
        format!(
            "samples: {shown}/{total}; {} not shown",
            total.saturating_sub(shown as u64)
        )
    }

    pub fn class_counts(&self) -> [(&'static str, u64); 4] {
        [
            ("malformed", self.malformed_lines),
            ("oversized", self.oversized_lines),
            ("skipped", self.skipped_lines),
            ("accounting", self.accounting_anomaly_lines),
        ]
    }

    pub fn summary_text(&self) -> Option<String> {
        let text = self
            .class_counts()
            .into_iter()
            .filter(|(_, count)| *count > 0)
            .map(|(label, count)| format!("{label}={count}"))
            .collect::<Vec<_>>()
            .join(" ");
        (!text.is_empty()).then_some(text)
    }

    pub fn merge(&mut self, other: Self) {
        self.malformed_lines = self.malformed_lines.saturating_add(other.malformed_lines);
        self.oversized_lines = self.oversized_lines.saturating_add(other.oversized_lines);
        self.skipped_lines = self.skipped_lines.saturating_add(other.skipped_lines);
        self.accounting_anomaly_lines = self
            .accounting_anomaly_lines
            .saturating_add(other.accounting_anomaly_lines);
        let remaining = MAX_PARSE_ISSUE_SAMPLES.saturating_sub(self.samples.len());
        self.samples
            .extend(other.samples.into_iter().take(remaining));
    }

    pub(crate) fn record(
        &mut self,
        source: SourceKind,
        path_hash: &str,
        offset: u64,
        kind: ParseIssueKind,
        reason: &str,
    ) {
        match kind {
            ParseIssueKind::Malformed => {
                self.malformed_lines = self.malformed_lines.saturating_add(1);
            }
            ParseIssueKind::Oversized => {
                self.oversized_lines = self.oversized_lines.saturating_add(1);
            }
            ParseIssueKind::Skipped => {
                self.skipped_lines = self.skipped_lines.saturating_add(1);
            }
            ParseIssueKind::AccountingAnomaly => {
                self.accounting_anomaly_lines = self.accounting_anomaly_lines.saturating_add(1);
            }
        }
        if self.samples.len() < MAX_PARSE_ISSUE_SAMPLES {
            // One broken conversation can share a reason with many others.
            // Keep the full counters and leave room for different native faults.
            if source.is_antigravity()
                && self.samples.iter().any(|sample| {
                    sample.source == source && sample.kind == kind && sample.reason == reason
                })
            {
                return;
            }
            self.samples.push(ParseIssueSample {
                source,
                path_hash: path_hash.chars().take(MAX_PATH_HASH_CHARS).collect(),
                offset,
                kind,
                reason: sanitize_parse_issue_reason(reason),
            });
        }
    }
}

/// Token counters stored on usage events and aggregated buckets.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageTokens {
    /// Non-cached prompt/input tokens.
    #[serde(default)]
    pub input_tokens: i64,
    /// Cache-read prompt tokens, formerly persisted as `cached_input_tokens`.
    #[serde(default, alias = "cached_input_tokens")]
    pub cache_read_tokens: i64,
    /// Cache-creation prompt tokens. Non-Anthropic sources normally keep this at 0.
    #[serde(default)]
    pub cache_creation_tokens: i64,
    /// Output/completion tokens excluding reasoning-only fields.
    #[serde(default)]
    pub output_tokens: i64,
    /// Extra reasoning tokens reported separately by providers that expose them.
    #[serde(default)]
    pub reasoning_output_tokens: i64,
    /// Total tokens for the event or bucket after source-specific normalization.
    #[serde(default)]
    pub total_tokens: i64,
}

/// Token and estimated-cost totals of the events a sync run newly wrote.
///
/// Accumulated in the writer only for rows that `INSERT OR IGNORE` actually
/// inserted, using the same `cost_with_cache_usd` the reports read. Cost is
/// kept in integer micro-USD so the stats stay `Eq` and sum without drift.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct InsertedUsage {
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub cache_read_tokens: i64,
    #[serde(default)]
    pub cache_creation_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub reasoning_output_tokens: i64,
    #[serde(default)]
    pub total_tokens: i64,
    /// Estimated `cost_with_cache_usd` in micro-USD.
    #[serde(default)]
    pub cost_micro_usd: i64,
    /// Inserted events the pricing catalog could not price.
    #[serde(default)]
    pub unpriced_events: u64,
}

impl InsertedUsage {
    /// Adds one inserted event.
    pub fn add_event(&mut self, tokens: &UsageTokens, cost_usd: f64, unpriced: bool) {
        self.input_tokens = self.input_tokens.saturating_add(tokens.input_tokens);
        self.cache_read_tokens = self
            .cache_read_tokens
            .saturating_add(tokens.cache_read_tokens);
        self.cache_creation_tokens = self
            .cache_creation_tokens
            .saturating_add(tokens.cache_creation_tokens);
        self.output_tokens = self.output_tokens.saturating_add(tokens.output_tokens);
        self.reasoning_output_tokens = self
            .reasoning_output_tokens
            .saturating_add(tokens.reasoning_output_tokens);
        self.total_tokens = self.total_tokens.saturating_add(tokens.total_tokens);
        if cost_usd.is_finite() && cost_usd > 0.0 {
            self.cost_micro_usd = self
                .cost_micro_usd
                .saturating_add((cost_usd * 1_000_000.0).round() as i64);
        }
        if unpriced {
            self.unpriced_events = self.unpriced_events.saturating_add(1);
        }
    }

    /// Adds another total, e.g. one shard commit into a source's run total.
    pub fn absorb(&mut self, other: InsertedUsage) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.cache_read_tokens = self
            .cache_read_tokens
            .saturating_add(other.cache_read_tokens);
        self.cache_creation_tokens = self
            .cache_creation_tokens
            .saturating_add(other.cache_creation_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.reasoning_output_tokens = self
            .reasoning_output_tokens
            .saturating_add(other.reasoning_output_tokens);
        self.total_tokens = self.total_tokens.saturating_add(other.total_tokens);
        self.cost_micro_usd = self.cost_micro_usd.saturating_add(other.cost_micro_usd);
        self.unpriced_events = self.unpriced_events.saturating_add(other.unpriced_events);
    }

    pub fn cost_usd(&self) -> f64 {
        self.cost_micro_usd as f64 / 1_000_000.0
    }
}

/// Optional conversation/session metadata attached to one normalized usage event.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionInfo {
    /// Stable session identifier from the source when available.
    pub session_id: String,
    /// Optional human-readable label, usually a transcript/file stem.
    pub session_label: Option<String>,
    /// Privacy-preserving hash of the source transcript or local DB session path.
    pub source_path_hash: Option<String>,
}

/// Stable, privacy-preserving project dimension values derived from a local path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectInfo {
    /// Hash key used as the durable project identifier in SQLite tables.
    pub project_hash: String,
    /// Human-readable project label shown in dashboards and exports.
    pub project_label: String,
    /// Optional repo or project reference such as a remote URL.
    pub project_ref: Option<String>,
    /// Hash of the detected repository root, used for grouping sibling worktrees.
    pub repo_root_hash: String,
    /// Hash of the original local path to avoid storing raw filesystem locations.
    pub path_hash: String,
}

/// Cost reported by the source itself, in USD, when the source records one.
///
/// This lives on the in-memory event and remote shard JSON only. Persist
/// converts it into the existing cost and `pricing_status` columns.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SourceCost {
    /// Source-reported total USD. Writer uses this only when `total > 0`.
    pub total: f64,
    /// Optional input-channel USD used to derive `cost_without_cache_usd`.
    #[serde(default)]
    pub input: Option<f64>,
    /// Optional output-channel USD used to derive `cost_without_cache_usd`.
    #[serde(default)]
    pub output: Option<f64>,
    /// Optional cache-read USD retained for audit JSON.
    #[serde(default)]
    pub cache_read: Option<f64>,
    /// Optional cache-write USD retained for audit JSON.
    #[serde(default)]
    pub cache_write: Option<f64>,
}

/// Canonical normalized usage event written to `usage_event`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageEvent {
    /// Stable idempotency key combining source-specific identity and event position.
    pub event_key: String,
    /// Source that produced the event.
    pub source: SourceKind,
    /// Relay/provider label attributed at sync time. Empty string means unattributed.
    #[serde(default)]
    pub provider_label: String,
    /// Normalized model name used for grouping and cost estimation.
    pub model: String,
    /// Source event timestamp in RFC 3339 format.
    pub event_at: String,
    /// 30-minute bucket start in RFC 3339 format.
    pub hour_start: String,
    /// Token usage associated with this event.
    pub tokens: UsageTokens,
    /// Optional project metadata resolved from the local working directory.
    pub project: Option<ProjectInfo>,
    /// Optional session metadata used by report-first commands.
    pub session: Option<SessionInfo>,
    /// Cost reported by the source itself, in USD, when the source records one.
    /// `None` for sources that do not report cost.
    #[serde(default)]
    pub source_cost: Option<SourceCost>,
}

/// Deterministic activity bucket used by behavior-oriented dashboard views.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ActivityCategory {
    /// Code-writing or implementation turns.
    Coding,
    /// Failure diagnosis and debugging turns.
    Debugging,
    /// Feature discovery or product-shaping turns.
    Feature,
    /// Refactoring/cleanup turns.
    Refactoring,
    /// Test writing or verification turns.
    Testing,
    /// Read/search/navigation-heavy exploration turns.
    Exploration,
    /// Planning or task-organization turns.
    Planning,
    /// Sub-agent or delegation turns.
    Delegation,
    /// Git/history/release-control turns.
    Git,
    /// Build/deploy/packaging turns.
    BuildDeploy,
    /// Conversational turns without a stronger tool signal.
    Conversation,
    /// Brainstorming/ideation turns.
    Brainstorming,
    /// Fallback category when the source lacks enough behavior evidence.
    General,
}

impl ActivityCategory {
    /// Stable lowercase identifier stored in SQLite and JSON payloads.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Coding => "coding",
            Self::Debugging => "debugging",
            Self::Feature => "feature",
            Self::Refactoring => "refactoring",
            Self::Testing => "testing",
            Self::Exploration => "exploration",
            Self::Planning => "planning",
            Self::Delegation => "delegation",
            Self::Git => "git",
            Self::BuildDeploy => "build_deploy",
            Self::Conversation => "conversation",
            Self::Brainstorming => "brainstorming",
            Self::General => "general",
        }
    }

    /// Parses the lowercase identifier produced by [`Self::as_str`].
    pub fn parse_id(value: &str) -> Option<Self> {
        match value {
            "coding" => Some(Self::Coding),
            "debugging" => Some(Self::Debugging),
            "feature" => Some(Self::Feature),
            "refactoring" => Some(Self::Refactoring),
            "testing" => Some(Self::Testing),
            "exploration" => Some(Self::Exploration),
            "planning" => Some(Self::Planning),
            "delegation" => Some(Self::Delegation),
            "git" => Some(Self::Git),
            "build_deploy" => Some(Self::BuildDeploy),
            "conversation" => Some(Self::Conversation),
            "brainstorming" => Some(Self::Brainstorming),
            "general" => Some(Self::General),
            _ => None,
        }
    }
}

impl Display for ActivityCategory {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Coarse tool/action family persisted for behavior analytics.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    /// Built-in model/tool call such as Read, Edit, Grep, or Bash.
    Core,
    /// MCP server tool call.
    Mcp,
    /// Shell command execution.
    Bash,
    /// Skill invocation or skill-backed action.
    Skill,
    /// Sub-agent spawn or delegation action.
    Agent,
    /// Planning/task-list action.
    Planning,
    /// Read-like file/navigation action.
    Read,
    /// Write/edit-like action.
    Edit,
    /// Search-like action.
    Search,
    /// Fallback for source-specific tools that do not map cleanly yet.
    Other,
}

impl ToolKind {
    /// Stable lowercase identifier stored in SQLite and JSON payloads.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Mcp => "mcp",
            Self::Bash => "bash",
            Self::Skill => "skill",
            Self::Agent => "agent",
            Self::Planning => "planning",
            Self::Read => "read",
            Self::Edit => "edit",
            Self::Search => "search",
            Self::Other => "other",
        }
    }

    /// Parses the lowercase identifier produced by [`Self::as_str`].
    pub fn parse_id(value: &str) -> Option<Self> {
        match value {
            "core" => Some(Self::Core),
            "mcp" => Some(Self::Mcp),
            "bash" => Some(Self::Bash),
            "skill" => Some(Self::Skill),
            "agent" => Some(Self::Agent),
            "planning" => Some(Self::Planning),
            "read" => Some(Self::Read),
            "edit" => Some(Self::Edit),
            "search" => Some(Self::Search),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

impl Display for ToolKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Normalized turn-level behavior fact.
///
/// A turn aggregates one or more usage events without storing full prompt or
/// assistant text. Parsers may start with one event per turn and later merge
/// source-specific message groups as more evidence becomes available.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageTurn {
    /// Stable idempotency key for the turn.
    pub turn_key: String,
    /// Source that produced the turn.
    pub source: SourceKind,
    /// Optional source session identifier.
    pub session_id: Option<String>,
    /// Privacy-preserving hash of the source transcript/file path.
    pub source_path_hash: Option<String>,
    /// Optional project hash dimension.
    pub project_hash: Option<String>,
    /// Primary model observed for this turn.
    pub primary_model: String,
    /// Turn start timestamp in RFC 3339 format.
    pub started_at: String,
    /// Deterministic activity category.
    pub category: ActivityCategory,
    /// Whether this turn performed an edit/write action.
    pub has_edits: bool,
    /// Deterministic retry count estimate for this turn.
    pub retries: i64,
    /// Whether this edit turn completed without a detected retry.
    pub one_shot: bool,
    /// Number of API calls/events represented by this turn.
    pub call_count: i64,
    /// Token usage attributed to this turn.
    pub tokens: UsageTokens,
}

impl UsageTurn {
    /// Creates a conservative one-event turn from an existing normalized event.
    pub fn from_event(event: &UsageEvent, category: ActivityCategory) -> Self {
        Self {
            turn_key: format!("turn:{}", event.event_key),
            source: event.source,
            session_id: event
                .session
                .as_ref()
                .map(|session| session.session_id.clone()),
            source_path_hash: event
                .session
                .as_ref()
                .and_then(|session| session.source_path_hash.clone()),
            project_hash: event
                .project
                .as_ref()
                .map(|project| project.project_hash.clone()),
            primary_model: event.model.clone(),
            started_at: event.event_at.clone(),
            category,
            has_edits: false,
            retries: 0,
            one_shot: false,
            call_count: 1,
            tokens: event.tokens.clone(),
        }
    }
}

/// Normalized tool/action fact.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageToolCall {
    /// Stable idempotency key for this action.
    pub tool_call_key: String,
    /// Optional parent turn key when known.
    pub turn_key: Option<String>,
    /// Optional parent usage event key when known.
    pub event_key: Option<String>,
    /// Source that produced the action.
    pub source: SourceKind,
    /// Optional source session identifier.
    pub session_id: Option<String>,
    /// Privacy-preserving hash of the source transcript/file path.
    pub source_path_hash: Option<String>,
    /// Optional project hash dimension.
    pub project_hash: Option<String>,
    /// Optional model associated with the action.
    pub model: Option<String>,
    /// Action timestamp in RFC 3339 format.
    pub occurred_at: String,
    /// Source tool name, e.g. `Read`, `Edit`, `Bash`, or an MCP tool name.
    pub tool_name: String,
    /// Coarse tool/action family.
    pub tool_kind: ToolKind,
    /// MCP server name when this is an MCP action.
    pub mcp_server: Option<String>,
    /// MCP tool name when this is an MCP action.
    pub mcp_tool: Option<String>,
    /// Privacy-preserving hash/fingerprint of the input when available.
    pub input_fingerprint: Option<String>,
    /// Short safe preview that must not contain full prompts or full file text.
    pub safe_preview: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_ide_stable_id_round_trips_across_consumers() {
        let source = SourceKind::AntigravityIde;
        assert_eq!(source.as_str(), "antigravity_ide");
        assert_eq!(SourceKind::parse_id("antigravity_ide"), Some(source));
        assert_eq!(SourceKind::from_str("antigravity_ide", false), Ok(source));
        let json = serde_json::to_string(&source).expect("serialize source");
        assert_eq!(json, "\"antigravity_ide\"");
        assert_eq!(
            serde_json::from_str::<SourceKind>(&json).expect("deserialize source"),
            source
        );
        assert_ne!(source, SourceKind::Antigravity);
    }

    #[test]
    fn source_kind_antigravity_is_stable_id() {
        let source = SourceKind::parse_id("antigravity").expect("source should parse");
        assert_eq!(source, SourceKind::Antigravity);
        assert_eq!(source.as_str(), "antigravity");
        assert!(SourceKind::parse_id("gemini").is_none());
    }

    #[test]
    fn usage_event_old_shard_json_defaults_source_cost() {
        let event: UsageEvent = serde_json::from_str(
            r#"{
                "event_key": "omp:abc",
                "source": "omp",
                "model": "gpt-5.5",
                "event_at": "2026-01-02T00:00:00Z",
                "hour_start": "2026-01-02T00:00:00Z",
                "tokens": { "input_tokens": 1, "output_tokens": 1, "total_tokens": 2 }
            }"#,
        )
        .expect("legacy shard JSON without source_cost");
        assert!(event.source_cost.is_none());
        assert_eq!(event.provider_label, "");
        assert_eq!(event.source, SourceKind::Omp);
    }

    #[test]
    fn parse_issues_old_json_deserializes_new_counters_as_zero() {
        let issues: ParseIssues =
            serde_json::from_str(r#"{"malformed_lines":2,"oversized_lines":1,"samples":[]}"#)
                .expect("legacy parse issues JSON");
        assert_eq!(issues.malformed_lines, 2);
        assert_eq!(issues.oversized_lines, 1);
        assert_eq!(issues.skipped_lines, 0);
        assert_eq!(issues.accounting_anomaly_lines, 0);
        assert_eq!(issues.total(), 3);
        assert_eq!(issues.informational_total(), 0);
    }

    #[test]
    fn parse_issue_sample_reason_defaults_when_missing() {
        let sample: ParseIssueSample = serde_json::from_str(
            r#"{"source":"zcode","path_hash":"hash","offset":0,"kind":"skipped"}"#,
        )
        .expect("legacy sample JSON");
        assert_eq!(sample.reason, "");
        assert_eq!(sample.cli_line(None), "skipped [location unavailable]");

        let mut issues = ParseIssues::default();
        issues.record(
            SourceKind::Zcode,
            "hash",
            0,
            ParseIssueKind::Skipped,
            "zcode_unfinished:error:invalid_request!!!plus extra",
        );
        issues.record(
            SourceKind::Zcode,
            "hash",
            0,
            ParseIssueKind::Skipped,
            &"a".repeat(80),
        );
        assert_eq!(
            issues.samples[0].reason,
            "zcode_unfinished:error:invalid_requestplusextra"
        );
        assert_eq!(issues.samples[1].reason.len(), MAX_PARSE_ISSUE_REASON_CHARS);
        assert_eq!(
            issues.samples[0].cli_line(None),
            "skipped zcode_unfinished:error:invalid_requestplusextra [location unavailable]"
        );
        assert!(
            !issues.samples[0].cli_line(None).contains("@0"),
            "reason samples must not print @0"
        );
    }

    #[test]
    fn parse_issue_sample_location_units_and_privacy() {
        for (source, expected) in [
            (SourceKind::Codex, " @12345"),
            (SourceKind::Grok, " @12345"),
            (SourceKind::Zcode, " timestamp_ms=12345"),
            (SourceKind::Opencode, ""),
        ] {
            let sample = ParseIssueSample {
                source,
                path_hash: "private-hash".into(),
                offset: 12345,
                kind: ParseIssueKind::Malformed,
                reason: "invalid_json\n\u{1b}".into(),
            };
            let line = sample.cli_line(Some("C:/private/nested/safe\t.jsonl"));
            assert_eq!(line, format!("malformed invalid_json{expected} safe.jsonl"));
            assert!(!line.contains("private"));
            assert!(!line.chars().any(char::is_control));
            if source == SourceKind::Opencode {
                assert!(!line.contains("12345"));
            }
        }
    }

    #[test]
    fn parse_issues_sample_summary_retains_counts_after_merge() {
        for count in [0_u64, 8, 9, 13] {
            let mut issues = ParseIssues::default();
            for offset in 0..count {
                let mut shard = ParseIssues::default();
                shard.record(
                    SourceKind::Grok,
                    "hash",
                    offset,
                    ParseIssueKind::AccountingAnomaly,
                    "usage_incomplete",
                );
                issues.merge(shard);
            }
            let shown = count.min(8);
            assert_eq!(issues.samples.len(), shown as usize);
            assert_eq!(issues.total(), 0);
            assert_eq!(issues.informational_total(), count);
            assert_eq!(
                issues.sample_summary(),
                format!("samples: {shown}/{count}; {} not shown", count - shown)
            );
        }
    }

    #[test]
    fn parse_issue_kinds_round_trip_including_new_classes() {
        for kind in [
            ParseIssueKind::Malformed,
            ParseIssueKind::Oversized,
            ParseIssueKind::Skipped,
            ParseIssueKind::AccountingAnomaly,
        ] {
            let encoded = serde_json::to_string(&kind).expect("serialize kind");
            let decoded: ParseIssueKind = serde_json::from_str(&encoded).expect("deserialize kind");
            assert_eq!(decoded, kind);
        }
        assert_eq!(
            serde_json::to_string(&ParseIssueKind::Skipped).expect("skipped"),
            "\"skipped\""
        );
        assert_eq!(
            serde_json::to_string(&ParseIssueKind::AccountingAnomaly).expect("anomaly"),
            "\"accounting_anomaly\""
        );

        let mut issues = ParseIssues::default();
        issues.record(SourceKind::Zcode, "hash", 1, ParseIssueKind::Skipped, "");
        issues.record(
            SourceKind::Zcode,
            "hash",
            2,
            ParseIssueKind::AccountingAnomaly,
            "",
        );
        let encoded = serde_json::to_string(&issues).expect("serialize issues");
        let decoded: ParseIssues = serde_json::from_str(&encoded).expect("deserialize issues");
        assert_eq!(decoded.skipped_lines, 1);
        assert_eq!(decoded.accounting_anomaly_lines, 1);
        assert_eq!(decoded.total(), 0);
        assert_eq!(decoded.informational_total(), 2);
        assert_eq!(decoded.samples.len(), 2);
        assert_eq!(
            decoded.summary_text().as_deref(),
            Some("skipped=1 accounting=1")
        );
        assert!(serde_json::from_str::<ParseIssueKind>("\"mystery\"").is_err());
    }
}
