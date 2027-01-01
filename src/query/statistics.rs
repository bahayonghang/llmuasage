use std::collections::{BTreeMap, HashMap};

use super::{Dashboard, QueryFilter, top_sessions::report_session_identity_sql};
use crate::{
    domain::source_descriptor::registered_source_descriptors, error::Result, store::Store,
};
use rusqlite::{
    OptionalExtension, params_from_iter,
    types::{Value, ValueRef},
};
use serde::{Deserialize, Serialize};

pub(super) const PRICED: &str = "pricing_status IN ('static', 'snapshot', 'source_reported')";
// Only certified native Antigravity snapshots store reasoning outside visible output.
pub(super) const SEPARATE_REASONING: &str = "CASE WHEN reasoning_output_tokens > 0
    AND source IN ('antigravity','antigravity_ide','antigravity_app')
    AND NULLIF(source_path_hash,'') IS NOT NULL
    AND EXISTS (SELECT 1 FROM meta WHERE key='token_accounting_version.'
        || CASE WHEN host_id='local' THEN '' ELSE host_id || '.' END || source
        AND value='3')
    THEN reasoning_output_tokens ELSE 0 END";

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
        self.record_summary(filter, &super::RecordScope::default())
    }

    /// Reads committed totals and the legacy-accounting disclosure in one SQLite
    /// snapshot, even while a running sync is publishing additional shards.
    pub fn statistics_summary_with_history(
        &self,
        filter: &QueryFilter,
    ) -> Result<(StatisticsSummary, bool)> {
        self.with_read_snapshot(|| {
            let totals = self.statistics_summary(filter)?;
            for source in registered_source_descriptors() {
                if source.capabilities.parser
                    && Store::has_legacy_token_accounting_in(&self.conn, source.kind)?
                {
                    return Ok((totals, true));
                }
            }
            Ok((totals, false))
        })
    }

    /// Same accounting as `statistics_summary`, restricted to the exact events in a
    /// records drill. A drill with no members does not suggest an unrelated event.
    pub fn record_summary(
        &self,
        filter: &QueryFilter,
        drill: &super::RecordScope,
    ) -> Result<StatisticsSummary> {
        self.with_read_snapshot(|| self.read_statistics_summary(filter, drill))
    }

    /// When all events belong to one source, its index cannot prune a model
    /// lookup. Read model matches from the compact index in this same snapshot.
    /// Bound the extra work for dense matches and keep range scans unchanged.
    fn summary_input(
        &self,
        filter: &QueryFilter,
        drill: &super::RecordScope,
        scope: super::filter::SqlFilter,
    ) -> Result<(String, Vec<Value>)> {
        const MAX_LOOKUPS: usize = 256;
        let predicate = scope.where_sql();
        if let Some(source) = filter.source
            && filter
                .model
                .as_deref()
                .is_some_and(|m| !m.trim().is_empty())
            && filter.since.is_none()
            && filter.until.is_none()
            && self.window.rolling_bounds().is_none()
            && filter.project_hash.is_none()
            && filter.host_id.is_none()
            && drill.is_empty()
            && self.conn.query_row(
                "SELECT (SELECT MIN(source) FROM usage_event) IS ?1
                    AND (SELECT MAX(source) FROM usage_event) IS ?1",
                [source.as_str()],
                |row| row.get::<_, bool>(0),
            )?
        {
            let sql = format!(
                "SELECT rowid FROM usage_event INDEXED BY idx_usage_event_home_compact_cover
                 {predicate} LIMIT {}",
                MAX_LOOKUPS + 1
            );
            let ids = self
                .conn
                .prepare_cached(&sql)?
                .query_map(params_from_iter(scope.params()), |row| {
                    row.get::<_, i64>(0).map(Value::Integer)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if ids.is_empty() {
                return Ok(("usage_event WHERE 0".into(), ids));
            }
            if ids.len() <= MAX_LOOKUPS {
                // Preserve the source/path index's order for SQLite SUM, even
                // with different path hashes and tied event timestamps.
                let slots = std::iter::repeat_n("?", ids.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let input = format!(
                    "(SELECT * FROM usage_event WHERE rowid IN ({slots})
                      ORDER BY source_path_hash, rowid) AS usage_event"
                );
                return Ok((input, ids));
            }
        }
        Ok((format!("usage_event {predicate}"), scope.into_params()))
    }

    fn read_statistics_summary(
        &self,
        filter: &QueryFilter,
        drill: &super::RecordScope,
    ) -> Result<StatisticsSummary> {
        let window = self.window.bind(filter);
        let (input, input_params) =
            self.summary_input(filter, drill, drill.event_filter(&window, None))?;
        let day = window.local_date_expr("event_at");
        let identity = report_session_identity_sql("");
        // One marker probe in the same snapshot can rule out the correlated
        // lookup for every event. Remote keys include the host before the source.
        let certified: bool = self.conn.query_row("SELECT EXISTS(SELECT 1 FROM meta
            WHERE key GLOB 'token_accounting_version.*' AND value='3'
            AND (key GLOB '*.antigravity' OR key GLOB '*.antigravity_ide' OR key GLOB '*.antigravity_app'))",
            [], |row| row.get(0))?;
        let (prefix, from, subtract_reasoning, reasoning_sum) = if certified {
            (
                format!(
                    "WITH scoped AS (SELECT usage_event.*, {SEPARATE_REASONING} AS separate_reasoning
                FROM {input})"
                ),
                "scoped",
                " - separate_reasoning",
                "COALESCE(SUM(separate_reasoning),0)",
            )
        } else {
            (String::new(), input.as_str(), "", "0")
        };
        let gap = "total_tokens - input_tokens - cache_read_tokens \
                   - cache_creation_tokens - output_tokens";
        let sql = format!("{prefix} SELECT
            COALESCE(SUM(total_tokens),0), COALESCE(SUM(input_tokens),0),
            COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_creation_tokens),0),
            COALESCE(SUM(output_tokens),0), COALESCE(SUM(reasoning_output_tokens),0),
            COALESCE(SUM(MAX({gap}{subtract_reasoning},0)),0),
            COALESCE(SUM(MAX(-({gap}{subtract_reasoning}),0)),0),
            COUNT(*), COUNT(DISTINCT {identity}), COUNT(DISTINCT {day}),
            COUNT(*) FILTER (WHERE {PRICED}), COUNT(*) FILTER (WHERE pricing_status='source_reported'),
            SUM(cost_with_cache_usd) FILTER (WHERE {PRICED}), {reasoning_sum}
            FROM {from}");
        let mut summary =
            self.conn
                .query_row(&sql, params_from_iter(input_params.iter()), |row| {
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
            && drill.is_empty()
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
            let instant = super::filter::utc_instant_sql("event_at");
            let sql = format!(
                "SELECT event_at FROM usage_event {} ORDER BY {instant} DESC LIMIT 1",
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

pub(super) type CalendarBounds = (&'static str, chrono::NaiveDate, chrono::NaiveDate);

pub(super) fn calendar_bounds(label: &str) -> Option<CalendarBounds> {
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

/// Mirrors SQLite's compensated floating-point `SUM()` implementation.
///
/// Top Sessions historically accumulated costs inside SQLite. Keeping the
/// same Kahan-Babuska-Neumaier step preserves serialized `cost_usd` bytes when
/// the reducer moves into Rust, including cancellation-heavy value sequences.
#[derive(Default)]
pub(super) struct SqliteFloatSum {
    sum: f64,
    error: f64,
    count: usize,
}

impl SqliteFloatSum {
    pub(super) fn add(&mut self, value: f64) {
        let sum = self.sum;
        let next = sum + value;
        if sum.abs() > value.abs() {
            self.error += (sum - next) + value;
        } else {
            self.error += (value - next) + sum;
        }
        self.sum = next;
        self.count += 1;
    }

    pub(super) fn finish(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else if self.error.is_finite() {
            self.sum + self.error
        } else {
            self.sum
        }
    }
}

#[derive(Default)]
struct Totals {
    tokens: i64,
    records: i64,
    priced: i64,
    cost: SqliteFloatSum,
}

// Preserve SQLite SUM's integer overflow error across partial groups.
pub(super) fn add_integer(total: &mut i64, value: i64) -> rusqlite::Result<()> {
    *total = total.checked_add(value).ok_or_else(|| {
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
            Some("integer overflow".into()),
        )
    })?;
    Ok(())
}

impl Totals {
    fn add(&mut self, metrics: &StatisticsMetrics) -> rusqlite::Result<()> {
        add_integer(&mut self.tokens, metrics.total_tokens)?;
        add_integer(&mut self.records, metrics.event_count)?;
        add_integer(&mut self.priced, metrics.priced_records)?;
        if let Some(cost) = metrics.cost_usd {
            self.cost.add(cost);
        }
        Ok(())
    }

    fn metrics(&self) -> StatisticsMetrics {
        StatisticsMetrics {
            total_tokens: self.tokens,
            event_count: self.records,
            priced_records: self.priced,
            cost_usd: (self.cost.count > 0).then(|| self.cost.finish()),
        }
    }
}

fn ranked(
    totals: HashMap<String, Totals>,
    metric: StatisticsMetric,
) -> Result<Vec<StatisticsRank>> {
    let mut rows: Vec<_> = totals
        .into_iter()
        .map(|(name, t)| StatisticsRank {
            name: Some(name),
            metrics: t.metrics(),
        })
        .collect();
    rows.sort_unstable_by(|a, b| {
        let (a_metrics, b_metrics) = (&a.metrics, &b.metrics);
        match metric {
            StatisticsMetric::Tokens => b_metrics.total_tokens.cmp(&a_metrics.total_tokens),
            StatisticsMetric::Records => b_metrics.event_count.cmp(&a_metrics.event_count),
            StatisticsMetric::Cost => b_metrics
                .cost_usd
                .partial_cmp(&a_metrics.cost_usd)
                .unwrap_or(std::cmp::Ordering::Equal),
        }
        .then_with(|| a.name.cmp(&b.name))
    });
    if rows.len() > 5 {
        let mut other = Totals::default();
        for row in rows.drain(5..) {
            other.add(&row.metrics)?;
        }
        rows.push(StatisticsRank {
            name: None,
            metrics: other.metrics(),
        });
    }
    Ok(rows)
}

#[derive(Default)]
struct DistributionGroup {
    input: i64,
    output: i64,
    totals: Totals,
}

// 只保留不同的 (时段, 模型, 来源)，不让 SQLite 为每条事件排序长名称和计价字段。
// 组内按扫描顺序累加；组间按原 GROUP BY 的 BINARY 顺序折叠，保留两级费用舍入。
fn distribution_groups(
    rows: &mut rusqlite::Rows<'_>,
) -> rusqlite::Result<BTreeMap<[String; 3], DistributionGroup>> {
    let mut groups = BTreeMap::new();
    let mut key: [String; 3] = Default::default();
    while let Some(row) = rows.next()? {
        for (column, part) in key.iter_mut().enumerate() {
            let value = row.get_ref(column)?;
            if value != ValueRef::Text(part.as_bytes()) {
                value.as_str()?.clone_into(part);
            }
        }
        let group: &mut DistributionGroup = match groups.get_mut(&key) {
            Some(group) => group,
            None => groups.entry(key.clone()).or_default(),
        };
        add_integer(&mut group.input, row.get(3)?)?;
        add_integer(&mut group.output, row.get(4)?)?;
        let cost_usd = row.get::<_, Option<f64>>(6)?;
        group.totals.add(&StatisticsMetrics {
            total_tokens: row.get(5)?,
            event_count: 1,
            priced_records: i64::from(cost_usd.is_some()),
            cost_usd,
        })?;
    }
    Ok(groups)
}

#[derive(Default)]
struct PeriodTotals {
    input: i64,
    output: i64,
    totals: Totals,
    split: BTreeMap<String, Totals>,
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
        self.with_read_snapshot(|| {
            let key = self.statistics_bucket_expr(filter, "all", "event_at")?;
            self.read_distribution(filter, metric, split, drill, &key, calendar_bounds)
        })
    }

    /// Groups matching events by `key`. `bounds` maps a non-hour label to its unit and dates.
    pub(super) fn read_distribution(
        &self,
        filter: &QueryFilter,
        metric: StatisticsMetric,
        split: Option<StatisticsSplit>,
        drill: &super::RecordScope,
        key: &str,
        bounds: fn(&str) -> Option<CalendarBounds>,
    ) -> Result<StatisticsDistribution> {
        let window = self.window.bind(filter);
        let scope = drill.event_filter(&window, None);
        let where_sql = scope.where_sql();
        self.with_read_snapshot(|| {
            let sql = format!(
                "SELECT {key} AS label, model, source, input_tokens, output_tokens, total_tokens,
                CASE WHEN {PRICED} THEN cost_with_cache_usd END
                FROM usage_event {where_sql}"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let mut rows = stmt.query(params_from_iter(scope.params()))?;
            let mut buckets = BTreeMap::<String, PeriodTotals>::new();
            let mut models = HashMap::<String, Totals>::new();
            let mut sources = HashMap::<String, Totals>::new();
            for ([label, model, source], group) in distribution_groups(&mut rows)? {
                let bucket = buckets.entry(label).or_default();
                add_integer(&mut bucket.input, group.input)?;
                add_integer(&mut bucket.output, group.output)?;
                let mut metrics = group.totals.metrics();
                // SQLite 的 SUM 在正负无穷相抵时返回 NULL。
                metrics.cost_usd = metrics.cost_usd.filter(|cost| !cost.is_nan());
                bucket.totals.add(&metrics)?;
                if let Some(split) = split {
                    let name = match split {
                        StatisticsSplit::Model => &model,
                        StatisticsSplit::Source => &source,
                    };
                    bucket
                        .split
                        .entry(name.clone())
                        .or_default()
                        .add(&metrics)?;
                }
                models.entry(model).or_default().add(&metrics)?;
                sources.entry(source).or_default().add(&metrics)?;
            }
            let models = ranked(models, metric)?;
            let sources = ranked(sources, metric)?;
            let ranks = match split {
                Some(StatisticsSplit::Source) => &sources,
                _ => &models,
            };
            let mut periods = Vec::with_capacity(buckets.len());
            for (label, bucket) in &buckets {
                periods.push(self.record_period(filter, drill, label, bucket, bounds)?);
            }
            periods.sort_by_key(|period| period.start_at);
            let indices: HashMap<_, _> = periods
                .iter()
                .enumerate()
                .map(|(i, p)| (p.label.as_str(), i))
                .collect();
            let mut series = Vec::new();
            for (label, bucket) in buckets {
                let mut points = BTreeMap::<u32, Totals>::new();
                for (name, total) in bucket.split {
                    let rank = ranks
                        .iter()
                        .position(|r| r.name.as_ref() == Some(&name))
                        .unwrap_or(5) as u32;
                    points.entry(rank).or_default().add(&total.metrics())?;
                }
                for (rank, total) in points {
                    series.push(StatisticsSeriesPoint {
                        period: indices[label.as_str()],
                        rank,
                        metrics: total.metrics(),
                    });
                }
            }
            Ok(StatisticsDistribution {
                periods,
                sources,
                models,
                series,
            })
        })
    }

    fn record_period(
        &self,
        filter: &QueryFilter,
        drill: &super::RecordScope,
        label: &str,
        totals: &PeriodTotals,
        bounds: fn(&str) -> Option<CalendarBounds>,
    ) -> Result<StatisticsPeriod> {
        use chrono::{DateTime, Duration};
        let zone = filter.timezone.resolved();
        let (unit, mut start_at, mut end_at) = if let Ok(hour) = DateTime::parse_from_rfc3339(label)
        {
            let (start, end) = zone.hour_bounds(hour);
            ("hour", start, end)
        } else {
            let (unit, since, until) = bounds(label).ok_or(rusqlite::Error::InvalidQuery)?;
            let end = until.succ_opt().ok_or(rusqlite::Error::InvalidQuery)?;
            (
                unit,
                zone.local_date_start_utc(since),
                zone.local_date_start_utc(end),
            )
        };
        if let Some(since) = filter.since {
            start_at = start_at.max(zone.local_date_start_utc(since));
        }
        if let Some(end) = filter.until.and_then(|day| day.succ_opt()) {
            end_at = end_at.min(zone.local_date_start_utc(end));
        }
        if let Some((start, end)) = self.window.rolling_bounds() {
            start_at = start_at.max(start);
            end_at = end_at.min(end);
        }
        if let Some((start, end)) = drill.period() {
            start_at = start_at.max(start);
            end_at = end_at.min(end);
        }
        let since = zone.date_at(start_at);
        let until = zone.date_at(end_at - Duration::nanoseconds(1));
        Ok(StatisticsPeriod {
            label: label.to_owned(),
            unit,
            since: since.to_string(),
            until: until.to_string(),
            start_at,
            end_at,
            input_tokens: totals.input,
            output_tokens: totals.output,
            metrics: totals.totals.metrics(),
        })
    }
}
