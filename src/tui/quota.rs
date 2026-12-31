use std::time::Duration;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::subscription::{
    DiagnosticHint, FetchContext, MetricHint, QuotaAccess, QuotaFetchOutcome,
    QuotaPresentationHints, UsageFetchDiagnostic, UsageFetchReport, UsageMetric,
    fetch_all_cancellable,
};
use crate::util::resolve_home_dir;

#[derive(Clone, Copy)]
enum GrantCheck {
    Present,
    Reveal(QuotaAccess),
    Watch,
}

type Wake = std::sync::mpsc::Sender<super::TuiEvent>;

struct Publisher {
    request: u64,
    tx: mpsc::Sender<(u64, Option<QuotaUpdate>)>,
    wake: Option<Wake>,
}

impl Publisher {
    fn notify(wake: &Option<Wake>) {
        if let Some(wake) = wake {
            let _ = wake.send(super::TuiEvent::Tick);
        }
    }

    async fn publish(
        &self,
        ctx: &FetchContext,
        check: GrantCheck,
        mut result: QuotaFetchOutcome,
    ) -> Option<QuotaFetchOutcome> {
        loop {
            // Reserve capacity before taking a file lock. No queue wait,
            // runtime progress or input from the terminal is needed to unlock.
            let slot = self.tx.clone().reserve_owned().await.ok()?;
            let ctx = ctx.clone();
            let wake = self.wake.clone();
            let request = self.request;
            let (previous, checked) = tokio::task::spawn_blocking(move || {
                let checked = QuotaAccess::try_present(&ctx, |current| {
                    if matches!(check, GrantCheck::Watch) && current == result.access {
                        return;
                    }
                    let show_emails = matches!(check, GrantCheck::Reveal(access)
                        if access == current && result.access == current);
                    result.restrict_to(current);
                    let (accept, receipt) = std::sync::mpsc::sync_channel(1);
                    let update = QuotaUpdate {
                        accept,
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
                    slot.send((request, Some(update)));
                    Self::notify(&wake);
                    // The receiver is dropped before the policy lock. A successful
                    // nonblocking acceptance therefore precedes a revoking save.
                    let _ = receipt.recv_timeout(Duration::from_millis(8));
                });
                (result, checked)
            })
            .await
            .ok()?;
            result = previous;
            if checked {
                return Some(result);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

pub(super) struct QuotaController {
    runtime: tokio::runtime::Handle,
    tx: mpsc::Sender<(u64, Option<QuotaUpdate>)>,
    rx: mpsc::Receiver<(u64, Option<QuotaUpdate>)>,
    wake: Option<Wake>,
    checks: Option<mpsc::Sender<GrantCheck>>,
    next_check: Option<GrantCheck>,
    active_cancel: Option<CancellationToken>,
    fetching: bool,
    revealing: bool,
    request: u64,
    #[cfg(test)]
    expired_offers: usize,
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
            wake: None,
            checks: None,
            next_check: None,
            active_cancel: None,
            fetching: false,
            revealing: false,
            request: 0,
            #[cfg(test)]
            expired_offers: 0,
        })
    }

    pub(super) fn wake_on_update(&mut self, wake: Wake) {
        self.wake = Some(wake);
    }

    #[cfg(test)]
    pub(super) fn expired_offers(&self) -> usize {
        self.expired_offers
    }

    pub(super) fn has_update(&self) -> bool {
        !self.rx.is_empty()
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
        let publisher = Publisher {
            request,
            tx: self.tx.clone(),
            wake: self.wake.clone(),
        };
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
                sent = publisher.tx.send((request, None)) => if sent.is_err() { return },
            }
            Publisher::notify(&publisher.wake);
            let mut initial = true;
            loop {
                let check = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return,
                    check = requests.recv() => match check {
                        Some(check) => check,
                        None => return,
                    },
                    _ = tokio::time::sleep(Duration::from_millis(180)), if !initial => GrantCheck::Watch,
                };
                initial = false;
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return,
                    next = publisher.publish(&ctx, check, result) => match next {
                        Some(next) => result = next,
                        None => return,
                    },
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
            let mut check = GrantCheck::Present;
            if let Some(update) = update {
                if update.accept.try_send(()).is_ok() {
                    self.fetching = false;
                    self.revealing = false;
                    self.next_check = None;
                    latest = Some(update);
                    continue;
                }
                // Expiry is not authorization. Mask the page and retry only
                // after this stale offer has actually left the queue.
                #[cfg(test)]
                {
                    self.expired_offers += 1;
                }
                self.fetching = true;
                latest = None;
                if update.show_emails
                    && let Some(access) = update.view.access
                {
                    check = GrantCheck::Reveal(access);
                }
            }
            self.next_check = Some(check);
        }
        latest
    }

