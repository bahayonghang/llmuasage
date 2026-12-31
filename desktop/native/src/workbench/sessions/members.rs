use crate::model::sessions::{MemberCursor, MemberPage};
use gpui::{
    Context, Div, FocusHandle, KeyDownEvent, Role, ScrollHandle, Window, div, prelude::*, px, rgb,
    text,
};

use super::{
    Panel, ROW, Stops, Workbench,
    view::{PageButton, retry, section},
};
use crate::{
    model::records::PAGE_SIZE,
    prefs::Preferences,
    readings::grouped,
    theme::Sky,
    workbench::{Dismiss, filters::action, live_status},
};

pub(super) struct Members {
    key: String,
    total: usize,
    // Each entry is the starting cursor for the following page. A failed
    // fetch keeps this position, so Retry repeats the exact same request.
    cursors: Vec<MemberCursor>,
    scroll: ScrollHandle,
    invoker: FocusHandle,
}

impl Workbench {
    pub(super) fn open_rank(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.sessions;
        let Some(Ok(rows)) = &state.ranking.result else {
            return;
        };
        let Some(row) = rows.get(index) else { return };
        self.open_members(
            row.session_id.clone(),
            row.event_count as usize,
            state.targets[ROW + index].focus.clone(),
            window,
            cx,
        );
    }

    pub(super) fn open_members(
        &mut self,
        key: String,
        total: usize,
        invoker: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(self.sessions.stops.back.handle(40, cx), cx);
        self.sessions.members = Some(Members {
            key,
            total,
            invoker,
            cursors: Vec::new(),
            scroll: ScrollHandle::default(),
        });
        self.load_members(cx);
    }

    fn load_members(&mut self, cx: &mut Context<Self>) {
        let Some(member) = &self.sessions.members else {
            return;
        };
        let key = member.key.clone();
        let cursor = member.cursors.last().cloned();
        member.scroll.set_offset(Default::default());
        self.session_read(
            |s| &mut s.events,
            move |query, cancel| query.members(key, cursor, cancel),
            cx,
        );
    }

    fn return_from_members(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(member) = self.sessions.members.take() {
            self.sessions.events = Panel::default();
            self.sessions.returning = true;
            window.focus(&member.invoker, cx);
            // The writer can commit while a member page is open. Revalidate
            // the pinned report before restoring any rows or totals.
            if !self.sessions.directory.active {
                self.sessions.rank_return = Some(member.invoker);
            }
            self.sessions.validation = Panel::default();
            self.load_sessions(false, cx);
        }
    }

    fn move_members(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.sessions;
        let Some(member) = &mut state.members else {
            return;
        };
        if next {
            let Some(Ok(page)) = &mut state.events.result else {
                return;
            };
            let Some(cursor) = page.next_cursor.take() else {
                return;
            };
            member.cursors.push(cursor);
        } else if member.cursors.pop().is_none() {
            return;
        }
        window.focus(state.stops.back.handle(40, cx), cx);
        self.load_members(cx);
    }
}

