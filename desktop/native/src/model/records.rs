use std::sync::Arc;

use chrono::{DateTime, Utc};
use llmusage::{
    AppPaths, ReportTimezone,
    query::{LogRecord, LogsQuery, RecordScope, StatisticsSummary},
};

use super::{Cancel, LoadError, Reader};
use crate::scope::{Resolved, Scope};

pub(crate) const PAGE_SIZE: u32 = 20;

// An opaque logs cursor alone cannot identify the selection or the database
// that produced it. Keep both with the cursor, including for the way back.
pub(crate) struct Selection {
    pub scope: Scope,
    pub cutoff: DateTime<Utc>,
    pub timezone: ReportTimezone,
    pub totals: StatisticsSummary,
    revision: String,
    drill: RecordScope,
}

impl Selection {
    fn resolve(&self, revision: &str) -> Result<Resolved, LoadError> {
        if self.revision != revision {
            return Err(LoadError::Changed);
        }
        let resolved = self
            .scope
            .resolve(self.cutoff)
            .map_err(|_| LoadError::Failed)?;
        if self.timezone != resolved.filter.timezone {
            return Err(LoadError::Changed);
        }
        Ok(resolved)
    }
}

#[derive(Clone)]
pub(crate) struct Position {
    pub selection: Arc<Selection>,
    cursor: Option<String>,
}

pub(crate) enum Request {
    First(Scope, DateTime<Utc>),
    At(Position),
}

pub(crate) struct Page {
    pub position: Position,
    pub rows: Vec<LogRecord>,
    next_cursor: Option<String>,
}

impl Page {
    pub fn has_next(&self) -> bool {
        self.next_cursor.is_some()
    }

    pub fn next(&self) -> Option<Position> {
        Some(Position {
            selection: self.position.selection.clone(),
            cursor: Some(self.next_cursor.clone()?),
        })
    }
}

impl Reader {
    pub(crate) fn records(
        &self,
        paths: &AppPaths,
        request: Request,
        cancel: &Cancel,
    ) -> Result<Page, LoadError> {
        self.read(paths, cancel, move |read| {
            let resolved = match &request {
                Request::First(scope, cutoff) => {
                    scope.resolve(*cutoff).map_err(|_| LoadError::Failed)?
                }
                Request::At(at) => at.selection.resolve(read.revision)?,
            };
            let dashboard = read.dashboard(resolved.window)?;
            let position = match request {
                Request::First(scope, cutoff) => Position {
                    selection: Arc::new(Selection {
                        scope,
                        cutoff,
                        timezone: resolved.filter.timezone.clone(),
                        totals: dashboard.statistics_summary(&resolved.filter)?,
                        revision: read.revision.to_owned(),
                        drill: RecordScope::default(),
                    }),
                    cursor: None,
                },
                Request::At(at) => at,
            };
            read.task.check()?;
            let logs = dashboard.record_logs(
                &LogsQuery {
                    filter: resolved.filter,
                    page_size: PAGE_SIZE,
                    cursor: position.cursor.clone(),
                    ..LogsQuery::default()
                },
                &position.selection.drill,
            )?;
            Ok(Page {
                position,
                rows: logs.records,
                next_cursor: logs.next_cursor,
            })
        })
    }

    // A timer need only validate the existing selection, not re-scan the
    // history or interrupt a reader who has an archive open.
    pub(crate) fn check_records(
        &self,
        paths: &AppPaths,
        selection: Arc<Selection>,
        cancel: &Cancel,
    ) -> Result<(), LoadError> {
        self.read(paths, cancel, move |read| {
            selection.resolve(read.revision).map(|_| ())
        })
    }

    pub(crate) fn record_archive(
        &self,
        paths: &AppPaths,
        selection: Arc<Selection>,
        key: String,
        cancel: &Cancel,
    ) -> Result<Option<String>, LoadError> {
        self.read(paths, cancel, move |read| {
            let resolved = selection.resolve(read.revision)?;
            let dashboard = read.dashboard(resolved.window)?;
            let mut logs = dashboard.record_logs(
                &LogsQuery {
                    filter: resolved.filter,
                    event_key: Some(key.clone()),
                    ..LogsQuery::default()
                },
                &selection.drill,
            )?;
            let row = logs.records.pop().filter(|row| row.event_key == key);
            Ok(row.ok_or(LoadError::Changed)?.raw_json)
        })
    }
}

#[cfg(test)]
#[path = "records/tests.rs"]
mod tests;
