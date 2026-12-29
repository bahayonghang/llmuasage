use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

use async_channel::{Receiver, Sender};
use llmusage::{
    AppPaths, JobEvent, JobRegistry, JobStatus, SourceKind, Store, SyncOptions,
    store::{UsageRevisionObserver, latest_schema_version, read_schema_version},
};
use rusqlite::{Connection, OpenFlags};

use crate::{
    model::{BUSY_TIMEOUT, Cancel, LOAD_TIMEOUT, LoadError, Reader},
    scope::Scope,
};

/// The report scope is presentation state only. Supplying a source or a
/// lookback would override the shared policy for this run.
pub(crate) fn import_options(_scope: &Scope) -> SyncOptions {
    SyncOptions::default()
}

// Only typed, display-safe values cross into GPUI. A progress event can carry
// the current file, and both errors and summaries can contain private paths.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Phase {
    #[default]
    Idle,
    Starting,
    Waiting(Option<String>),
    Acquired,
    Source {
        source: SourceKind,
        files: u64,
    },
    Progress {
        source: SourceKind,
        files: u64,
        imported: u64,
    },
    Remote,
    Cancelling,
    Completed {
        seen: usize,
        inserted: usize,
        stored: usize,
    },
    Partial {
        seen: usize,
        inserted: usize,
        stored: usize,
        affected: usize,
    },
    Skipped,
    Protected,
    SourceFailed,
    Cancelled,
    Failed(LoadError),
}

impl Phase {
    pub(crate) fn finish(
        summary: &llmusage::parsers::SyncSummaryEvent,
        counts: llmusage::sync::JobSourceCounts,
    ) -> Self {
        let seen = summary.total_seen;
        let inserted = summary.total_inserted;
        let stored = summary.stored_events;
        let affected = counts.unavailable + counts.warnings;
        if seen == 0 && counts.available == 0 {
            if counts.unavailable > counts.protected {
                Self::SourceFailed
            } else if counts.protected > 0 {
                Self::Protected
            } else {
                Self::Skipped
            }
        } else if affected > 0 {
            Self::Partial {
                seen,
                inserted,
                stored,
                affected,
            }
        } else {
            Self::Completed {
                seen,
                inserted,
                stored,
            }
        }
    }

    pub(crate) fn terminal(&self) -> bool {
        matches!(
            self,
            Self::Completed { .. }
                | Self::Partial { .. }
                | Self::Skipped
                | Self::Protected
                | Self::SourceFailed
                | Self::Cancelled
                | Self::Failed(_)
        )
    }
}

#[derive(Default)]
struct Control {
    cancelled: AtomicBool,
    preflight: Cancel,
    id: OnceLock<String>,
}

impl Control {
    fn cancel(&self, registry: &JobRegistry) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.preflight.cancel();
        if let Some(id) = self.id.get() {
            registry.cancel(id);
        }
    }
}

struct Active {
    control: Arc<Control>,
    drained: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

// The application retains a clone beyond the GPUI event loop. Window teardown
// only signals cancellation. Joining here, *after* the loop, lets blocking
// parsers finish and the registry retire its own fenced lease before exit.
#[derive(Clone)]
pub(crate) struct SyncLife {
    registry: JobRegistry,
    worker: Arc<Mutex<Option<Active>>>,
}

impl Default for SyncLife {
    fn default() -> Self {
        Self {
            registry: JobRegistry::with_source_outcomes(),
            worker: Default::default(),
        }
    }
}

impl SyncLife {
    pub(crate) fn start(
        &self,
        reader: &Reader,
        paths: Arc<AppPaths>,
        options: SyncOptions,
    ) -> Result<Receiver<Phase>, LoadError> {
        let mut worker = self.worker.lock().map_err(|_| LoadError::Failed)?;
        if worker
            .as_ref()
            .is_some_and(|w| !w.drained.load(Ordering::Acquire))
        {
            return Err(LoadError::Locked);
        }
        let reader = reader.clone();
        let registry = self.registry.clone();
        let control = Arc::new(Control::default());
        let running = control.clone();
        let drained = Arc::new(AtomicBool::new(false));
        let done = drained.clone();
        // Coalesce progress only. The last send, after all work has drained,
        // is always the terminal outcome. No UI polling or idle timer.
        let (tx, rx) = async_channel::bounded(1);
        let handle = thread::Builder::new()
            .name("local-import".into())
            .spawn(move || {
                let result = run(&reader, paths, options, &registry, &running, &tx);
                done.store(true, Ordering::Release);
                let _ = tx.force_send(match result {
                    Ok(phase) => phase,
                    Err(LoadError::Cancelled) => Phase::Cancelled,
                    Err(error) => Phase::Failed(error),
                });
            })?;
        *worker = Some(Active {
            control,
            drained,
            handle,
        });
        Ok(rx)
    }

