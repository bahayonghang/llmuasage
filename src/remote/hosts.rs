//! SSH registration and policy updates are serialized by the worker lock.
//! The file grants a single immutable identity. An uncommitted registration
//! is invisible even if its matching file has already been published.
use super::{
    RemoteCommandRunner, SshOperation,
    register::{self, RegistrationFact, RegistrationFailure},
};
use crate::{
    AppPaths,
    error::{LlmusageError, Result},
    runtime::policy::SharedPolicy,
    runtime::policy::host_identity,
    store::{HolderKind, HostStore},
    store::{Host, Store},
};
use std::time::{Duration, Instant};

pub(super) fn policy_error(error: anyhow::Error) -> LlmusageError {
    LlmusageError::ConfigInvalid {
        detail: error.to_string(),
    }
}

/// Only classifications cross the settings boundary. SSH stderr, paths and
/// targets are not part of these diagnostics.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum HostIssue {
    Invalid,
    Duplicate,
    History,
    Changed,
    Busy,
    Protocol,
    Connection,
    Cancelled,
    Timeout,
    Storage,
}

impl From<LlmusageError> for HostIssue {
    fn from(error: LlmusageError) -> Self {
        match error {
            LlmusageError::LockBusy { .. } => Self::Busy,
            LlmusageError::Io(e) if e.kind() == std::io::ErrorKind::WouldBlock => Self::Busy,
            LlmusageError::LockLost => Self::Changed,
            LlmusageError::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => Self::Timeout,
            LlmusageError::Io(e) if e.kind() == std::io::ErrorKind::Interrupted => Self::Cancelled,
            _ => Self::Storage,
        }
    }
}

fn validation(error: RegistrationFailure) -> HostIssue {
    match error.fact {
        Some(RegistrationFact::Duplicate { .. }) => HostIssue::Duplicate,
        _ => HostIssue::Invalid,
    }
}

fn connection(error: RegistrationFailure) -> HostIssue {
    if matches!(error.fact, Some(RegistrationFact::Protocol { .. })) {
        return HostIssue::Protocol;
    }
    match HostIssue::from(error.error) {
        issue @ (HostIssue::Timeout | HostIssue::Cancelled) => issue,
        _ => HostIssue::Connection,
    }
}

/// A short-lived test result bound to the exact profile and submitted inputs.
/// Saving always requires a fresh successful handshake as well.
#[derive(Clone)]
pub struct TestedHost {
    root: std::path::PathBuf,
    label: String,
    target: String,
    protocol: u32,
    completed: Instant,
}

impl TestedHost {
    pub fn matches(&self, label: &str, target: &str) -> bool {
        self.label == label && self.target == target && !self.remaining_validity().is_zero()
    }

    /// Time left before a fresh connection test is required. Saving rechecks the inputs.
    pub fn remaining_validity(&self) -> Duration {
        self.remaining_validity_at(Instant::now())
    }

    fn remaining_validity_at(&self, now: Instant) -> Duration {
        Duration::from_secs(300).saturating_sub(now.saturating_duration_since(self.completed))
    }

    pub fn protocol(&self) -> u32 {
        self.protocol
    }
}

/// Local snapshot of the SSH registrations that the user actually saw.
/// Editing requires the same identity and a valid worker permit.
#[derive(Clone)]
pub struct ManagedHosts {
    paths: AppPaths,
    policy: SharedPolicy,
    hosts: Vec<Host>,
}

