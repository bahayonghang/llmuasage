use gpui::{
    AnyElement, Context, Div, FontWeight, KeyDownEvent, Role, Stateful, Window, div, prelude::*,
    px, rgb, text,
};
use llmusage::query::{SessionAnalysis, SessionGroup, TopSessionRow, TopSessionsSort as Sort};

use super::{
    DAY, METRIC, MODELS, PERIOD, PROJECTS, ROW, SORT, State, Target, Transfer, WEEK, Workbench,
};
use crate::{
    model::LoadError,
    prefs::Preferences,
    readings::{cost, grouped},
    theme::Sky,
    workbench::{controls::Unavailable, filters::action, icon::Icon, live_status},
};

const CHECK_ORDER: isize = 34;
pub(super) const RECENT_RETRY_ORDER: isize = 37;
const RELOAD_ORDER: isize = 39;

fn tab_order(recent: bool) -> isize {
    35 + isize::from(recent)
}

pub(super) fn section() -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .flex_shrink_0()
        .gap(px(8.))
}

pub(super) fn retry(
    id: &'static str,
    reason: LoadError,
    label: &'static str,
    p: Preferences,
    sky: Sky,
    order: isize,
) -> Stateful<Div> {
    action(
        id,
        format!("{label} · {}", reason.message(p)),
        order,
        false,
        sky,
    )
    .max_w_full()
}

pub(super) struct PageButton {
    pub id: &'static str,
    pub next: bool,
    pub enabled: bool,
    pub busy: bool,
}

impl PageButton {
    pub fn render(
        self,
        p: Preferences,
        sky: Sky,
        bind: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    ) -> AnyElement {
        let (icon, label) = if self.next {
            (Icon::Next, p.tr("下一页", "Next page"))
        } else {
            (Icon::Previous, p.tr("上一页", "Previous page"))
        };
        let id = self.id;
        if self.enabled && !self.busy {
            return bind(
                sky.chrome(crate::platform::EffectiveMaterial::Solid, 50)
                    .button(id, label, icon, true),
            )
            .into_any_element();
        }
        Unavailable::pager(
            sky.chrome(crate::platform::EffectiveMaterial::Solid, 50)
                .button_frame(id, label, icon, true),
            self.busy,
            true,
            sky,
        )
        .into_any_element()
    }
}

