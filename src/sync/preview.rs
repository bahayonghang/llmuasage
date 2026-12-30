//! Confirmation binds one ordinary import to the inputs presented to the user.
//! This object contains sensitive locations. Do not log or serialize it.
use std::{collections::BTreeMap, path::PathBuf};

use anyhow::{Result, ensure};
use tokio::sync::mpsc::Receiver;

use super::{JobEvent, JobId, JobRegistry, SyncRunOptions};
use crate::{
    LlmusageError, SourceKind, Store, registry,
    runtime::policy::{SharedPolicy, SourceLocation, host_identity, input_roots},
};

#[derive(Clone, PartialEq, Eq)]
struct LocalInput {
    source: SourceKind,
    location: Option<SourceLocation>,
    roots: Vec<(PathBuf, Option<PathBuf>)>,
    selected_db: Option<(PathBuf, Option<PathBuf>)>,
}

/// Scheduled admission was skipped. No job was created or queued.
#[derive(Debug, thiserror::Error)]
#[error("sync busy")]
pub struct SyncBusy;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Manual,
    Scheduled { ssh: bool, pricing: bool },
}

#[derive(Clone, PartialEq, Eq)]
pub struct SyncPreview {
    trigger: Trigger,
    root: PathBuf,
    database: PathBuf,
    local: Vec<LocalInput>,
    hosts: BTreeMap<String, String>,
    recent_days: Option<u32>,
    parallelism: Option<usize>,
    online: bool,
}

fn inputs(policy: &SharedPolicy) -> Vec<LocalInput> {
    registry::registered_source_descriptors()
        .iter()
        .filter(|d| policy.enabled_sources().contains(&d.kind))
        .map(|d| {
            let source = d.kind;
            let location = policy.effective_location(source);
            let roots = input_roots(source, location.clone())
                .into_iter()
                .map(|path| {
                    let target = path.canonicalize().ok();
                    (path, target)
                })
                .collect();
            let selected_db = (source == SourceKind::Opencode).then(|| {
                let path = crate::integrations::opencode::parser_db(location.clone());
                let target = path.canonicalize().ok();
                (path, target)
            });
            LocalInput {
                selected_db,
                source,
                location,
                roots,
            }
        })
        .collect()
}

impl SyncPreview {
    /// Reads the same profile and registered SSH identities used for admission.
    /// Never bootstraps, contacts a host, or updates pricing.
    pub fn load(store: &Store) -> Result<Self> {
        Self::read(store, Trigger::Manual).map(|(preview, _)| preview)
    }

    /// Read a fresh ordinary import scope for one tick. Neither grant is
    /// inherited from an earlier job. [`SyncBusy`] means skip this tick.
    pub fn scheduled(store: &Store, allow_ssh: bool, allow_pricing: bool) -> Result<Self> {
        let trigger = Trigger::Scheduled {
            ssh: allow_ssh,
            pricing: allow_pricing,
        };
        Self::read(store, trigger).map(|(preview, _)| preview)
    }

    pub(super) fn is_scheduled(&self) -> bool {
        matches!(self.trigger, Trigger::Scheduled { .. })
    }

    fn read(store: &Store, trigger: Trigger) -> Result<(Self, SharedPolicy)> {
        let policy = SharedPolicy::try_load(&store.paths).map_err(|error| {
            if trigger != Trigger::Manual
                && error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
            {
                error.context(SyncBusy)
            } else {
                error
            }
        })?;
        let ((policy, registered), online) = match trigger {
            Trigger::Manual => (
                policy.with_registered_hosts(&store.paths)?,
                super::pricing_refresh::is_live_refresh_enabled(),
            ),
            Trigger::Scheduled { ssh, pricing } => {
                let hosts = if ssh {
                    crate::store::HostStore::try_registered_before_sync(&store.paths.db_path)?
                        .ok_or(SyncBusy)?
                } else {
                    Vec::new()
                };
                (
                    policy.with_host_snapshot(hosts),
                    pricing && super::pricing_refresh::environment_allows_refresh(),
                )
            }
        };
        super::policy::Discovery::new(&policy, &SyncRunOptions::default())?;
        let local = inputs(&policy);
        let hosts = registered
            .iter()
            .map(|host| (host.label.clone(), host_identity(host)))
            .collect();
        let preview = Self {
            trigger,
            root: store.paths.root_dir.clone(),
            database: store.paths.db_path.clone(),
            local,
            hosts,
            recent_days: policy.recent_days(),
            parallelism: policy.parallelism(),
            online,
        };
        Ok((preview, policy))
    }

