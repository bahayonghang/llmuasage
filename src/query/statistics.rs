use super::{Dashboard, QueryFilter, top_sessions::report_session_identity_sql};
use crate::error::Result;
use rusqlite::{OptionalExtension, params_from_iter};
use serde::{Deserialize, Serialize};

pub(super) const PRICED: &str = "pricing_status IN ('static', 'snapshot', 'source_reported')";

/// Exact range totals for the local statistics clients, independent of auxiliary queries.
#[derive(Debug, Clone, Serialize)]
pub struct StatisticsSummary {
    pub total_tokens: i64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_output_tokens: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub separate_reasoning_tokens: i64,
    pub unclassified_tokens: i64,
    pub excess_tokens: i64,
    pub event_count: i64,
    pub session_count: i64,
    pub active_days: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_matching_event_at: Option<String>,
    pub priced_records: i64,
    pub source_reported_records: i64,
    pub cost_usd: Option<f64>,
    pub cache_read_share: Option<f64>,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

impl Dashboard {
    /// Reads normalized events once. Resolve gaps on each event so surplus and deficit cannot cancel.
    pub fn statistics_summary(&self, filter: &QueryFilter) -> Result<StatisticsSummary> {
        let window = self.window.bind(filter);
        let scope = window.event_filter(None);
        let day = window.local_date_expr("event_at");
        let identity = report_session_identity_sql("");
        let gap = "total_tokens - input_tokens - cache_read_tokens - cache_creation_tokens - output_tokens - separate_reasoning";
        // Certified Antigravity native snapshots store visible output and reasoning separately.
        // Hook and legacy events can include the same reasoning in their output.
        let sql = format!("WITH scoped AS (
            SELECT usage_event.*, CASE WHEN reasoning_output_tokens > 0
                AND source IN ('antigravity','antigravity_ide','antigravity_app')
                AND NULLIF(source_path_hash,'') IS NOT NULL
                AND EXISTS (SELECT 1 FROM meta WHERE key='token_accounting_version.'
                    || CASE WHEN host_id='local' THEN '' ELSE host_id || '.' END || source
                    AND value='3')
                THEN reasoning_output_tokens ELSE 0 END AS separate_reasoning
            FROM usage_event {})
            SELECT
            COALESCE(SUM(total_tokens),0), COALESCE(SUM(input_tokens),0),
            COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_creation_tokens),0),
            COALESCE(SUM(output_tokens),0), COALESCE(SUM(reasoning_output_tokens),0),
            COALESCE(SUM(MAX({gap},0)),0), COALESCE(SUM(MAX(-({gap}),0)),0),
            COUNT(*), COUNT(DISTINCT {identity}), COUNT(DISTINCT {day}),
            COUNT(*) FILTER (WHERE {PRICED}), COUNT(*) FILTER (WHERE pricing_status='source_reported'),
            SUM(cost_with_cache_usd) FILTER (WHERE {PRICED}), COALESCE(SUM(separate_reasoning),0)
            FROM scoped", scope.where_sql());
        let mut summary =
            self.conn
                .query_row(&sql, params_from_iter(scope.params().iter()), |row| {
                    let input_tokens: i64 = row.get(1)?;
                    let cache_read_tokens: i64 = row.get(2)?;
                    let cache_creation_tokens: i64 = row.get(3)?;
                    let inputs = input_tokens + cache_read_tokens + cache_creation_tokens;
                    Ok(StatisticsSummary {
                        total_tokens: row.get(0)?,
                        input_tokens,
                        cache_read_tokens,
                        cache_creation_tokens,
                        output_tokens: row.get(4)?,
                        reasoning_output_tokens: row.get(5)?,
                        separate_reasoning_tokens: row.get(14)?,
                        unclassified_tokens: row.get(6)?,
                        excess_tokens: row.get(7)?,
                        event_count: row.get(8)?,
                        session_count: row.get(9)?,
                        active_days: row.get(10)?,
                        latest_matching_event_at: None,
                        priced_records: row.get(11)?,
                        source_reported_records: row.get(12)?,
                        cost_usd: row.get(13)?,
                        cache_read_share: (inputs > 0)
                            .then(|| cache_read_tokens as f64 / inputs as f64),
                    })
                })?;
        if summary.event_count == 0
            && (filter.since.is_some()
                || filter.until.is_some()
                || self.window.rolling_bounds().is_some())
        {
            let all_dates = QueryFilter {
                since: None,
                until: None,
                ..filter.clone()
            };
            let history = all_dates.event_filter(None);
            // SQLite rounds fractional instants to milliseconds. Compare whole UTC seconds
            // with the stored offset first, then all nine fraction digits, returning the original.
            let sql = format!(
                "SELECT event_at FROM usage_event {}
                 ORDER BY unixepoch(substr(event_at,1,19) || ltrim(substr(event_at,20),'.0123456789')) DESC,
                          llmusage_fraction_ns(event_at) DESC LIMIT 1",
                history.where_sql()
            );
            summary.latest_matching_event_at = self
                .conn
                .query_row(&sql, params_from_iter(history.params().iter()), |row| {
                    row.get(0)
                })
                .optional()?;
        }
        Ok(summary)
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StatisticsMetric {
    #[default]
    Tokens,
    Records,
    Cost,
}

impl StatisticsMetric {
    fn column(self) -> &'static str {
        match self {
            Self::Tokens => "total_tokens",
            Self::Records => "event_count",
            Self::Cost => "cost_usd",
        }
    }
}