fn totals(data: &SessionAnalysis, p: Preferences, sky: Sky) -> Div {
    let t = &data.summary;
    let sessions = grouped(t.session_count as u64);
    let tokens = grouped(t.total_tokens as u64);
    let headline = if p.english {
        format!(
            "{sessions} {} · {tokens} {}",
            p.unit(t.session_count as u64, "个会话", "session", "sessions"),
            p.unit(t.total_tokens as u64, "Token", "token", "tokens")
        )
    } else {
        format!("{sessions} 个会话 · {tokens} Token")
    };
    let events = t.event_count as u64;
    let priced = t.priced_records as u64;
    let fees = format!(
        "{} {} · {} {}/{}",
        p.tr("已知费用", "Known cost"),
        cost(t.cost_usd, priced, events, p.english),
        p.tr("已计价", "Priced"),
        grouped(priced),
        grouped(events),
    );
    let share = match t.cache_read_share {
        Some(share) => format!("{:.1}%", share * 100.),
        None => p.tr("无输入", "No input").to_owned(),
    };
    let cache = format!(
        "{} {} {} · {share}",
        p.tr("缓存读取", "Cache read"),
        grouped(t.cache_read_tokens as u64),
        p.unit(t.cache_read_tokens as u64, "Token", "token", "tokens"),
    );
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(
            live_status("session-total", headline)
                .text_size(crate::theme::type_size(16.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(live_status("session-cost", fees))
        .child(live_status("session-cache", cache).text_color(rgb(sky.secondary)))
}

fn groups(rows: &[SessionGroup], model: bool, target: &Target, p: Preferences, sky: Sky) -> Div {
    let (heading, other, unknown) = if model {
        (
            p.tr("模型", "Models"),
            p.tr("其他模型", "Other models"),
            p.tr("未知模型", "Unknown model"),
        )
    } else {
        (
            p.tr("项目", "Projects"),
            p.tr("其他项目", "Other projects"),
            p.tr("未知项目", "Unknown project"),
        )
    };
    let mut list = section().child(
        div()
            .flex()
            .justify_between()
            .child(sky.section(heading))
            .child(
                div()
                    .text_color(rgb(sky.secondary))
                    .child(p.tr("记录 / Token", "Records / Tokens")),
            ),
    );
    for (index, row) in rows.iter().enumerate() {
        let name = if row.other {
            other
        } else if let Some(key) = row.key.as_deref() {
            row.name.as_deref().unwrap_or(key)
        } else {
            unknown
        };
        let value = format!(
            "{} / {}",
            grouped(row.event_count as u64),
            grouped(row.total_tokens as u64)
        );
        let (id, label_id, value_id) = if model {
            ("session-model", "session-model-name", "session-model-value")
        } else {
            (
                "session-project",
                "session-project-name",
                "session-project-value",
            )
        };
        list = list.child(
            div()
                .id((id, index))
                .flex()
                .items_start()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(text!(id = (label_id, index), name.to_owned())),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(sky.numbers)
                        .text_right()
                        .child(text!(id = (value_id, index), value)),
                ),
        );
    }
    let id = if model {
        "session-models"
    } else {
        "session-projects"
    };
    div().min_w_0().child(
        list.id(id)
            .accessibility_id(id)
            .role(Role::Group)
            .aria_label(heading)
            .aria_keyshortcuts("ArrowUp ArrowDown PageUp PageDown")
            .track_focus(&target.focus)
            .anchor_scroll(Some(target.anchor.clone()))
            .min_h(sky.metrics.target())
            .border_2()
            .border_color(gpui::transparent_black())
            .rounded(px(8.))
            .p(sky.metrics.gap(4.))
            .focus(move |s| sky.focus_outline(s)),
    )
}

fn pair(left: Div, right: Div, stack: bool) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_start()
        .gap(px(24.))
        .when(stack, |el| el.flex_col())
        .child(
            left.when(!stack, |el| el.flex_1())
                .when(stack, |el| el.w_full()),
        )
        .child(
            right
                .when(!stack, |el| el.flex_1())
                .when(stack, |el| el.w_full()),
        )
}

pub(super) fn scroll_sessions(
    view: &mut Workbench,
    event: &KeyDownEvent,
    _: &mut Window,
    cx: &mut Context<Workbench>,
) {
    // At high magnification a single focused item can exceed the viewport.
    // Overlap successive pages so a line across the edge remains legible.
    let scroll = &view.sessions.scroll;
    let mut offset = scroll.offset();
    let page = scroll.bounds().size.height * 0.75;
    match event.keystroke.key.as_str() {
        "up" => offset.y += px(48.),
        "down" => offset.y -= px(48.),
        "pageup" => offset.y += page,
        "pagedown" => offset.y -= page,
        _ => return,
    }
    scroll.set_offset(offset);
    cx.stop_propagation();
    cx.notify();
}

impl Workbench {
    pub(in crate::workbench) fn render_sessions(
        &mut self,
        sky: Sky,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.prefs;
        let state = &mut self.sessions;
        state.transfer_focus(window, cx);
        if state.expired.is_some() {
            return div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(12.))
                .child(live_status(
                    "sessions-changed",
                    LoadError::Changed.message(p),
                ))
                .child(
                    action(
                        "reload-sessions",
                        if state.directory.active {
                            p.tr("从第一页重新读取", "Reload first page")
                        } else {
                            p.tr("重新读取会话", "Reload sessions")
                        },
                        RELOAD_ORDER,
                        false,
                        sky,
                    )
                    .accessibility_id("reload-sessions")
                    .track_focus(state.stops.reload.handle(RELOAD_ORDER, cx))
                    .on_click(cx.listener(|view, _, _, cx| view.load_sessions(true, cx))),
                )
                .into_any_element();
        }
        let mut body = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(12.));
        if let Some(invoker) = &state.rank_return {
            return match state.validation.result {
                Some(Err(error)) => retry(
                    "session-check",
                    error,
                    p.tr("重试更新", "Retry update"),
                    p,
                    sky,
                    CHECK_ORDER,
                )
                .track_focus(invoker)
                .on_click(cx.listener(|view, _, _, cx| view.load_sessions(false, cx)))
                .into_any_element(),
                _ => live_status(
                    "session-check-loading",
                    p.tr("正在核对会话排行…", "Checking session ranking…"),
                )
                .track_focus(invoker)
                .into_any_element(),
            };
        }
        if let Some(Err(error)) = state.validation.result {
            body = body.child(
                retry(
                    "session-check",
                    error,
                    p.tr("重试更新", "Retry update"),
                    p,
                    sky,
                    CHECK_ORDER,
                )
                .track_focus(state.stops.check.handle(CHECK_ORDER, cx))
                .on_click(cx.listener(|view, _, _, cx| view.load_sessions(false, cx))),
            );
        }
        if let Some(members) = &state.members {
            return body
                .child(members.render(
                    &state.events,
                    &state.stops,
                    state.directory.active,
                    p,
                    sky,
                    cx,
                ))
                .into_any_element();
        }
        state.prepare_targets(window, cx);
        let mut tabs = div()
            .id("sessions-view")
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .gap(px(4.))
            .role(Role::TabList)
            .aria_label(p.tr("会话视图", "Session view"));
        for (recent, label) in [
            (false, p.tr("活动与排行", "Activity and ranking")),
            (true, p.tr("最近会话", "Recent sessions")),
        ] {
            let id = if recent {
                "session-recent"
            } else {
                "session-activity"
            };
            let focus = state.stops.tabs[usize::from(recent)].handle(tab_order(recent), cx);
            tabs = tabs.child(
                sky.selection(
                    id,
                    label,
                    Role::Tab,
                    state.directory.active == recent,
                    false,
                )
                .track_focus(focus)
                .on_click(cx.listener(move |view, _, window, cx| {
                    let tab = &view.sessions.stops.tabs[usize::from(recent)];
                    window.focus(tab.handle(tab_order(recent), cx), cx);
                    if view.sessions.directory.active != recent {
                        view.sessions.transfer = Transfer::None;
                        view.sessions.directory.active = recent;
                        view.load_sessions(true, cx);
                    }
                })),
            );
        }
        body = body.child(tabs);
        if state.directory.active {
            return state.recent_view(body, p, sky, cx).into_any_element();
        }
        let mut page = section()
            .id("sessions-page")
            .accessibility_id("sessions-page")
            .role(Role::Group)
            .flex_1()
            .min_h_0()
            .gap(sky.metrics.gap(16.))
            .overflow_y_scroll()
            .track_scroll(&state.scroll)
            .on_key_down(cx.listener(scroll_sessions));
        let stack = compact || window.viewport_size().width < sky.metrics.text(1216.);
        page = match &state.analysis.result {
            None => page.child(live_status(
                "activity-loading",
                p.tr("正在读取会话活动…", "Loading session activity…"),
            )),
            Some(Err(error)) => page.child(
                retry(
                    "retry-activity",
                    *error,
                    p.tr("重试会话活动", "Retry session activity"),
                    p,
                    sky,
                    39,
                )
                .track_focus(state.stops.activity_retry.handle(39, cx))
                .on_click(cx.listener(|view, _, _, cx| view.load_activity(cx))),
            ),
            Some(Ok(data)) if data.summary.event_count == 0 => page.child(live_status(
                "sessions-empty",
                p.tr("当前范围内没有会话。", "No sessions in this selection."),
            )),
            Some(Ok(data)) => page.child(totals(data, p, sky)),
        };
        let ranks = state.ranks(p, sky, cx);
        page = page.child(pair(ranks, state.charts(p, sky, cx), stack));
        if let Some(Ok(data)) = &state.analysis.result
            && data.summary.event_count > 0
        {
            page = page.child(pair(
                groups(&data.projects, false, &state.targets[PROJECTS], p, sky),
                groups(&data.models, true, &state.targets[MODELS], p, sky),
                stack,
            ));
        }
        body.child(page).into_any_element()
    }
}

