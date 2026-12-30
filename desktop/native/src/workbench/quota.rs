mod display;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Context, Div, FocusHandle, FontWeight, KeyDownEvent, Role, ScrollHandle, Window,
    div, point, prelude::*, px, rgb, text,
};
use llmusage::{
    subscription::{FetchContext, QuotaAccess, QuotaFetchOutcome, UsageOutput},
    util::resolve_home_dir,
};

use super::{Page, Workbench, filters::action};
use crate::{
    model::{
        Cancel, LoadError,
        quota::presentation::{Frame, Offer},
    },
    prefs::Preferences,
    theme::Sky,
};

// 限制整次展示交接的重试时间，不延长单次授权持锁等待，也不占用服务商的查询期限。
const PRESENTATION_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct State {
    pending: Option<Arc<Cancel>>,
    watch: Option<gpui::Task<()>>,
    presentation: Option<gpui::Task<()>>,
    manual: bool,
    data: Option<QuotaFetchOutcome>,
    error: Option<LoadError>,
    disclosures: Vec<Option<Disclosure>>,
    verifying_focus: Option<FocusHandle>,
    retired: Vec<FocusHandle>,
    scroll: ScrollHandle,
}

struct Disclosure {
    focus: FocusHandle,
    visible: bool,
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(pending) = &self.pending {
            pending.cancel();
        }
    }
}

impl State {
    fn restrict_to(&mut self, access: QuotaAccess, cx: &mut Context<Workbench>) {
        if let Some(mut data) = self.data.take() {
            // 旧控件的显示操作随重绑失效；正在刷新的新结果有独立的交接。
            if self.pending.is_none() {
                self.presentation = None;
            }
            data.restrict_to(access);
            self.bind(data, None, cx);
            cx.notify();
        }
    }

    fn receive_presentation(
        &mut self,
        offer: Option<Offer>,
        queued: &mut Option<QuotaFetchOutcome>,
        reveal: Option<usize>,
        elapsed: Duration,
    ) -> Option<Frame> {
        let had_data = self.data.is_some();
        if queued.is_none() {
            *queued = self.data.take();
        }
        let frame = offer
            .filter(|_| elapsed < PRESENTATION_TIMEOUT)
            .and_then(|offer| offer.present(queued, reveal));
        if frame.is_none() {
            if had_data {
                self.data = None;
                self.watch = None;
                // 等待复核时只把原按钮的焦点借给可见的明细区，不保留邮箱控件。
                self.verifying_focus = reveal
                    .and_then(|i| self.disclosures.get_mut(i)?.take())
                    .map(|control| control.focus);
                self.retire_disclosures();
            }
            if elapsed < PRESENTATION_TIMEOUT {
                return None;
            }
            *queued = None;
            self.retired.extend(self.verifying_focus.take());
            self.error = Some(LoadError::Timeout);
        }
        self.presentation = None;
        self.pending = None;
        frame
    }

    fn retire_disclosures(&mut self) {
        // Keep a disappearing button's handle until the next frame so
        // keyboard input can return to the details group on revocation.
        self.retired
            .extend(self.disclosures.drain(..).flatten().map(|d| d.focus));
    }

    fn bind(
        &mut self,
        data: QuotaFetchOutcome,
        remap: Option<(usize, usize)>,
        cx: &mut Context<Workbench>,
    ) {
        // 只沿展示复核确认的同一账号移动原句柄。用户已切走时不主动聚焦；
        // 被过滤的账号仍随旧控件退场，不能把焦点或可见状态传给补位行。
        let mut retained = remap.and_then(|(from, to)| {
            let focus = self
                .verifying_focus
                .take()
                .or_else(|| Some(self.disclosures.get_mut(from)?.take()?.focus))?;
            Some((to, focus))
        });
        self.retired.extend(self.verifying_focus.take());
        self.retire_disclosures();
        self.disclosures = data
            .outcome
            .report
            .outputs
            .iter()
            .enumerate()
            .map(|(i, output)| {
                email(output).map(|_| {
                    let focus = retained
                        .take_if(|(to, _)| *to == i)
                        .map_or_else(|| cx.focus_handle(), |(_, focus)| focus);
                    Disclosure {
                        focus: focus.tab_index(200 + i as isize).tab_stop(true),
                        visible: false,
                    }
                })
            })
            .collect();
        self.data = Some(data);
    }
}

