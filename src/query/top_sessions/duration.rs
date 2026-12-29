//! One ordered event stream. Keep the current session and at most 50 winners.
use rusqlite::{Connection, Row, params_from_iter, types::ValueRef};

use super::{Dashboard, TopSessionRow, TopSessionsQuery, active_gap, session_time_span};
use crate::{error::Result, query::statistics::SqliteFloatSum};

pub(super) fn projection(identity: &str, input: &str) -> String {
    use crate::query::statistics::{PRICED, SEPARATE_REASONING};

    let instant = crate::query::filter::utc_instant_sql("e.event_at");
    // Keep the v24 scan order for equal instants. Adding event_at to the sort
    // would change the compensated cost sum for equivalent timestamp spellings.
    format!(
        "/* top_sessions_grouped */
        SELECT {identity} AS session_key, {instant} AS instant, e.event_at,
               e.session_label, e.project_label, e.source, e.total_tokens,
               e.output_tokens + {SEPARATE_REASONING},
               CASE WHEN {PRICED} THEN e.cost_with_cache_usd END, e.session_id
        FROM {input} ORDER BY session_key, instant"
    )
}

pub(super) fn load(
    db: &Dashboard,
    query: &TopSessionsQuery,
    limit: usize,
) -> Result<Vec<TopSessionRow>> {
    let filter = &query.filter;
    let mut use_index_order = db.window.rolling_bounds().is_none()
        && filter.since.is_none()
        && filter.until.is_none()
        && filter.source.is_none()
        && filter.model.is_none()
        && filter.project_hash.is_none()
        && filter.host_id.is_none();

    // The v24 expression trims ASCII spaces. It orders IDs exactly as the
    // report unless trimming Unicode whitespace changes a key. Check in the
    // event stream, without another read in the common case. On a mismatch
    // discard the partial ranking and use the full expression in this snapshot.
    'projection: loop {
        let identity = if use_index_order {
            super::session_identity_sql("e")
        } else {
            super::report_session_identity_sql("e")
        };
        let (sql, filter) = super::grouped_sql(query, db.window, true, &identity);
        let mut statement = db.conn.prepare(&sql)?;
        let mut events = statement.query(params_from_iter(filter.params()))?;
        let mut best = Vec::with_capacity(limit);
        let mut key = String::new();
        let mut current: Option<Session> = None;
        while let Some(event) = events.next()? {
            if use_index_order && !compatible(event.get_ref(9)?) {
                use_index_order = false;
                continue 'projection;
            }
            let id = event.get_ref(0)?;
            let bytes = id.as_bytes().map_err(rusqlite::Error::from)?;
            if current
                .as_ref()
                .is_none_or(|s| s.row.session_id.as_bytes() != bytes)
            {
                if let Some(session) = current.take() {
                    session.rank(&mut best, limit);
                }
                current = Some(Session::new(
                    id.as_str().map_err(rusqlite::Error::from)?,
                    event.get(5)?,
                ));
            }
            current
                .as_mut()
                .expect("session started")
                .push(event, &db.conn, &mut key)?;
        }
        if let Some(session) = current {
            session.rank(&mut best, limit);
        }
        break finalize(best);
    }
}

fn finalize(mut best: Vec<TopSessionRow>) -> Result<Vec<TopSessionRow>> {
    for row in &mut best {
        if row.first_event_at.is_empty() {
            // As in the SQL aggregate, a session of only NULL instants cannot
            // supply the required first/last timestamp for a returned row.
            return Err(rusqlite::Error::InvalidColumnType(
                8,
                "first_event_at".into(),
                rusqlite::types::Type::Null,
            )
            .into());
        }
        // SQLite substr(key, 31) counts characters and stops at embedded NUL.
        for stamp in [&mut row.first_event_at, &mut row.last_event_at] {
            *stamp = stamp.chars().take_while(|c| *c != '\0').skip(30).collect();
        }
        row.span_minutes = session_time_span(&[&row.first_event_at, &row.last_event_at]).0;
    }
    Ok(best)
}

fn compatible(raw: ValueRef<'_>) -> bool {
    match raw {
        ValueRef::Null => true,
        ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .is_ok_and(|id| !id.contains('\0') && id.trim() == id.trim_matches(' ')),
        _ => false,
    }
}