/// Aggregates have the same units and pricing basis for every period and dimension.
#[derive(Debug, Clone, Serialize)]
pub struct StatisticsMetrics {
    pub total_tokens: i64,
    pub event_count: i64,
    pub priced_records: i64,
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StatisticsPeriod {
    pub label: String,
    pub unit: &'static str,
    pub start_at: chrono::DateTime<chrono::Utc>,
    pub end_at: chrono::DateTime<chrono::Utc>,
    pub since: String,
    pub until: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    #[serde(flatten)]
    pub metrics: StatisticsMetrics,
}

#[derive(Debug, Clone, Serialize)]
pub struct StatisticsRank {
    /// Null is the combined remainder after the named Top 5.
    pub name: Option<String>,
    #[serde(flatten)]
    pub metrics: StatisticsMetrics,
}

#[derive(Debug, Clone, Serialize)]
pub struct StatisticsDistribution {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub series: Vec<StatisticsSeriesPoint>,
    pub periods: Vec<StatisticsPeriod>,
    pub models: Vec<StatisticsRank>,
    pub sources: Vec<StatisticsRank>,
}

/// A series uses the same period and Top 5 / Other order as the two visible axes.
#[derive(Debug, Clone, Serialize)]
pub struct StatisticsSeriesPoint {
    pub period: usize,
    pub rank: u32,
    #[serde(flatten)]
    pub metrics: StatisticsMetrics,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StatisticsSplit {
    Model,
    Source,
}

fn calendar_bounds(label: &str) -> Option<(&'static str, chrono::NaiveDate, chrono::NaiveDate)> {
    use chrono::NaiveDate;
    if let Ok(day) = label.parse::<NaiveDate>() {
        return Some(("day", day, day));
    }
    if let Some((start, end)) = super::month_date_bounds(label) {
        return Some(("month", start, end));
    }
    let (first, last) = label.split_once('–').unwrap_or((label, label));
    let unit = if first == last { "year" } else { "years" };
    Some((
        unit,
        NaiveDate::from_ymd_opt(first.parse().ok()?, 1, 1)?,
        NaiveDate::from_ymd_opt(last.parse().ok()?, 12, 31)?,
    ))
}

fn metric_columns() -> String {
    format!(
        "SUM(total_tokens) AS total_tokens, COUNT(*) AS event_count,
        COUNT(*) FILTER (WHERE {PRICED}) AS priced_records,
        SUM(cost_with_cache_usd) FILTER (WHERE {PRICED}) AS cost_usd"
    )
}

fn read_metrics(row: &rusqlite::Row<'_>) -> rusqlite::Result<StatisticsMetrics> {
    Ok(StatisticsMetrics {
        total_tokens: row.get("total_tokens")?,
        event_count: row.get("event_count")?,
        priced_records: row.get("priced_records")?,
        cost_usd: row.get("cost_usd")?,
    })
}

impl Dashboard {
    /// At most 120 reporting-calendar periods and five named entries plus a remainder per ranking.
    pub fn statistics_distribution(
        &self,
        filter: &QueryFilter,
        metric: StatisticsMetric,
    ) -> Result<StatisticsDistribution> {
        self.record_distribution(filter, metric, None, &super::RecordScope::default())
    }

