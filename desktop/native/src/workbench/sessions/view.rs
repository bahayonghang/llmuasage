use gpui::{
    AnyElement, Context, Div, FontWeight, Role, Stateful, Window, div, prelude::*, px, rgb, text,
};
use llmusage::query::{SessionAnalysis, SessionGroup, TopSessionRow, TopSessionsSort as Sort};

use super::{ROW, SORT, State, Workbench};
use crate::{
    model::LoadError,
    prefs::Preferences,
    readings::{cost, grouped},
    theme::Sky,
    workbench::{filters::action, live_status},
};

const CHECK_ORDER: isize = 34;

fn tab_order(recent: bool) -> isize {
    35 + isize::from(recent)
}

pub(super) fn title(label: &'static str) -> Div {
    div()
        .text_size(crate::theme::type_size(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text!(id = label, label))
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

fn totals(data: &SessionAnalysis, p: Preferences, sky: Sky) -> Div {
    let t = &data.summary;
    let sessions = grouped(t.session_count as u64);
    let tokens = grouped(t.total_tokens as u64);
    let headline = if p.english {
        format!("{sessions} sessions · {tokens} tokens")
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
        p.tr("Token", "tokens"),
    );
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(
            live_status("session-total", headline)
                .text_size(crate::theme::type_size(24.))
                .line_height(crate::theme::type_size(32.)),
        )
        .child(live_status("session-cost", fees))
        .child(live_status("session-cache", cache).text_color(rgb(sky.secondary)))
}

fn groups(rows: &[SessionGroup], model: bool, p: Preferences, sky: Sky) -> Div {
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
        div().flex().justify_between().child(title(heading)).child(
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
    list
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
                    self.actions
                        .button(
                            cx,
                            "reload-sessions",
                            if state.directory.active {
                                p.tr("从第一页重新读取", "Reload first page")
                            } else {
                                p.tr("重新读取会话", "Reload sessions")
                            },
                            39,
                            false,
                            sky,
                        )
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
            .gap(px(16.));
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
                .track_focus(&self.actions.focus("session-check", CHECK_ORDER, cx))
                .on_click(cx.listener(|view, _, _, cx| view.load_sessions(false, cx))),
            );
        }
        if let Some(members) = &state.members {
            return body
                .child(members.render(&state.events, state.directory.active, p, sky, cx))
                .into_any_element();
        }
        state.prepare_targets(window, cx);
        let mut tabs = div().flex().flex_shrink_0().gap(px(8.));
        for (recent, label) in [
            (false, p.tr("活动与排行", "Activity and ranking")),
            (true, p.tr("最近会话", "Recent sessions")),
        ] {
            tabs = tabs.child(
                self.actions
                    .button(
                        cx,
                        ("sessions-view", usize::from(recent)),
                        label,
                        tab_order(recent),
                        state.directory.active == recent,
                        sky,
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if view.sessions.directory.active != recent {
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
            .flex_1()
            .min_h_0()
            .gap(px(24.))
            .overflow_y_scroll()
            .track_scroll(&state.scroll);
        let stack = compact || window.viewport_size().width < px(1080.);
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
                .track_focus(&self.actions.focus("retry-activity", 39, cx))
                .on_click(cx.listener(|view, _, _, cx| view.load_activity(cx))),
            ),
            Some(Ok(data)) if data.summary.event_count == 0 => page.child(live_status(
                "sessions-empty",
                p.tr("当前范围内没有会话。", "No sessions in this selection."),
            )),
            Some(Ok(data)) => page
                .child(totals(data, p, sky))
                .child(state.daily(data, p, sky, cx))
                .child(pair(
                    groups(&data.projects, false, p, sky),
                    groups(&data.models, true, p, sky),
                    stack,
                )),
        };
        let ranks = state.ranks(p, sky, cx);
        let week = state.weekly(p, sky, cx);
        body.child(page.child(pair(
            ranks,
            week,
            stack || window.viewport_size().width < px(1220.),
        )))
        .into_any_element()
    }
}

impl State {
    pub(super) fn choice(
        &self,
        slot: usize,
        label: &'static str,
        active: bool,
        sky: Sky,
    ) -> Stateful<Div> {
        let target = &self.targets[slot];
        action(
            ("session-choice", slot),
            label,
            40 + slot as isize,
            active,
            sky,
        )
        .track_focus(&target.focus)
        .anchor_scroll(Some(target.anchor.clone()))
        .aria_selected(active)
    }

    fn ranks(&self, p: Preferences, sky: Sky, cx: &Context<Workbench>) -> Div {
        let mut controls = div().flex().flex_wrap().gap(px(4.));
        for (index, (sort, label)) in [
            (Sort::Tokens, p.tr("按 Token", "By tokens")),
            (Sort::Cost, p.tr("估算费用", "Estimated cost")),
            (Sort::Duration, p.tr("活跃分钟", "Active minutes")),
        ]
        .into_iter()
        .enumerate()
        {
            controls = controls.child(
                self.choice(SORT + index, label, self.sort == sort, sky)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        window.focus(&view.sessions.targets[SORT + index].focus, cx);
                        if view.sessions.sort != sort {
                            view.sort_sessions(sort, cx);
                        }
                    })),
            );
        }
        let mut rank = section()
            .child(title(p.tr("会话排行 · 前 10", "Top 10 sessions")))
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
            format!("{tokens} tokens · {minutes} min")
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
        div()
            .id(("session-rank", index))
            .role(Role::Button)
            .aria_label(label)
            .track_focus(&target.focus)
            .anchor_scroll(Some(target.anchor.clone()))
            .flex()
            .flex_col()
            .min_h(px(56.))
            .px(px(8.))
            .py(px(4.))
            .cursor_pointer()
            .rounded(px(8.))
            .border_2()
            .border_color(gpui::transparent_black())
            .hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
            .focus(move |s| sky.focus_outline(s))
            .on_click(cx.listener(move |view, _, window, cx| view.open_rank(index, window, cx)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(8.))
                    .child(format!("{number}. {source} · {name}"))
                    .child(div().text_right().font_family(sky.numbers).child(value)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(8.))
                    .child(format!("{} {}", grouped(count), p.tr("条记录", "records")))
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
