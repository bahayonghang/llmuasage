mod import;

use chrono::{DateTime, Utc};
use llmusage::{
    AppPaths, SourceDiagnostics,
    query::{PricingGroup, SyncMetricsPayload, SyncSourcePayload},
    store::{UsageRevisionObserver, WorkerLockMeta, latest_schema_version},
};

pub(crate) use import::{Phase, Receipt, SyncLife, import_preview};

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
                    let legacy = db.legacy_sources(filter.source)?;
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
                Section::Models | Section::Costs => {
                    let group = match section {
                        Section::Costs => PricingGroup::SourceModel,
                        _ => PricingGroup::Model,
                    };
                    let prices = db.pricing_page(filter, group, page, PAGE_SIZE)?;
                    report.page = prices.page;
                    report.count = prices.total;
                    for r in prices.rows {
                        let (name, detail) = if let Some(source) = r.source {
                            (
                                format!("{source} · {}", r.model),
                                Detail::Cost {
                                    priced: r.priced,
                                    usd: r.cost_usd,
                                },
                            )
                        } else {
                            (
                                r.model,
                                Detail::Model {
                                    input: r.input,
                                    output: r.output,
                                    cache_read: r.cache_read,
                                    cache_write: r.cache_write,
                                    reasoning: r.reasoning,
                                    pricing: r.pricing,
                                    priced: r.priced,
                                    usd: r.cost_usd,
                                },
                            )
                        };
                        report.rows.push(Row {
                            name,
                            tokens: r.total_tokens,
                            events: Some(r.events),
                            detail,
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