impl Target {
    pub(super) fn row(
        &self,
        id: &'static str,
        index: usize,
        key: String,
        label: String,
        sky: Sky,
    ) -> Stateful<Div> {
        div()
            .id((id, index))
            .accessibility_id(format!("{id}-{index}"))
            .aria_value(key)
            .role(Role::Button)
            .aria_label(label)
            .track_focus(&self.focus)
            .anchor_scroll(Some(self.anchor.clone()))
            .flex()
            .flex_col()
            .min_h(sky.metrics.row())
            .min_w_0()
            .px(px(8.))
            .flex_shrink_0()
            .rounded(px(8.))
            .border_2()
            .border_color(gpui::transparent_black())
            .hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
            .active(move |s| {
                s.bg(rgb(sky.rail))
                    .text_color(rgb(sky.ink))
                    .border_color(rgb(sky.focus))
            })
            .focus(move |s| sky.focus_outline(s))
    }
}

impl State {
    pub(super) fn await_first_row(&mut self, window: &mut Window, cx: &mut Context<Workbench>) {
        let recent = self.directory.active;
        let tab = &self.stops.tabs[usize::from(recent)];
        window.focus(tab.handle(tab_order(recent), cx), cx);
        self.transfer = Transfer::FirstRow;
    }

    fn begin_transfer(&mut self, window: &mut Window, cx: &mut Context<Workbench>) {
        let Transfer::Replacing { ranks, week_plot } = &mut self.transfer else {
            return;
        };
        let slot = self.targets.iter().position(|t| t.focus.is_focused(window));
        let stops = &self.stops;
        if self.expired.is_none()
            && !self.directory.active
            && let Some(slot) = slot
        {
            // 排序和周期在读取中也存在，保留原句柄及其绑定的滚动区。
            // 行号不是会话身份，周图的重试按钮也不是周图。
            self.transfer = if (ROW..PERIOD).contains(&slot) {
                ranks
                    .get_mut(slot - ROW)
                    .map(std::mem::take)
                    .map_or(Transfer::FirstRow, Transfer::Rank)
            } else if slot == WEEK && !*week_plot {
                Transfer::FirstRow
            } else if slot < METRIC {
                Transfer::Reveal(slot)
            } else {
                Transfer::Control(slot)
            };
            if !matches!(self.transfer, Transfer::Reveal(_)) {
                window.focus(stops.tabs[0].handle(tab_order(false), cx), cx);
            }
            return;
        }
        let displaced = slot.is_some()
            || stops.reload.is_focused(window)
            || stops.check.is_focused(window)
            || stops.activity_retry.is_focused(window)
            || stops.back.is_focused(window)
            || stops.members.focused(window)
            || stops.recent.focused(window);
        self.transfer = Transfer::None;
        self.targets.clear();
        self.scroll = Default::default();
        if self.expired.is_some() {
            if displaced || stops.tabs.iter().any(|tab| tab.is_focused(window)) {
                window.focus(stops.reload.handle(RELOAD_ORDER, cx), cx);
            }
        } else if displaced {
            self.await_first_row(window, cx);
        }
    }

