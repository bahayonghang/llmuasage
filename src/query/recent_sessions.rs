use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{params_from_iter, types::Value};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    Dashboard, QueryFilter, RecordScope, filter::SqlFilter, statistics::PRICED,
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
    /// Version-bound beginning of the directory, used when paging backwards.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_cursor: Option<String>,
    pub next_cursor: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    scope: String,
    database: String,
    revision: i64,
    after: Option<(String, String)>,
}

impl Cursor {
    fn decode(raw: &str) -> Result<Self> {
        URL_SAFE_NO_PAD
            .decode(raw)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or(LlmusageError::InvalidSessionCursor)
    }

    fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).expect("session cursor serializes"))
    }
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
        let limit = if page_size == 0 {
            20
        } else {
            page_size.min(100)
        };
        let selection = self.recent_selection(filter, record_scope);
        self.with_read_snapshot(|| {
            let current = self.recent_cursor(filter, &selection, cursor)?;
            self.read_recent_page(selection, limit, current)
        })
    }

    pub(crate) fn validate_recent_session_cursor(
        &self,
        filter: &QueryFilter,
        record_scope: &RecordScope,
        cursor: &str,
    ) -> Result<()> {
        let selection = self.recent_selection(filter, record_scope);
        self.with_read_snapshot(|| {
            self.recent_cursor(filter, &selection, Some(cursor))?;
            Ok(())
        })
    }

    fn recent_selection(&self, filter: &QueryFilter, record_scope: &RecordScope) -> SqlFilter {
        record_scope.event_filter(&self.window.bind(filter), Some("e"))
    }

    fn recent_cursor(
        &self,
        filter: &QueryFilter,
        selection: &SqlFilter,
        cursor: Option<&str>,
    ) -> Result<Cursor> {
        let provided = cursor.map(Cursor::decode).transpose()?;
        let file = crate::store::database_file_key(&self.conn, &self.store.paths.db_path)?;
        // SQLite increments the destination schema cookie on online restore,
        // even if the same file, v25 nonce and event counter are reused.
        // Read it in the same snapshot as usage_revision and the page.
        let schema: i64 = self
            .conn
            .query_row("PRAGMA main.schema_version", [], |r| r.get(0))?;
        let scope = URL_SAFE_NO_PAD.encode(Sha256::digest(format!(
            "utc-instants-v4|{file:?}|{schema}|{:?}|{:?}",
            filter.timezone, selection
        )));
        let (database, revision) = crate::store::read_usage_revision(&self.conn)?;
        if let Some(cursor) = provided {
            if cursor.scope != scope || cursor.database != database || cursor.revision != revision {
                return Err(LlmusageError::StaleSessionCursor);
            }
            return Ok(cursor);
        }
        Ok(Cursor {
            scope,
            database,
            revision,
            after: None,
        })
    }

    fn read_recent_page(
        &self,
        selection: SqlFilter,
        limit: u32,
        mut current: Cursor,
    ) -> Result<RecentSessionPage> {
        let after = current.after.take();
        let first_cursor = after.is_none().then(|| current.encode());
        let mut params = selection.params().to_vec();
        let boundary = if let Some((at, id)) = after {
            params.extend([Value::Text(at.clone()), Value::Text(at), Value::Text(id)]);
            "WHERE last_at < ? OR (last_at = ? AND canonical_id > ?)"
        } else {
            ""
        };
        let sql = recent_sql(&selection, boundary);
        params.push(Value::Integer(i64::from(limit) + 1));
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt
            .query_map(params_from_iter(params), |r| {
                Ok(RecentSession {
                    session_id: r.get(0)?,
                    session_label: r.get(1)?,
                    project_label: r.get(2)?,
                    source: r.get(3)?,
                    last_event_at: r.get(4)?,
                    event_count: r.get(5)?,
                    total_tokens: r.get(6)?,
                    priced_records: r.get(7)?,
                    cost_usd: r.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let next_cursor = if rows.len() > limit as usize {
            rows.pop();
            let last = rows.last().expect("positive page size");
            current.after = Some((last.last_event_at.clone(), last.session_id.clone()));
            Some(current.encode())
        } else {
            None
        };
        Ok(RecentSessionPage {
            rows,
            first_cursor,
            next_cursor,
        })
    }
}

fn recent_sql(selection: &SqlFilter, boundary: &str) -> String {
    let identity = report_session_identity_sql("e");
    let instant = super::filter::utc_instant_sql("event_at");
    format!("WITH sessions AS (
        SELECT {identity} AS canonical_id, MIN(NULLIF(session_label,'')), MIN(NULLIF(project_label,'')),
               CASE WHEN MIN(source)=MAX(source) THEN MIN(source) END,
               MAX({instant}) AS last_at,
               COUNT(*), SUM(total_tokens), COUNT(*) FILTER (WHERE {PRICED}),
               COALESCE(SUM(cost_with_cache_usd) FILTER (WHERE {PRICED}),0.0)
        FROM usage_event e {} GROUP BY canonical_id
    ) SELECT * FROM sessions {boundary} ORDER BY last_at DESC, canonical_id LIMIT ?", selection.where_sql())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppPaths, Store};

    #[test]
    fn recent_query_plan_stays_bounded_on_later_pages() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::new(&AppPaths::with_root(temp.path().to_owned())?)?;
        store.bootstrap()?;
        let conn = if let Some(path) = std::env::var_os("LLMUSAGE_RECENT_PLAN_FIXTURE") {
            let conn = rusqlite::Connection::open_with_flags(
                path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            crate::store::sqlite_functions::register_functions(&conn)?;
            conn
        } else {
            store.open_connection()?
        };
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM usage_event", [], |r| r.get(0))?;
        println!("plan fixture events={count}");
        let selection = QueryFilter::default().event_filter(Some("e"));
        for (boundary, mut params) in [
            ("", vec![]),
            (
                "WHERE last_at < ? OR (last_at = ? AND canonical_id > ?)",
                vec![
                    Value::Text("t".into()),
                    Value::Text("t".into()),
                    Value::Text("id".into()),
                ],
            ),
        ] {
            let sql = recent_sql(&selection, boundary);
            assert!(sql.ends_with("LIMIT ?"));
            params.push(Value::Integer(21));
            let plan = super::super::explain_query_plan(&conn, &sql, params_from_iter(params))?;
            println!("{}", plan.join(" | "));
            assert!(plan.iter().any(|line| line.contains("sessions")));
        }
        Ok(())
    }
}