    /// Shares one transaction and grouping expression across trend, Top 5 and record series.
    pub fn record_distribution(
        &self,
        filter: &QueryFilter,
        metric: StatisticsMetric,
        split: Option<StatisticsSplit>,
        drill: &super::RecordScope,
    ) -> Result<StatisticsDistribution> {
        let window = self.window.bind(filter);
        let mut scope = window.event_filter(None);
        drill.apply(&mut scope, None);
        let where_sql = scope.where_sql();
        let columns = metric_columns();
        self.with_read_snapshot(|| {
            let key = self.statistics_bucket_expr(filter, "all", "event_at")?;
            let sql = format!("SELECT {key} AS label,
                SUM(input_tokens), SUM(output_tokens), {columns}
                FROM usage_event {where_sql} GROUP BY label ORDER BY MIN(event_at)");
            let zone = filter.timezone.resolved();
            let periods: Vec<StatisticsPeriod> = self.conn.prepare(&sql)?.query_map(params_from_iter(scope.params().iter()), |row| {
                use chrono::{DateTime, Duration};
                let label: String = row.get(0)?;
                let (unit, mut start_at, mut end_at) = if let Ok(hour) = DateTime::parse_from_rfc3339(&label) {
                    let (start, end) = zone.hour_bounds(hour);
                    ("hour", start, end)
                } else {
                    let (unit, since, until) = calendar_bounds(&label).ok_or(rusqlite::Error::InvalidQuery)?;
                    let end = until.succ_opt().ok_or(rusqlite::Error::InvalidQuery)?;
                    (unit, zone.local_date_start_utc(since), zone.local_date_start_utc(end))
                };
                if let Some(since) = filter.since {
                    start_at = start_at.max(zone.local_date_start_utc(since));
                }
                if let Some(end) = filter.until.and_then(|day| day.succ_opt()) {
                    end_at = end_at.min(zone.local_date_start_utc(end));
                }
                if let Some((start,end)) = self.window.rolling_bounds() {
                    start_at = start_at.max(start);
                    end_at = end_at.min(end);
                }
                if let Some((start, end)) = drill.period() {
                    start_at = start_at.max(start);
                    end_at = end_at.min(end);
                }
                let since = zone.date_at(start_at);
                let until = zone.date_at(end_at - Duration::nanoseconds(1));
                Ok(StatisticsPeriod { label, unit, since:since.to_string(), until:until.to_string(), start_at, end_at,
                    input_tokens: row.get(1)?, output_tokens: row.get(2)?, metrics: read_metrics(row)? })
            })?.collect::<rusqlite::Result<_>>()?;
            let ranking = |dimension: &str| -> Result<Vec<StatisticsRank>> {
                let order = metric.column();
                let sql = format!("WITH grouped AS (
                    SELECT {dimension} AS name, {columns} FROM usage_event {where_sql} GROUP BY {dimension}),
                    ranked AS (SELECT *, ROW_NUMBER() OVER (ORDER BY {order} DESC, name) AS pos FROM grouped)
                    SELECT CASE WHEN pos<=5 THEN name END AS label,
                        SUM(total_tokens) AS total_tokens, SUM(event_count) AS event_count,
                        SUM(priced_records) AS priced_records, SUM(cost_usd) AS cost_usd
                    FROM ranked GROUP BY label ORDER BY MIN(pos)");
                Ok(self.conn.prepare(&sql)?.query_map(params_from_iter(scope.params().iter()), |row| {
                    Ok(StatisticsRank { name: row.get(0)?, metrics: read_metrics(row)? })
                })?.collect::<rusqlite::Result<_>>()?)
            };
            let models = ranking("model")?;
            let sources = ranking("source")?;
            let mut series = Vec::new();
            if let Some(split) = split && !periods.is_empty() {
                let (dimension,ranks) = match split { StatisticsSplit::Model => ("model",&models), StatisticsSplit::Source => ("source",&sources) };
                let mut params = scope.params().to_vec();
                let mut cases = String::new();
                for (index,rank) in ranks.iter().enumerate() {
                    if let Some(name) = &rank.name {
                        params.push(rusqlite::types::Value::Text(name.clone()));
                        cases.push_str(&format!(" WHEN ?{} THEN {index}", params.len()));
                    }
                }
                let sql = format!("WITH matching AS NOT MATERIALIZED (SELECT * FROM usage_event {where_sql})
                    SELECT {key} AS label, CASE {dimension}{cases} ELSE 5 END AS rank, {columns}
                    FROM matching GROUP BY label, rank ORDER BY label, rank");
                let indices: std::collections::HashMap<_,_> = periods.iter().enumerate().map(|(i,p)| (p.label.as_str(),i)).collect();
                series = self.conn.prepare(&sql)?.query_map(params_from_iter(params.iter()), |row| {
                    let label: String = row.get(0)?;
                    Ok(StatisticsSeriesPoint { period: indices[label.as_str()], rank: row.get(1)?, metrics: read_metrics(row)? })
                })?.collect::<rusqlite::Result<_>>()?;
            }
            Ok(StatisticsDistribution { periods, sources, models, series })
        })
    }
}
