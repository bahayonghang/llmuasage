//! SSH registration and policy updates are serialized by the worker lock.
//! The file grants a single immutable identity. An uncommitted registration
//! is invisible even if its matching file has already been published.
use crate::{
    error::{LlmusageError, Result},
    runtime::policy::{PolicyChange, SharedPolicy},
    store::{Host, Store},
};

pub(super) fn policy_error(error: anyhow::Error) -> LlmusageError {
    LlmusageError::ConfigInvalid {
        detail: error.to_string(),
    }
}

pub(super) fn publish(
    store: &Store,
    policy: &SharedPolicy,
    host: &Host,
    enabled: Option<bool>,
) -> Result<()> {
    let mut changes = Vec::new();
    if !policy.has_host_map() {
        // First edit of a legacy profile must preserve the other active hosts.
        for other in store.hosts().list()? {
            if other.host_id != host.host_id && policy.host_enabled(&other) {
                changes.push(PolicyChange::Host(other, true));
            }
        }
    }
    changes.push(match enabled {
        Some(value) => PolicyChange::Host(host.clone(), value),
        None => PolicyChange::ForgetHost(host.host_id.clone()),
    });
    policy.save(&changes).map_err(policy_error)?;
    Ok(())
}

pub(crate) fn retire_host(store: &Store, policy: &SharedPolicy, host: &Host) -> Result<()> {
    store
        .hosts()
        .retire_ssh(&host.host_id, || publish(store, policy, host, None))
}
