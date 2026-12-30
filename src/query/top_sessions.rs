use std::{cmp::Ordering, collections::HashMap};

#[cfg(test)]
use std::collections::BinaryHeap;

use chrono::{DateTime, FixedOffset};
use rusqlite::{params_from_iter, types::Value};
use serde::{Deserialize, Serialize};

use crate::error::Result;

use super::{Dashboard, QueryFilter};

mod duration;

const DEFAULT_LIMIT: u32 = 10;
const MAX_LIMIT: u32 = 50;
const ACTIVE_GAP_CAP_MINUTES: i64 = 30;
const TOP_SESSIONS_COVER_INDEX: &str = "idx_usage_event_top_sessions_cover";
// v24 身份表达式之后的显式列，顺序由迁移定义的索引校验。
const TOP_SESSIONS_COVER_COLUMNS: &[&str] = &[
    "event_at",
    "session_label",
    "project_label",
    "source",
    "total_tokens",
    "output_tokens",
    "reasoning_output_tokens",
    "cost_with_cache_usd",
    "model",
    "project_hash",
    "host_id",
];
const TOP_SESSIONS_UNHINTED_FROM: &str = "usage_event AS e";

/// Server-side ordering for [`Dashboard::top_sessions`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TopSessionsSort {
    #[default]
    Tokens,
    Duration,
    Cost,
}

impl TopSessionsSort {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tokens" => Some(Self::Tokens),
            "duration" => Some(Self::Duration),
            "cost" => Some(Self::Cost),
            _ => None,
        }
    }
}

/// Query object for the Top Sessions ranking.
#[derive(Debug, Clone)]
pub struct TopSessionsQuery {
    pub filter: QueryFilter,
    pub sort: TopSessionsSort,
    /// Requested row count. `0` uses 10; all values are clamped to `1..=50`.
    pub limit: u32,
}

impl Default for TopSessionsQuery {
    fn default() -> Self {
        Self {
            filter: QueryFilter::default(),
            sort: TopSessionsSort::Tokens,
            limit: DEFAULT_LIMIT,
        }
    }
}

/// One ranked session aggregate.
///
/// Session identity deliberately matches `reports::event_session_id`: a
/// trimmed non-empty source session id wins, then source path hash, then the
/// source-specific event-key fallback. Source prefixes prevent equal ids from
/// unrelated tools from merging. The Logs API keeps exposing the underlying
/// nullable source session id; this canonical id is the ranking/group key.
#[derive(Debug, Clone, Serialize)]
pub struct TopSessionRow {
    pub session_id: String,
    pub session_label: Option<String>,
    pub project_label: Option<String>,
    pub source: Option<String>,
    /// First event in the current filtered range, serialized as RFC3339 UTC.
    pub first_event_at: String,
    /// Last event in the current filtered range, serialized as RFC3339 UTC.
    pub last_event_at: String,
    pub total_tokens: i64,
    pub output_tokens: i64,
    pub cost_usd: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priced_records: Option<i64>,
    pub span_minutes: i64,
    pub active_minutes: i64,
    pub event_count: i64,
}

#[cfg(test)]
struct SessionAccumulator {
    total_tokens: i64,
    cost_usd: SqliteFloatSum,
}

#[cfg(test)]
impl SessionAccumulator {
    fn ranking_metrics(&self) -> RankingMetrics {
        RankingMetrics {
            total_tokens: self.total_tokens,
            active_minutes: 0,
            cost_usd: self.cost_usd.finish(),
        }
    }
}

#[cfg(test)]
use super::statistics::SqliteFloatSum;