impl Workbench {
    // Observe only the policy while Quota is mounted. Never poll the API or
    // refresh GPUI frames when the policy is unchanged.
    fn watch_quota(&mut self, mut before: QuotaAccess, cx: &mut Context<Self>) {
        let paths = self.paths.clone();
        self.quota.watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let profile = paths.clone();
                let next = cx
                    .background_spawn(async move { QuotaAccess::load(&profile) })
                    .await;
                if next == before {
                    continue;
                }
                before = next;
                if this
                    .update(cx, |view, cx| {
                        view.quota.restrict_to(next, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}

impl Workbench {
    pub(super) fn leave_quota(&mut self) {
        // Drop the report as well as disclosure state. Re-entry must check the
        // shared cache again, never present the previous account from memory.
        self.quota = State::default();
    }

    pub(super) fn load_quota(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.page != Page::Quota || self.settings.is_some() {
            return;
        }
        let state = &mut self.quota;
        if let Some(previous) = &state.pending {
            if !manual || state.manual {
                return;
            }
            previous.cancel();
        }
        let request = Arc::new(Cancel::default());
        state.presentation = None;
        state.retired.extend(state.verifying_focus.take());
        state.pending = Some(request.clone());
        state.manual = manual;
        for control in state.disclosures.iter_mut().flatten() {
            control.visible = false;
        }
        state.error = None;
        let paths = self.paths.clone();
        let reader = self.reader.clone();
        let cancel = request.clone();
        let read = cx.background_spawn(async move {
            let context =
                FetchContext::production(resolve_home_dir(), paths.subscription_cache_path());
            reader.quota(context, manual, &cancel)
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                let state = &mut view.quota;
                if !state
                    .pending
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &request))
                {
                    return;
                }
                match result {
                    Ok(data) => view.present_quota(Some(data), None, cx),
                    Err(error) => {
                        state.pending = None;
                        state.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_quota_email(
        &mut self,
        index: usize,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.quota;
        let Some(Some(control)) = state.disclosures.get_mut(index) else {
            return;
        };
        // 重绑后送达的旧控件事件不能操作占据同一行的新账号。
        if &control.focus != focus {
            return;
        }
        window.focus(focus, cx);
        if control.visible {
            control.visible = false;
            cx.notify();
            return;
        }
        if state.pending.is_none() && state.presentation.is_none() {
            self.present_quota(None, Some(index), cx);
        }
    }

    fn present_quota(
        &mut self,
        mut queued: Option<QuotaFetchOutcome>,
        reveal: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let paths = self.paths.clone();
        self.quota.presentation = Some(cx.spawn(async move |this, cx| {
            let started = Instant::now();
            loop {
                // 由已获调度的 UI 任务发起一次核验。离页或刷新会丢弃任务和候选，
                // 后台释放文件锁不依赖下一次绘制。
                let profile = paths.clone();
                let (send, receive) = async_channel::bounded(1);
                let _worker = cx.background_spawn(async move { Offer::publish(&profile, send) });
                let offer = receive.recv().await.ok();
                let retry = this.update_in(cx, |view, window, cx| {
                    let state = &mut view.quota;
                    let had_data = state.data.is_some();
                    let Some(frame) =
                        state.receive_presentation(offer, &mut queued, reveal, started.elapsed())
                    else {
                        let retry = state.presentation.is_some();
                        if had_data || !retry {
                            cx.notify();
                        }
                        return retry;
                    };
                    let rebind = frame.reveal.is_none()
                        || !had_data
                        || state.disclosures.len() != frame.data.outcome.report.outputs.len();
                    let access = frame.data.access;
                    if rebind {
                        state.bind(frame.data, reveal.zip(frame.reveal), cx);
                    } else {
                        state.data = Some(frame.data);
                    }
                    if let Some(index) = frame.reveal
                        && let Some(Some(control)) = state.disclosures.get_mut(index)
                    {
                        control.visible = control.focus.is_focused(window);
                    }
                    if rebind {
                        view.watch_quota(access, cx);
                    }
                    cx.notify();
                    false
                });
                if !matches!(retry, Ok(true)) {
                    break;
                }
                // 等清空通知交还给事件循环后再复核，不在慢帧期间累计授权或重绘。
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
        }));
    }

    pub(super) fn render_quota(
        &mut self,
        sky: Sky,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // 主动移焦即放弃这次显示意图，之后再 Tab 回明细也不应重新展开。
        self.quota
            .verifying_focus
            .take_if(|focus| !focus.is_focused(window));
        if self
            .quota
            .retired
            .drain(..)
            .any(|handle| handle.is_focused(window))
        {
            window.focus(&self.actions.focus("quota-data", 199, cx), cx);
        }
        let state = &self.quota;
        let p = self.prefs;
        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(state.status(p, sky));
        if let Some(data) = &state.data {
            if state.error.is_some() {
                column = column.child(text!(p.tr("显示上次结果", "Showing previous results")));
            }
            let report = &data.outcome.report;
            if !data.access.valid() {
                column = column.child(text!(p.tr(
                    "无法读取共享配置。请还原有效的版本 1 配置，再刷新。",
                    "Cannot read sync-policy.json. Restore a valid version 1 copy, then refresh."
                )));
            } else if report.outputs.is_empty()
                && report.diagnostics.is_empty()
                && data
                    .access
                    .providers()
                    .all(|(name, enabled)| enabled && data.observation(name).is_some())
            {
                column = column
                    .child(
                        div()
                            .py(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text!(p.tr("未找到凭据。", "No credentials found."))),
                    )
                    .child(text!(p.tr(
                        "请先登录 Claude、Codex、Grok 或 Kimi，然后刷新。",
                        "Sign in to Claude, Codex, Grok or Kimi, then choose Refresh."
                    )));
            }
            let mut focused = None;
            for i in 0..report.outputs.len() {
                if state.disclosures[i]
                    .as_ref()
                    .is_some_and(|d| self.reveal.targets(&d.focus))
                {
                    focused = Some(1 + i + usize::from(state.error.is_some()));
                }
                column = column.child(self.quota_provider(data, i, sky, compact, cx));
            }
            column = super::controls::Reveal::child(column, focused, &state.scroll);
            if data.access.valid() {
                for (provider, enabled) in data.access.providers() {
                    if report.outputs.iter().any(|o| o.provider == provider)
                        || report.diagnostics.iter().any(|d| d.provider == provider)
                    {
                        continue;
                    }
                    let status = if !enabled {
                        p.tr("已停用", "Disabled")
                    } else if data.observation(provider).is_none() {
                        p.tr("请刷新以查询", "Refresh to check")
                    } else {
                        p.tr("未登录", "Not signed in")
                    };
                    column = column.child(
                        div()
                            .id(provider)
                            .text_color(rgb(sky.secondary))
                            .child(text!(format!("{provider} · {status}"))),
                    );
                }
            }
            if !report.diagnostics.is_empty() {
                let message = if report.outputs.is_empty() {
                    p.tr(
                        "所有服务商均未返回额度。请刷新重试。",
                        "No providers returned quota. Refresh to retry.",
                    )
                } else {
                    p.tr(
                        "部分服务商未返回额度。请刷新重试。",
                        "Some providers failed. Refresh to retry.",
                    )
                };
                column = column.child(
                    div()
                        .border_t_1()
                        .border_color(rgb(sky.divider))
                        .pt(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(text!(message)),
                );
                for (i, diagnostic) in report.diagnostics.iter().enumerate() {
                    let provider = display::label(&diagnostic.provider, p);
                    let message = display::failure(data.diagnostic(i), p);
                    column = column.child(
                        div()
                            .id(("quota-error", i))
                            .child(text!(format!("{provider} · {message}")))
                            .when_some(updated(data, &diagnostic.provider, p), |el, source| {
                                el.child(div().text_color(rgb(sky.secondary)).child(text!(source)))
                            }),
                    );
                }
            }
        }
        self.quota_viewport(column, sky, cx)
    }

    fn quota_provider(
        &self,
        data: &QuotaFetchOutcome,
        i: usize,
        sky: Sky,
        compact: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = self.prefs;
        let output = &data.outcome.report.outputs[i];
        let state = &self.quota;
        let name = display::label(&output.provider, p);
        let plan = display::label(output.plan.as_deref().unwrap_or_default(), p);
        let mut header = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(12.))
            .child(
                div()
                    .text_size(crate::theme::type_size(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text!(name.to_owned())),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w_full()
                    .text_color(rgb(sky.secondary))
                    .child(text!(format!("{} · {plan}", p.tr("方案", "Plan")))),
            );
        let mut group = div()
            .id(("quota-provider", i))
            .flex()
            .flex_col()
            .gap(px(8.))
            .border_t_1()
            .border_color(rgb(sky.divider))
            .pt(px(12.));
        if let Some(control) = &state.disclosures[i] {
            let verb = if control.visible {
                p.tr("隐藏邮箱", "Hide email")
            } else {
                p.tr("显示邮箱", "Show email")
            };
            let focus = control.focus.clone();
            let toggle = action(("quota-email", i), verb, 200 + i as isize, false, sky)
                .accessibility_id(format!("quota-email-{i}"))
                .track_focus(&control.focus)
                .aria_label(format!("{verb} · {name}"))
                .aria_expanded(control.visible)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.toggle_quota_email(i, &focus, window, cx);
                }));
            header = header.child(toggle);
        }
        group = group
            .child(header)
            .when_some(updated(data, &output.provider, p), |el, source| {
                el.child(div().text_color(rgb(sky.secondary)).child(text!(source)))
            });
        if state.disclosures[i].as_ref().is_some_and(|c| c.visible)
            && let Some(address) = email(output)
        {
            group = group.child(identifier(
                sky,
                "address",
                address,
                if compact || sky.metrics.text(14.) > px(18.) {
                    26
                } else {
                    64
                },
                p.tr("当前邮箱已显示", "Email is visible"),
            ));
        }
        if output.metrics.is_empty() {
            group.child(div().text_color(rgb(sky.secondary)).child(text!(
                p.tr("提供方未返回额度窗口。", "No quota windows reported.")
            )))
        } else {
            group.child(windows(data, i, p, sky, compact))
        }
    }
}

impl State {
    fn status(&self, p: Preferences, sky: Sky) -> Div {
        let mut status = div().flex().flex_wrap().items_center().gap(px(12.));
        if let Some(data) = &self.data {
            let source = if !data.access.valid() {
                p.tr("设置错误", "Invalid settings")
            } else if data.access.providers().all(|(_, enabled)| !enabled) {
                p.tr("全部停用", "All disabled")
            } else if data
                .access
                .providers()
                .all(|(name, _)| data.observation(name).is_none())
            {
                p.tr("请刷新以查询", "Refresh to check")
            } else if data.outcome.cache_hit {
                p.tr("已读取缓存", "Cached")
            } else if data
                .access
                .providers()
                .any(|(name, _)| data.observation(name).is_some_and(|(_, cached)| cached))
            {
                p.tr("缓存与本次查询", "Cached and live")
            } else {
                p.tr("本次查询", "Live check")
            };
            status = status.child(
                div()
                    .rounded(px(8.))
                    .px(px(8.))
                    .py(px(4.))
                    .bg(rgb(sky.input_wash))
                    .text_color(rgb(sky.input))
                    .child(text!(source)),
            );
        }
        let verifying = self.presentation.is_some() && self.data.is_none();
        let notice = if self.pending.is_some() || verifying {
            if self.data.is_some() {
                p.tr(
                    "正在刷新，仍显示上次结果…",
                    "Refreshing… Showing previous results.",
                )
            } else {
                p.tr("正在读取额度…", "Checking quota…")
            }
        } else if let Some(error) = self.error {
            match error {
                LoadError::Timeout => p.tr(
                    "额度查询超时。请刷新重试。",
                    "Quota check timed out. Refresh to retry.",
                ),
                LoadError::Cancelled => p.tr("额度查询已取消。", "Quota check cancelled."),
                _ => p.tr(
                    "无法读取额度。请刷新重试。",
                    "Cannot check quota. Refresh to retry.",
                ),
            }
        } else {
            p.tr(
                "统计自动刷新已暂停。手动刷新将跳过缓存。",
                "Statistics paused. Refresh bypasses the cache.",
            )
        };
        status.child(
            div()
                .id("quota-status")
                .role(Role::Status)
                .aria_label(notice)
                .text_color(rgb(sky.secondary))
                .child(notice),
        )
    }
}

impl Workbench {
    fn quota_viewport(&self, column: Div, sky: Sky, cx: &Context<Self>) -> AnyElement {
        let p = self.prefs;
        let state = &self.quota;
        let focus = state
            .verifying_focus
            .clone()
            .unwrap_or_else(|| self.actions.focus("quota-data", 199, cx));
        div()
            .id("quota-data")
            .flex_1()
            .min_h_0()
            .track_focus(&focus)
            .role(Role::Group)
            .aria_label(p.tr("额度明细", "Quota details"))
            .border_2()
            .border_color(gpui::transparent_black())
            .focus(move |style| style.border_color(rgb(sky.focus)))
            .track_scroll(&state.scroll)
            .overflow_y_scroll()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let scroll = &this.quota.scroll;
                let offset = scroll.offset().y;
                let page = scroll.bounds().size.height;
                let max = scroll.max_offset().y;
                let y = match event.keystroke.key.as_str() {
                    "down" => offset - px(48.),
                    "up" => offset + px(48.),
                    "pagedown" => offset - page,
                    "pageup" => offset + page,
                    "home" => px(0.),
                    "end" => -max,
                    _ => return,
                };
                scroll.set_offset(point(px(0.), y.clamp(-max, px(0.))));
                cx.stop_propagation();
                cx.notify();
            }))
            .child(column)
            .into_any_element()
    }
}

#[cfg(test)]
#[test]
fn queued_desktop_presentation_times_out_under_a_continuous_policy_writer() -> anyhow::Result<()> {
    use std::fs;

    use llmusage::{
        Fixture,
        runtime::policy::{PROVIDERS, PolicyChange, SharedPolicy},
        subscription::UsageEndpoints,
    };

    let runtime = Fixture::new()?;
    let paths = runtime.paths();
    SharedPolicy::load(paths)?
        .save(&PROVIDERS.map(|id| PolicyChange::QuotaEnabled(id.into(), false)))?;
    let endpoint = "http://127.0.0.1:0";
    let context = FetchContext {
        endpoints: UsageEndpoints {
            claude_usage: endpoint.into(),
            kimi_usage: endpoint.into(),
            grok_subscriptions: endpoint.into(),
            grok_task_usage: endpoint.into(),
            codex_usage: endpoint.into(),
        },
        user_home: paths.root_dir.clone(),
        cache_path: Some(paths.subscription_cache_path()),
        timeout: Duration::from_secs(1),
    };
    let request = Arc::new(Cancel::default());
    let mut queued = Some(
        crate::model::Reader::default()
            .quota(context, false, &request)
            .unwrap(),
    );
    let mut state = State::default();
    state.pending = Some(request);
    state.presentation = Some(gpui::Task::ready(()));
    let writer = fs::File::open(paths.root_dir.join("sync-policy.lock"))?;
    writer.lock()?;
    let attempt = |state: &mut State, queued: &mut _, elapsed| {
        let (send, receive) = async_channel::bounded(1);
        Offer::publish(paths, send);
        let offer = receive.recv_blocking().ok();
        assert!(offer.is_none());
        assert!(
            state
                .receive_presentation(offer, queued, None, elapsed)
                .is_none()
        );
        assert!(state.data.is_none());
    };
    attempt(&mut state, &mut queued, Duration::ZERO);
    assert!(state.pending.is_some());
    assert!(state.presentation.is_some());
    assert!(queued.is_some());
    attempt(&mut state, &mut queued, Duration::from_secs(5));
    assert!(
        state.pending.is_none(),
        "refresh remains busy under a writer"
    );
    assert!(state.presentation.is_none());
    assert_eq!(state.error, Some(LoadError::Timeout));
    assert!(queued.is_none());
    Ok(())
}

fn email(output: &UsageOutput) -> Option<&str> {
    output
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
}

fn updated(data: &QuotaFetchOutcome, name: &str, p: Preferences) -> Option<String> {
    let (at, cached) = data.observation(name)?;
    let instant = chrono::DateTime::from_timestamp(at.try_into().ok()?, 0)?;
    let source = if cached {
        p.tr("缓存", "Cached")
    } else {
        p.tr("本次查询", "Live check")
    };
    Some(format!(
        "{source} · {} {}",
        p.tr("更新于", "Updated"),
        instant.format("%Y-%m-%d %H:%M:%S UTC")
    ))
}

fn identifier(
    sky: Sky,
    id: &'static str,
    value: &str,
    max_width: usize,
    accessible: &str,
) -> impl IntoElement {
    // A plain String has no accessibility node. The explicit accessible
    // label must stay free of account details even during a disclosure.
    let mut lines = String::with_capacity(value.len());
    let mut width = 0;
    for c in value.chars() {
        let advance = if c.is_ascii() { 1 } else { 2 };
        if width + advance > max_width {
            lines.push('\n');
            width = 0;
        }
        lines.push(c);
        width += advance;
    }
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(accessible.to_owned())
        .font_family(sky.numbers)
        .child(lines)
}

fn windows(data: &QuotaFetchOutcome, index: usize, p: Preferences, sky: Sky, compact: bool) -> Div {
    let mut table = div().flex().flex_col().gap(px(8.));
    let heading = div()
        .flex()
        .items_center()
        .gap(px(16.))
        .text_color(rgb(sky.secondary))
        .child(div().flex_1().child(text!(p.tr("窗口", "Window"))))
        .child(
            div()
                .flex_1()
                .child(text!(p.tr("剩余 / 已用", "Remaining / used"))),
        )
        .when(!compact, |row| {
            row.child(div().flex_1().child(text!(p.tr("重置时间", "Resets at"))))
        });
    table = table.child(heading);
    for (j, metric) in data.outcome.report.outputs[index]
        .metrics
        .iter()
        .enumerate()
    {
        let hint = data.metric(index, j);
        let name = display::window(metric, hint, p);
        let amount = display::remaining(metric, hint, p);
        let reset = display::reset(metric.resets_at.as_deref(), p);
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(div().flex_1().min_w_0().child(if name.len() > 20 {
                identifier(sky, "window", &name, 20, &name).into_any_element()
            } else {
                text!(name).into_any_element()
            }))
            .child(
                div().flex_1().min_w_0().child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(sky.metrics.gap(8.))
                        .bg(rgb(sky.output_wash))
                        .text_color(rgb(sky.output))
                        .rounded(px(4.))
                        .px(px(8.))
                        .font_family(sky.numbers)
                        .text_size(crate::theme::type_size(16.))
                        .child(text!(amount))
                        .when(
                            !matches!(
                                hint.and_then(|h| h.remaining.as_ref()),
                                Some(llmusage::subscription::RemainingHint::Unknown)
                            ),
                            |cell| {
                                let used = if p.english {
                                    format!("({:.2}% used)", metric.used_percent)
                                } else {
                                    format!("已用 {:.2}%", metric.used_percent)
                                };
                                cell.child(text!(used))
                            },
                        ),
                ),
            );
        if compact {
            row = div().child(row).child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .text_color(rgb(sky.secondary))
                    .child(text!(p.tr("重置时间", "Resets at")))
                    .child(text!(reset)),
            );
        } else {
            row = row.child(div().flex_1().min_w_0().child(text!(reset)));
        }
        table = table.child(div().id(("metric", j)).child(row));
    }
    table
}
