use std::sync::{Arc, OnceLock};

use chrono::{DateTime, Utc};
use llmusage::{
    AppPaths, Dashboard, QueryFilter,
    query::{
        HourOfWeekCell, LogsPage, LogsQuery, RecentSessionPage, RecordScope, SessionAnalysis,
        TopSessionRow, TopSessionsQuery, TopSessionsSort,
    },
};

use super::{Cancel, LoadError, Reader, records::PAGE_SIZE};
use crate::scope::{Resolved, Scope};

// All panels, sort requests and member cursors belong to one applied selection.
// The first worker pins the database and resolved local zone. Other workers may
// finish independently, but cannot append results from a different snapshot.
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

    pub fn matches(&self, scope: &Scope, cutoff: DateTime<Utc>) -> bool {
        self.scope == *scope && self.cutoff == cutoff
    }

    fn resolve(&self, current: &str) -> Result<Resolved, LoadError> {
        let resolved = self
            .scope
            .resolve(self.cutoff)
            .map_err(|_| LoadError::Failed)?;
        let (revision, zone) = self
            .version
            .get_or_init(|| (current.to_owned(), resolved.timezone.clone()));
        if revision != current || *zone != resolved.timezone {
            return Err(LoadError::Changed);
        }
        Ok(resolved)
    }

    pub fn check(self: &Arc<Self>, cancel: &Cancel) -> Result<(), LoadError> {
        let selected = self.clone();
        self.reader.read(&self.paths, cancel, move |read| {
            selected.resolve(read.revision).map(|_| ())
        })
    }

    fn query<T: Send + 'static>(
        self: &Arc<Self>,
        cancel: &Cancel,
        fetch: impl FnOnce(&Dashboard, QueryFilter) -> Result<T, LoadError> + Send + 'static,
    ) -> Result<T, LoadError> {
        let selected = self.clone();
        self.reader.read(&self.paths, cancel, move |read| {
            let resolved = selected.resolve(read.revision)?;
            fetch(&read.dashboard(resolved.window)?, resolved.filter)
        })
    }

    pub fn analysis(self: &Arc<Self>, cancel: &Cancel) -> Result<SessionAnalysis, LoadError> {
        self.query(cancel, |db, filter| Ok(db.session_analysis(&filter)?))
    }

    pub fn week(self: &Arc<Self>, cancel: &Cancel) -> Result<Vec<HourOfWeekCell>, LoadError> {
        self.query(cancel, |db, filter| Ok(db.hour_of_week(&filter)?))
    }

    pub fn recent(
        self: &Arc<Self>,
        cursor: Option<String>,
        cancel: &Cancel,
    ) -> Result<RecentSessionPage, LoadError> {
        self.query(cancel, move |db, filter| {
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
        cursor: Option<String>,
        cancel: &Cancel,
    ) -> Result<LogsPage, LoadError> {
        // LogsQuery::session also matches label substrings. Only RecordScope
        // applies the ranking's exact report identity, including legacy keys.
        if key.is_empty() {
            return Err(LoadError::Failed);
        }
        let drill = RecordScope::parse(None, None, Some(&key)).map_err(|_| LoadError::Failed)?;
        self.query(cancel, move |db, filter| {
            Ok(db.record_logs(
                &LogsQuery {
                    filter,
                    page_size: PAGE_SIZE,
                    cursor,
                    ..LogsQuery::default()
                },
                &drill,
            )?)
        })
    }

    pub fn ranking(
        self: &Arc<Self>,
        sort: TopSessionsSort,
        cancel: &Cancel,
    ) -> Result<Vec<TopSessionRow>, LoadError> {
        self.query(cancel, move |db, filter| {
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
