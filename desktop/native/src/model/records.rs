use std::sync::Arc;

use chrono::{DateTime, NaiveDate, Utc};
use llmusage::{
    AppPaths, QueryFilter, ReportTimezone, SourceKind,
    query::{
        HeatmapPoint, LogRecord, LogsPage, LogsQuery, RecordScope, StatisticsDistribution,
        StatisticsMetric, StatisticsPeriod, StatisticsSplit, StatisticsSummary,
    },
};

use super::{Budget, Cancel, LOAD_TIMEOUT, LoadError, Reader};
use crate::scope::{Resolved, Scope};

pub(crate) const PAGE_SIZE: u32 = 20;

#[derive(Clone, Copy)]
pub(crate) struct Chart {
    pub metric: StatisticsMetric,
    pub split: StatisticsSplit,
}

impl Default for Chart {
    fn default() -> Self {
        Self {
            metric: StatisticsMetric::Tokens,
            split: StatisticsSplit::Model,
        }
    }
}

// Never write a temporary constraint into the report Scope. Dates narrow
// calendar coverage and bucket granularity, while the UTC bounds retain both
// partial hours and distinguish the two occurrences of a repeated hour.
#[derive(Clone, Default)]
pub(crate) struct Drill {
    source: Option<SourceKind>,
    model: Option<String>,
    dates: Option<(NaiveDate, NaiveDate)>,
    period: Option<(DateTime<Utc>, DateTime<Utc>)>,
    exact: RecordScope,
}

impl Drill {
    fn apply(&self, filter: &mut QueryFilter) {
        if let Some((start, end)) = self.dates {
            filter.since = Some(filter.since.map_or(start, |date| date.max(start)));
            filter.until = Some(filter.until.map_or(end, |date| date.min(end)));
        }
        if let Some(source) = self.source {
            filter.source = Some(source);
        }
        if let Some(model) = &self.model {
            filter.model = Some(model.clone());
        }
    }
}

pub(crate) struct Calendar {
    pub days: Vec<HeatmapPoint>,
    selection: Arc<Selection>,
}

impl Calendar {
    pub fn day(&self, index: usize) -> Option<Drill> {
        let cell = self.days.get(index)?;
        let date = cell.date.parse().ok()?;
        let parent = &self.selection.drill;
        if cell.event_count == 0 || parent.dates == Some((date, date)) {
            return None;
        }
        Some(Drill {
            dates: Some((date, date)),
            ..parent.clone()
        })
    }
}

// An opaque logs cursor alone cannot identify the selection or the database
// that produced it. Keep both with the cursor, including for the way back.
pub(crate) struct Selection {
    pub scope: Scope,
    pub cutoff: DateTime<Utc>,
    pub timezone: ReportTimezone,
    pub totals: StatisticsSummary,
    pub revision: String,
    drill: Drill,
}

impl Selection {
    fn resolve(&self, revision: &str) -> Result<Resolved, LoadError> {
        if self.revision != revision {
            return Err(LoadError::Changed);
        }
        let mut resolved = self
            .scope
            .resolve(self.cutoff)
            .map_err(|_| LoadError::Failed)?;
        if self.timezone != resolved.filter.timezone {
            return Err(LoadError::Changed);
        }
        self.drill.apply(&mut resolved.filter);
        Ok(resolved)
    }

    pub fn period(&self, period: &StatisticsPeriod) -> Option<Drill> {
        let bounds = (period.start_at, period.end_at);
        if self.drill.period.is_some_and(|(start, end)| {
            bounds == (start, end) || bounds.0 < start || bounds.1 > end
        }) {
            return None;
        }
        let dates = (period.since.parse().ok()?, period.until.parse().ok()?);
        if self
            .drill
            .dates
            .is_some_and(|(a, b)| dates.0 < a || dates.1 > b)
        {
            return None;
        }
        let exact = RecordScope::parse(
            Some(&period.start_at.to_rfc3339()),
            Some(&period.end_at.to_rfc3339()),
            None,
        )
        .ok()?;
        Some(Drill {
            dates: Some(dates),
            period: Some(bounds),
            exact,
            ..self.drill.clone()
        })
    }

