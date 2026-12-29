use std::time::Duration;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::subscription::{
    DiagnosticHint, FetchContext, MetricHint, QuotaAccess, QuotaPresentationHints,
    UsageFetchDiagnostic, UsageFetchReport, UsageMetric, fetch_all_cancellable,
};
use crate::util::resolve_home_dir;

enum GrantCheck {
    Present,
    Reveal(QuotaAccess),
}

pub(super) struct QuotaController {
    runtime: tokio::runtime::Handle,
    tx: mpsc::Sender<(u64, Option<QuotaUpdate>)>,
    rx: mpsc::Receiver<(u64, Option<QuotaUpdate>)>,
    checks: Option<mpsc::Sender<GrantCheck>>,
    active_cancel: Option<CancellationToken>,
    fetching: bool,
    request: u64,
}

impl QuotaController {
    pub(super) fn new() -> anyhow::Result<Self> {
        let (tx, rx) = mpsc::channel(4);
        Ok(Self {
            runtime: tokio::runtime::Handle::try_current().map_err(|err| {
                anyhow::anyhow!(
                    "{}: {err}",
                    crate::common::i18n::text(
                        "TUI requires a Tokio runtime",
                        "TUI 需要 Tokio 运行时"
                    )
                )
            })?,
            tx,
            rx,
            checks: None,
            active_cancel: None,
            fetching: false,
            request: 0,
        })
    }

    pub(super) fn is_fetching(&self) -> bool {
        self.fetching
    }

    pub(super) fn fetch_if_needed(&mut self, ctx: FetchContext) {
        self.start(ctx, false);
    }

    pub(super) fn force_fetch(&mut self, ctx: FetchContext) {
        self.start(ctx, true);
    }

    fn start(&mut self, ctx: FetchContext, bypass_cache: bool) {
        if self.fetching && !bypass_cache {
            return;
        }
        self.cancel_active();
        let cancel = CancellationToken::new();
        self.active_cancel = Some(cancel.clone());
        self.fetching = true;
        let request = self.request;
        let tx = self.tx.clone();
        let (checks, mut requests) = mpsc::channel(1);
        self.checks = Some(checks);
        self.runtime.spawn(async move {
            let mut result = tokio::select! {
                // A cancelled check can be ready at the same time as a cache
                // hit or a missing-login check. Never start either after exit.
                biased;
                _ = cancel.cancelled() => return,
                result = fetch_all_cancellable(&ctx, bypass_cache, None, || cancel.is_cancelled()) => result,
            };
            // Queue readiness only. The UI may have been delayed after
            // loading a snapshot. Wait for its acknowledgement before the
            // final grant check and keep file I/O on this worker.
            tokio::select! {
                _ = cancel.cancelled() => return,
                sent = tx.send((request, None)) => if sent.is_err() { return },
            }
            let mut initial = true;
            loop {
                let reveal = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return,
                    check = requests.recv() => match check {
                        Some(GrantCheck::Present) => None,
                        Some(GrantCheck::Reveal(access)) => Some(access),
                        None => return,
                    },
                    _ = tokio::time::sleep(Duration::from_millis(180)), if !initial => None,
                };
                let current = QuotaAccess::read(&ctx);
                if initial || current != result.access || reveal.is_some() {
                    let show_emails = reveal == Some(current) && result.access == current;
                    initial = false;
                    result.restrict_to(current);
                    let update = QuotaUpdate {
                        show_emails,
                        report: result.outcome.report.clone(),
                        view: QuotaView {
                            hints: result.presentation.clone(),
                            access: Some(current),
                            sources: current
                                .providers()
                                .filter_map(|(name, _)| {
                                    result
                                        .observation(name)
                                        .map(|(at, cached)| (name, at, cached))
                                })
                                .collect(),
                        },
                    };
                    tokio::select! {
                        _ = cancel.cancelled() => return,
                        sent = tx.send((request, Some(update))) => if sent.is_err() { return },
                    }
                }
            }
        });
    }

    pub(super) fn try_recv(&mut self) -> Option<QuotaUpdate> {
        // The policy watcher publishes complete snapshots. A later snapshot
        // may revoke a reading that the terminal has not displayed yet.
        let mut latest = None;
        while let Ok((request, update)) = self.rx.try_recv() {
            if request != self.request {
                continue;
            }
            if let Some(update) = update {
                self.fetching = false;
                latest = Some(update);
            } else if let Some(checks) = &self.checks {
                let _ = checks.try_send(GrantCheck::Present);
            }
        }
        latest
    }

    pub(super) fn reveal(&self, view: &QuotaView) {
        if !self.fetching
            && let (Some(tx), Some(access)) = (&self.checks, view.access)
        {
            let _ = tx.try_send(GrantCheck::Reveal(access));
        }
    }

    pub(super) fn cancel_active(&mut self) {
        self.checks = None;
        self.request = self.request.wrapping_add(1);
        if let Some(cancel) = self.active_cancel.take() {
            cancel.cancel();
        }
        self.fetching = false;
    }

    pub(super) fn shutdown(&mut self, _timeout: Duration) {
        self.cancel_active();
    }
}

