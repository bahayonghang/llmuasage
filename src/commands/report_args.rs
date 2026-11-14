use super::cli_errors::Diagnostic;
use crate::common::i18n::commands::{
    DiagnosticFacts as Facts, reports::DiagnosticFacts as ReportFacts,
};
use anyhow::{Result, anyhow};
use chrono::{FixedOffset, NaiveDate};
use clap::{Args, ValueEnum};

use crate::{
    models::SourceKind,
    query::{QueryFilter, reports},
    store::Store,
};

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum ReportOrderArg {
    Asc,
    #[default]
    Desc,
}

#[derive(Debug, Clone, Args, Default)]
pub struct ReportCommonArgs {
    /// Inclusive start date in YYYY-MM-DD or YYYYMMDD format.
    #[arg(
        short = 's',
        long,
        value_name = "YYYY-MM-DD|YYYYMMDD",
        value_parser = parse_report_date
    )]
    pub since: Option<String>,

    /// Inclusive end date in YYYY-MM-DD or YYYYMMDD format.
    #[arg(
        short = 'u',
        long,
        value_name = "YYYY-MM-DD|YYYYMMDD",
        value_parser = parse_report_date
    )]
    pub until: Option<String>,

    /// Emit stable JSON and suppress human-readable tables.
    #[arg(short = 'j', long)]
    pub json: bool,

    /// Include per-model breakdown rows/payloads where supported.
    #[arg(short = 'b', long)]
    pub breakdown: bool,

    /// Sort report rows by period/activity.
    #[arg(long, value_enum, default_value_t = ReportOrderArg::Desc)]
    pub order: ReportOrderArg,

    /// Report timezone: UTC, local (current fixed offset), or a fixed offset such as +08:00.
    #[arg(short = 'z', long, default_value = "local", value_parser = parse_timezone)]
    pub timezone: String,

    /// Lightweight locale selector for titles/number formatting.
    #[arg(short = 'l', long, hide = true, default_value = "en-US", value_parser = parse_locale)]
    pub locale: String,

    /// Use a narrower table layout.
    #[arg(long)]
    pub compact: bool,

    /// Hide cost fields from report tables and CLI JSON output.
    #[arg(long)]
    pub no_cost: bool,

    /// Restrict reports to one local source.
    #[arg(long, value_enum)]
    pub source: Option<SourceKind>,

    /// Restrict reports to one registered host label.
    #[arg(long, value_name = "LABEL")]
    pub host: Option<String>,
}

