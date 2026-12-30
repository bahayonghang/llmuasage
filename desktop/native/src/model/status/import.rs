use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

use async_channel::{Receiver, Sender};
use llmusage::{
    AppPaths, JobEvent, JobRegistry, JobStatus, SourceKind, Store,
    store::{UsageRevisionObserver, latest_schema_version, read_schema_version},
    sync::SyncPreview,
};
use rusqlite::{Connection, OpenFlags};

use crate::{
    model::{BUSY_TIMEOUT, Cancel, LOAD_TIMEOUT, LoadError, Reader, Task},
    prefs::{self, Schedule},
};

/// The report scope is presentation state only. Supplying a source or a
/// lookback would override the shared policy for this run.
pub(crate) fn import_preview(paths: &AppPaths) -> Result<SyncPreview, LoadError> {
    // Resolve the network ceiling before the first preview, not after consent.
    // No network I/O until a confirmed job has targets and a worker lease.
    llmusage::sync::enable_live_pricing_refresh();
    let mut store = Store::new(paths)?;
    if store.paths.db_path.try_exists()? {
        store.paths.db_path = store.paths.db_path.canonicalize()?;
    }
    SyncPreview::load(&store).map_err(|_| LoadError::Failed)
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
    Completed(Receipt),
    Partial(Receipt),
    Skipped,
    ScheduleNoTargets,
    ScheduleBusy,
    SchedulePreferencesBusy,
    ScheduleChanged,
    ScheduleInvalid,
    Protected,
    SourceFailed,
    RemoteFailed(usize),
    Unverified,
    Cancelled,
    Failed(LoadError),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RemoteReport {
    pub expected: usize,
    pub finished: usize,
    pub retained_shards: usize,
    /// Trailer totals come from the remote parser, before local deduplication.
    pub seen: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Receipt {
    pub seen: usize,
    pub inserted: usize,
    pub stored: usize,
    pub affected: usize,
    pub remote: RemoteReport,
    pub issues: u64,
}

#[derive(Default)]
struct Outcome<'a> {
    sources: std::collections::BTreeSet<SourceKind>,
    hosts: std::collections::BTreeSet<&'a str>,
    remote: RemoteReport,
    issues: u64,
    partial: bool,
    host_failed: bool,
}

impl<'a> Outcome<'a> {
    fn expected(preview: &'a SyncPreview) -> Self {
        Self {
            sources: preview.sources().map(|(source, _)| source).collect(),
            hosts: preview.hosts().collect(),
            remote: RemoteReport {
                expected: preview.hosts().count(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn source(&mut self, stats: &llmusage::parsers::SourceSyncStats) {
        self.issues = self.issues.saturating_add(stats.parse_issues.total());
        self.partial |= !stats.absent && stats.last_error.is_some();
    }

    fn host(&mut self, label: &str, stats: &[llmusage::parsers::SourceSyncStats]) {
        if !self.hosts.remove(label) {
            self.partial = true;
            return;
        }
        self.remote.finished += 1;
        for source in stats {
            self.source(source);
            self.remote.seen = self.remote.seen.saturating_add(source.events_seen);
        }
    }

    fn finish(
        &self,
        summary: llmusage::parsers::SyncSummaryEvent,
        counts: llmusage::sync::JobSourceCounts,
    ) -> Phase {
        // The registry knows about history protection decided after parsing.
        // A remote-only job, however, can succeed with no local parser at all.
        if self.host_failed
            && self.remote.finished == 0
            && self.remote.retained_shards == 0
            && counts.available == 0
            && summary.total_seen == 0
        {
            return Phase::RemoteFailed(self.remote.expected);
        }
        if summary.total_seen == 0 && counts.available == 0 && self.remote.expected == 0 {
            return if counts.unavailable > counts.protected {
                Phase::SourceFailed
            } else if counts.protected > 0 {
                Phase::Protected
            } else {
                Phase::Skipped
            };
        }
        let receipt = Receipt {
            seen: summary.total_seen,
            inserted: summary.total_inserted,
            stored: summary.stored_events,
            affected: counts.unavailable + counts.warnings,
            issues: self.issues,
            remote: self.remote.clone(),
        };
        if self.partial
            || receipt.affected != 0
            || receipt.issues != 0
            || !self.sources.is_empty()
            || !self.hosts.is_empty()
        {
            Phase::Partial(receipt)
        } else {
            Phase::Completed(receipt)
        }
    }
}

impl Phase {
    #[cfg(test)]
    pub(crate) fn finish(
        summary: &llmusage::parsers::SyncSummaryEvent,
        counts: llmusage::sync::JobSourceCounts,
    ) -> Self {
        Outcome::default().finish(summary.clone(), counts)
    }

    pub(crate) fn terminal(&self) -> bool {
        matches!(
            self,
            Self::Completed(_)
                | Self::Partial(_)
                | Self::Skipped
                | Self::ScheduleNoTargets
                | Self::ScheduleBusy
                | Self::SchedulePreferencesBusy
                | Self::ScheduleChanged
                | Self::ScheduleInvalid
                | Self::Protected
                | Self::SourceFailed
                | Self::RemoteFailed(_)
                | Self::Unverified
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

#[derive(Default)]
enum Worker {
    #[default]
    Idle,
    Running(Active),
    Closed,
}

enum Request {
    Manual(Reader, SyncPreview),
    Scheduled(Schedule),
}

// The application retains a clone beyond the GPUI event loop. Window teardown
// only signals cancellation. Joining here, *after* the loop, lets blocking
// parsers finish and the registry retire its own fenced lease before exit.
#[derive(Clone)]
pub(crate) struct SyncLife {
    registry: JobRegistry,
    worker: Arc<Mutex<Worker>>,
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
        preview: SyncPreview,
    ) -> Result<Receiver<Phase>, LoadError> {
        self.launch(paths, Request::Manual(reader.clone(), preview))
    }

    pub(crate) fn scheduled(
        &self,
        paths: Arc<AppPaths>,
        config: Schedule,
    ) -> Result<Receiver<Phase>, LoadError> {
        self.launch(paths, Request::Scheduled(config))
    }

    fn launch(&self, paths: Arc<AppPaths>, request: Request) -> Result<Receiver<Phase>, LoadError> {
        let mut worker = self.worker.lock().map_err(|_| LoadError::Failed)?;
        match &*worker {
            Worker::Closed => return Err(LoadError::Cancelled),
            Worker::Running(active) if !active.drained.load(Ordering::Acquire) => {
                return Err(LoadError::Locked);
            }
            _ => {}
        }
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
                let scheduled = matches!(request, Request::Scheduled(_));
                let result = run(paths, request, &registry, &running, &tx);
                done.store(true, Ordering::Release);
                let _ = tx.force_send(match result {
                    Ok(phase) => phase,
                    Err(LoadError::Cancelled) => Phase::Cancelled,
                    Err(LoadError::Locked) if scheduled => Phase::ScheduleBusy,
                    Err(error) => Phase::Failed(error),
                });
            })?;
        *worker = Worker::Running(Active {
            control,
            drained,
            handle,
        });
        Ok(rx)
    }

    pub(crate) fn cancel(&self) {
        if let Worker::Running(worker) = &*self.worker.lock().expect("import worker poisoned") {
            worker.control.cancel(&self.registry);
        }
    }

    pub(crate) fn shutdown(&self) -> anyhow::Result<()> {
        let worker = std::mem::replace(
            &mut *self.worker.lock().expect("import worker poisoned"),
            Worker::Closed,
        );
        if let Worker::Running(worker) = worker {
            worker.control.cancel(&self.registry);
            worker
                .handle
                .join()
                .map_err(|_| anyhow::anyhow!("Import worker stopped unexpectedly"))?;
        }
        Ok(())
    }
}

// 只读检查版本并保留连接，禁止向不支持的数据库写入协调表。
// 只有允许等待的手动导入才使用查询工作池并读取锁持有人。
fn preflight(
    paths: &AppPaths,
    task: Option<&Task>,
) -> Result<(Store, Option<String>, Option<Connection>), LoadError> {
    let mut store = Store::new(paths)?;
    if !store.paths.db_path.try_exists()? {
        return Ok((store, None, None));
    }
    store.paths.db_path = store.paths.db_path.canonicalize()?;
    let db = Connection::open_with_flags(&store.paths.db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if let Some(task) = task {
        db.busy_timeout(BUSY_TIMEOUT)?;
        task.register(db.get_interrupt_handle())?;
    } else {
        db.busy_timeout(std::time::Duration::ZERO)?;
    }
    let version = read_schema_version(&db)?;
    if version > latest_schema_version() {
        return Err(LoadError::TooNew);
    }
    let holder = if task.is_some() && version == latest_schema_version() {
        UsageRevisionObserver::default()
            .observe_runtime(&store)?
            .worker_lock
            .map(super::holder)
    } else {
        None
    };
    Ok((store, holder, Some(db)))
}

fn run(
    paths: Arc<AppPaths>,
    request: Request,
    registry: &JobRegistry,
    control: &Control,
    updates: &Sender<Phase>,
) -> Result<Phase, LoadError> {
    let scheduled = matches!(request, Request::Scheduled(_));
    let ((store, holder, _pin), preview) = match request {
        Request::Manual(reader, approved) => {
            let opened = reader
                .workers
                .run(&control.preflight, LOAD_TIMEOUT, move |task| {
                    preflight(&paths, Some(task))
                })?;
            (opened, approved)
        }
        Request::Scheduled(config) => {
            // 偏好保存尚未完成或失败时，内存里的新授权不能替代已保存的授权。
            if control.cancelled.load(Ordering::SeqCst) {
                return Ok(Phase::Cancelled);
            }
            match prefs::try_load_schedule(&paths) {
                Ok(None) => return Ok(Phase::SchedulePreferencesBusy),
                Ok(Some(saved)) if config.minutes.is_some() => {
                    if saved != config {
                        return Ok(Phase::ScheduleChanged);
                    }
                }
                _ => return Ok(Phase::ScheduleInvalid),
            }
            let opened = preflight(&paths, None)?;
            match SyncPreview::scheduled(&opened.0, config.ssh, config.pricing) {
                Ok(preview) if preview.has_targets() => (opened, preview),
                Ok(_) => return Ok(Phase::ScheduleNoTargets),
                Err(error) if error.is::<llmusage::sync::SyncBusy>() => {
                    return Ok(Phase::ScheduleBusy);
                }
                Err(_) => return Ok(Phase::ScheduleInvalid),
            }
        }
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    runtime.block_on(async {
        if control.cancelled.load(Ordering::SeqCst) {
            return Ok(Phase::Cancelled);
        }
        let (id, mut events) = match preview.start(registry, &store) {
            Ok(started) => started,
            Err(error) if error.is::<llmusage::sync::SyncBusy>() => {
                return Ok(Phase::ScheduleBusy);
            }
            Err(error) => {
                // 只有核对成功且快照不符才算变更。锁争用或读取失败时没有可比较的快照。
                return match error.downcast_ref::<llmusage::JobStartError>() {
                    Some(llmusage::JobStartError::Active(_)) => Err(LoadError::Locked),
                    _ if matches!(
                        error.downcast_ref::<llmusage::LlmusageError>(),
                        Some(llmusage::LlmusageError::StaleSyncPreview)
                    ) =>
                    {
                        Err(LoadError::Changed)
                    }
                    _ if scheduled => Ok(Phase::ScheduleInvalid),
                    _ => Ok(Phase::Unverified),
                };
            }
        };
        let mut outcome = Outcome::expected(&preview);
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
                JobEvent::SourceFinished { source, stats } => {
                    outcome.sources.remove(&source);
                    outcome.source(&stats);
                    continue;
                }
                JobEvent::RemoteHostStarted { .. } => Phase::Remote,
                JobEvent::RemoteHostSkipped { .. } => {
                    outcome.host_failed = true;
                    outcome.partial = true;
                    continue;
                }
                JobEvent::RemoteHostFinished { label, stats, .. } => {
                    outcome.host(&label, &stats);
                    continue;
                }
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
            Some(JobStatus::Completed) => {
                outcome.remote.retained_shards = registry
                    .retained_remote_shards(id)
                    .ok_or(LoadError::Failed)?;
                Ok(outcome.finish(
                    completion.ok_or(LoadError::Failed)?,
                    registry
                        .completed_source_counts(id)
                        .ok_or(LoadError::Failed)?,
                ))
            }
            Some(JobStatus::Cancelled) => Ok(Phase::Cancelled),
            Some(JobStatus::Failed) if registry.preview_invalidated(id) => Err(LoadError::Changed),
            Some(JobStatus::Failed) if !scheduled && store.current_worker_lock()?.is_some() => {
                Err(LoadError::Locked)
            }
            _ => Err(LoadError::Failed),
        }
    })
}

#[cfg(test)]
mod schedule_read {
    use std::{
        fs,
        time::{Duration, Instant},
    };

    use super::*;

    #[test]
    fn scheduled_tick_skips_busy_preferences_then_recovers_next_interval() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let paths = Arc::new(AppPaths::with_root(root.to_owned())?);
        fs::write(
            root.join("sync-policy.json"),
            include_bytes!("../../../../../tests/fixtures/policy/all-disabled.json"),
        )?;
        let config = Schedule {
            minutes: Some(15),
            ..Default::default()
        };
        let life = SyncLife::default();
        let tick = || life.scheduled(paths.clone(), config).unwrap();
        let file = root.join("desktop.json");
        let pending = root.join(".desktop.json.llmusage-pending");
        let recovery = root.join(".desktop.json.llmusage-recovery");
        let saved = br#"{"schedule_minutes":15}"#;
        let staged = br#"{"schedule_minutes":15,"schedule_ssh":true}"#;
        let writer = fs::File::create(root.join(".desktop.json.lock"))?;
        writer.try_lock()?;
        fs::write(&file, staged)?;
        fs::write(&recovery, saved)?;
        fs::write(&pending, b"present\n")?;

        let start = Instant::now();
        let busy = tick();
        assert_eq!(busy.recv_blocking()?, Phase::SchedulePreferencesBusy);
        assert!(start.elapsed() < Duration::from_millis(500));
        assert_eq!(fs::read(&file)?, staged);
        assert_eq!(fs::read(&recovery)?, saved);
        assert!(pending.try_exists()?);

        // 模拟写入中断。只有下一轮才能恢复原授权并读取全关的共享策略。
        drop(writer);
        assert!(busy.recv_blocking().is_err());
        assert_eq!(tick().recv_blocking()?, Phase::ScheduleNoTargets);
        assert_eq!(fs::read(&file)?, saved);
        assert!(!pending.try_exists()?);
        assert!(!recovery.try_exists()?);

        fs::write(&file, b"{")?;
        assert_eq!(tick().recv_blocking()?, Phase::ScheduleInvalid);
        life.shutdown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use llmusage::parsers::{SourceSyncStats, SyncSummaryEvent};

    #[test]
    fn host_reports_count_once_and_keep_local_totals_separate() {
        let mut receipt = Outcome {
            hosts: ["bench"].into(),
            remote: RemoteReport {
                expected: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut stats = SourceSyncStats {
            events_seen: 1,
            events_inserted: 1,
            ..Default::default()
        };
        stats.parse_issues.skipped_lines = 1;
        assert_eq!(stats.parse_issues.informational_total(), 1);
        receipt.host("bench", &[stats]);
        let summary = SyncSummaryEvent {
            sources: 0,
            total_seen: 0,
            total_inserted: 0,
            stored_events: 1,
        };
        assert!(matches!(
            receipt.finish(summary.clone(), Default::default()),
            Phase::Completed(Receipt {
                seen: 0,
                inserted: 0,
                stored: 1,
                issues: 0,
                affected: 0,
                remote: RemoteReport {
                    expected: 1,
                    finished: 1,
                    retained_shards: 0,
                    seen: 1
                }
            })
        ));
        receipt.host("bench", &[]);
        assert!(matches!(
            receipt.finish(summary, Default::default()),
            Phase::Partial(Receipt {
                remote: RemoteReport { finished: 1, .. },
                ..
            })
        ));
    }
}