    fn transfer_focus(&mut self, window: &mut Window, cx: &mut Context<Workbench>) {
        self.begin_transfer(window, cx);
        if matches!(self.transfer, Transfer::None) {
            return;
        }
        if let Transfer::Reveal(slot) = self.transfer {
            self.reveal_after_refresh(slot, window, cx);
            return;
        }
        // 等待时由当前标签接住焦点；用户已移走时取消交接，空页则留在标签。
        let recent = self.directory.active;
        if !self.stops.tabs[usize::from(recent)].is_focused(window) {
            self.transfer = Transfer::None;
            return;
        }
        if let Transfer::Control(slot) = self.transfer {
            let Some(present) = self.control_available(slot) else {
                return;
            };
            if present {
                window.focus(&self.targets[slot].focus, cx);
                self.reveal_after_refresh(slot, window, cx);
                return;
            }
            self.transfer = Transfer::FirstRow;
        }
        let index = if recent {
            match self.directory.first_available() {
                None => return,
                Some(Ok(available)) => available.then_some(0),
                Some(Err(_)) => {
                    window.focus(self.stops.recent.retry.handle(RECENT_RETRY_ORDER, cx), cx);
                    None
                }
            }
        } else {
            let Some(result) = &self.ranking.result else {
                return;
            };
            match result {
                Ok(rows) if !rows.is_empty() => {
                    if let Transfer::Rank(key) = &self.transfer
                        && let Some(index) = rows.iter().position(|row| row.session_id == *key)
                    {
                        Some(ROW + index)
                    } else {
                        self.scroll.set_offset(Default::default());
                        Some(ROW)
                    }
                }
                _ => None,
            }
        };
        self.transfer = Transfer::None;
        if let Some(index) = index {
            self.prepare_targets(window, cx);
            window.focus(&self.targets[index].focus, cx);
            if !recent {
                self.reveal_after_refresh(index, window, cx);
            }
        }
    }