struct Session {
    row: TopSessionRow,
    cost: SqliteFloatSum,
    previous: Option<(i64, i64)>,
}

impl Session {
    fn new(id: &str, source: String) -> Self {
        Self {
            row: TopSessionRow {
                session_id: id.to_owned(),
                session_label: None,
                project_label: None,
                source: Some(source),
                total_tokens: 0,
                output_tokens: 0,
                cost_usd: 0.0,
                priced_records: Some(0),
                span_minutes: 0,
                active_minutes: 0,
                event_count: 0,
                first_event_at: String::new(),
                last_event_at: String::new(),
            },
            cost: SqliteFloatSum::default(),
            previous: None,
        }
    }

    fn push(&mut self, event: &Row<'_>, db: &Connection, key: &mut String) -> rusqlite::Result<()> {
        let row = &mut self.row;
        choose_label(&mut row.session_label, event.get_ref(3)?)?;
        choose_label(&mut row.project_label, event.get_ref(4)?)?;
        if row.source.as_deref() != Some(event.get_ref(5)?.as_str()?) {
            row.source = None;
        }
        add_tokens(&mut row.total_tokens, event.get(6)?)?;
        add_tokens(&mut row.output_tokens, event.get(7)?)?;
        row.event_count += 1;
        if let Some(cost) = event.get::<_, Option<f64>>(8)? {
            self.cost.add(cost);
            *row.priced_records.get_or_insert(0) += 1;
        }
        let Some(instant) = event.get_ref(1)?.as_str_or_null()? else {
            self.previous = None;
            return Ok(());
        };
        // Preserve the exact MIN/MAX(instant || event_at) keys. Even distinct
        // malformed spellings can parse to the same time (or both fail).
        key.clear();
        key.push_str(instant);
        key.push_str(event.get_ref(2)?.as_str()?);
        if row.first_event_at.is_empty() || *key < row.first_event_at {
            row.first_event_at.clone_from(key);
        }
        if *key > row.last_event_at {
            std::mem::swap(key, &mut row.last_event_at);
        }
        let current = epoch(db, instant)?;
        if let (Some((seconds, nanos)), Some((prev, fraction))) = (current, self.previous) {
            let elapsed = seconds - prev - i64::from(nanos < fraction);
            row.active_minutes += active_gap(elapsed / 60);
        }
        self.previous = current;
        Ok(())
    }

    fn rank(mut self, best: &mut Vec<TopSessionRow>, limit: usize) {
        // Session keys arrive in ascending order, so earlier rows win ties.
        let at = best.partition_point(|other| other.active_minutes >= self.row.active_minutes);
        if at < limit {
            if best.len() == limit {
                best.pop();
            }
            self.row.cost_usd = self.cost.finish();
            best.insert(at, self.row);
        }
    }
}

fn epoch(db: &Connection, instant: &str) -> rusqlite::Result<Option<(i64, i64)>> {
    // The sortable key has nine fractional digits after the UTC second.
    if instant.len() == 30
        && let Some(time) = crate::store::sqlite_functions::parse_fast_utc(instant.as_bytes())
        && let Ok(nanos) = instant[20..29].parse()
    {
        return Ok(Some((time.timestamp(), nanos)));
    }
    // Use the original expression for exceptional spellings. SQLite accepts
    // 24:00:00, normalizes some invalid days, and rejects leap seconds.
    db.prepare_cached("SELECT unixepoch(substr(?1,1,19)), CAST(substr(?1,21,9) AS INTEGER)")?
        .query_row([instant], |row| {
            Ok(row.get::<_, Option<i64>>(0)?.zip(row.get(1)?))
        })
}

fn choose_label(label: &mut Option<String>, value: ValueRef<'_>) -> rusqlite::Result<()> {
    // Match SQLite BINARY ordering before validating and copying long labels.
    if let Some(text) = value.as_bytes_or_null()?.filter(|s| !s.is_empty())
        && label.as_ref().is_none_or(|old| text < old.as_bytes())
    {
        *label = Some(value.as_str()?.to_owned());
    }
    Ok(())
}

fn add_tokens(total: &mut i64, value: i64) -> rusqlite::Result<()> {
    // SQL SUM raises SQLITE_ERROR on overflow even for a session outside LIMIT.
    *total = total.checked_add(value).ok_or_else(|| {
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
            Some("integer overflow".into()),
        )
    })?;
    Ok(())
}
