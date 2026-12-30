use super::{Duration, FetchContext, Instant};
use crate::{
    AppPaths,
    runtime::policy::{DEFAULT_QUOTA_TTL_SECONDS, PROVIDERS, SharedPolicy},
};

/// Provider display names in the order of the runtime policy IDs.
pub const LABELS: [&str; 4] = ["Claude", "Kimi", "Grok Build", "Codex"];

/// Credential-free permission snapshot shared by the two quota views.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuotaAccess {
    pub(super) enabled: [bool; 4],
    pub(super) revisions: [u64; 4],
    pub(super) ttl: u32,
    valid: bool,
}

impl QuotaAccess {
    /// Read only the shared policy. A damaged document never grants access.
    pub fn load(paths: &AppPaths) -> Self {
        match SharedPolicy::load(paths) {
            Ok(policy) => Self::from_policy(&policy),
            Err(_) => Self::denied(),
        }
    }

    pub(crate) fn try_present(ctx: &FetchContext, present: impl FnOnce(Self)) -> bool {
        let Some(paths) = ctx.paths() else {
            present(Self::denied());
            return true;
        };
        Self::try_present_at(&paths, present)
    }

    /// 在共享策略锁内完成有界的展示交接。写锁忙时返回 false，由调用方重试；
    /// 读取失败只能交付拒绝状态。不得在回调中等待网络或保存策略。
    pub fn try_present_at(paths: &AppPaths, present: impl FnOnce(Self)) -> bool {
        match SharedPolicy::try_quota_snapshot(paths) {
            Ok(Some((policy, _lock))) => present(Self::from_policy(&policy)),
            Ok(None) => return false,
            Err(_) => present(Self::denied()),
        }
        true
    }

    pub(super) fn denied() -> Self {
        Self {
            enabled: [false; 4],
            revisions: [0; 4],
            ttl: 0,
            valid: false,
        }
    }

    pub(super) fn from_policy(policy: &SharedPolicy) -> Self {
        Self {
            enabled: PROVIDERS.map(|id| policy.quota_enabled(id)),
            ttl: policy.quota_ttl_seconds(),
            revisions: PROVIDERS.map(|id| policy.quota_revision(id)),
            valid: true,
        }
    }

    pub fn valid(self) -> bool {
        self.valid
    }

    pub(super) async fn read(
        paths: Option<&AppPaths>,
        budget: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Self {
        let Some(paths) = paths else {
            return Self {
                enabled: [true; 4],
                revisions: [0; 4],
                ttl: DEFAULT_QUOTA_TTL_SECONDS,
                valid: true,
            };
        };
        match SharedPolicy::quota_snapshot(paths, budget, cancelled).await {
            Ok(Some(policy)) => Self::from_policy(&policy),
            Ok(None) | Err(_) => Self::denied(),
        }
    }

    pub(super) fn retains(self, i: usize, initial: Self) -> bool {
        self.enabled[i] && initial.enabled[i] && self.revisions[i] == initial.revisions[i]
    }

    pub fn providers(self) -> impl Iterator<Item = (&'static str, bool)> {
        LABELS.into_iter().zip(self.enabled)
    }
    pub(super) fn any(self) -> bool {
        self.enabled.contains(&true)
    }
}

impl FetchContext {
    pub(super) fn lock_budget(&self, deadline: Option<Instant>) -> Duration {
        deadline.map_or(self.timeout, |end| {
            end.saturating_duration_since(Instant::now())
        })
    }

    // AppPaths fixes the production cache at <runtime>/cache/subscription-usage.json.
    // Library callers may also supply an isolated standalone file or no cache.
    pub(super) fn paths(&self) -> Option<AppPaths> {
        let path = self.cache_path.as_ref()?;
        let parent = path.parent()?;
        let runtime = if parent.ends_with("cache") {
            parent.parent()?
        } else {
            parent
        };
        AppPaths::with_root(runtime.to_path_buf()).ok()
    }
}
