use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{params_from_iter, types::Value};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    Dashboard, QueryFilter, RecordScope, statistics::PRICED,
    top_sessions::report_session_identity_sql,
};
use crate::error::{LlmusageError, Result};

#[derive(Debug, Serialize)]
pub struct RecentSession {
    pub session_id: String,
    pub session_label: Option<String>,
    pub project_label: Option<String>,
    pub source: Option<String>,
    pub last_event_at: String,
    pub event_count: i64,
    pub total_tokens: i64,
    pub priced_records: i64,
    pub cost_usd: f64,
}

#[derive(Debug, Serialize)]
pub struct RecentSessionPage {
    pub rows: Vec<RecentSession>,
    pub next_cursor: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    scope: String,
    database: String,
    revision: i64,
    at: String,
    id: String,
}

impl Dashboard {
    /// Returns a bounded page in descending activity order with a stable ascending identity tie-breaker.
    pub fn recent_sessions(
        &self,
        filter: &QueryFilter,
        record_scope: &RecordScope,
        page_size: u32,
        cursor: Option<&str>,
    ) -> Result<RecentSessionPage> {
        let size = if page_size == 0 {
            20
        } else {
            page_size.min(100)
        };
        let cursor: Option<Cursor> = cursor
            .map(|raw| {
                URL_SAFE_NO_PAD
                    .decode(raw)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .ok_or(LlmusageError::InvalidSessionCursor)
            })
            .transpose()?;
        let mut selection = self.window.bind(filter).event_filter(Some("e"));
        record_scope.apply(&mut selection, Some("e"));
        let scope = URL_SAFE_NO_PAD.encode(Sha256::digest(
            format!("{:?}|{:?}", filter.timezone, selection).as_bytes(),
        ));
        self.with_read_snapshot(|| {
            let (database,revision): (String,i64) = self.conn.query_row("SELECT database_id, revision FROM usage_revision WHERE id=1", [], |r| Ok((r.get(0)?,r.get(1)?)))?;
            let mut params = selection.params().to_vec();
            let boundary = if let Some(cursor) = cursor {
                if (cursor.scope.as_str(),cursor.database.as_str(),cursor.revision) != (scope.as_str(),database.as_str(),revision) {
                    return Err(LlmusageError::StaleSessionCursor);
                }
                params.extend([Value::Text(cursor.at.clone()), Value::Text(cursor.at), Value::Text(cursor.id)]);
                "WHERE last_at < ? OR (last_at = ? AND canonical_id > ?)"
            } else { "" };
            let identity = report_session_identity_sql("e");
            // event_at is stored UTC. Normalize historical Z/+00:00 and variable fraction widths
            // before MAX and comparison, retaining all nine fractional digits.
            let sql = format!("WITH sessions AS (
                SELECT {identity} AS canonical_id, MIN(NULLIF(session_label,'')), MIN(NULLIF(project_label,'')),
                       CASE WHEN MIN(source)=MAX(source) THEN MIN(source) END,
                       MAX(substr(event_at,1,19) || printf('.%09dZ',llmusage_fraction_ns(event_at))) AS last_at,
                       COUNT(*), SUM(total_tokens), COUNT(*) FILTER (WHERE {PRICED}),
                       COALESCE(SUM(cost_with_cache_usd) FILTER (WHERE {PRICED}),0.0)
                FROM usage_event e {} GROUP BY canonical_id
            ) SELECT * FROM sessions {boundary} ORDER BY last_at DESC, canonical_id LIMIT ?", selection.where_sql());
            params.push(Value::Integer(i64::from(size)+1));
            let mut stmt = self.conn.prepare(&sql)?;
            let mut rows = stmt.query_map(params_from_iter(params), |r| Ok(RecentSession {
                session_id:r.get(0)?, session_label:r.get(1)?, project_label:r.get(2)?, source:r.get(3)?,
                last_event_at:r.get(4)?, event_count:r.get(5)?, total_tokens:r.get(6)?, priced_records:r.get(7)?, cost_usd:r.get(8)?
            }))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let next_cursor = if rows.len() > size as usize {
                rows.pop();
                let row = rows.last().expect("at least one requested session");
                let cursor = Cursor {scope,database,revision,at:row.last_event_at.clone(),id:row.session_id.clone()};
                Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&cursor).expect("session cursor serializes")))
            } else {None};
            Ok(RecentSessionPage {rows,next_cursor})
        })
    }
}
