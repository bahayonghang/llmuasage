use chrono::{DateTime, FixedOffset, NaiveDate, Offset, Utc};
use chrono_tz::Tz;
use rusqlite::types::Value;

use crate::{models::SourceKind, query::timezone::ResolvedZone};

/// Timezone used by report and dashboard queries when interpreting date filters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportTimezone {
    /// Interpret dates as UTC calendar days.
    Utc,
    /// Interpret dates with the machine's IANA timezone and its DST rules.
    ///
    /// If the machine's zone cannot be resolved, use its current fixed UTC
    /// offset for all dates in the query.
    Local,
    /// Interpret dates with a caller-provided fixed offset.
    Fixed(FixedOffset),
    /// Interpret dates with a caller-provided IANA timezone and its DST rules.
    Iana(Tz),
}

/// Stable read-side filter accepted by dashboard and ccr-ui integration APIs.
///
/// All persisted timestamps remain UTC. `since` and `until` are interpreted as
/// local calendar dates in [`QueryFilter::timezone`] and converted back to UTC
/// bounds before the SQLite query runs.
#[derive(Debug, Clone)]
pub struct QueryFilter {
    /// Optional source/platform filter.
    pub source: Option<SourceKind>,
    /// Optional exact model filter.
    pub model: Option<String>,
    /// Optional inclusive local start date.
    pub since: Option<NaiveDate>,
    /// Optional inclusive local end date.
    pub until: Option<NaiveDate>,
    /// Optional exact project hash filter.
    pub project_hash: Option<String>,
    /// Optional host filter. Values are internal `host_id`s, not labels.
    pub host_id: Option<String>,
    /// Timezone used to interpret `since`/`until` and date groupings.
    pub timezone: ReportTimezone,
}

impl Default for QueryFilter {
    fn default() -> Self {
        Self {
            source: None,
            model: None,
            since: None,
            until: None,
            project_hash: None,
            host_id: None,
            timezone: ReportTimezone::Local,
        }
    }
}

impl QueryFilter {
    pub(crate) fn bucket_filter(&self, alias: Option<&str>) -> SqlFilter {
        let mut filter = self.sql_filter(alias, "hour_start");
        // A 30-minute UTC bucket can straddle local midnight (e.g. Kathmandu).
        // The projection uses exact event instants for both selection and grouping.
        let zone = self.timezone.resolved();
        let today = zone.date_at(Utc::now());
        let start = self.since.unwrap_or(today);
        let end = self.until.and_then(|date| date.succ_opt()).unwrap_or(today);
        filter.exact_bucket_events = [start, end]
            .into_iter()
            .any(|date| zone.local_date_start_utc(date).timestamp().rem_euclid(1800) != 0);
        filter
    }

    pub(crate) fn event_filter(&self, alias: Option<&str>) -> SqlFilter {
        self.sql_filter(alias, "event_at")
    }

    pub(crate) fn turn_filter(&self, alias: Option<&str>) -> SqlFilter {
        self.sql_filter_with_model_column(alias, "started_at", "primary_model")
    }

    pub(crate) fn tool_filter(&self, alias: Option<&str>) -> SqlFilter {
        self.sql_filter(alias, "occurred_at")
    }

    /// SQL expression for the local `YYYY-MM-DD` of `column`, DST-aware.
    pub(crate) fn local_date_expr(&self, column: &str) -> String {
        self.timezone.resolved().local_date_expr(column)
    }

    /// SQL expression for the local `YYYY-MM` of `column`, DST-aware.
    pub(crate) fn local_month_expr(&self, column: &str) -> String {
        self.timezone.resolved().local_month_expr(column)
    }

    /// SQL expression for the local `YYYY-WW` of `column`, DST-aware.
    pub(crate) fn local_week_expr(&self, column: &str) -> String {
        self.timezone.resolved().local_week_expr(column)
    }

