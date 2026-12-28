//! Pin a validated configuration before the writer lock wait. Tokio scopes
//! follow the future (including thread migration), never another task. This
//! keeps parser and executor signatures and process-wide login roots intact.
use crate::{AppPaths, runtime::policy::SharedPolicy};

tokio::task_local! {
    static SNAPSHOT: Option<SharedPolicy>;
}

pub(crate) async fn scope<F: Future>(snapshot: Option<SharedPolicy>, future: F) -> F::Output {
    SNAPSHOT.scope(snapshot, future).await
}

pub(super) fn current(paths: &AppPaths) -> anyhow::Result<SharedPolicy> {
    match SNAPSHOT.try_with(Clone::clone) {
        Ok(Some(policy)) if policy.belongs_to(paths) => Ok(policy),
        Ok(None) => anyhow::bail!(crate::runtime::policy::INVALID),
        _ => SharedPolicy::load(paths),
    }
}
