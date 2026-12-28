mod import;

use chrono::{DateTime, Utc};
use llmusage::{
    AppPaths, SourceDiagnostics, SourceKind,
    query::{SyncMetricsPayload, SyncSourcePayload},
    sources::registered_source_descriptors,
    store::{UsageRevisionObserver, WorkerLockMeta, latest_schema_version},
};

pub(crate) use import::{Phase, SyncLife, import_preview};

use super::{Budget, Cancel, LOAD_TIMEOUT, LoadError, Reader, Store};
use crate::scope::Scope;

pub(crate) const PAGE_SIZE: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Sync,
    Diagnostics,
    Trends,
    Models,
    Sources,
    Hosts,
    Projects,
    Costs,
}

pub(crate) struct Row {
    pub name: String,
    pub tokens: i64,
    pub events: Option<i64>,
    pub detail: Detail,
}

pub(crate) enum Detail {
    Trend,
    Model {
        input: i64,
        output: i64,
        cache_read: i64,
        cache_write: i64,
        reasoning: i64,
        pricing: String,
        priced: i64,
        usd: Option<f64>,
    },
    Source(Option<String>),
    Host {
        key: String,
        latest: Option<String>,
    },
    Project {
        key: String,
        reference: Option<String>,
    },
    Cost {
        priced: i64,
        usd: Option<f64>,
    },
}

impl Row {
    pub(crate) fn filter(&self, scope: &Scope) -> Option<Scope> {
        let (key, host) = match &self.detail {
            Detail::Host { key, .. } => (key, true),
            Detail::Project { key, .. } => (key, false),
            _ => return None,
        };
        if key.trim().is_empty() {
            return None;
        }
        let mut next = scope.clone();
        if host {
            next.host_id.clone_from(key);
        } else {
            next.project_hash.clone_from(key);
        }
        Some(next)
    }
}

#[derive(Debug)]
pub(crate) struct Run {
    pub command: &'static str,
    pub status: &'static str,
    pub at: String,
}

// Persisted diagnostics can include arbitrary command text, paths, failed
// inputs and provider errors. Only transport closed labels and parsed times.
impl Run {
    fn new(command: &str, status: &str, at: &str) -> Self {
        let command = match command {
            "sync" => "sync",
            "sync --rebuild" => "sync --rebuild",
            "hook-run" => "hook-run",
            "init" => "init",
            "serve" => "serve",
            _ => "llmusage",
        };
        let status = match status {
            "success" => "success",
            "failed" => "failed",
            "running" => "running",
            "aborted" => "aborted",
            "cancelled" => "cancelled",
            _ => "?",
        };
        Self {
            command,
            status,
            at: timestamp(at),
        }
    }
}

fn timestamp(raw: &str) -> String {
    DateTime::parse_from_rfc3339(raw)
        .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(|_| "?".into())
}

fn holder(lock: WorkerLockMeta) -> String {
    let kind = match lock.holder_kind.as_str() {
        "cli" => "cli",
        "library" => "library",
        "hook" => "hook",
        _ => "?",
    };
    format!(
        "{kind} · PID {} · {}",
        lock.holder_pid,
        timestamp(&lock.acquired_at)
    )
}

pub(crate) struct Center {
    pub last: Option<Run>,
    pub metrics: SyncMetricsPayload,
    pub sources: Vec<SyncSourcePayload>,
    pub legacy: Vec<&'static str>,
}

#[derive(Default)]
pub(crate) struct Report {
    // A lock-only response has no statistics snapshot.
    pub revision: Option<String>,
    pub timezone: String,
    pub holder: Option<String>,
    pub center: Option<Center>,
    pub diagnostics: Vec<SourceDiagnostics>,
    pub failures: Vec<Run>,
    pub rows: Vec<Row>,
    pub count: usize,
    pub page: usize,
}

impl Report {
    // Only project rows on the visible page, preserving Dashboard ordering.
    fn visible<T>(&mut self, rows: Vec<T>, page: usize) -> impl Iterator<Item = T> + use<T> {
        self.count = rows.len();
        self.page = page.min(self.count.saturating_sub(1) / PAGE_SIZE);
        rows.into_iter().skip(self.page * PAGE_SIZE).take(PAGE_SIZE)
    }
}