impl ManagedHosts {
    pub fn load(paths: &AppPaths) -> Result<Self, HostIssue> {
        let policy = SharedPolicy::try_load(paths).map_err(|error| {
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::WouldBlock)
            {
                HostIssue::Busy
            } else {
                HostIssue::Storage
            }
        })?;
        let hosts = HostStore::registered_before_sync(&paths.db_path)?
            .into_iter()
            .filter(|h| h.transport == "ssh" && h.host_id != "local")
            .collect();
        Ok(Self {
            paths: paths.clone(),
            policy,
            hosts,
        })
    }

    pub fn list(&self) -> &[Host] {
        &self.hosts
    }

    pub fn enabled(&self, host: &Host) -> bool {
        self.policy.host_enabled(host)
    }

    /// Explicit connection test. No worker lock, bootstrap, file changes or import.
    pub fn test(
        &self,
        label: &str,
        target: &str,
        runner: &dyn RemoteCommandRunner,
    ) -> Result<TestedHost, HostIssue> {
        let current = HostStore::registered_before_sync(&self.paths.db_path)?;
        let host = register::draft(&current, label, target, "llmusage").map_err(validation)?;
        let handshake = register::handshake(&host, runner).map_err(connection)?;
        Ok(TestedHost {
            root: self.paths.root_dir.clone(),
            label: label.into(),
            target: target.into(),
            protocol: handshake.shard_protocol,
            completed: Instant::now(),
        })
    }

    pub fn register(
        &self,
        tested: &TestedHost,
        label: &str,
        target: &str,
        operation: &SshOperation,
    ) -> Result<(), HostIssue> {
        if !tested.matches(label, target) || tested.root != self.paths.root_dir {
            return Err(HostIssue::Changed);
        }
        operation.check()?;
        self.locked(|store| {
            let host = register::draft(&store.hosts().list()?, label, target, "llmusage")
                .map_err(validation)?;
            store
                .hosts()
                .check_history(&host)
                .map_err(|error| match error {
                    LlmusageError::ConfigInvalid { .. } => HostIssue::History,
                    other => other.into(),
                })?;
            register::handshake(&host, operation).map_err(connection)?;
            register::commit(store, &self.policy, &host, Some((operation, tested))).map_err(
                |error| {
                    if tested.matches(label, target) {
                        error.into()
                    } else {
                        HostIssue::Changed
                    }
                },
            )?;
            Ok(())
        })
    }

    pub fn set_enabled(&self, host: &Host, enabled: bool) -> Result<(), HostIssue> {
        self.edit(host, Some(enabled))
    }

    /// Only forget this registration. Imported data is retained.
    pub fn remove(&self, host: &Host) -> Result<(), HostIssue> {
        self.edit(host, None)
    }

    fn edit(&self, host: &Host, enabled: Option<bool>) -> Result<(), HostIssue> {
        let identity = host_identity(host);
        if !self.hosts.iter().any(|h| host_identity(h) == identity) {
            return Err(HostIssue::Changed);
        }
        self.locked(|store| {
            let current = store
                .hosts()
                .get_by_label(&host.label)?
                .ok_or(HostIssue::Changed)?;
            if host_identity(&current) != identity {
                return Err(HostIssue::Changed);
            }
            if enabled.is_some() {
                let writer = self.policy.try_host_writer().map_err(LlmusageError::from)?;
                store.write_transaction(|_| {
                    writer
                        .publish_host(&store.hosts().list()?, &current, enabled)
                        .map_err(policy_error)
                })?;
            } else if !store.hosts().retire_ssh(&current, &self.policy, false)? {
                return Err(HostIssue::Changed);
            }
            Ok(())
        })
    }

    fn locked(&self, edit: impl FnOnce(&Store) -> Result<(), HostIssue>) -> Result<(), HostIssue> {
        let store = Store::new(&self.paths)?;
        let lock = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Library)?;
        let _heartbeat = lock.start_default_heartbeat();
        let fenced = lock.fenced_store();
        fenced.bootstrap()?;
        edit(&fenced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_test_result_expires_at_five_minutes_from_handshake() {
        let completed = Instant::now();
        let host = TestedHost {
            root: Default::default(),
            label: "station".into(),
            target: "work.invalid".into(),
            protocol: 2,
            completed,
        };
        let remaining = |ms| host.remaining_validity_at(completed + Duration::from_millis(ms));
        assert_eq!(remaining(299_999), Duration::from_millis(1));
        assert_eq!(remaining(300_000), Duration::ZERO);
        assert_eq!(remaining(301_000), Duration::ZERO);
    }
}
