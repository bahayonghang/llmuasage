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
        _ => SharedPolicy::admitted(paths),
    }
}

use crate::{SourceKind, registry, runtime::policy::SourceLocation};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

pub(super) struct Discovery {
    paths: BTreeMap<SourceKind, SourceLocation>,
    allowed: Option<BTreeSet<SourceKind>>,
}

tokio::task_local! {
    static DISCOVERY: Discovery;
}

impl Discovery {
    pub(super) fn new(
        policy: &SharedPolicy,
        options: &super::SyncRunOptions,
    ) -> anyhow::Result<Self> {
        // 等锁时联接可能改指另一来源。先报告预览失效，再按原始目录检查冲突。
        super::preview::verify_inputs(policy)?;
        let mut paths = policy.effective_locations();
        // Preserve the historical three-root reconciliation for legacy
        // profiles and explicit repair. A configured subset authorizes only
        // those passive input roots, even when a parser is shared.
        let allowed = (policy.explicit_sources() && !options.rebuild).then(|| {
            options
                .source
                .map(|one| [one].into())
                .unwrap_or_else(|| policy.enabled_sources().clone())
        });
        let selected = |kind| {
            options.source.map_or_else(
                || options.rebuild || policy.enabled_sources().contains(&kind),
                |only| only == kind,
            )
        };
        let parsers = registry::registered_source_descriptors()
            .iter()
            .filter(|d| d.capabilities.parser);
        if (policy.explicit_sources() || parsers.clone().any(|d| policy.location(d.kind).is_some()))
            && parsers.clone().any(|d| selected(d.kind))
        {
            crate::runtime::policy::validate_discovery(&paths, selected)?;
        }
        if let Some(channel) = super::preview::approved_opencode() {
            paths.insert(SourceKind::Opencode, channel);
        }
        Ok(Self { paths, allowed })
    }

    pub(super) async fn run<F: Future>(self, future: F) -> F::Output {
        DISCOVERY.scope(self, future).await
    }
}

#[cfg(test)]
pub(crate) async fn with_test_discovery<F: Future>(policy: &SharedPolicy, future: F) -> F::Output {
    Discovery::new(policy, &super::SyncRunOptions::default())
        .unwrap()
        .run(future)
        .await
}

pub(crate) fn allowed(source: SourceKind) -> bool {
    DISCOVERY
        .try_with(|d| d.allowed.as_ref().is_none_or(|set| set.contains(&source)))
        .unwrap_or(true)
}

pub(crate) fn location(source: SourceKind) -> Option<SourceLocation> {
    DISCOVERY
        .try_with(|d| d.paths.get(&source).cloned())
        .ok()
        .flatten()
}

pub(crate) fn folder(source: SourceKind) -> Option<PathBuf> {
    location(source).and_then(|v| v.paths().first().cloned())
}