    /// SQL expression for the local clock hour `YYYY-MM-DD HH:00` of `column`.
    pub(crate) fn local_hour_expr(&self, column: &str) -> String {
        self.timezone.resolved().local_hour_expr(column)
    }

    fn sql_filter(&self, alias: Option<&str>, time_column: &str) -> SqlFilter {
        self.sql_filter_with_model_column(alias, time_column, "model")
    }

    fn sql_filter_with_model_column(
        &self,
        alias: Option<&str>,
        time_column: &str,
        model_column: &str,
    ) -> SqlFilter {
        let mut filter = SqlFilter::default();

        if let Some(source) = self.source {
            filter.push(
                format!("{} = ?", column(alias, "source")),
                source.as_str().to_string(),
            );
        }
        if let Some(host_id) = self
            .host_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            filter.push(
                format!("{} = ?", column(alias, "host_id")),
                host_id.to_string(),
            );
        }
        if let Some(model) = self
            .model
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            filter.push(
                format!("{} = ?", column(alias, model_column)),
                model.to_string(),
            );
        }
        if let Some(project_hash) = self
            .project_hash
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            filter.push(
                format!("{} = ?", column(alias, "project_hash")),
                project_hash.to_string(),
            );
        }
        if let Some(since) = self.since {
            filter.push(
                format!("{} >= ?", column(alias, time_column)),
                self.utc_boundary_prefix(since),
            );
        }
        if let Some(until) = self.until
            && let Some(exclusive) = until.succ_opt()
        {
            filter.push(
                format!("{} < ?", column(alias, time_column)),
                self.utc_boundary_prefix(exclusive),
            );
        }

        filter
    }

    // The whole-second prefix sorts before every spelling of that UTC second
    // (Z, +00:00, and fractional seconds). Keep the indexed column bare.
    fn utc_boundary_prefix(&self, date: NaiveDate) -> String {
        self.local_date_start_utc(date)
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string()
    }

    /// UTC instant at which `date` begins in the filter's timezone.
    ///
    /// Delegates to the resolved zone so DST spring-forward/fall-back edges are
    /// handled with real tz rules rather than one snapshot offset.
    fn local_date_start_utc(&self, date: NaiveDate) -> DateTime<Utc> {
        self.timezone.resolved().local_date_start_utc(date)
    }
}

impl ReportTimezone {
    pub(crate) fn date_at(&self, now: DateTime<Utc>) -> NaiveDate {
        self.resolved().date_at(now)
    }

    /// Resolves to something that can answer per-instant offset questions.
    ///
    /// `Local` becomes the machine's IANA zone when it can be determined, so
    /// historical dates use the offset that was actually in effect then.
    pub(crate) fn resolved(&self) -> ResolvedZone {
        match self {
            Self::Utc => ResolvedZone::Fixed(Utc.fix()),
            Self::Local => ResolvedZone::local(),
            Self::Fixed(offset) => ResolvedZone::Fixed(*offset),
            Self::Iana(tz) => ResolvedZone::Iana(*tz),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SqlFilter {
    exact_bucket_events: bool,
    clauses: Vec<String>,
    params: Vec<Value>,
}

impl SqlFilter {
    pub(crate) fn bucket_rows(&self) -> &'static str {
        if self.exact_bucket_events {
            // SQLite flattens this projection, preserving range scans on event_at.
            "(SELECT event_at AS hour_start, hour_start AS stored_hour_start, 1 AS event_count,
                     host_id, source, provider_label, model, project_hash, project_label, project_ref,
                     input_tokens, cache_creation_tokens, cache_read_tokens, output_tokens,
                     reasoning_output_tokens, total_tokens, cost_with_cache_usd, cost_without_cache_usd,
                     pricing_status, pricing_source, pricing_rate FROM usage_event)"
        } else {
            "usage_bucket_30m"
        }
    }

    pub(crate) fn bucket_count_expr(&self) -> &'static str {
        if self.exact_bucket_events {
            "COUNT(DISTINCT json_array(host_id, source, provider_label, model, stored_hour_start, COALESCE(project_hash,'')))"
        } else {
            "COUNT(*)"
        }
    }