    // 等终端输出结束再请后台复核，避免慢帧耗尽下一次交接的 8 毫秒窗口。
    pub(super) fn after_frame(&mut self) {
        if let (Some(check), Some(checks)) = (self.next_check.take(), &self.checks) {
            let _ = checks.try_send(check);
        }
    }

    pub(super) fn reveal(&mut self, view: &QuotaView) {
        // 通道腾空不代表显示已完成。只允许一个显示请求，直到接收结果或离页。
        if !self.fetching
            && !self.revealing
            && let Some(access) = view.access
        {
            self.next_check = Some(GrantCheck::Reveal(access));
            self.revealing = true;
        }
    }

    pub(super) fn cancel_active(&mut self) {
        self.checks = None;
        self.next_check = None;
        self.revealing = false;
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
    accept: std::sync::mpsc::SyncSender<()>,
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
                "{} / {}",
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
                        controller.after_frame();
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                })
                .await?;
                Ok(report)
            })
    }
}

// 额度发现会优先读取进程的目录覆盖。只在独立的测试进程中运行查询，
// 不修改并行用例的环境，也不把父进程的登录目录传给后台任务。
#[cfg(test)]
pub(super) async fn isolated_test(
    check: impl Future<Output = anyhow::Result<()>>,
) -> anyhow::Result<()> {
    use anyhow::Context as _;
    use std::{env, process::Command};

    const CHILD: &str = "LLMUSAGE_ISOLATED_TUI_QUOTA_TEST";
    const DONE: &str = "isolated terminal quota assertions passed";
    let thread = std::thread::current();
    let name = thread.name().context("missing terminal quota test name")?;
    if env::var(CHILD).as_deref() == Ok(name) {
        check.await?;
        println!("{DONE}");
        return Ok(());
    }

    let home = tempfile::tempdir()?;
    let root = home.path();
    let exe = env::current_exe().context("locating terminal quota test binary")?;
    anyhow::ensure!(exe.is_file(), "missing terminal quota test binary");
    let mut child = Command::new(&exe);
    child
        .args(["--exact", name, "--nocapture"])
        .current_dir(root)
        .env_clear()
        .env(CHILD, name)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("TMPDIR", root)
        .env("TMP", root)
        .env("TEMP", root)
        .env("LLMUSAGE_HOME", root.join("profile"))
        .env("LLMUSAGE_PRICING_REFRESH", "off")
        .env("NO_PROXY", "*");
    #[cfg(windows)]
    child.env(
        "SystemRoot",
        env::var_os("SystemRoot").context("missing SystemRoot")?,
    );
    let output = child
        .output()
        .with_context(|| format!("starting {name} with {}", exe.display()))?;
    // --exact 未匹配到测试也会成功退出，必须确认子进程执行完断言。
    anyhow::ensure!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains(DONE),
        "{name}: {output:?}"
    );
    Ok(())
}