    pub(crate) fn cancel(&self) {
        if let Some(worker) = self.worker.lock().expect("import worker poisoned").as_ref() {
            worker.control.cancel(&self.registry);
        }
    }

    pub(crate) fn shutdown(&self) -> anyhow::Result<()> {
        let worker = self.worker.lock().expect("import worker poisoned").take();
        if let Some(worker) = worker {
            worker.control.cancel(&self.registry);
            worker
                .handle
                .join()
                .map_err(|_| anyhow::anyhow!("Import worker stopped unexpectedly"))?;
        }
        Ok(())
    }
}

fn run(
    reader: &Reader,
    paths: Arc<AppPaths>,
    options: SyncOptions,
    registry: &JobRegistry,
    control: &Control,
    updates: &Sender<Phase>,
) -> Result<Phase, LoadError> {
    // Reader::read takes a bootstrap lease on a cold profile. Admission must
    // instead allow a genuine CLI lock waiter, but never let lock acquisition
    // write even its coordination table into a newer database.
    let (store, holder, _pin) =
        reader
            .workers
            .run(&control.preflight, LOAD_TIMEOUT, move |task| {
                let mut store = Store::new(&paths)?;
                if !store.paths.db_path.try_exists()? {
                    return Ok((store, None, None));
                }
                store.paths.db_path = store.paths.db_path.canonicalize()?;
                let db = Connection::open_with_flags(
                    &store.paths.db_path,
                    OpenFlags::SQLITE_OPEN_READ_ONLY,
                )?;
                db.busy_timeout(BUSY_TIMEOUT)?;
                task.register(db.get_interrupt_handle())?;
                let version = read_schema_version(&db)?;
                if version > latest_schema_version() {
                    return Err(LoadError::TooNew);
                }
                let holder = if version == latest_schema_version() {
                    UsageRevisionObserver::default()
                        .observe_runtime(&store)?
                        .worker_lock
                        .map(super::holder)
                } else {
                    None
                };
                Ok((store, holder, Some(db)))
            })?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        if control.cancelled.load(Ordering::SeqCst) {
            return Ok(Phase::Cancelled);
        }
        llmusage::sync::enable_live_pricing_refresh();
        let (id, mut events) =
            registry
                .try_start(&store, options)
                .map_err(|error| match error {
                    llmusage::JobStartError::Active(_) => LoadError::Locked,
                    llmusage::JobStartError::InvalidRequest(_) => LoadError::Failed,
                })?;
        let id = control.id.get_or_init(|| id);
        // Close the race between admission and publishing the job ID.
        if control.cancelled.load(Ordering::SeqCst) {
            registry.cancel(id);
        }
        let mut holder = holder;
        let mut completion = None;
        while let Some(event) = events.recv().await {
            let phase = match event {
                JobEvent::LockWaiting { .. } => Phase::Waiting(holder.take()),
                JobEvent::LockAcquired { .. } => Phase::Acquired,
                JobEvent::SourceStarted {
                    source,
                    files_total,
                } => Phase::Source {
                    source,
                    files: files_total,
                },
                JobEvent::Progress {
                    source,
                    files_scanned,
                    records_imported,
                    ..
                } => Phase::Progress {
                    source,
                    files: files_scanned,
                    imported: records_imported,
                },
                JobEvent::RemoteHostStarted { .. } => Phase::Remote,
                JobEvent::Finished { summary } => {
                    completion = Some(summary);
                    continue;
                }
                _ => continue,
            };
            if !control.cancelled.load(Ordering::SeqCst) {
                let _ = updates.force_send(phase);
            }
        }
        match registry.snapshot(id).map(|s| s.status) {
            Some(JobStatus::Completed) => Ok(Phase::finish(
                &completion.ok_or(LoadError::Failed)?,
                registry
                    .completed_source_counts(id)
                    .ok_or(LoadError::Failed)?,
            )),
            Some(JobStatus::Cancelled) => Ok(Phase::Cancelled),
            Some(JobStatus::Failed) if store.current_worker_lock()?.is_some() => {
                Err(LoadError::Locked)
            }
            _ => Err(LoadError::Failed),
        }
    })
}
