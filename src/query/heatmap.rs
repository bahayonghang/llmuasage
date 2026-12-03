use chrono::{Duration, NaiveDate, Utc};
use rusqlite::params_from_iter;
use serde::{Deserialize, Serialize};

use super::{Dashboard, QueryFilter, ReportTimezone};
use crate::error::Result;

/// One day on the activity heatmap (F4.3).
///
/// `event_count` and `total_tokens` are summed from `usage_bucket_30m`
/// using [`QueryFilter::timezone`] to fold UTC `hour_start` rows into
/// local calendar dates. Days without activity are zero-filled so
/// callers can render a continuous grid.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HeatmapPoint {
    /// Local calendar date in `YYYY-MM-DD`.
    pub date: String,
    /// Number of usage events that landed on this local date.
    pub event_count: i64,
    /// Total tokens accumulated on this local date.
    pub total_tokens: i64,
}

const MAX_DAYS: u32 = 366;

pub(super) fn load(
    dashboard: &Dashboard,
    filter: &QueryFilter,
    days: u32,
    scope: &super::RecordScope,
) -> Result<Vec<HeatmapPoint>> {
    let window = days.clamp(1, MAX_DAYS);
    let window_end = filter.until.unwrap_or_else(|| {
        dashboard
            .window
            .as_of()
            .map(|t| filter.timezone.date_at(t))
            .unwrap_or_else(|| today_in(&filter.timezone))
    });
    let earliest = window_end
        .checked_sub_signed(Duration::days((window - 1) as i64))
        .unwrap_or(window_end);

    let earliest = if dashboard.window.as_of().is_some() {
        filter.since.map_or(earliest, |date| earliest.max(date))
    } else {
        earliest
    };
    let days = (window_end - earliest).num_days() + 1;
    let observed = load_observed(dashboard, filter, &earliest, scope)?;

    Ok((0..days)
        .map(|offset| {
            let date = earliest + Duration::days(offset);
            let key = date.format("%Y-%m-%d").to_string();
            let (event_count, total_tokens) = observed
                .iter()
                .find(|(captured_date, _, _)| captured_date == &key)
                .map(|(_, events, tokens)| (*events, *tokens))
                .unwrap_or_default();
            HeatmapPoint {
                date: key,
                event_count,
                total_tokens,
            }
        })
        .collect())
}

fn load_observed(
    dashboard: &Dashboard,
    filter: &QueryFilter,
    earliest_local: &NaiveDate,
    scope: &super::RecordScope,
) -> Result<Vec<(String, i64, i64)>> {
    let coverage = QueryFilter {
        since: Some(
            filter
                .since
                .map_or(*earliest_local, |date| date.max(*earliest_local)),
        ),
        ..filter.clone()
    };
    let window = dashboard.window.bind(&coverage);
    let (sql_filter, source, time, count) = if scope.is_empty() {
        let sql = window.bucket_filter(None);
        let source = sql.bucket_rows();
        (sql, source, "hour_start", "SUM(event_count)")
    } else {
        let mut sql = window.event_filter(None);
        scope.apply(&mut sql, None);
        (sql, "usage_event", "event_at", "COUNT(*)")
    };
    let local_date = filter.local_date_expr(time);
    let sql = format!(
        r#"
        SELECT
            {local_date} AS local_date,
            COALESCE({count}, 0),
            COALESCE(SUM(total_tokens), 0)
        FROM {source}
        {}
        GROUP BY local_date
        ORDER BY local_date ASC
        "#,
        sql_filter.where_sql(),
    );
    let mut stmt = dashboard.conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(sql_filter.params().iter()), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<i64>>(1)?.unwrap_or_default(),
            row.get::<_, Option<i64>>(2)?.unwrap_or_default(),
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn today_in(timezone: &ReportTimezone) -> NaiveDate {
    timezone.date_at(Utc::now())
}