pub(crate) fn load(
    dashboard: &Dashboard,
    query: &TopSessionsQuery,
    include_pricing: bool,
) -> Result<Vec<TopSessionRow>> {
    let limit = normalize_limit(query.limit);
    if include_pricing && query.sort == TopSessionsSort::Duration {
        return dashboard.with_read_snapshot(|| duration::load(dashboard, query, limit as usize));
    }
    // Keep the original machine projection and v24 expression index readable for existing consumers.
    let identity = if include_pricing {
        report_session_identity_sql("e")
    } else {
        session_identity_sql("e")
    };
    let (sql, filter) = grouped_sql(query, dashboard.window, include_pricing, &identity);
    let mut params = filter.params().to_vec();
    if query.sort != TopSessionsSort::Duration {
        params.push(Value::Integer(i64::from(limit)));
    }
    let mut stmt = dashboard.conn.prepare(&sql)?;
    let candidates = stmt
        .query_map(params_from_iter(params.iter()), |row| {
            Ok(TopSessionRow {
                session_id: row.get(0)?,
                session_label: row.get(1)?,
                project_label: row.get(2)?,
                source: row.get(3)?,
                total_tokens: row.get(4)?,
                output_tokens: row.get(5)?,
                cost_usd: row.get(6)?,
                priced_records: row.get(10)?,
                span_minutes: 0,
                active_minutes: row.get(11)?,
                event_count: row.get(7)?,
                first_event_at: row.get(8)?,
                last_event_at: row.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let session_ids = (query.sort != TopSessionsSort::Duration).then(|| {
        candidates
            .iter()
            .map(|row| row.session_id.clone())
            .collect::<Vec<_>>()
    });
    let times = load_session_times(
        dashboard,
        &query.filter,
        session_ids.as_deref(),
        &identity,
        include_pricing,
    )?;
    let mut rows = Vec::with_capacity(candidates.len());
    for mut row in candidates {
        let event_times = times.get(&row.session_id).cloned().unwrap_or_default();
        if include_pricing
            && let (Some(first), Some(last)) = (event_times.first(), event_times.last())
        {
            row.first_event_at.clone_from(first);
            row.last_event_at.clone_from(last);
        }
        let (span_minutes, active_minutes) = if event_times.is_empty() {
            session_time_span(&[&row.first_event_at, &row.last_event_at])
        } else {
            session_time_span(&event_times)
        };
        row.span_minutes = span_minutes;
        row.active_minutes = active_minutes;
        rows.push(row);
    }
    rows.sort_by(|a, b| compare_rows(a, b, query.sort));
    rows.truncate(limit as usize);
    Ok(rows)
}

fn grouped_sql(
    query: &TopSessionsQuery,
    window: super::StatisticsWindow,
    include_pricing: bool,
    identity: &str,
) -> (String, super::filter::SqlFilter) {
    let filter = window.bind(&query.filter).event_filter(Some("e"));
    let where_sql = filter.where_sql();
    let unbounded = window.rolling_bounds().is_none()
        && query.filter.since.is_none()
        && query.filter.until.is_none();
    let priced_duration = include_pricing && query.sort == TopSessionsSort::Duration;
    if priced_duration && unbounded && where_sql.is_empty() {
        return (duration::projection(identity, None), filter);
    }
    let input = if unbounded {
        format!("{TOP_SESSIONS_UNHINTED_FROM} INDEXED BY {TOP_SESSIONS_COVER_INDEX}{where_sql}")
    } else {
        format!("{TOP_SESSIONS_UNHINTED_FROM}{where_sql}")
    };
    if priced_duration {
        return (duration::projection(identity, Some(&input)), filter);
    }
    let order = match query.sort {
        TopSessionsSort::Tokens => "total_tokens DESC",
        TopSessionsSort::Duration => "canonical_session_id ASC",
        TopSessionsSort::Cost => "cost_usd DESC",
    };
    let limit_clause = if query.sort == TopSessionsSort::Duration {
        ""
    } else {
        "LIMIT ?"
    };
    let reasoning = if include_pricing {
        super::statistics::SEPARATE_REASONING
    } else {
        "e.reasoning_output_tokens"
    };
    let (metrics, coverage) = grouped_metrics(reasoning, include_pricing);
    let sql = format!(
        "/* top_sessions_grouped */
        SELECT {identity} AS canonical_session_id, {metrics},
            MIN(e.event_at), MAX(e.event_at), {coverage}, 0
        FROM {input} GROUP BY canonical_session_id
        ORDER BY {order}, canonical_session_id ASC {limit_clause}"
    );
    (sql, filter)
}

fn grouped_metrics(reasoning: &str, priced: bool) -> (String, String) {
    let cost_filter = if priced {
        format!(" FILTER (WHERE {})", super::statistics::PRICED)
    } else {
        String::new()
    };
    let coverage = if priced {
        format!("COUNT(*){cost_filter}")
    } else {
        "NULL".into()
    };
    let metrics = format!(
        "MIN(NULLIF(e.session_label, '')), MIN(NULLIF(e.project_label, '')),
        CASE WHEN MIN(e.source) = MAX(e.source) THEN MIN(e.source) END,
        COALESCE(SUM(e.total_tokens), 0) AS total_tokens,
        COALESCE(SUM(e.output_tokens + {reasoning}), 0),
        COALESCE(SUM(e.cost_with_cache_usd){cost_filter}, 0.0) AS cost_usd, COUNT(*)"
    );
    (metrics, coverage)
}

fn active_gap(minutes: i64) -> i64 {
    if (1..=ACTIVE_GAP_CAP_MINUTES).contains(&minutes) {
        minutes
    } else {
        0
    }
}

fn load_session_times(
    dashboard: &Dashboard,
    filter: &QueryFilter,
    session_ids: Option<&[String]>,
    identity: &str,
    chronological: bool,
) -> Result<HashMap<String, Vec<String>>> {
    if let Some(session_ids) = session_ids
        && session_ids.is_empty()
    {
        return Ok(HashMap::new());
    }
    let mut sql_filter = dashboard.window.bind(filter).event_filter(Some("e"));
    if let Some(session_ids) = session_ids {
        let placeholders = std::iter::repeat_n("?", session_ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        sql_filter.push_raw(format!("({identity}) IN ({placeholders})"));
        for session_id in session_ids {
            sql_filter.push_value(Value::Text(session_id.clone()));
        }
    }
    let order = if chronological {
        super::filter::utc_instant_sql("e.event_at")
    } else {
        "e.event_at".to_owned()
    };
    let sql = format!(
        "/* top_sessions_times */ SELECT {identity}, e.event_at FROM usage_event e{} ORDER BY 1 ASC, {order} ASC, e.event_at ASC",
        sql_filter.where_sql()
    );
    let mut stmt = dashboard.conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(sql_filter.params().iter()), |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut grouped = HashMap::<String, Vec<String>>::new();
    for row in rows {
        let (session_id, event_at) = row?;
        grouped.entry(session_id).or_default().push(event_at);
    }
    Ok(grouped)
}

#[cfg(test)]
fn projection_sql(query: &TopSessionsQuery) -> (String, super::filter::SqlFilter) {
    grouped_sql(query, Default::default(), false, &session_identity_sql("e"))
}

#[cfg(test)]
struct RankedRow {
    row: TopSessionRow,
    sort: TopSessionsSort,
}

#[cfg(test)]
struct RankedAccumulator {
    session_id: String,
    accumulator: SessionAccumulator,
    sort: TopSessionsSort,
}

#[cfg(test)]
impl PartialEq for RankedRow {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

#[cfg(test)]
impl Eq for RankedRow {}

#[cfg(test)]
impl PartialOrd for RankedRow {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
impl Ord for RankedRow {
    fn cmp(&self, other: &Self) -> Ordering {
        debug_assert_eq!(self.sort, other.sort);
        compare_rows(&self.row, &other.row, self.sort)
    }
}

#[cfg(test)]
impl PartialEq for RankedAccumulator {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

#[cfg(test)]
impl Eq for RankedAccumulator {}

#[cfg(test)]
impl PartialOrd for RankedAccumulator {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
impl Ord for RankedAccumulator {
    fn cmp(&self, other: &Self) -> Ordering {
        debug_assert_eq!(self.sort, other.sort);
        compare_rankings(
            &self.session_id,
            self.accumulator.ranking_metrics(),
            &other.session_id,
            other.accumulator.ranking_metrics(),
            self.sort,
        )
    }
}

#[cfg(test)]
fn select_top_rows(
    rows: impl IntoIterator<Item = TopSessionRow>,
    limit: usize,
    sort: TopSessionsSort,
) -> Vec<TopSessionRow> {
    let mut top = BinaryHeap::<RankedRow>::with_capacity(limit.saturating_add(1));
    for row in rows {
        let should_insert = if top.len() < limit {
            true
        } else {
            top.peek()
                .is_some_and(|worst| compare_rows(&row, &worst.row, sort).is_lt())
        };
        if should_insert {
            if top.len() == limit {
                top.pop();
            }
            top.push(RankedRow { row, sort });
        }
    }
    let mut rows = top.into_iter().map(|ranked| ranked.row).collect::<Vec<_>>();
    rows.sort_by(|a, b| compare_rows(a, b, sort));
    rows
}

#[cfg(test)]
fn select_top_accumulators(
    sessions: HashMap<String, SessionAccumulator>,
    limit: usize,
    sort: TopSessionsSort,
) -> Vec<(String, SessionAccumulator)> {
    debug_assert_ne!(sort, TopSessionsSort::Duration);
    let mut top = BinaryHeap::<RankedAccumulator>::with_capacity(limit.saturating_add(1));
    for (session_id, accumulator) in sessions {
        let should_insert = if top.len() < limit {
            true
        } else {
            top.peek().is_some_and(|worst| {
                compare_rankings(
                    &session_id,
                    accumulator.ranking_metrics(),
                    &worst.session_id,
                    worst.accumulator.ranking_metrics(),
                    sort,
                )
                .is_lt()
            })
        };
        if should_insert {
            if top.len() == limit {
                top.pop();
            }
            top.push(RankedAccumulator {
                session_id,
                accumulator,
                sort,
            });
        }
    }
    let mut sessions = top
        .into_iter()
        .map(|ranked| (ranked.session_id, ranked.accumulator))
        .collect::<Vec<_>>();
    sessions.sort_by(|(a_id, a), (b_id, b)| {
        compare_rankings(a_id, a.ranking_metrics(), b_id, b.ranking_metrics(), sort)
    });
    sessions
}

fn session_time_span(times: &[impl AsRef<str>]) -> (i64, i64) {
    session_time_span_with(times, |raw| DateTime::parse_from_rfc3339(raw).ok())
}

fn session_time_span_with(
    times: &[impl AsRef<str>],
    mut parse: impl FnMut(&str) -> Option<DateTime<FixedOffset>>,
) -> (i64, i64) {
    let first = times.first().and_then(|raw| parse(raw.as_ref()));
    let mut previous = first;
    let mut active = 0;
    for raw in times.iter().skip(1) {
        let current = parse(raw.as_ref());
        if let (Some(next), Some(previous)) = (current.as_ref(), previous.as_ref()) {
            active += active_gap((*next - *previous).num_minutes());
        }
        previous = current;
    }
    let span = previous
        .zip(first)
        .map(|(last, first)| (last - first).num_minutes().max(0))
        .unwrap_or(0);
    (span, active)
}

fn compare_rows(a: &TopSessionRow, b: &TopSessionRow, sort: TopSessionsSort) -> Ordering {
    compare_rankings(
        &a.session_id,
        RankingMetrics {
            total_tokens: a.total_tokens,
            active_minutes: a.active_minutes,
            cost_usd: a.cost_usd,
        },
        &b.session_id,
        RankingMetrics {
            total_tokens: b.total_tokens,
            active_minutes: b.active_minutes,
            cost_usd: b.cost_usd,
        },
        sort,
    )
}

#[derive(Clone, Copy)]
struct RankingMetrics {
    total_tokens: i64,
    active_minutes: i64,
    cost_usd: f64,
}

fn compare_rankings(
    a_id: &str,
    a: RankingMetrics,
    b_id: &str,
    b: RankingMetrics,
    sort: TopSessionsSort,
) -> Ordering {
    let primary = match sort {
        TopSessionsSort::Tokens => b.total_tokens.cmp(&a.total_tokens),
        TopSessionsSort::Duration => b.active_minutes.cmp(&a.active_minutes),
        TopSessionsSort::Cost => b.cost_usd.total_cmp(&a.cost_usd),
    };
    primary.then_with(|| a_id.cmp(b_id))
}

fn normalize_limit(limit: u32) -> u32 {
    if limit == 0 {
        DEFAULT_LIMIT
    } else {
        limit.clamp(1, MAX_LIMIT)
    }
}

/// Exact SQL expression used by the historical v24 ranking index.
pub(super) fn session_identity_sql(alias: &str) -> String {
    identity_sql(alias, "")
}

/// The session report uses Rust str::trim, which includes Unicode White_Space.
pub(super) fn report_session_identity_sql(alias: &str) -> String {
    // SQLite trim accepts the full Unicode whitespace set as one literal.
    // A visible ASCII character at both ends means trim would return the original ID.
    const SPACE: &str = "\t\n\x0b\x0c\r \u{0085}\u{00a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}";
    identity_sql(alias, SPACE)
}

fn identity_sql(alias: &str, report_whitespace: &str) -> String {
    let column = |name: &str| {
        if alias.is_empty() {
            name.to_string()
        } else {
            format!("{alias}.{name}")
        }
    };
    let event_key = column("event_key");
    let source = column("source");
    let session_id = column("session_id");
    let source_path_hash = column("source_path_hash");
    let tail = format!("substr({event_key}, instr({event_key}, ':') + 1)");
    let second = format!("instr({tail}, ':')");
    let after_second = format!("substr({tail}, {second} + 1)");
    let third = format!("instr({after_second}, ':')");
    let fallback = format!(
        "WHEN {source_path_hash} IS NOT NULL \
           THEN {source} || ':' || {source_path_hash} \
         WHEN {source} IN ('codex', 'claude') AND {second} > 0 AND {third} > 0 \
           THEN {source} || ':' || substr({tail}, 1, {second} + {third} - 1) \
         ELSE {event_key} END"
    );
    if report_whitespace.is_empty() {
        return format!(
            "CASE WHEN trim(COALESCE({session_id}, '')) <> '' \
           THEN {source} || ':' || trim({session_id}) {fallback}"
        );
    }
    format!(
        "COALESCE({source} || ':' || NULLIF(CASE
        WHEN unicode(substr({session_id},1,1)) BETWEEN 33 AND 126
         AND unicode(substr({session_id},-1)) BETWEEN 33 AND 126 THEN {session_id}
        ELSE trim({session_id},'{report_whitespace}') END,''), CASE {fallback})"
    )
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, NaiveDate};
    use rusqlite::{params_from_iter, types::Value as SqlValue};
    use tempfile::TempDir;

    use crate::{AppPaths, Store, models::SourceKind};

    use super::*;

    fn fixture() -> Result<(TempDir, Store)> {
        let temp = TempDir::new()?;
        let paths = AppPaths::with_root(temp.path().join(".llmusage"))?;
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        Ok((temp, store))
    }

    fn projection_plan(
        dashboard: &Dashboard,
        query: &TopSessionsQuery,
    ) -> Result<(String, String)> {
        let (sql, filter) = projection_sql(query);
        let mut params = filter.params().to_vec();
        if query.sort != TopSessionsSort::Duration {
            params.push(SqlValue::Integer(i64::from(normalize_limit(query.limit))));
        }
        let explain = format!("EXPLAIN QUERY PLAN {sql}");
        let plan = dashboard
            .conn
            .prepare(&explain)?
            .query_map(params_from_iter(params.iter()), |row| {
                row.get::<_, String>(3)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .join("\n");
        Ok((sql, plan))
    }

    fn compact_sql(sql: &str) -> String {
        sql.chars()
            .filter(|character| !character.is_ascii_whitespace())
            .collect()
    }

    fn exact_top_sessions_cover_index_sql() -> String {
        let identity = session_identity_sql("");
        let columns = TOP_SESSIONS_COVER_COLUMNS.join(", ");
        format!("CREATE INDEX {TOP_SESSIONS_COVER_INDEX} ON usage_event(({identity}), {columns})")
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_event(
        store: &Store,
        event_key: &str,
        source: &str,
        model: &str,
        event_at: &str,
        session_id: Option<&str>,
        source_path_hash: Option<&str>,
        session_label: Option<&str>,
        project_hash: Option<&str>,
        project_label: Option<&str>,
        host_id: Option<&str>,
        total_tokens: i64,
        output_tokens: i64,
        reasoning_output_tokens: i64,
        cost_usd: f64,
    ) -> Result<()> {
        store.open_connection()?.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, model, event_at, hour_start,
                input_tokens, cache_creation_tokens, cache_read_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                project_hash, project_label, path_hash, session_id, session_label,
                source_path_hash, host_id, created_at, cost_with_cache_usd,
                cost_without_cache_usd, pricing_status
            ) VALUES (?1, ?2, ?3, ?4, ?4, 0, 0, 0, ?12, ?13, ?11,
                      ?8, ?9, ?1, ?5, ?7, ?6, COALESCE(?10, ''), ?4, ?14, ?14, 'static')
            "#,
            rusqlite::params![
                event_key,
                source,
                model,
                event_at,
                session_id,
                source_path_hash,
                session_label,
                project_hash,
                project_label,
                host_id,
                total_tokens,
                output_tokens,
                reasoning_output_tokens,
                cost_usd,
            ],
        )?;
        Ok(())
    }

    fn seed_oracle_fixture(store: &Store) -> Result<()> {
        for event in [
            (
                "explicit-2",
                "codex",
                "gpt-a",
                "2026-05-02T00:30:00Z",
                Some("  explicit  "),
                Some("ignored-path"),
                Some("Zulu"),
                Some("project-a"),
                Some("Project Z"),
                Some("host-a"),
                7,
                2,
                3,
                1.0,
            ),
            (
                "explicit-1",
                "codex",
                "gpt-a",
                "2026-05-02T00:00:00Z",
                Some("explicit"),
                None,
                Some("Alpha"),
                Some("project-a"),
                Some("Project A"),
                Some("host-a"),
                5,
                1,
                1,
                1.0e16,
            ),
            (
                "explicit-3",
                "codex",
                "gpt-a",
                "2026-05-02T01:31:00Z",
                Some("explicit"),
                None,
                None,
                Some("project-a"),
                None,
                Some("host-a"),
                9,
                4,
                0,
                -1.0e16,
            ),
            (
                "path-event",
                "claude",
                "gpt-b",
                "2026-05-03T00:00:00Z",
                Some("  "),
                Some("path-fallback"),
                Some("Path label"),
                Some("project-b"),
                Some("Project B"),
                Some("host-b"),
                21,
                5,
                2,
                2.5,
            ),
            (
                "codex:thread-x:turn-y:event-1",
                "codex",
                "gpt-c",
                "2026-05-04T00:00:00Z",
                None,
                None,
                None,
                None,
                None,
                None,
                21,
                6,
                0,
                2.5,
            ),
            (
                "claude:thread-x:turn-y:event-2",
                "claude",
                "gpt-b",
                "2026-05-04T00:10:00Z",
                None,
                None,
                Some("Claude fallback"),
                Some("project-b"),
                Some("Project B"),
                Some("host-b"),
                3,
                1,
                0,
                0.0,
            ),
            (
                "opencode:event:fallback",
                "opencode",
                "gpt-d",
                "2026-05-05T00:00:00Z",
                None,
                None,
                Some("Event fallback"),
                None,
                None,
                Some("host-c"),
                0,
                0,
                0,
                0.0,
            ),
            (
                "empty-path",
                "codex",
                "gpt-e",
                "2026-05-06T00:00:00Z",
                None,
                Some(""),
                Some("Empty path"),
                None,
                None,
                Some("host-c"),
                1,
                0,
                0,
                0.0,
            ),
        ] {
            insert_event(
                store, event.0, event.1, event.2, event.3, event.4, event.5, event.6, event.7,
                event.8, event.9, event.10, event.11, event.12, event.13,
            )?;
        }
        Ok(())
    }

    #[test]
    fn limit_defaults_and_clamps() {
        assert_eq!(normalize_limit(0), 10);
        assert_eq!(normalize_limit(1), 1);
        assert_eq!(normalize_limit(500), 50);
    }

    #[test]
    fn sort_parser_is_strict() {
        assert_eq!(
            TopSessionsSort::parse("duration"),
            Some(TopSessionsSort::Duration)
        );
        assert!(TopSessionsSort::parse("messages").is_none());
        assert_eq!(TopSessionsQuery::default().limit, 10);
    }

    #[test]
    fn single_projection_matches_legacy_for_empty_store() -> Result<()> {
        let (_temp, store) = fixture()?;
        let dashboard = Dashboard::open(&store)?;
        let query = TopSessionsQuery::default();
        dashboard
            .conn
            .execute_batch(&format!("DROP INDEX {TOP_SESSIONS_COVER_INDEX};"))?;
        let legacy =
            serde_json::to_vec(&load_legacy(&dashboard, &query)?).expect("legacy rows serialize");
        dashboard
            .conn
            .execute_batch(&exact_top_sessions_cover_index_sql())?;
        assert_eq!(
            serde_json::to_vec(&load(&dashboard, &query, false)?)
                .expect("candidate rows serialize"),
            legacy
        );
        Ok(())
    }

    #[test]
    fn single_projection_matches_legacy_serialized_oracle_matrix() -> Result<()> {
        let (_temp, store) = fixture()?;
        seed_oracle_fixture(&store)?;
        let dashboard = Dashboard::open(&store)?;
        let filters = [
            QueryFilter::default(),
            QueryFilter {
                source: Some(SourceKind::Codex),
                ..QueryFilter::default()
            },
            QueryFilter {
                model: Some("gpt-b".to_string()),
                ..QueryFilter::default()
            },
            QueryFilter {
                project_hash: Some("project-a".to_string()),
                ..QueryFilter::default()
            },
            QueryFilter {
                host_id: Some("host-b".to_string()),
                ..QueryFilter::default()
            },
            QueryFilter {
                since: Some(NaiveDate::from_ymd_opt(2026, 5, 2).unwrap()),
                until: Some(NaiveDate::from_ymd_opt(2026, 5, 4).unwrap()),
                timezone: super::super::ReportTimezone::Fixed(
                    FixedOffset::east_opt(8 * 3_600).unwrap(),
                ),
                ..QueryFilter::default()
            },
            QueryFilter {
                source: Some(SourceKind::Claude),
                model: Some("gpt-b".to_string()),
                project_hash: Some("project-b".to_string()),
                host_id: Some("host-b".to_string()),
                since: Some(NaiveDate::from_ymd_opt(2026, 5, 3).unwrap()),
                until: Some(NaiveDate::from_ymd_opt(2026, 5, 4).unwrap()),
                timezone: super::super::ReportTimezone::Utc,
            },
        ];

        let mut cases = Vec::new();
        for filter in filters {
            for sort in [
                TopSessionsSort::Tokens,
                TopSessionsSort::Duration,
                TopSessionsSort::Cost,
            ] {
                for limit in [0, 1, 10, 50, 500] {
                    cases.push(TopSessionsQuery {
                        filter: filter.clone(),
                        sort,
                        limit,
                    });
                }
            }
        }

        dashboard
            .conn
            .execute_batch(&format!("DROP INDEX {TOP_SESSIONS_COVER_INDEX};"))?;
        let legacy_oracles = cases
            .iter()
            .map(|query| {
                Ok((
                    query.clone(),
                    serde_json::to_vec(&load_legacy(&dashboard, query)?)
                        .expect("legacy rows serialize"),
                ))
            })
            .collect::<Result<Vec<_>>>()?;

        dashboard
            .conn
            .execute_batch(&exact_top_sessions_cover_index_sql())?;
        for (query, legacy) in legacy_oracles {
            let candidate = load(&dashboard, &query, false)?;
            assert_eq!(
                serde_json::to_vec(&candidate).expect("candidate rows serialize"),
                legacy,
                "serialized mismatch for sort={:?}, limit={}, filter={:?}",
                query.sort,
                query.limit,
                query.filter,
            );
        }
        Ok(())
    }

    #[test]
    fn tokens_and_cost_sql_group_and_limit() -> Result<()> {
        use std::sync::Mutex;

        static SQL: Mutex<Vec<String>> = Mutex::new(Vec::new());
        fn capture(event: rusqlite::trace::TraceEvent<'_>) {
            if let rusqlite::trace::TraceEvent::Stmt(_, sql) = event {
                SQL.lock()
                    .expect("top sessions SQL lock")
                    .push(sql.to_string());
            }
        }
        fn compact(sql: &str) -> String {
            sql.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase()
        }

        let (_temp, store) = fixture()?;
        seed_oracle_fixture(&store)?;
        let mut dashboard = Dashboard::open(&store)?;
        for sort in [TopSessionsSort::Tokens, TopSessionsSort::Cost] {
            for limit in [1, 50] {
                let query = TopSessionsQuery {
                    sort,
                    limit,
                    ..TopSessionsQuery::default()
                };
                SQL.lock().expect("top sessions SQL lock").clear();
                crate::testing::trace_statements(&mut dashboard.conn, Some(capture));
                let rows = dashboard.top_sessions(&query)?;
                crate::testing::trace_statements(&mut dashboard.conn, None);
                let sqls = SQL.lock().expect("top sessions SQL lock");
                let ranking = sqls
                    .iter()
                    .map(|sql| compact(sql))
                    .filter(|sql| {
                        sql.contains("from usage_event")
                            && !sql.contains("explain")
                            && !sql.contains("top_sessions_times")
                    })
                    .collect::<Vec<_>>();
                assert!(
                    ranking
                        .iter()
                        .any(|sql| { sql.contains("group by") && sql.contains("limit") }),
                    "sort={sort:?} limit={limit} must execute GROUP BY + LIMIT ranking SQL, got {sqls:?}"
                );
                assert!(
                    ranking.iter().all(|sql| sql.contains("group by")),
                    "sort={sort:?} must not project ungrouped usage_event rows for ranking: {sqls:?}"
                );
                assert!(
                    rows.len() <= limit as usize,
                    "sort={sort:?} limit={limit} returned {} rows",
                    rows.len()
                );
                drop(sqls);
            }
        }
        Ok(())
    }

    #[test]
    fn modern_duration_reads_one_filtered_event_projection_and_ranks_whole_minute_gaps()
    -> Result<()> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static READS: AtomicUsize = AtomicUsize::new(0);
        let (_temp, store) = fixture()?;
        store.open_connection()?.execute_batch("INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,input_tokens,cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
            VALUES ('a','codex','m','active','2026-01-01T09:00:00.000000001+02:00','',1,0,0,0,0,1,''),
                   ('b','codex','m','active','2026-01-01T08:31:00+01:00','',1,0,0,0,0,1,''),
                   ('c','codex','m','active','2026-01-01T07:32:00Z','',1,0,0,0,0,1,''),
                   ('d','codex','m','active','2026-01-01T08:03:00Z','',1,0,0,0,0,1,''),
                   ('e','codex','m','idle','2026-01-01T09:10:00Z','',1,0,0,0,0,1,'');")?;
        let mut dashboard = Dashboard::open(&store)?;
        READS.store(0, Ordering::Relaxed);
        crate::testing::trace_statements(
            &mut dashboard.conn,
            Some(|event| {
                if let rusqlite::trace::TraceEvent::Stmt(_, sql) = event {
                    READS.fetch_add(
                        sql.to_lowercase().matches("from usage_event").count(),
                        Ordering::Relaxed,
                    );
                }
            }),
        );
        let query = TopSessionsQuery {
            sort: TopSessionsSort::Duration,
            limit: 1,
            ..Default::default()
        };
        let rows = dashboard.ranked_sessions(&query)?;
        assert_eq!(READS.load(Ordering::Relaxed), 1);
        assert_eq!(rows[0].session_id, "codex:active");
        assert_eq!((rows[0].active_minutes, rows[0].span_minutes), (31, 62));

        // A mismatch in the very last v24 group must not restart the projection.
        store.open_connection()?.execute(
            "UPDATE usage_event SET session_id = 'idle' || char(12288) WHERE event_key = 'e'",
            [],
        )?;
        READS.store(0, Ordering::Relaxed);
        let changed = dashboard.ranked_sessions(&TopSessionsQuery { limit: 2, ..query })?;
        assert_eq!(changed[1].session_id, "codex:idle");
        assert_eq!(READS.load(Ordering::Relaxed), 1);
        Ok(())
    }

    fn ranked_duration_plan(
        dashboard: &mut Dashboard,
        filter: QueryFilter,
    ) -> Result<(String, String)> {
        // SQLite 在调用线程同步回调。只记录本连接实际执行的投影，解绑后再解释已绑定参数的 SQL。
        thread_local! {
            static READS: std::cell::RefCell<Vec<Option<String>>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        fn capture(event: rusqlite::trace::TraceEvent<'_>) {
            if let rusqlite::trace::TraceEvent::Stmt(stmt, sql) = event
                && sql.contains("usage_event")
            {
                READS.with_borrow_mut(|reads| reads.push(stmt.expanded_sql()));
            }
        }

        let query = TopSessionsQuery {
            filter,
            sort: TopSessionsSort::Duration,
            ..Default::default()
        };
        crate::testing::trace_statements(&mut dashboard.conn, Some(capture));
        let rows = dashboard.ranked_sessions(&query);
        crate::testing::trace_statements(&mut dashboard.conn, None);
        let reads = READS.take();
        assert!(
            rows?
                .first()
                .is_some_and(|row| row.priced_records.is_some())
        );
        let [sql]: [_; 1] = reads.try_into().expect("one duration event projection");
        let sql = sql.expect("expanded duration SQL");
        let plan = crate::query::explain_query_plan(&dashboard.conn, &sql, [])?;
        // 含价投影还会按键查询 meta；这里只计事件表读取和排序。
        let mut steps = plan.into_iter().filter(|step| {
            step.starts_with("SCAN e")
                || step.starts_with("SEARCH e ")
                || step.starts_with("USE TEMP B-TREE")
        });
        let read = steps.next().expect("duration event read");
        assert_eq!(
            steps.next().as_deref(),
            Some("USE TEMP B-TREE FOR ORDER BY")
        );
        assert_eq!(steps.next(), None);
        Ok((sql, read))
    }

    #[test]
    fn modern_duration_plans_distinguish_full_filtered_and_bounded_reads() -> Result<()> {
        use crate::query::{ReportTimezone, StatisticsWindow};

        let (_temp, store) = fixture()?;
        seed_oracle_fixture(&store)?;
        let mut dashboard = Dashboard::open(&store)?;
        let (_, read) = ranked_duration_plan(&mut dashboard, QueryFilter::default())?;
        assert_eq!(read, "SCAN e", "full duration ranking must scan the table");

        let hint = format!("INDEXED BY {TOP_SESSIONS_COVER_INDEX}");
        for filter in [
            QueryFilter {
                source: Some(SourceKind::Codex),
                ..Default::default()
            },
            QueryFilter {
                model: Some("gpt-b".into()),
                ..Default::default()
            },
            QueryFilter {
                project_hash: Some("project-a".into()),
                ..Default::default()
            },
            QueryFilter {
                host_id: Some("host-b".into()),
                ..Default::default()
            },
        ] {
            let (sql, read) = ranked_duration_plan(&mut dashboard, filter)?;
            assert!(sql.contains(&hint), "missing v24 hint: {read}");
            assert!(read.contains(TOP_SESSIONS_COVER_INDEX), "{read}");
        }

        let day = NaiveDate::from_ymd_opt(2026, 5, 3);
        let fixed = StatisticsWindow::default();
        let rolling = StatisticsWindow::parse(Some("rolling24h"), Some("2026-05-03T12:00:00Z"))
            .expect("fixed rolling window");
        for (window, since, until) in [
            (fixed, day, None),
            (fixed, None, day),
            (fixed, day, day),
            (rolling, None, None),
        ] {
            dashboard = dashboard.with_statistics_window(window);
            let filter = QueryFilter {
                since,
                until,
                timezone: ReportTimezone::Utc,
                ..Default::default()
            };
            let (sql, read) = ranked_duration_plan(&mut dashboard, filter)?;
            assert!(!sql.contains("INDEXED BY") && !sql.contains("NOT INDEXED"));
            assert!(
                read.starts_with("SEARCH e ") && read.contains("event_at"),
                "{read}"
            );
        }
        Ok(())
    }

    #[test]
    fn unbounded_projection_shapes_force_the_exact_covering_index() -> Result<()> {
        let (_temp, store) = fixture()?;
        let dashboard = Dashboard::open(&store)?;
        let shapes = [
            ("all", QueryFilter::default()),
            (
                "source",
                QueryFilter {
                    source: Some(SourceKind::Codex),
                    ..QueryFilter::default()
                },
            ),
            (
                "model",
                QueryFilter {
                    model: Some("gpt-5".to_string()),
                    ..QueryFilter::default()
                },
            ),
            (
                "project",
                QueryFilter {
                    project_hash: Some("project-a".to_string()),
                    ..QueryFilter::default()
                },
            ),
            (
                "host",
                QueryFilter {
                    host_id: Some("local".to_string()),
                    ..QueryFilter::default()
                },
            ),
        ];

        for (shape, filter) in shapes {
            let (sql, plan) = projection_plan(
                &dashboard,
                &TopSessionsQuery {
                    filter,
                    ..TopSessionsQuery::default()
                },
            )?;
            assert!(
                sql.contains(&format!("INDEXED BY {TOP_SESSIONS_COVER_INDEX}")),
                "unbounded {shape} grouped query must force the accepted index: {sql}"
            );
            assert!(
                plan.contains(TOP_SESSIONS_COVER_INDEX),
                "unbounded {shape} grouped query must use the covering index: {plan}"
            );
        }
        Ok(())
    }

    #[test]
    fn bounded_projection_shapes_keep_event_at_planner_freedom() -> Result<()> {
        let (_temp, store) = fixture()?;
        let dashboard = Dashboard::open(&store)?;
        let date = NaiveDate::from_ymd_opt(2026, 5, 1).unwrap();
        let shapes = [
            (
                "since",
                QueryFilter {
                    since: Some(date),
                    ..QueryFilter::default()
                },
            ),
            (
                "until",
                QueryFilter {
                    until: Some(date),
                    ..QueryFilter::default()
                },
            ),
            (
                "range",
                QueryFilter {
                    since: Some(date),
                    until: Some(date),
                    ..QueryFilter::default()
                },
            ),
        ];

        for (shape, filter) in shapes {
            let (sql, _plan) = projection_plan(
                &dashboard,
                &TopSessionsQuery {
                    filter,
                    ..TopSessionsQuery::default()
                },
            )?;
            assert!(
                !sql.contains("INDEXED BY"),
                "bounded {shape} grouped query must not force an index: {sql}"
            );
            assert!(
                sql.contains("GROUP BY canonical_session_id"),
                "bounded {shape} grouped query must still group sessions: {sql}"
            );
        }
        Ok(())
    }

    #[test]
    fn v24_index_expression_and_projection_identity_are_exactly_in_sync() -> Result<()> {
        let (_temp, store) = fixture()?;
        let conn = store.open_connection()?;
        let actual: String = conn.query_row(
            "SELECT sql FROM sqlite_schema WHERE type = 'index' AND name = ?1",
            [TOP_SESSIONS_COVER_INDEX],
            |row| row.get(0),
        )?;
        let expected = exact_top_sessions_cover_index_sql();
        assert_eq!(compact_sql(&actual), compact_sql(&expected));
        Ok(())
    }

    #[test]
    fn bounded_top_k_matches_full_sort_for_pseudorandom_ties() {
        for seed in 0_u64..32 {
            let mut state = seed.wrapping_add(1);
            let rows = (0..200)
                .map(|index| {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    let primary = ((state >> 32) % 11) as i64;
                    ranking_row(index, primary)
                })
                .collect::<Vec<_>>();
            for sort in [
                TopSessionsSort::Tokens,
                TopSessionsSort::Duration,
                TopSessionsSort::Cost,
            ] {
                for limit in [1, 3, 10, 50] {
                    let mut oracle = rows.clone();
                    oracle.sort_by(|a, b| compare_rows(a, b, sort));
                    oracle.truncate(limit);
                    let bounded_ids = if sort == TopSessionsSort::Duration {
                        select_top_rows(rows.clone(), limit, sort)
                            .into_iter()
                            .map(|row| row.session_id)
                            .collect::<Vec<_>>()
                    } else {
                        select_top_accumulators(
                            rows.iter()
                                .map(|row| (row.session_id.clone(), ranking_accumulator(row)))
                                .collect(),
                            limit,
                            sort,
                        )
                        .into_iter()
                        .map(|(session_id, _)| session_id)
                        .collect::<Vec<_>>()
                    };
                    assert_eq!(
                        bounded_ids,
                        oracle
                            .into_iter()
                            .map(|row| row.session_id)
                            .collect::<Vec<_>>(),
                        "seed={seed}, sort={sort:?}, limit={limit}"
                    );
                }
            }
        }
    }

    #[test]
    fn active_time_parses_each_event_once_and_keeps_legacy_semantics() {
        let times = [
            "2026-05-01T00:00:00Z".to_string(),
            "2026-05-01T00:30:00Z".to_string(),
            "2026-05-01T01:00:00+00:00".to_string(),
            "invalid".to_string(),
        ];
        let mut parse_count = 0;
        let candidate = session_time_span_with(&times, |raw| {
            parse_count += 1;
            DateTime::parse_from_rfc3339(raw).ok()
        });
        assert_eq!(parse_count, times.len());
        assert_eq!(
            candidate,
            session_time_span_legacy(&times, &times[0], &times[times.len() - 1])
        );
    }

    fn ranking_row(index: usize, primary: i64) -> TopSessionRow {
        TopSessionRow {
            session_id: format!("session-{index:03}"),
            session_label: None,
            project_label: None,
            source: Some("codex".to_string()),
            first_event_at: "2026-05-01T00:00:00Z".to_string(),
            last_event_at: "2026-05-01T00:00:00Z".to_string(),
            total_tokens: primary,
            output_tokens: 0,
            cost_usd: primary as f64,
            priced_records: None,
            span_minutes: 0,
            active_minutes: primary,
            event_count: 1,
        }
    }

    fn ranking_accumulator(row: &TopSessionRow) -> SessionAccumulator {
        let mut cost_usd = SqliteFloatSum::default();
        cost_usd.add(row.cost_usd);
        SessionAccumulator {
            total_tokens: row.total_tokens,
            cost_usd,
        }
    }

    fn load_legacy(dashboard: &Dashboard, query: &TopSessionsQuery) -> Result<Vec<TopSessionRow>> {
        let limit = normalize_limit(query.limit);
        let candidate_limit = (query.sort != TopSessionsSort::Duration).then_some(limit);
        let identity = session_identity_sql("e");
        let filter = query.filter.event_filter(Some("e"));
        let order = match query.sort {
            TopSessionsSort::Tokens => "total_tokens DESC",
            TopSessionsSort::Duration => "canonical_session_id ASC",
            TopSessionsSort::Cost => "cost_usd DESC",
        };
        let limit_clause = candidate_limit.map_or("", |_| "LIMIT ?");
        let sql = format!(
            r#"
            SELECT
                {identity} AS canonical_session_id,
                MIN(NULLIF(e.session_label, '')) AS session_label,
                MIN(NULLIF(e.project_label, '')) AS project_label,
                CASE WHEN MIN(e.source) = MAX(e.source) THEN MIN(e.source) ELSE NULL END AS source,
                COALESCE(SUM(e.total_tokens), 0) AS total_tokens,
                COALESCE(SUM(e.output_tokens + e.reasoning_output_tokens), 0) AS output_tokens,
                COALESCE(SUM(e.cost_with_cache_usd), 0.0) AS cost_usd,
                COUNT(*) AS event_count,
                MIN(e.event_at) AS first_at,
                MAX(e.event_at) AS last_at
            FROM usage_event e
            {}
            GROUP BY canonical_session_id
            ORDER BY {order}, canonical_session_id ASC
            {limit_clause}
            "#,
            filter.where_sql()
        );
        let mut params = filter.into_params();
        if let Some(candidate_limit) = candidate_limit {
            params.push(SqlValue::Integer(candidate_limit as i64));
        }
        let mut stmt = dashboard.conn.prepare(&sql)?;
        let candidates = stmt
            .query_map(params_from_iter(params.iter()), |row| {
                Ok(TopSessionRow {
                    session_id: row.get(0)?,
                    session_label: row.get(1)?,
                    project_label: row.get(2)?,
                    source: row.get(3)?,
                    total_tokens: row.get(4)?,
                    output_tokens: row.get(5)?,
                    cost_usd: row.get(6)?,
                    priced_records: None,
                    span_minutes: 0,
                    active_minutes: 0,
                    event_count: row.get(7)?,
                    first_event_at: row.get(8)?,
                    last_event_at: row.get(9)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let all_times = if query.sort == TopSessionsSort::Duration {
            Some(all_session_event_times_legacy(dashboard, &query.filter)?)
        } else {
            None
        };
        let mut rows = Vec::with_capacity(candidates.len());
        for mut row in candidates {
            let owned_times;
            let times: &[String] = if let Some(all_times) = &all_times {
                all_times
                    .get(&row.session_id)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
            } else {
                owned_times =
                    session_event_times_legacy(dashboard, &query.filter, &row.session_id)?;
                &owned_times
            };
            let (span, active) =
                session_time_span_legacy(times, &row.first_event_at, &row.last_event_at);
            row.span_minutes = span;
            row.active_minutes = active;
            rows.push(row);
        }
        rows.sort_by(|a, b| compare_rows(a, b, query.sort));
        rows.truncate(limit as usize);
        Ok(rows)
    }

    fn all_session_event_times_legacy(
        dashboard: &Dashboard,
        filter: &QueryFilter,
    ) -> Result<HashMap<String, Vec<String>>> {
        let identity = session_identity_sql("e");
        let filter = filter.event_filter(Some("e"));
        let sql = format!(
            "SELECT {identity}, e.event_at FROM usage_event e{} ORDER BY 1 ASC, e.event_at ASC",
            filter.where_sql()
        );
        let mut stmt = dashboard.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(filter.params().iter()), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut grouped = HashMap::<String, Vec<String>>::new();
        for row in rows {
            let (session_id, event_at) = row?;
            grouped.entry(session_id).or_default().push(event_at);
        }
        Ok(grouped)
    }

    fn session_event_times_legacy(
        dashboard: &Dashboard,
        filter: &QueryFilter,
        session_id: &str,
    ) -> Result<Vec<String>> {
        let identity = session_identity_sql("e");
        let mut filter = filter.event_filter(Some("e"));
        filter.push(format!("({identity}) = ?"), session_id.to_string());
        let sql = format!(
            "SELECT e.event_at FROM usage_event e{} ORDER BY e.event_at ASC",
            filter.where_sql()
        );
        let mut stmt = dashboard.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(filter.params().iter()), |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn session_time_span_legacy(times: &[String], first_at: &str, last_at: &str) -> (i64, i64) {
        let parse = |raw: &str| DateTime::parse_from_rfc3339(raw).ok();
        let span = parse(last_at)
            .zip(parse(first_at))
            .map(|(last, first)| (last - first).num_minutes().max(0))
            .unwrap_or(0);
        let active = times
            .windows(2)
            .filter_map(|pair| parse(&pair[1]).zip(parse(&pair[0])))
            .map(|(next, previous)| (next - previous).num_minutes())
            .filter(|gap| *gap > 0 && *gap <= ACTIVE_GAP_CAP_MINUTES)
            .sum();
        (span, active)
    }
}