    pub fn has_targets(&self) -> bool {
        !self.local.is_empty() || !self.hosts.is_empty()
    }

    /// Parser IDs and the number of explicitly configured inputs (0 = automatic).
    pub fn sources(&self) -> impl Iterator<Item = (SourceKind, usize)> + '_ {
        self.local.iter().map(|item| {
            (
                item.source,
                item.location.as_ref().map_or(0, |l| l.paths().len()),
            )
        })
    }

    /// User-defined labels only. Never expose transport targets or commands.
    pub fn hosts(&self) -> impl Iterator<Item = &str> {
        self.hosts.keys().map(String::as_str)
    }

    pub fn recent_days(&self) -> Option<u32> {
        self.recent_days
    }
    pub fn parallelism(&self) -> Option<usize> {
        self.parallelism
    }
    pub fn online_pricing(&self) -> bool {
        self.has_targets() && self.online
    }

    /// Revalidate all visible inputs and private identities immediately before
    /// admission. On mismatch ask again. No second unbound policy read.
    pub fn start(&self, jobs: &JobRegistry, store: &Store) -> Result<(JobId, Receiver<JobEvent>)> {
        ensure!(self.has_targets(), "no sync targets");
        let (current, policy) = Self::read(store, self.trigger)?;
        ensure!(*self == current, LlmusageError::StaleSyncPreview);
        jobs.start_preview(store, current, policy)
    }
}

tokio::task_local! {
    pub(super) static APPROVED: Option<SyncPreview>;
}

/// 定时授权只属于当前任务，不能被进程内较早的手动同步扩大。
pub(super) fn scheduled_pricing() -> Option<bool> {
    APPROVED
        .try_with(|scope| {
            scope
                .as_ref()
                .filter(|preview| preview.is_scheduled())
                .map(SyncPreview::online_pricing)
        })
        .ok()
        .flatten()
}

pub(super) fn pricing_permitted() -> bool {
    APPROVED
        .try_with(|scope| scope.as_ref().is_none_or(SyncPreview::online_pricing))
        .unwrap_or(true)
}

pub(super) fn verify_hosts(hosts: &[crate::store::Host]) -> Result<()> {
    APPROVED
        .try_with(|scope| {
            if let Some(approved) = scope {
                // 登记表的标签唯一，按标签核对身份，不依赖查询顺序。
                ensure!(
                    approved.hosts.len() == hosts.len()
                        && hosts.iter().all(|host| {
                            approved
                                .hosts
                                .get(&host.label)
                                .is_some_and(|identity| *identity == host_identity(host))
                        }),
                    LlmusageError::StaleSyncPreview
                );
            }
            Ok(())
        })
        .unwrap_or(Ok(()))
}

pub(super) fn verify_inputs(policy: &SharedPolicy) -> Result<()> {
    APPROVED
        .try_with(|scope| {
            if let Some(approved) = scope {
                ensure!(
                    approved.local == inputs(policy),
                    LlmusageError::StaleSyncPreview
                );
            }
            Ok(())
        })
        .unwrap_or(Ok(()))
}

/// Keep lexical file and cursor keys. The writer owns the check so every
/// local batch, even on another thread, uses the original approval. The
/// Antigravity family shares a discovery pass and commits one snapshot.
pub(super) fn bind_writer(writer: &mut crate::store::SyncRunWriter) {
    let Ok(Some(local)) = APPROVED.try_with(|scope| scope.as_ref().map(|p| p.local.clone())) else {
        return;
    };
    writer.local_input_guard = Some(Box::new(move |source| {
        for input in &local {
            if input.source == source || (source.is_antigravity() && input.source.is_antigravity())
            {
                for (path, target) in input.roots.iter().chain(&input.selected_db) {
                    if path.canonicalize().ok() != *target {
                        return Err(LlmusageError::StaleSyncPreview);
                    }
                }
            }
        }
        Ok(())
    }));
}

/// 目录冲突检查完成后，固定已确认的通道，避免新出现的 opencode.db 覆盖 nightly。
pub(super) fn approved_opencode() -> Option<SourceLocation> {
    APPROVED
        .try_with(|scope| {
            let (path, target) = scope
                .as_ref()?
                .local
                .iter()
                .find_map(|input| input.selected_db.as_ref())?;
            Some(SourceLocation::File(
                target.as_ref().unwrap_or(path).clone(),
            ))
        })
        .ok()
        .flatten()
}