impl Reader {
    pub(crate) fn status(
        &self,
        paths: &AppPaths,
        scope: &Scope,
        cutoff: DateTime<Utc>,
        section: Section,
        page: usize,
        cancel: &Cancel,
    ) -> Result<Report, LoadError> {
        let scope = scope.clone();
        let budget = Budget::foreground(LOAD_TIMEOUT);
        let result = self.project(paths, cancel, budget, move |read| {
            let resolved = scope.resolve(cutoff).map_err(|_| LoadError::Failed)?;
            let db = read.dashboard(resolved.window)?;
            let filter = &resolved.filter;
            let mut report = Report {
                revision: Some(read.revision.to_owned()),
                timezone: resolved.timezone,
                ..Report::default()
            };
            match section {
                Section::Sync => {
                    let center = db.sync_command_center(filter)?;
                    let mut legacy = Vec::new();
                    for source in registered_source_descriptors() {
                        read.task.check()?;
                        if source.capabilities.parser
                            && filter.source.is_none_or(|id| id == source.kind)
                            && read.store.has_legacy_token_accounting(source.kind)?
                        {
                            legacy.push(source.stable_id);
                        }
                    }
                    report.holder = read
                        .state
                        .observer
                        .observe_runtime(read.store)?
                        .worker_lock
                        .map(holder);
                    report.center = Some(Center {
                        last: center.last_run.map(|r| {
                            Run::new(
                                &r.command,
                                &r.status,
                                r.finished_at.as_ref().unwrap_or(&r.started_at),
                            )
                        }),
                        metrics: center.metrics,
                        sources: center.sources,
                        legacy,
                    });
                }
                Section::Diagnostics => {
                    let diagnostics = db.diagnostics()?;
                    report.diagnostics = diagnostics.by_source;
                    report.failures = diagnostics
                        .recent_failures
                        .into_iter()
                        .map(|r| {
                            Run::new(
                                &r.command,
                                &r.status,
                                r.finished_at.as_ref().unwrap_or(&r.started_at),
                            )
                        })
                        .collect();
                }
                Section::Trends => {
                    let window = scope
                        .validate()
                        .map_err(|_| LoadError::Failed)?
                        .trend_window;
                    report.rows = report
                        .visible(db.trends(window, filter)?, page)
                        .map(|r| Row {
                            name: r.label,
                            tokens: r.total_tokens,
                            events: None,
                            detail: Detail::Trend,
                        })
                        .collect();
                }
                Section::Models => {
                    for r in report.visible(db.model_breakdown(filter)?, page) {
                        let (priced, usd) = match r.pricing_status.as_str() {
                            "unpriced" => (0, None),
                            "mixed" => {
                                read.task.check()?;
                                let mut model = filter.clone();
                                model.model = Some(r.model.clone());
                                let summary = db.statistics_summary(&model)?;
                                (summary.priced_records, summary.cost_usd)
                            }
                            _ => (r.event_count, Some(r.cost_with_cache_usd)),
                        };
                        report.rows.push(Row {
                            name: r.model,
                            tokens: r.total_tokens,
                            events: Some(r.event_count),
                            detail: Detail::Model {
                                input: r.input_tokens,
                                output: r.output_tokens,
                                cache_read: r.cache_read_tokens,
                                cache_write: r.cache_creation_tokens,
                                reasoning: r.reasoning_output_tokens,
                                pricing: r.pricing_status,
                                priced,
                                usd,
                            },
                        });
                    }
                }
                Section::Sources => {
                    report.rows = report
                        .visible(db.source_breakdown(filter)?, page)
                        .map(|r| Row {
                            name: r.source,
                            tokens: r.total_tokens,
                            events: Some(r.event_count),
                            detail: Detail::Source(r.last_event_at),
                        })
                        .collect();
                }
                Section::Hosts => {
                    report.rows = report
                        .visible(db.host_breakdown(filter)?, page)
                        .map(|r| Row {
                            name: r.label,
                            tokens: r.total_tokens,
                            events: Some(r.event_count),
                            detail: Detail::Host {
                                key: r.host_id,
                                latest: r.last_event_at,
                            },
                        })
                        .collect();
                }
                Section::Projects => {
                    report.rows = report
                        .visible(db.project_breakdown(filter)?, page)
                        .map(|r| Row {
                            name: r.project_label,
                            tokens: r.total_tokens,
                            events: Some(r.event_count),
                            detail: Detail::Project {
                                key: r.project_hash,
                                reference: r.project_ref,
                            },
                        })
                        .collect();
                }
                Section::Costs => {
                    // CostLine has no coverage field. Use the same exact scoped
                    // summary as Overview so zero never implies free by default.
                    for r in report.visible(db.cost_breakdown(filter)?, page) {
                        read.task.check()?;
                        let mut pair = filter.clone();
                        pair.source =
                            Some(SourceKind::parse_id(&r.source).ok_or(LoadError::Failed)?);
                        pair.model = Some(r.model.clone());
                        let price = db.statistics_summary(&pair)?;
                        report.rows.push(Row {
                            name: format!("{} · {}", r.source, r.model),
                            tokens: r.total_tokens,
                            events: Some(r.event_count),
                            detail: Detail::Cost {
                                priced: price.priced_records,
                                usd: price.cost_usd,
                            },
                        });
                    }
                }
            }
            Ok(report)
        });
        let cause = match result {
            Err(error @ (LoadError::Locked | LoadError::Changed)) if section == Section::Sync => {
                error
            }
            other => return other,
        };
        // An external importer can hold the bootstrap lease or commit between
        // the two revision reads. Only report its live owner, never mixed totals.
        let paths = paths.clone();
        self.workers.run_with(cancel, budget, move |_| {
            let observed =
                UsageRevisionObserver::default().observe_runtime(&Store::new(&paths)?)?;
            if observed.schema_version > latest_schema_version() {
                return Err(LoadError::TooNew);
            }
            let owner = observed.worker_lock.ok_or(cause)?;
            Ok(Report {
                holder: Some(holder(owner)),
                ..Report::default()
            })
        })
    }
}

#[cfg(test)]
mod tests;
