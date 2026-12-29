//! One ordered event stream. Keep the current session and at most 50 winners.
use chrono::{DateTime, FixedOffset};
use rusqlite::{Row, params_from_iter};

use super::{Dashboard, TopSessionRow, active_gap, session_time_span};
use crate::{
    error::Result,
    query::{filter::SqlFilter, statistics::SqliteFloatSum},
};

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
               CASE WHEN {PRICED} THEN e.cost_with_cache_usd END
        FROM {input} ORDER BY session_key, instant"
    )
}

pub(super) fn load(
    db: &Dashboard,
    sql: &str,
    filter: &SqlFilter,
    limit: usize,
) -> Result<Vec<TopSessionRow>> {
    let mut statement = db.conn.prepare(sql)?;
    let mut events = statement.query(params_from_iter(filter.params()))?;
    let mut best = Vec::with_capacity(limit);
    let mut current: Option<Session> = None;
    while let Some(event) = events.next()? {
        let id = event.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
        if current.as_ref().is_none_or(|s| s.row.session_id != id) {
            if let Some(session) = current.take() {
                session.rank(&mut best, limit);
            }
            current = Some(Session::new(id, event.get(5)?));
        }
        current.as_mut().expect("session started").push(event)?;
    }
    if let Some(session) = current {
        session.rank(&mut best, limit);
    }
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
        row.span_minutes = session_time_span(&[&row.first_event_at, &row.last_event_at]).0;
    }
    Ok(best)
}

struct Session {
    row: TopSessionRow,
    cost: SqliteFloatSum,
    first: Option<DateTime<FixedOffset>>,
    previous: Option<DateTime<FixedOffset>>,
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
            first: None,
            previous: None,
        }
    }

    fn push(&mut self, event: &Row<'_>) -> rusqlite::Result<()> {
        let row = &mut self.row;
        choose_label(&mut row.session_label, event.get_ref(3)?.as_str_or_null()?);
        choose_label(&mut row.project_label, event.get_ref(4)?.as_str_or_null()?);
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
        let raw = event.get_ref(2)?.as_str()?;
        let current = DateTime::parse_from_rfc3339(instant).ok();
        // Match MIN/MAX of the normalized instant followed by its raw spelling.
        if row.first_event_at.is_empty()
            || (current == self.first && raw < row.first_event_at.as_str())
        {
            row.first_event_at.clear();
            row.first_event_at.push_str(raw);
            self.first = current;
        }
        if self.previous != current || raw > row.last_event_at.as_str() {
            row.last_event_at.clear();
            row.last_event_at.push_str(raw);
        }
        // Chrono represents leap seconds with extra nanoseconds. They
        // break adjacency because SQLite unixepoch returns NULL for :60.
        if let (Some(now), Some(previous)) = (current, self.previous)
            && now.timestamp_subsec_nanos() < 1_000_000_000
            && previous.timestamp_subsec_nanos() < 1_000_000_000
        {
            row.active_minutes += active_gap((now - previous).num_minutes());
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

fn choose_label(label: &mut Option<String>, value: Option<&str>) {
    if let Some(text) = value.filter(|s| !s.is_empty())
        && label.as_deref().is_none_or(|old| text < old)
    {
        *label = Some(text.to_owned());
    }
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