impl ReportCommonArgs {
    pub fn to_filter(
        &self,
        store: &Store,
        project: Option<String>,
    ) -> Result<reports::ReportFilter> {
        Ok(reports::ReportFilter {
            filter: QueryFilter {
                source: self.source,
                model: None,
                since: self.since.as_deref().map(parse_date_value).transpose()?,
                until: self.until.as_deref().map(parse_date_value).transpose()?,
                project_hash: None,
                host_id: resolve_host_id(store, self.host.as_deref())?,
                timezone: parse_timezone_value(&self.timezone)?,
            },
            order: match self.order {
                ReportOrderArg::Asc => reports::SortOrder::Asc,
                ReportOrderArg::Desc => reports::SortOrder::Desc,
            },
            locale: self.locale.clone(),
            project,
            breakdown: self.breakdown,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ReportSectionArg {
    Daily,
    Weekly,
    Monthly,
    Session,
}

impl ReportSectionArg {
    pub fn kind(self) -> reports::PeriodKind {
        match self {
            Self::Daily => reports::PeriodKind::Daily,
            Self::Weekly => reports::PeriodKind::Weekly,
            Self::Monthly => reports::PeriodKind::Monthly,
            Self::Session => reports::PeriodKind::Session,
        }
    }
}

#[derive(Debug, Clone, Args, Default)]
pub struct UnifiedReportArgs {
    /// Add per-source rows to the CLI JSON report.
    #[arg(short = 'A', long)]
    pub by_agent: bool,

    /// Include additional report periods in one combined output.
    #[arg(long, value_delimiter = ',', value_enum, value_name = "SECTION")]
    pub sections: Vec<ReportSectionArg>,
}

#[derive(Debug, Clone, Args, Default)]
pub struct DailyArgs {
    #[command(flatten)]
    pub common: ReportCommonArgs,

    #[command(flatten)]
    pub unified: UnifiedReportArgs,

    /// Show the full daily history instead of the default last 7 days.
    #[arg(long)]
    pub all: bool,

    /// Group daily rows by project/instance.
    #[arg(short = 'i', long)]
    pub instances: bool,

    /// Filter by project label, hash, or reference.
    #[arg(short = 'p', long)]
    pub project: Option<String>,
}

#[derive(Debug, Clone, Args, Default)]
pub struct MonthlyArgs {
    #[command(flatten)]
    pub common: ReportCommonArgs,

    #[command(flatten)]
    pub unified: UnifiedReportArgs,
}

#[derive(Debug, Clone, Args, Default)]
pub struct WeeklyArgs {
    #[command(flatten)]
    pub common: ReportCommonArgs,

    #[command(flatten)]
    pub unified: UnifiedReportArgs,
}

#[derive(Debug, Clone, Args, Default)]
pub struct SessionArgs {
    #[command(flatten)]
    pub common: ReportCommonArgs,

    #[command(flatten)]
    pub unified: UnifiedReportArgs,

    /// Show one session by exact or partial session id.
    #[arg(short = 'i', long = "id")]
    pub id: Option<String>,

    /// Filter by project label, hash, or reference.
    #[arg(short = 'p', long)]
    pub project: Option<String>,
}

#[derive(Debug, Clone, Args, Default)]
pub struct BlocksArgs {
    #[command(flatten)]
    pub common: ReportCommonArgs,

    /// Only display the currently active block.
    #[arg(short = 'a', long)]
    pub active: bool,

    /// Only display recent blocks (last three days) plus the active block.
    #[arg(short = 'r', long)]
    pub recent: bool,

    /// Use an explicit token limit or `max` for the historical max block.
    #[arg(short = 't', long, value_name = "NUMBER|max", value_parser = parse_token_limit)]
    pub token_limit: Option<TokenLimitArg>,

    /// Session/block length in hours.
    #[arg(short = 'n', long, default_value = "5", value_parser = parse_positive_f64)]
    pub session_length: f64,
}

impl BlocksArgs {
    pub fn to_options(&self) -> reports::BlockReportOptions {
        reports::BlockReportOptions {
            active_only: self.active,
            recent_only: self.recent,
            token_limit: self.token_limit.as_ref().map(|value| match value {
                TokenLimitArg::Max => reports::TokenLimit::Max,
                TokenLimitArg::Value(value) => reports::TokenLimit::Value(*value),
            }),
            session_length_hours: self.session_length,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenLimitArg {
    Max,
    Value(u64),
}

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum CostSourceArg {
    #[default]
    Auto,
    Llmusage,
    Hook,
    Both,
}

#[derive(Debug, Clone, Args)]
pub struct StatuslineArgs {
    /// Enable statusline cache writes (default).
    #[arg(long = "cache", default_value_t = true)]
    pub cache: bool,

    /// Disable statusline cache fallback/write.
    #[arg(long = "no-cache")]
    pub no_cache: bool,

    /// Refresh interval in seconds for cache freshness.
    #[arg(long, default_value = "5", value_parser = parse_positive_u64)]
    pub refresh_interval: u64,

    /// Choose which local cost source to prefer.
    #[arg(long, value_enum, default_value_t = CostSourceArg::Auto)]
    pub cost_source: CostSourceArg,
}

impl Default for StatuslineArgs {
    fn default() -> Self {
        Self {
            cache: true,
            no_cache: false,
            refresh_interval: 5,
            cost_source: CostSourceArg::Auto,
        }
    }
}

impl StatuslineArgs {
    pub fn use_cache(&self) -> bool {
        self.cache && !self.no_cache
    }
}

fn resolve_host_id(store: &Store, label: Option<&str>) -> Result<Option<String>> {
    let Some(label) = label.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if let Some(host) = store.hosts().get_by_label(label)? {
        return Ok(Some(host.host_id));
    }
    let labels = store
        .hosts()
        .list()?
        .into_iter()
        .map(|host| host.label)
        .collect::<Vec<_>>();
    let listed = if labels.is_empty() {
        "(none)".to_string()
    } else {
        labels.join(", ")
    };
    Err(Diagnostic::with_facts(
        format!("unknown host label '{label}'; registered labels: {listed}"),
        Facts::Reports(ReportFacts::UnknownHost {
            label: label.to_string(),
            labels,
        }),
    )
    .into())
}

fn parse_report_date(value: &str) -> std::result::Result<String, String> {
    parse_date_value(value)
        .map(|_| value.to_string())
        .map_err(|err| err.to_string())
}

fn parse_date_value(value: &str) -> Result<NaiveDate> {
    let format = if value.len() == 8 && value.chars().all(|ch| ch.is_ascii_digit()) {
        "%Y%m%d"
    } else if value.len() == 10
        && value.as_bytes().get(4) == Some(&b'-')
        && value.as_bytes().get(7) == Some(&b'-')
        && value
            .chars()
            .enumerate()
            .all(|(index, ch)| matches!(index, 4 | 7) || ch.is_ascii_digit())
    {
        "%Y-%m-%d"
    } else {
        return Err(anyhow!(Diagnostic::with_facts(
            "date must use YYYY-MM-DD or YYYYMMDD format",
            Facts::Reports(ReportFacts::DateFormat {})
        )));
    };
    NaiveDate::parse_from_str(value, format).map_err(|_| {
        anyhow!(Diagnostic::with_facts(
            "date must use a valid YYYY-MM-DD or YYYYMMDD value",
            Facts::Reports(ReportFacts::DateValue {})
        ))
    })
}

fn parse_timezone(value: &str) -> std::result::Result<String, String> {
    parse_timezone_value(value)
        .map(|_| value.to_string())
        .map_err(|err| err.to_string())
}

fn parse_timezone_value(value: &str) -> Result<reports::ReportTimezone> {
    if value.eq_ignore_ascii_case("utc") {
        return Ok(reports::ReportTimezone::Utc);
    }
    if value.eq_ignore_ascii_case("local") {
        return Ok(reports::ReportTimezone::Local);
    }
    if value.is_ascii()
        && value.len() == 6
        && matches!(&value[0..1], "+" | "-")
        && &value[3..4] == ":"
    {
        let sign = if &value[0..1] == "-" { -1 } else { 1 };
        let hours: i32 = value[1..3].parse()?;
        let minutes: i32 = value[4..6].parse()?;
        if hours > 23 || minutes > 59 {
            return Err(anyhow!(Diagnostic::with_facts(
                "timezone offset must be between -23:59 and +23:59",
                Facts::Reports(ReportFacts::TimezoneRange {})
            )));
        }
        let seconds = sign * (hours * 3600 + minutes * 60);
        let Some(offset) = FixedOffset::east_opt(seconds) else {
            return Err(anyhow!(Diagnostic::with_facts(
                "invalid timezone offset",
                Facts::Reports(ReportFacts::TimezoneOffset {})
            )));
        };
        return Ok(reports::ReportTimezone::Fixed(offset));
    }
    Err(anyhow!(Diagnostic::with_facts(
        "timezone must be UTC, local (current fixed offset), or a fixed offset like +08:00",
        Facts::Reports(ReportFacts::TimezoneFormat {})
    )))
}

fn parse_locale(value: &str) -> std::result::Result<String, String> {
    match value {
        "en-US" | "zh-CN" | "ja-JP" => Ok(value.to_string()),
        _ => Err("locale must be one of en-US, zh-CN, ja-JP".to_string()),
    }
}

fn parse_token_limit(value: &str) -> std::result::Result<TokenLimitArg, String> {
    if value.eq_ignore_ascii_case("max") {
        return Ok(TokenLimitArg::Max);
    }
    let parsed = value
        .parse::<u64>()
        .map_err(|_| "token limit must be a positive integer or max".to_string())?;
    if parsed == 0 {
        return Err("token limit must be greater than zero".to_string());
    }
    Ok(TokenLimitArg::Value(parsed))
}

fn parse_positive_f64(value: &str) -> std::result::Result<f64, String> {
    let parsed = value
        .parse::<f64>()
        .map_err(|_| "value must be a positive number".to_string())?;
    if parsed <= 0.0 || !parsed.is_finite() {
        return Err("value must be a finite positive number".to_string());
    }
    Ok(parsed)
}

fn parse_positive_u64(value: &str) -> std::result::Result<u64, String> {
    let parsed = value
        .parse::<u64>()
        .map_err(|_| "value must be a positive integer".to_string())?;
    if parsed == 0 {
        return Err("value must be greater than zero".to_string());
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_dates_accept_compact_and_iso_forms() {
        let compact = parse_date_value("20260425").unwrap();
        let iso = parse_date_value("2026-04-25").unwrap();
        assert_eq!(compact, iso);
        assert_eq!(parse_report_date("20260425").unwrap(), "20260425");
        assert_eq!(parse_report_date("2026-04-25").unwrap(), "2026-04-25");
    }

    #[test]
    fn report_dates_reject_other_forms_with_actionable_error() {
        for invalid in ["2026/04/25", "2026-4-5", "20261340", "abcd"] {
            let error = parse_date_value(invalid).unwrap_err().to_string();
            assert!(
                error.contains("YYYY-MM-DD or YYYYMMDD"),
                "{invalid}: {error}"
            );
        }
    }
}
