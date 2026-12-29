use std::sync::{Arc, OnceLock, Weak};

use chrono::{DateTime, Utc};
use llmusage::{
    AppPaths, Dashboard, QueryFilter,
    query::{
        HourOfWeekCell, LogRecord, LogsQuery, RecentSessionPage, RecordScope, SessionAnalysis,
        TopSessionRow, TopSessionsQuery, TopSessionsSort,
    },
};

use super::{Cancel, LoadError, Read, Reader, records::PAGE_SIZE};
use crate::scope::{Resolved, Scope};

// The shared log cursor only carries (timestamp, event key). A member page
// additionally belongs to one exact session in one pinned report selection.
#[derive(Clone, Debug)]
pub(crate) struct MemberCursor {
    selection: Weak<Sessions>,
    session: String,
    cursor: String,
}

#[derive(Debug)]
pub(crate) struct MemberPage {
    pub records: Vec<LogRecord>,
    pub next_cursor: Option<MemberCursor>,
}

enum Request {
    Projection,
    Bound,
}

// The first validated result pins the database and resolved local zone for
// all panels, sort requests and member cursors in this selection.
pub(crate) struct Sessions {
    reader: Reader,
    paths: Arc<AppPaths>,
    scope: Scope,
    cutoff: DateTime<Utc>,
    version: OnceLock<(String, String)>,
}

impl Sessions {
    pub fn new(
        reader: Reader,
        paths: Arc<AppPaths>,
        scope: Scope,
        cutoff: DateTime<Utc>,
    ) -> Arc<Self> {
        Arc::new(Self {
            reader,
            paths,
            scope,
            cutoff,
            version: OnceLock::new(),
        })
    }

    pub fn revision(&self) -> Option<String> {
        self.version.get().map(|(revision, _)| revision.clone())
    }

    pub fn matches(&self, scope: &Scope, cutoff: DateTime<Utc>) -> bool {
        self.scope == *scope && self.cutoff == cutoff
    }

    fn resolve(&self, current: &str) -> Result<Resolved, LoadError> {
        let resolved = self
            .scope
            .resolve(self.cutoff)
            .map_err(|_| LoadError::Failed)?;
        if let Some((revision, zone)) = self.version.get()
            && (revision != current || *zone != resolved.timezone)
        {
            return Err(LoadError::Changed);
        }
        Ok(resolved)
    }

    pub fn check(self: &Arc<Self>, cancel: &Cancel) -> Result<(), LoadError> {
        // A failed first load left no snapshot to validate. Refresh must retry it.
        self.version.get().ok_or(LoadError::Changed)?;
        let selected = self.clone();
        self.reader.read(&self.paths, cancel, move |read| {
            selected.resolve(read.revision).map(|_| ())
        })
    }

    fn query<T: Send + 'static>(
        self: &Arc<Self>,
        cancel: &Cancel,
        request: Request,
        mut fetch: impl FnMut(&Dashboard, QueryFilter) -> Result<T, LoadError> + Send + 'static,
    ) -> Result<T, LoadError> {
        let selected = self.clone();
        let unpinned = self.version.get().is_none();
        let load = move |read: &Read<'_>| {
            let resolved = selected.resolve(read.revision)?;
            let value = fetch(&read.dashboard(resolved.window)?, resolved.filter)?;
            let version = unpinned.then(|| (read.revision.to_owned(), resolved.timezone));
            Ok((value, version))
        };
        let (value, version) = match request {
            Request::Projection if unpinned => {
                self.reader.read_projection(&self.paths, cancel, load)
            }
            _ => self.reader.read(&self.paths, cancel, load),
        }?;
        // A sibling may have finished between resolve and the final revision
        // check. Only publish if we won the pin or agree with its winner.
        if let Some(version) = version
            && let Err(other) = self.version.set(version)
            && self.version.get() != Some(&other)
        {
            return Err(LoadError::Changed);
        }
        Ok(value)
    }

    pub fn analysis(self: &Arc<Self>, cancel: &Cancel) -> Result<SessionAnalysis, LoadError> {
        self.query(cancel, Request::Projection, |db, filter| {
            Ok(db.session_analysis(&filter)?)
        })
    }

    pub fn week(self: &Arc<Self>, cancel: &Cancel) -> Result<Vec<HourOfWeekCell>, LoadError> {
        self.query(cancel, Request::Projection, |db, filter| {
            Ok(db.hour_of_week(&filter)?)
        })
    }

    pub fn recent(
        self: &Arc<Self>,
        cursor: Option<String>,
        cancel: &Cancel,
    ) -> Result<RecentSessionPage, LoadError> {
        let request = if cursor.is_some() {
            Request::Bound
        } else {
            Request::Projection
        };
        self.query(cancel, request, move |db, filter| {
            Ok(db.recent_sessions(
                &filter,
                &RecordScope::default(),
                PAGE_SIZE,
                cursor.as_deref(),
            )?)
        })
    }

    pub fn members(
        self: &Arc<Self>,
        key: String,
        cursor: Option<MemberCursor>,
        cancel: &Cancel,
    ) -> Result<MemberPage, LoadError> {
        // LogsQuery::session also matches label substrings. Only RecordScope
        // applies the ranking's exact report identity, including legacy keys.
        if key.is_empty() {
            return Err(LoadError::Failed);
        }
        let selection = Arc::downgrade(self);
        if let Some(after) = &cursor
            && (after.session != key || !selection.ptr_eq(&after.selection))
        {
            return Err(LoadError::Changed);
        }
        let drill = RecordScope::parse(None, None, Some(&key)).map_err(|_| LoadError::Failed)?;
        let mut logs = LogsQuery {
            page_size: PAGE_SIZE,
            cursor: cursor.map(|after| after.cursor),
            ..LogsQuery::default()
        };
        let page = self.query(cancel, Request::Bound, move |db, filter| {
            logs.filter = filter;
            Ok(db.record_logs(&logs, &drill)?)
        })?;
        Ok(MemberPage {
            records: page.records,
            next_cursor: page.next_cursor.map(|cursor| MemberCursor {
                selection,
                session: key,
                cursor,
            }),
        })
    }

    pub fn ranking(
        self: &Arc<Self>,
        sort: TopSessionsSort,
        cancel: &Cancel,
    ) -> Result<Vec<TopSessionRow>, LoadError> {
        self.query(cancel, Request::Projection, move |db, filter| {
            Ok(db.ranked_sessions(&TopSessionsQuery {
                filter,
                sort,
                limit: 10,
            })?)
        })
    }
}

#[cfg(test)]
#[path = "sessions/tests.rs"]
mod tests;