pub(super) fn production_context(cache_path: std::path::PathBuf) -> FetchContext {
    FetchContext::production(resolve_home_dir(), cache_path)
}

impl Drop for QuotaController {
    fn drop(&mut self) {
        self.cancel_active();
    }
}

pub(super) struct QuotaUpdate {
    pub show_emails: bool,
    pub report: UsageFetchReport,
    pub view: QuotaView,
}

#[derive(Default)]
pub(super) struct QuotaView {
    pub hints: QuotaPresentationHints,
    pub access: Option<QuotaAccess>,
    pub sources: Vec<(&'static str, u64, bool)>,
}

impl QuotaView {
    pub(super) fn refresh_hint(&self) -> Option<String> {
        let names = self
            .access?
            .providers()
            .filter_map(|(name, enabled)| {
                (enabled && !self.sources.iter().any(|(key, _, _)| *key == name)).then_some(name)
            })
            .collect::<Vec<_>>();
        (!names.is_empty()).then(|| {
            format!(
                "{} · {}",
                crate::common::i18n::text("Refresh to check (r)", "请刷新以查询（r）"),
                names.join(", ")
            )
        })
    }
}

#[derive(Default)]
struct FramePresentation {
    access: Option<QuotaAccess>,
    refresh_hint: Option<String>,
    sources: Vec<(&'static str, u64, bool)>,
    metrics: Vec<(usize, MetricHint)>,
    diagnostics: Vec<(usize, DiagnosticHint)>,
}

thread_local! {
    static PRESENTATION: std::cell::RefCell<FramePresentation> = std::cell::RefCell::new(FramePresentation::default());
}

pub(super) fn access() -> Option<QuotaAccess> {
    PRESENTATION.with(|value| value.borrow().access)
}

pub(super) fn refresh_hint() -> Option<String> {
    PRESENTATION.with(|value| value.borrow().refresh_hint.clone())
}

pub(super) fn source(provider: &str) -> Option<(u64, bool)> {
    PRESENTATION.with(|value| {
        value
            .borrow()
            .sources
            .iter()
            .find(|(key, _, _)| *key == provider)
            .map(|(_, time, cached)| (*time, *cached))
    })
}

/// Render-only scope. Pointer identities are used only as keys during this frame.
pub(super) fn with_presentation<T>(
    report: Option<&UsageFetchReport>,
    view: Option<&QuotaView>,
    render: impl FnOnce() -> T,
) -> T {
    struct Restore(FramePresentation);
    impl Drop for Restore {
        fn drop(&mut self) {
            PRESENTATION.with(|value| {
                value.replace(std::mem::take(&mut self.0));
            });
        }
    }
    let mut frame = FramePresentation::default();
    // Legacy reports still have provider timestamps even without metric hints.
    if let Some(view) = view {
        frame.access = view.access;
        frame.refresh_hint = view.refresh_hint();
        frame.sources.clone_from(&view.sources);
    }
    if let (Some(report), Some(view)) = (report, view)
        && view.hints.matches(report)
    {
        let hints = &view.hints;
        for (output, metrics) in report.outputs.iter().zip(&hints.metrics) {
            frame.metrics.extend(
                output
                    .metrics
                    .iter()
                    .zip(metrics.iter().flatten())
                    .map(|(metric, hint)| (metric as *const UsageMetric as usize, hint.clone())),
            );
        }
        frame.diagnostics.extend(
            report
                .diagnostics
                .iter()
                .zip(&hints.diagnostics)
                .filter_map(|(diagnostic, hint)| {
                    hint.as_ref().map(|hint| {
                        (
                            diagnostic as *const UsageFetchDiagnostic as usize,
                            hint.clone(),
                        )
                    })
                }),
        );
    }
    let _restore = Restore(PRESENTATION.with(|value| value.replace(frame)));
    render()
}

pub(super) fn metric_hint(metric: &UsageMetric) -> Option<MetricHint> {
    PRESENTATION.with(|value| {
        value
            .borrow()
            .metrics
            .iter()
            .find(|(key, _)| *key == metric as *const UsageMetric as usize)
            .map(|(_, hint)| hint.clone())
    })
}

pub(super) fn diagnostic_hint(diagnostic: &UsageFetchDiagnostic) -> Option<DiagnosticHint> {
    PRESENTATION.with(|value| {
        value
            .borrow()
            .diagnostics
            .iter()
            .find(|(key, _)| *key == diagnostic as *const UsageFetchDiagnostic as usize)
            .map(|(_, hint)| hint.clone())
    })
}

#[cfg(feature = "testing")]
impl crate::testing::Fixture {
    /// Run the terminal controller against an isolated loopback fixture.
    #[doc(hidden)]
    pub fn replay_terminal_quota(&self, port: u16) -> anyhow::Result<UsageFetchReport> {
        let base = format!("http://127.0.0.1:{port}");
        let context = FetchContext {
            user_home: self.paths().root_dir.clone(),
            cache_path: Some(self.paths().subscription_cache_path()),
            endpoints: crate::subscription::UsageEndpoints {
                claude_usage: format!("{base}/claude"),
                kimi_usage: format!("{base}/kimi"),
                grok_subscriptions: format!("{base}/plan"),
                grok_task_usage: format!("{base}/grok"),
                codex_usage: format!("{base}/codex"),
            },
            timeout: Duration::from_secs(2),
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let mut controller = QuotaController::new()?;
                controller.force_fetch(context);
                let report = tokio::time::timeout(Duration::from_secs(5), async {
                    loop {
                        if let Some(result) = controller.try_recv() {
                            break result.report;
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                })
                .await?;
                Ok(report)
            })
    }
}

#[cfg(test)]
pub(super) fn isolated_context(paths: &crate::AppPaths) -> FetchContext {
    let mut context = FetchContext::production(
        paths.root_dir.join("empty"),
        paths.subscription_cache_path(),
    );
    let api = &mut context.endpoints;
    for url in [
        &mut api.claude_usage,
        &mut api.kimi_usage,
        &mut api.grok_task_usage,
        &mut api.grok_subscriptions,
        &mut api.codex_usage,
    ] {
        *url = "http://127.0.0.1:1".into();
    }
    context
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subscription::{RemainingHint, UsageOutput, WindowHint};

    fn fixture() -> (UsageFetchReport, QuotaPresentationHints) {
        let report = UsageFetchReport {
            outputs: vec![UsageOutput {
                provider: "Kimi".into(),
                account: None,
                credential_source: None,
                plan: None,
                email: None,
                metrics: vec![UsageMetric {
                    label: "Weekly".into(),
                    used_percent: 0.0,
                    remaining_percent: 100.0,
                    remaining_label: Some("101/100 left".into()),
                    resets_at: None,
                }],
            }],
            diagnostics: vec![UsageFetchDiagnostic::error("Claude", "canonical")],
        };
        let mut hints = QuotaPresentationHints::default();
        hints.metrics.push(Some(vec![MetricHint {
            window: WindowHint::Weekly,
            prefix: None,
            remaining: Some(RemainingHint::Integer {
                remaining: 101,
                limit: 100,
            }),
        }]));
        hints
            .diagnostics
            .push(Some(DiagnosticHint::Http { status: 403 }));
        hints.bind(&report);
        (report, hints)
    }

    #[test]
    fn presentation_scope_is_bound_nested_and_unwind_safe() {
        let (report, hints) = fixture();
        let view = QuotaView {
            hints: hints.clone(),
            ..Default::default()
        };
        let metric = &report.outputs[0].metrics[0];
        assert!(metric_hint(metric).is_none());
        with_presentation(Some(&report), Some(&view), || {
            assert_eq!(
                metric_hint(metric),
                Some(hints.metrics[0].as_ref().unwrap()[0].clone())
            );
            assert_eq!(
                diagnostic_hint(&report.diagnostics[0]),
                Some(DiagnosticHint::Http { status: 403 })
            );
            let mut changed = report.clone();
            changed.outputs[0].metrics[0].remaining_percent = 5.0;
            with_presentation(Some(&changed), Some(&view), || {
                assert!(metric_hint(metric).is_none())
            });
            assert!(metric_hint(metric).is_some());
            let _ =
                std::panic::catch_unwind(|| with_presentation(None, None, || panic!("scope test")));
            assert!(metric_hint(metric).is_some());
        });
        assert!(metric_hint(metric).is_none());
    }

    #[tokio::test]
    async fn quota_first_frame_after_queued_revocation_omits_old_readings() -> anyhow::Result<()> {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};
        use crate::tui::{app::AppState, app::Panel, apply_quota_updates, draw};
        use ratatui::{Terminal, backend::TestBackend};

        let root = tempfile::tempdir()?;
        let paths = crate::AppPaths::with_root(root.path().to_owned())?;
        std::fs::create_dir_all(&paths.cache_dir)?;
        let cache = paths.subscription_cache_path();
        std::fs::write(
            &cache,
            serde_json::to_vec(&serde_json::json!({
                "fetched_at": chrono::Utc::now().timestamp(),
                "report": {"outputs": [{"provider": "Codex", "plan": "OldPlan", "metrics": []}],
                           "diagnostics": []}
            }))?,
        )?;
        let mut controller = QuotaController::new()?;
        controller.fetch_if_needed(isolated_context(&paths));
        // Revoke after enqueue. The next tick must be safe even before the watcher runs.
        tokio::time::timeout(Duration::from_secs(2), async {
            while controller.rx.is_empty() {
                tokio::task::yield_now().await;
            }
            SharedPolicy::load(&paths)?.save(
                &["claude", "kimi", "grok", "codex"]
                    .map(|key| PolicyChange::QuotaEnabled(key.into(), false)),
            )?;
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        let mut state = AppState::new();
        state.active_panel = Panel::Trends;
        let mut view = None;
        tokio::time::timeout(Duration::from_secs(2), async {
            while controller.is_fetching() {
                apply_quota_updates(&mut controller, &mut state, &mut view);
                assert!(
                    state
                        .quota_report
                        .as_ref()
                        .is_none_or(|r| r.outputs.is_empty())
                );
                tokio::task::yield_now().await;
            }
        })
        .await?;
        let mut terminal = Terminal::new(TestBackend::new(158, 44))?;
        terminal.draw(|frame| {
            with_presentation(state.quota_report.as_ref(), view.as_ref(), || {
                draw::draw(frame, &state)
            });
        })?;
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(text.contains("All disabled") || text.contains("全部停用"));
        assert!(!text.contains("OldPlan"));
        Ok(())
    }

    #[tokio::test]
    async fn quota_cancel_during_writer_wait_does_not_replace_cache() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let paths = crate::AppPaths::with_root(root.path().to_owned())?;
        let lock = std::fs::File::create_new(root.path().join("sync-policy.lock"))?;
        lock.lock_shared()?;
        // Bound even a regression to a synchronous wait on this single-thread runtime.
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _ = wait.recv_timeout(Duration::from_secs(2));
            drop(lock);
        });
        let mut controller = QuotaController::new()?;
        controller.force_fetch(isolated_context(&paths));
        tokio::time::sleep(Duration::from_millis(100)).await;
        controller.cancel_active();
        drop(release);
        holder.join().unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!paths.subscription_cache_path().exists());
        controller.force_fetch(isolated_context(&paths));
        tokio::time::timeout(Duration::from_secs(2), async {
            while controller.try_recv().is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await?;
        assert!(paths.subscription_cache_path().exists());
        Ok(())
    }

    #[tokio::test]
    async fn superseded_and_cancelled_quota_does_not_publish_a_check_started_after_exit()
    -> anyhow::Result<()> {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};

        let root = tempfile::tempdir()?;
        let paths = crate::AppPaths::with_root(root.path().to_owned())?;
        SharedPolicy::load(&paths)?.save(
            &["kimi", "grok", "codex"].map(|key| PolicyChange::QuotaEnabled(key.into(), false)),
        )?;
        let cache = paths.subscription_cache_path();
        let ctx = isolated_context(&paths);
        let mut controller = QuotaController::new()?;
        // A single-thread runtime holds all checks until the panel has closed.
        for _ in 0..32 {
            controller.force_fetch(ctx.clone());
        }
        controller.cancel_active();
        tokio::task::yield_now().await;
        assert!(!cache.exists(), "A cancelled check replaced the cache");
        assert!(controller.try_recv().is_none());
        controller.force_fetch(ctx);
        tokio::time::timeout(Duration::from_secs(2), async {
            while controller.try_recv().is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await?;
        assert!(cache.exists());
        Ok(())
    }

    #[tokio::test]
    async fn superseded_and_cancelled_queued_results_do_not_clear_current_request() {
        let mut controller = QuotaController::new().unwrap();
        let (report, presentation) = fixture();
        let old_request = controller.request;
        controller
            .tx
            .try_send((
                old_request,
                Some(QuotaUpdate {
                    show_emails: false,
                    report: report.clone(),
                    view: QuotaView {
                        hints: presentation.clone(),
                        ..Default::default()
                    },
                }),
            ))
            .unwrap_or_else(|_| panic!("queue old result"));
        controller.cancel_active();
        controller.fetching = true;
        assert!(controller.try_recv().is_none());
        assert!(controller.is_fetching());
        controller
            .tx
            .try_send((
                controller.request,
                Some(QuotaUpdate {
                    show_emails: false,
                    report: report.clone(),
                    view: QuotaView {
                        hints: presentation,
                        ..Default::default()
                    },
                }),
            ))
            .unwrap_or_else(|_| panic!("queue current result"));
        let accepted = controller.try_recv().unwrap();
        assert_eq!(accepted.report, report);
        assert!(accepted.view.hints.matches(&accepted.report));
        assert!(!controller.is_fetching());
        let (report, presentation) = fixture();
        controller
            .tx
            .try_send((
                controller.request,
                Some(QuotaUpdate {
                    show_emails: false,
                    report,
                    view: QuotaView {
                        hints: presentation,
                        ..Default::default()
                    },
                }),
            ))
            .unwrap_or_else(|_| panic!("queue cancelled result"));
        controller.cancel_active();
        assert!(controller.try_recv().is_none());
    }
}