    pub(crate) fn stored_bucket_time(&self) -> &'static str {
        if self.exact_bucket_events {
            "stored_hour_start"
        } else {
            "hour_start"
        }
    }

    pub(crate) fn push(&mut self, clause: impl Into<String>, value: impl Into<String>) {
        self.clauses.push(clause.into());
        self.params.push(Value::Text(value.into()));
    }

    pub(crate) fn push_value(&mut self, value: Value) {
        self.params.push(value);
    }

    pub(crate) fn push_raw(&mut self, clause: impl Into<String>) {
        self.clauses.push(clause.into());
    }

    pub(crate) fn where_sql(&self) -> String {
        if self.clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", self.clauses.join(" AND "))
        }
    }

    pub(crate) fn params(&self) -> &[Value] {
        &self.params
    }

    pub(crate) fn into_params(self) -> Vec<Value> {
        self.params
    }
}

fn column(alias: Option<&str>, name: &str) -> String {
    alias
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| format!("{value}.{name}"))
        .unwrap_or_else(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::{QueryFilter, ReportTimezone};
    use chrono::{FixedOffset, Local, NaiveDate, Offset, TimeZone, Utc};
    use chrono_tz::Tz;
    use rusqlite::types::Value;

    #[test]
    fn default_filter_timezone_is_local() {
        assert!(matches!(
            QueryFilter::default().timezone,
            ReportTimezone::Local
        ));
    }

    #[test]
    fn fixed_timezone_selects_the_local_date_at_a_utc_day_boundary() {
        let timezone = ReportTimezone::Fixed(FixedOffset::west_opt(8 * 3_600).unwrap());
        let now = Utc.with_ymd_and_hms(2026, 7, 20, 3, 0, 0).unwrap();

        assert_eq!(
            timezone.date_at(now),
            NaiveDate::from_ymd_opt(2026, 7, 19).unwrap()
        );
    }

    #[test]
    fn fixed_timezone_date_bounds_use_fixed_offset_without_dst_rules() {
        let filter = QueryFilter {
            since: Some(NaiveDate::from_ymd_opt(2026, 3, 8).unwrap()),
            until: Some(NaiveDate::from_ymd_opt(2026, 3, 8).unwrap()),
            timezone: ReportTimezone::Fixed(FixedOffset::west_opt(8 * 3600).unwrap()),
            ..QueryFilter::default()
        };

        let sql_filter = filter.event_filter(None);

        assert_eq!(
            sql_filter.where_sql(),
            " WHERE event_at >= ? AND event_at < ?"
        );
        assert_eq!(
            sql_filter.params(),
            &[
                Value::Text("2026-03-08T08:00:00".to_string()),
                Value::Text("2026-03-09T08:00:00".to_string())
            ]
        );
    }

    #[test]
    fn local_timezone_date_bounds_use_system_zone_rules() {
        let date = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let filter = QueryFilter {
            since: Some(date),
            until: Some(date),
            timezone: ReportTimezone::Local,
            ..QueryFilter::default()
        };
        let next_date = date.succ_opt().unwrap();
        let local_zone = iana_time_zone::get_timezone()
            .ok()
            .and_then(|name| name.parse::<Tz>().ok());
        let (expected_start, expected_end) = match local_zone {
            Some(zone) => (
                local_midnight_to_utc_text(date, zone),
                local_midnight_to_utc_text(next_date, zone),
            ),
            None => {
                let offset = Local::now().offset().fix();
                (
                    local_midnight_to_utc_text(date, offset),
                    local_midnight_to_utc_text(next_date, offset),
                )
            }
        };

        let sql_filter = filter.event_filter(None);

        assert_eq!(
            sql_filter.params(),
            &[Value::Text(expected_start), Value::Text(expected_end)],
            "`local` must use system IANA rules, with a fixed-offset fallback"
        );
    }

    fn local_midnight_to_utc_text(date: NaiveDate, zone: impl TimeZone) -> String {
        let local_start = date.and_hms_opt(0, 0, 0).expect("midnight is always valid");
        let utc = zone
            .from_local_datetime(&local_start)
            .earliest()
            .expect("the fixture's local midnight exists")
            .with_timezone(&Utc);
        utc.format("%Y-%m-%dT%H:%M:%S").to_string()
    }

    #[test]
    fn iana_timezone_date_bounds_follow_short_and_long_dst_days() {
        for (date, expected_start, expected_end) in [
            (
                NaiveDate::from_ymd_opt(2026, 3, 8).unwrap(),
                "2026-03-08T06:00:00",
                "2026-03-09T05:00:00",
            ),
            (
                NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
                "2026-11-01T05:00:00",
                "2026-11-02T06:00:00",
            ),
        ] {
            let filter = QueryFilter {
                since: Some(date),
                until: Some(date),
                timezone: ReportTimezone::Iana(chrono_tz::America::Chicago),
                ..QueryFilter::default()
            };

            let sql_filter = filter.event_filter(None);

            assert_eq!(
                sql_filter.where_sql(),
                " WHERE event_at >= ? AND event_at < ?"
            );
            assert_eq!(
                sql_filter.params(),
                &[
                    Value::Text(expected_start.to_string()),
                    Value::Text(expected_end.to_string()),
                ],
                "Chicago date bounds for {date} must use each midnight's offset"
            );
        }
    }

    #[test]
    fn sql_filter_with_model_column_applies_host_id_to_turns() {
        let filter = QueryFilter {
            host_id: Some("devbox".to_string()),
            ..QueryFilter::default()
        };

        let turn_filter = filter.turn_filter(Some("t"));
        assert_eq!(turn_filter.where_sql(), " WHERE t.host_id = ?");
        assert_eq!(turn_filter.params(), &[Value::Text("devbox".to_string())]);

        let tool_filter = filter.tool_filter(None);
        assert_eq!(tool_filter.where_sql(), " WHERE host_id = ?");
        assert_eq!(tool_filter.params(), &[Value::Text("devbox".to_string())]);
    }

    #[test]
    fn whitespace_only_host_model_project_skip_column_predicates() {
        let filter = QueryFilter {
            host_id: Some(" \t ".to_string()),
            model: Some("   ".to_string()),
            project_hash: Some("\n".to_string()),
            timezone: ReportTimezone::Utc,
            ..QueryFilter::default()
        };

        let sql_filter = filter.event_filter(None);
        let where_sql = sql_filter.where_sql();
        assert!(!where_sql.contains("host_id"));
        assert!(!where_sql.contains("model"));
        assert!(!where_sql.contains("project_hash"));
        assert!(sql_filter.params().is_empty());
    }

    #[test]
    fn until_at_max_date_omits_until_clause() {
        let filter = QueryFilter {
            until: Some(NaiveDate::MAX),
            timezone: ReportTimezone::Utc,
            ..QueryFilter::default()
        };

        let sql_filter = filter.event_filter(None);
        assert!(!sql_filter.where_sql().contains("event_at <"));
        assert!(sql_filter.params().is_empty());
    }

    #[test]
    fn since_only_emits_inclusive_lower_bound() {
        let filter = QueryFilter {
            since: Some(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()),
            timezone: ReportTimezone::Utc,
            ..QueryFilter::default()
        };

        let sql_filter = filter.event_filter(None);
        assert_eq!(sql_filter.where_sql(), " WHERE event_at >= ?");
        assert_eq!(
            sql_filter.params(),
            &[Value::Text("2026-01-01T00:00:00".to_string())]
        );
    }
}