    fn control_available(&self, slot: usize) -> Option<bool> {
        if slot == WEEK {
            return self.week.result.as_ref().map(|result| {
                result
                    .as_ref()
                    .is_ok_and(|cells| cells.iter().any(|cell| cell.event_count > 0))
            });
        }
        self.analysis.result.as_ref().map(|result| {
            result.as_ref().is_ok_and(|data| {
                if slot <= DAY {
                    !data.days.is_empty()
                } else {
                    data.summary.event_count > 0
                }
            })
        })
    }

    // 加载占位会缩短滚动区，名次不变也可能丢失原偏移。
    // 等活动页布局稳定后再显示仍有焦点的行或控件，不区分键鼠。
    fn reveal_after_refresh(
        &mut self,
        slot: usize,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) {
        let target = &self.targets[slot];
        if !target.focus.is_focused(window) {
            self.transfer = Transfer::None;
        } else if self.ranking.result.is_none()
            || self.analysis.result.is_none()
            || (self.weekly && self.week.result.is_none())
        {
            self.transfer = Transfer::Reveal(slot);
        } else {
            self.transfer = Transfer::None;
            // ScrollAnchor 在下一帧才写入偏移；重绘必须排在它之后。
            target.anchor.scroll_to(window, cx);
            window.on_next_frame(|window, _| window.refresh());
        }
    }

    pub(super) fn choice(
        &self,
        slot: usize,
        id: &'static str,
        label: &'static str,
        active: bool,
        sky: Sky,
    ) -> Stateful<Div> {
        let target = &self.targets[slot];
        let role = if (PERIOD..PERIOD + 2).contains(&slot) {
            Role::Tab
        } else {
            Role::RadioButton
        };
        sky.selection(id, label, role, active, false)
            // 分数缩放下滚动后，上下边界独立取整可能减少一个物理像素。
            .min_h(px(45.))
            .track_focus(&target.focus)
            .anchor_scroll(Some(target.anchor.clone()))
    }