    pub fn named(&self, split: StatisticsSplit, name: &str) -> Option<Drill> {
        if name.is_empty() || name.trim() != name {
            return None;
        }
        match split {
            StatisticsSplit::Model if self.scope.model.is_empty() && self.drill.model.is_none() => {
                Some(Drill {
                    model: Some(name.to_owned()),
                    ..self.drill.clone()
                })
            }
            StatisticsSplit::Source
                if self.scope.source.is_empty() && self.drill.source.is_none() =>
            {
                let source = SourceKind::parse_id(name)?;
                (source.as_str() == name).then(|| Drill {
                    source: Some(source),
                    ..self.drill.clone()
                })
            }
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Position {
    pub selection: Arc<Selection>,
    cursor: Option<String>,
}

impl Position {
    fn first(
        scope: Scope,
        cutoff: DateTime<Utc>,
        drill: Drill,
        timezone: ReportTimezone,
        totals: StatisticsSummary,
        revision: String,
    ) -> Self {
        Self {
            selection: Arc::new(Selection {
                scope,
                cutoff,
                drill,
                timezone,
                totals,
                revision,
            }),
            cursor: None,
        }
    }

    fn page(self, logs: LogsPage) -> Page {
        Page {
            position: self,
            rows: logs.records,
            next_cursor: logs.next_cursor,
        }
    }
}

pub(crate) enum Request {
    First(Scope, DateTime<Utc>, Drill),
    Drill(Arc<Selection>, Drill),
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
    /// Only a fresh, independent first page can start a new snapshot.
    /// Existing selections and their cursors keep the ordinary revision fence.
    pub(crate) fn import_records(
        &self,
        paths: &AppPaths,
        request: Request,
        cancel: &Cancel,
    ) -> Result<Page, LoadError> {
        let Request::First(scope, cutoff, drill) = request else {
            return self.records(paths, request, cancel);
        };
        // Each attempt registers its own SQLite interrupt. A retry still
        // shares the original deadline and cancellation signal.
        let budget = Budget::foreground(LOAD_TIMEOUT);
        for _ in 0..2 {
            let paths = paths.clone();
            let state = self.state.clone();
            let scope = scope.clone();
            let drill = drill.clone();
            let page = self.workers.run_with(cancel, budget, move |task| {
                let mut resolved = scope.resolve(cutoff).map_err(|_| LoadError::Failed)?;
                drill.apply(&mut resolved.filter);
                let mut store = llmusage::Store::new(&paths)?;
                state.prepare(&mut store, task)?;
                let Some(reader) = llmusage::Dashboard::open_record_first(
                    &store,
                    &state.observer,
                    super::BUSY_TIMEOUT,
                    resolved.window,
                )?
                else {
                    return Ok(None);
                };
                #[cfg(test)]
                if let Some(hook) = state.before_pin.get() {
                    hook(&store, task);
                }
                task.register(reader.interrupt_handle())?;
                let Some((totals, logs, revision)) =
                    reader.read(&resolved.filter, &drill.exact, PAGE_SIZE)?
                else {
                    return Ok(None);
                };
                task.check()?;
                if paths.db_path.canonicalize()? != store.paths.db_path {
                    return Err(LoadError::Changed);
                }
                let position = Position::first(
                    scope,
                    cutoff,
                    drill,
                    resolved.filter.timezone,
                    totals,
                    revision,
                );
                Ok(Some(position.page(logs)))
            })?;
            if let Some(page) = page {
                return Ok(page);
            }
        }
        Err(LoadError::Changed)
    }

    pub(crate) fn records(
        &self,
        paths: &AppPaths,
        request: Request,
        cancel: &Cancel,
    ) -> Result<Page, LoadError> {
        let load = |read: &super::Read<'_>, request| {
            let first = |scope: Scope, cutoff, drill: Drill, mut resolved: Resolved| {
                drill.apply(&mut resolved.filter);
                let dashboard = read.dashboard(resolved.window)?;
                let totals = dashboard.record_summary(&resolved.filter, &drill.exact)?;
                let position = Position::first(
                    scope,
                    cutoff,
                    drill,
                    resolved.filter.timezone.clone(),
                    totals,
                    read.revision.to_owned(),
                );
                Ok::<_, LoadError>((dashboard, resolved.filter, position))
            };
            let (dashboard, filter, position) = match request {
                Request::First(scope, cutoff, drill) => {
                    let resolved = scope.resolve(cutoff).map_err(|_| LoadError::Failed)?;
                    first(scope, cutoff, drill, resolved)?
                }
                Request::Drill(parent, drill) => {
                    let resolved = parent.resolve(read.revision)?;
                    first(parent.scope.clone(), parent.cutoff, drill, resolved)?
                }
                Request::At(at) => {
                    let resolved = at.selection.resolve(read.revision)?;
                    (read.dashboard(resolved.window)?, resolved.filter, at)
                }
            };
            read.task.check()?;
            let logs = dashboard.record_logs(
                &LogsQuery {
                    filter,
                    page_size: PAGE_SIZE,
                    cursor: position.cursor.clone(),
                    ..LogsQuery::default()
                },
                &position.selection.drill.exact,
            )?;
            Ok(position.page(logs))
        };
        // Only a new selection can move to a newer snapshot. Drill and At
        // must stay pinned to the selection the user actually saw.
        let budget = Budget::foreground(LOAD_TIMEOUT);
        match request {
            Request::First(scope, cutoff, drill) => {
                self.project(paths, cancel, budget, move |read| {
                    load(read, Request::First(scope.clone(), cutoff, drill.clone()))
                })
            }
            pinned => self.read_once(paths, cancel, budget, move |read| load(read, pinned)),
        }
    }

    pub(crate) fn record_chart(
        &self,
        paths: &AppPaths,
        selection: Arc<Selection>,
        chart: Chart,
        cancel: &Cancel,
    ) -> Result<StatisticsDistribution, LoadError> {
        self.read(paths, cancel, move |read| {
            let resolved = selection.resolve(read.revision)?;
            Ok(read.dashboard(resolved.window)?.record_distribution(
                &resolved.filter,
                chart.metric,
                Some(chart.split),
                &selection.drill.exact,
            )?)
        })
    }

    pub(crate) fn record_calendar(
        &self,
        paths: &AppPaths,
        selection: Arc<Selection>,
        cancel: &Cancel,
    ) -> Result<Calendar, LoadError> {
        self.read(paths, cancel, move |read| {
            let resolved = selection.resolve(read.revision)?;
            let days = read.dashboard(resolved.window)?.record_heatmap(
                &resolved.filter,
                365,
                &selection.drill.exact,
            )?;
            Ok(Calendar { days, selection })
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
        let budget = Budget::foreground(LOAD_TIMEOUT);
        self.read_once(paths, cancel, budget, move |read| {
            let resolved = selection.resolve(read.revision)?;
            let dashboard = read.dashboard(resolved.window)?;
            let mut logs = dashboard.record_logs(
                &LogsQuery {
                    filter: resolved.filter,
                    event_key: Some(key.clone()),
                    ..LogsQuery::default()
                },
                &selection.drill.exact,
            )?;
            let row = logs.records.pop().filter(|row| row.event_key == key);
            Ok(row.ok_or(LoadError::Changed)?.raw_json)
        })
    }
}

#[cfg(test)]
#[path = "records/tests.rs"]
mod tests;