#[cfg(test)]
pub(super) fn isolated_context(paths: &crate::AppPaths) -> FetchContext {
    assert!(
        ["CODEX_HOME", "GROK_HOME", "KIMI_CODE_HOME", "XDG_DATA_HOME"]
            .iter()
            .all(|key| std::env::var_os(key).is_none()),
        "terminal quota fixture inherited a credential directory"
    );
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

    enum Pending {
        Readiness,
        Reading,
        Disclosure,
    }

    enum Edit {
        Disable,
        Unrelated,
    }

    #[tokio::test]
    async fn quota_first_frame_after_queued_revocation_omits_old_readings() -> anyhow::Result<()> {
        isolated_test(replay_queued_quota(Pending::Readiness, Edit::Disable)).await
    }

    #[tokio::test]
    async fn quota_revoke_before_accepting_queued_reading() -> anyhow::Result<()> {
        isolated_test(replay_queued_quota(Pending::Reading, Edit::Disable)).await
    }

    #[tokio::test]
    async fn quota_revoke_before_accepting_queued_disclosure() -> anyhow::Result<()> {
        isolated_test(replay_queued_quota(Pending::Disclosure, Edit::Disable)).await
    }

    #[tokio::test]
    async fn quota_delayed_terminal_retries_reading_and_disclosure_after_unrelated_save()
    -> anyhow::Result<()> {
        isolated_test(async {
            replay_queued_quota(Pending::Reading, Edit::Unrelated).await?;
            replay_queued_quota(Pending::Disclosure, Edit::Unrelated).await
        })
        .await
    }

    async fn replay_queued_quota(pending: Pending, edit: Edit) -> anyhow::Result<()> {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};
        use crate::tui::{TuiEvent, app::AppState, app::Panel, apply_quota_updates, draw};
        use ratatui::{Terminal, backend::TestBackend};

        let root = tempfile::tempdir()?;
        let paths = crate::AppPaths::with_root(root.path().to_owned())?;
        std::fs::create_dir_all(&paths.cache_dir)?;
        std::fs::write(
            paths.subscription_cache_path(),
            serde_json::to_vec(&serde_json::json!({
                "fetched_at": chrono::Utc::now().timestamp(),
                "report": {"outputs": [{"provider": "Codex", "plan": "OldPlan",
                    "email": "private@example.invalid", "metrics": []}], "diagnostics": []}
            }))?,
        )?;
        let policy = SharedPolicy::load(&paths)?;
        let mut controller = QuotaController::new()?;
        let mut state = AppState::new();
        state.active_panel = Panel::Trends;
        state.quota_fetching = true;
        let mut view = None;
        let (wake, events) = std::sync::mpsc::channel();
        controller.wake_on_update(wake);
        let notified = || async {
            while !matches!(events.try_recv(), Ok(TuiEvent::Tick)) {
                tokio::task::yield_now().await;
            }
        };
        controller.fetch_if_needed(isolated_context(&paths));
        tokio::time::timeout(Duration::from_secs(2), async {
            notified().await;
            if !matches!(pending, Pending::Readiness) {
                apply_quota_updates(&mut controller, &mut state, &mut view);
                controller.after_frame();
                notified().await;
            }
            if matches!(pending, Pending::Disclosure) {
                while controller.is_fetching() {
                    apply_quota_updates(&mut controller, &mut state, &mut view);
                    controller.after_frame();
                    if controller.is_fetching() {
                        notified().await;
                    }
                }
                assert!(state.hide_usage_emails);
                assert_eq!(state.quota_report.as_ref().unwrap().outputs.len(), 1);
                controller.reveal(view.as_ref().unwrap());
                controller.after_frame();
                notified().await;
            }
        })
        .await?;

        // Pause this single-thread runtime until a writer has committed.
        // Neither the writer nor the UI may need the other to keep polling.
        let changes = match edit {
            Edit::Disable => ["claude", "kimi", "grok", "codex"]
                .map(|key| PolicyChange::QuotaEnabled(key.into(), false))
                .into(),
            Edit::Unrelated => vec![PolicyChange::Parallelism(Some(2))],
        };
        let (saved, wait) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            let _ = saved.send(policy.save(&changes));
        });
        wait.recv_timeout(Duration::from_secs(1))??;
        writer.join().unwrap();

        // An input-driven redraw can precede the next periodic tick.
        state.handle_resize(158, 44);
        state.scroll[Panel::Trends as usize].scroll_down();
        let mut terminal = Terminal::new(TestBackend::new(158, 44))?;
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                assert!(controller.has_update());
                apply_quota_updates(&mut controller, &mut state, &mut view);
                terminal.draw(|frame| {
                    with_presentation(state.quota_report.as_ref(), view.as_ref(), || {
                        draw::draw(frame, &state)
                    });
                })?;
                controller.after_frame();
                let text: String = terminal
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect();
                if !controller.is_fetching() && matches!(edit, Edit::Unrelated) {
                    assert!(text.contains("OldPlan"));
                    assert_eq!(
                        text.contains("private@"),
                        matches!(pending, Pending::Disclosure)
                    );
                    break;
                }
                assert!(state.hide_usage_emails);
                assert!(
                    state
                        .quota_report
                        .as_ref()
                        .is_none_or(|r| r.outputs.is_empty())
                );
                assert!(!text.contains("OldPlan") && !text.contains("private@"));
                if !controller.is_fetching() {
                    assert!(text.contains("All disabled") || text.contains("全部停用"));
                    break;
                }
                notified().await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await?
    }

    #[tokio::test]
    async fn quota_cancel_during_writer_wait_does_not_replace_cache() -> anyhow::Result<()> {
        isolated_test(check_cancel_during_writer_wait()).await
    }

    async fn check_cancel_during_writer_wait() -> anyhow::Result<()> {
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
        let report = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Some(update) = controller.try_recv() {
                    break update.report;
                }
                controller.after_frame();
                tokio::task::yield_now().await;
            }
        })
        .await?;
        assert!(report.outputs.is_empty() && report.diagnostics.is_empty());
        assert!(paths.subscription_cache_path().exists());
        Ok(())
    }

    #[tokio::test]
    async fn superseded_and_cancelled_quota_does_not_publish_a_check_started_after_exit()
    -> anyhow::Result<()> {
        isolated_test(check_cancel_before_start()).await
    }

    async fn check_cancel_before_start() -> anyhow::Result<()> {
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
                controller.after_frame();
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
        let (accept, _receipt) = std::sync::mpsc::sync_channel(1);
        controller
            .tx
            .try_send((
                old_request,
                Some(QuotaUpdate {
                    accept: accept.clone(),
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
                    accept: accept.clone(),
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
                    accept: accept.clone(),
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