    fn charts(&self, p: Preferences, sky: Sky, cx: &Context<Workbench>) -> Div {
        let mut tabs = div()
            .id("sessions-chart")
            .role(Role::TabList)
            .aria_label(p.tr("活动分布", "Activity distribution"))
            .flex()
            .flex_wrap()
            .gap(px(4.));
        for (weekly, id, label) in [
            (false, "session-day-tab", p.tr("每日活动", "Daily activity")),
            (
                true,
                "session-week-tab",
                p.tr("每周活动", "Weekly activity"),
            ),
        ] {
            let slot = PERIOD + usize::from(weekly);
            tabs = tabs.child(
                self.choice(slot, id, label, self.weekly == weekly, sky)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let state = &mut view.sessions;
                        window.focus(&state.targets[slot].focus, cx);
                        state.weekly = weekly;
                        if state.needs_week() {
                            view.load_week(cx);
                        } else {
                            cx.notify();
                        }
                    })),
            );
        }
        let panel = section().child(tabs);
        if self.weekly {
            panel.child(self.weekly(p, sky, cx))
        } else if let Some(Ok(data)) = &self.analysis.result
            && !data.days.is_empty()
        {
            panel.child(self.daily(data, p, sky, cx))
        } else {
            panel
        }
    }

    fn ranks(&self, p: Preferences, sky: Sky, cx: &Context<Workbench>) -> Div {
        let mut controls = div()
            .id("sessions-sort")
            .role(Role::RadioGroup)
            .aria_label(p.tr("会话排序", "Rank by"))
            .flex()
            .flex_wrap()
            .gap(px(4.));
        for (index, (sort, id, label)) in [
            (Sort::Tokens, "sort-tokens", p.tr("按 Token", "By tokens")),
            (Sort::Cost, "sort-cost", p.tr("估算费用", "Estimated cost")),
            (
                Sort::Duration,
                "sort-minutes",
                p.tr("活跃分钟", "Active minutes"),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            controls = controls.child(
                self.choice(SORT + index, id, label, self.sort == sort, sky)
                    // Reserve the bold selected label's width before any sort.
                    .min_w(sky.metrics.text(if p.english { 120. } else { 68. }) + px(20.))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        window.focus(&view.sessions.targets[SORT + index].focus, cx);
                        if view.sessions.sort != sort {
                            view.sort_sessions(sort, cx);
                        }
                    })),
            );
        }
        let mut rank = section()
            .gap(px(0.))
            .child(sky.section(p.tr("会话排行 · 前 10", "Top 10 sessions")))
            .child(controls);
        match &self.ranking.result {
            None => rank.child(live_status(
                "ranking-loading",
                p.tr("正在读取排行…", "Loading ranking…"),
            )),
            Some(Err(error)) => rank.child(
                retry(
                    "retry-ranking",
                    *error,
                    p.tr("重试排行", "Retry ranking"),
                    p,
                    sky,
                    47,
                )
                .track_focus(&self.targets[ROW].focus)
                .anchor_scroll(Some(self.targets[ROW].anchor.clone()))
                .on_click(cx.listener(|view, _, _, cx| view.sort_sessions(view.sessions.sort, cx))),
            ),
            Some(Ok(rows)) if rows.is_empty() => rank.child(live_status(
                "ranking-empty",
                p.tr("暂无排行。", "No ranked sessions."),
            )),
            Some(Ok(rows)) => {
                for (index, row) in rows.iter().enumerate() {
                    rank = rank.child(self.row(index, row, p, sky, cx));
                }
                rank
            }
        }
    }

    fn row(
        &self,
        index: usize,
        row: &TopSessionRow,
        p: Preferences,
        sky: Sky,
        cx: &Context<Workbench>,
    ) -> Stateful<Div> {
        let number = index + 1;
        let target = &self.targets[ROW + index];
        let name = row
            .session_label
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or(row.project_label.as_deref())
            .unwrap_or(&row.first_event_at);
        let source = row
            .source
            .as_deref()
            .unwrap_or_else(|| p.tr("多个来源", "Multiple sources"));
        let tokens = grouped(row.total_tokens as u64);
        let count = row.event_count as u64;
        let priced = row.priced_records.unwrap_or(0) as u64;
        let minutes = grouped(row.active_minutes as u64);
        let cost = cost(Some(row.cost_usd), priced, count, p.english);
        let value = if p.english {
            format!(
                "{tokens} {} · {minutes} min",
                p.unit(row.total_tokens as u64, "Token", "token", "tokens")
            )
        } else {
            format!("{tokens} Token · {minutes} 分钟")
        };
        let fee = format!(
            "{cost} · {} {}/{}",
            p.tr("已计价", "Priced"),
            grouped(priced),
            grouped(count)
        );
        let label = format!(
            "{} {number} · {source} · {name} · {value} · {fee}",
            p.tr("打开会话", "Open session")
        );
        target
            .row("session-rank", index, row.session_id.clone(), label, sky)
            .py(sky.metrics.gap(2.))
            .on_click(cx.listener(move |view, _, window, cx| view.open_rank(index, window, cx)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{number}. {source} · {name}")),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_right()
                            .font_family(sky.numbers)
                            .child(value),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(8.))
                    .child(format!(
                        "{} {}",
                        grouped(count),
                        p.tr("条记录", if count == 1 { "record" } else { "records" })
                    ))
                    .child(div().text_right().font_family(sky.numbers).child(fee)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_reaches_retry_update_before_the_session_tabs() {
        let orders = [CHECK_ORDER, tab_order(false), tab_order(true)];
        assert!(orders.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
