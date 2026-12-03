use rusqlite::params_from_iter;
use serde::Serialize;

use super::{Dashboard, QueryFilter, StatisticsSummary, top_sessions::report_session_identity_sql};
use crate::error::Result;

/// The most recent 120 active reporting days and the top ten named groups per dimension.
const DAY_LIMIT: usize = 120;
const GROUP_LIMIT: usize = 10;

#[derive(Debug, Serialize)]
pub struct SessionAnalysis {
    pub summary: StatisticsSummary,
    pub days: Vec<SessionDay>,
    pub projects: Vec<SessionGroup>,
    pub models: Vec<SessionGroup>,
}

#[derive(Debug, Serialize)]
pub struct SessionDay {
    pub day: String,
    pub session_count: i64,
    pub event_count: i64,
    pub total_tokens: i64,
}

#[derive(Debug, Serialize)]
pub struct SessionGroup {
    pub key: Option<String>,
    pub name: Option<String>,
    /// The overflow of named groups. The unknown group instead has a null key.
    pub other: bool,
    pub event_count: i64,
    pub total_tokens: i64,
}

impl Dashboard {
    pub fn session_analysis(&self, filter: &QueryFilter) -> Result<SessionAnalysis> {
        let window = self.window.bind(filter);
        let scope = window.event_filter(None);
        let day = window.local_date_expr("event_at");
        let identity = report_session_identity_sql("");
        self.with_read_snapshot(|| {
            let summary = self.statistics_summary(filter)?;
            let daily_sql = format!("SELECT {day} AS day, COUNT(DISTINCT {identity}), COUNT(*),
                SUM(total_tokens) FROM usage_event {} GROUP BY day ORDER BY day DESC LIMIT {DAY_LIMIT}",
                scope.where_sql());
            let mut days = self.conn.prepare(&daily_sql)?.query_map(params_from_iter(scope.params()), |row| {
                Ok(SessionDay { day:row.get(0)?, session_count:row.get(1)?, event_count:row.get(2)?, total_tokens:row.get(3)? })
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
            days.reverse();

            let groups = |key: &str, name: &str| -> Result<Vec<SessionGroup>> {
                let sql = format!("WITH grouped AS (
                    SELECT CASE WHEN trim({key}) <> '' THEN {key} END AS id, MIN(NULLIF(trim({name}), '')) AS label,
                        COUNT(*) AS records, SUM(total_tokens) AS tokens FROM usage_event {}
                    GROUP BY id
                ), ranked AS (
                    SELECT *, ROW_NUMBER() OVER (PARTITION BY id IS NULL ORDER BY tokens DESC, id) AS pos FROM grouped
                ), bounded AS (
                    SELECT *, id IS NOT NULL AND pos > {GROUP_LIMIT} AS other FROM ranked
                )
                SELECT CASE WHEN NOT other THEN id END AS group_key, CASE WHEN NOT other THEN label END, other,
                    SUM(records), SUM(tokens) FROM bounded GROUP BY other, group_key
                    ORDER BY other, SUM(tokens) DESC, group_key", scope.where_sql());
                Ok(self.conn.prepare(&sql)?.query_map(params_from_iter(scope.params()), |row| {
                    Ok(SessionGroup { key:row.get(0)?, name:row.get(1)?, other:row.get(2)?, event_count:row.get(3)?, total_tokens:row.get(4)? })
                })?.collect::<rusqlite::Result<_>>()?)
            };
            Ok(SessionAnalysis {summary, days, projects:groups("project_hash", "project_label")?, models:groups("model","model")?})
        })
    }
}