impl Members {
    pub(super) fn render(
        &self,
        events: &Panel<MemberPage>,
        stops: &Stops,
        recent: bool,
        p: Preferences,
        sky: Sky,
        cx: &Context<Workbench>,
    ) -> Div {
        let page = self.cursors.len() + 1;
        let pages = self.total.div_ceil(PAGE_SIZE as usize);
        let label = if p.english && self.total == 1 {
            format!("1 member record · Page {page} / {pages}")
        } else if p.english {
            format!("{} member records · Page {page} / {pages}", self.total)
        } else {
            format!("{} 条成员记录 · 第 {page} / {pages} 页", self.total)
        };
        let mut controls = div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .child(
                action(
                    "session-back",
                    if recent {
                        p.tr("返回最近会话", "Back to recent sessions")
                    } else {
                        p.tr("返回会话排行", "Back to session ranking")
                    },
                    40,
                    false,
                    sky,
                )
                .track_focus(stops.back.handle(40, cx))
                .on_click(cx.listener(|view, _, window, cx| view.return_from_members(window, cx))),
            )
            .child(live_status("session-page", label));
        let has_next = matches!(&events.result, Some(Ok(page)) if page.next_cursor.is_some());
        for (id, next, enabled, order, slot) in [
            ("session-prev", false, page > 1, 41, &stops.members.prev),
            ("session-next", true, has_next, 42, &stops.members.next),
        ] {
            let button = PageButton {
                id,
                next,
                enabled,
                busy: events.loading.is_some(),
            };
            controls = controls.child(button.render(p, sky, |el| {
                el.track_focus(slot.handle(order, cx)).on_click(
                    cx.listener(move |view, _, window, cx| view.move_members(next, window, cx)),
                )
            }));
        }
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(12.))
            .on_action(cx.listener(|view, _: &Dismiss, window, cx| {
                cx.stop_propagation();
                view.return_from_members(window, cx);
            }))
            .on_key_down(cx.listener(|view, e: &KeyDownEvent, _, cx| {
                let Some(member) = &view.sessions.members else {
                    return;
                };
                let scroll = &member.scroll;
                let mut offset = scroll.offset();
                match e.keystroke.key.as_str() {
                    "up" => offset.y += px(64.),
                    "down" => offset.y -= px(64.),
                    "pageup" => offset.y += scroll.bounds().size.height,
                    "pagedown" => offset.y -= scroll.bounds().size.height,
                    "home" => offset = Default::default(),
                    "end" => offset.x = -scroll.max_offset().x,
                    "left" => offset.x += px(80.),
                    "right" => offset.x -= px(80.),
                    _ => return,
                }
                scroll.set_offset(offset);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(controls);
        let rows = match &events.result {
            None => {
                return body.child(live_status(
                    "members-loading",
                    p.tr("正在读取成员记录…", "Loading member records…"),
                ));
            }
            Some(Err(error)) => {
                return body.child(
                    retry(
                        "members-retry",
                        *error,
                        p.tr("重试成员记录", "Retry member records"),
                        p,
                        sky,
                        43,
                    )
                    .track_focus(stops.members.retry.handle(43, cx))
                    .on_click(cx.listener(|view, _, window, cx| {
                        window.focus(view.sessions.stops.back.handle(40, cx), cx);
                        view.load_members(cx);
                    })),
                );
            }
            Some(Ok(page)) => &page.records,
        };
        let viewport = div()
            .id("members-table")
            .accessibility_id("members-table")
            .role(Role::Group)
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .items_start()
            .overflow_scroll()
            .track_scroll(&self.scroll);
        // Let the content size itself to the longest line. A block constrained
        // to the viewport clips the text without creating any scroll range.
        let mut list = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_w(gpui::relative(1.))
            .child(
                div()
                    .whitespace_nowrap()
                    .child(live_status("session-key", self.key.clone())),
            );
        for (index, row) in rows.iter().enumerate() {
            let ordinal = (page - 1) * PAGE_SIZE as usize + index + 1;
            let amount = if row.pricing_status == "unpriced" {
                p.tr("未计价", "Unpriced").to_owned()
            } else {
                // A bound such as "<$0.00000001" belongs in summaries only.
                format!("{} USD", row.cost_with_cache_usd)
            };
            let reading = format!(
                "{ordinal}. {} · {} {} · {amount} · {}",
                row.source,
                grouped(row.total_tokens as u64),
                p.unit(row.total_tokens as u64, "Token", "token", "tokens"),
                row.model
            );
            let names = [row.session_label.as_deref(), row.project_label.as_deref()]
                .into_iter()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let reading = if names.is_empty() {
                reading
            } else {
                format!("{reading} · {names}")
            };
            let event = format!("{} · {}", row.event_at, row.event_key);
            list = list.child(
                section()
                    .id(("session-event", index))
                    .accessibility_id(format!("session-event-{index}"))
                    .role(Role::Group)
                    .aria_label(format!("{reading} · {event}"))
                    .border_b_1()
                    .border_color(rgb(sky.divider))
                    .py(sky.metrics.gap(4.))
                    .gap(sky.metrics.gap(4.))
                    .whitespace_nowrap()
                    .child(text!(id = ("member-values", index), reading))
                    .child(
                        div()
                            .font_family(sky.numbers)
                            .text_color(rgb(sky.secondary))
                            .child(text!(id = ("member-time", index), event)),
                    ),
            );
        }
        body.child(viewport.child(list))
    }
}
