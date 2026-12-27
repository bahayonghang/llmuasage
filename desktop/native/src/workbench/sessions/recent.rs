use gpui::{Context, Div, FocusHandle, Role, ScrollHandle, Window, div, prelude::*, px, rgb};
use llmusage::query::RecentSessionPage;
use std::cell::OnceCell;

use super::{
    Panel, State, Workbench,
    view::{retry, status},
};
use crate::{
    model::{LoadError, records::PAGE_SIZE},
    prefs::Preferences,
    readings::{cost, grouped},
    theme::Sky,
    workbench::filters::action,
};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Step {
    #[default]
    Current,
    Previous,
    Next,
}

#[derive(Default)]
pub(super) struct Directory {
    pub(super) active: bool,
    // Only one page of data. A position is the server-issued start cursor,
    // including the versioned first cursor when navigating backwards.
    starts: Vec<String>,
    page: Option<RecentSessionPage>,
    request: Panel<RecentSessionPage>,
    step: Step,
    error: Option<LoadError>,
    prev: OnceCell<FocusHandle>,
    next: OnceCell<FocusHandle>,
}

impl Directory {
    pub(super) fn new(active: bool) -> Self {
        Self {
            active,
            ..Self::default()
        }
    }

    pub(super) fn idle(&self) -> bool {
        self.request.loading.is_none() && self.error.is_none()
    }

    pub(super) fn finish(&mut self, scroll: &ScrollHandle) {
        let Some(result) = self.request.result.take() else {
            return;
        };
        let mut page = match result {
            Err(error) => {
                self.error = Some(error);
                return;
            }
            Ok(page) => page,
        };
        // Never advance history on dispatch: a failed move is retryable from
        // the same visible page and a superseded operation changes nothing.
        match self.step {
            Step::Next => self
                .starts
                .push(self.page.as_mut().unwrap().next_cursor.take().unwrap()),
            Step::Previous => {
                self.starts.pop();
            }
            Step::Current if self.starts.is_empty() => {
                self.starts.push(page.first_cursor.take().unwrap())
            }
            Step::Current => {}
        }
        if self.step != Step::Current {
            scroll.set_offset(Default::default());
        }
        self.page = Some(page);
    }
}

impl Workbench {
    pub(super) fn read_recent(&mut self, step: Step, cx: &mut Context<Self>) {
        let directory = &mut self.sessions.directory;
        let cursor = match step {
            Step::Current => directory.starts.last().cloned(),
            Step::Next => {
                let Some(next) = directory.page.as_ref().and_then(|p| p.next_cursor.clone()) else {
                    return;
                };
                Some(next)
            }
            Step::Previous if directory.starts.len() > 1 => {
                Some(directory.starts[directory.starts.len() - 2].clone())
            }
            Step::Previous => return,
        };
        directory.step = step;
        directory.error = None;
        self.session_read(
            |s| &mut s.directory.request,
            move |selection, cancel| selection.recent(cursor, cancel),
            cx,
        );
    }

    fn open_recent(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.sessions;
        let Some(row) = state
            .directory
            .page
            .as_ref()
            .and_then(|p| p.rows.get(index))
        else {
            return;
        };
        let key = row.session_id.clone();
        let count = row.event_count as usize;
        let invoker = state.targets[index].focus.clone();
        state.directory.request = Panel::default();
        self.open_members(key, count, invoker, window, cx);
    }
}

impl State {
    pub(super) fn recent_view(
        &self,
        mut body: Div,
        p: Preferences,
        sky: Sky,
        cx: &Context<Workbench>,
    ) -> Div {
        let d = &self.directory;
        let mut controls = div()
            .flex()
            .items_center()
            .flex_wrap()
            .flex_shrink_0()
            .gap(px(8.));
        if let Some(error) = d.error {
            let step = d.step;
            controls = controls.child(
                retry("recent-retry", error, p.tr("重试", "Retry"), p, sky, 37)
                    .on_click(cx.listener(move |view, _, _, cx| view.read_recent(step, cx))),
            );
        }
        if d.request.loading.is_some() {
            controls = controls.child(status(
                "recent-loading",
                p.tr("正在读取最近会话…", "Loading recent sessions…"),
            ));
        }
        let Some(page) = &d.page else {
            return body.child(controls);
        };
        if page.rows.is_empty() {
            return body.child(controls).child(status(
                "recent-empty",
                p.tr("当前范围内没有会话。", "No sessions in this selection."),
            ));
        }
        let number = d.starts.len();
        let count = page.rows.len();
        let position = if p.english {
            format!("Page {number} · {count} sessions")
        } else {
            format!("第 {number} 页 · {count} 个会话")
        };
        controls = controls.child(status("recent-position", position));
        for (step, enabled, slot, order, label) in [
            (
                Step::Previous,
                number > 1,
                &d.prev,
                38,
                p.tr("上一页", "Previous page"),
            ),
            (
                Step::Next,
                page.next_cursor.is_some(),
                &d.next,
                39,
                p.tr("下一页", "Next page"),
            ),
        ] {
            if enabled {
                let focus = slot
                    .get_or_init(|| cx.focus_handle().tab_index(order).tab_stop(true))
                    .clone();
                controls = controls.child(
                    action(("recent-move", order as usize), label, order, false, sky)
                        .track_focus(&focus)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            window.focus(&focus, cx);
                            view.read_recent(step, cx);
                        })),
                );
            }
        }
        body = body.child(controls);
        let mut list = div()
            .id("recent-list")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        for (index, row) in page.rows.iter().enumerate() {
            let target = &self.targets[index];
            let ordinal = (number - 1) * PAGE_SIZE as usize + index + 1;
            let key = &row.session_id;
            let name = row
                .session_label
                .as_deref()
                .or(row.project_label.as_deref())
                .filter(|name| !name.trim().is_empty() && *name != key);
            let title = match name {
                Some(name) => format!("{ordinal}. {name} · {key}"),
                None => format!("{ordinal}. {key}"),
            };
            let price = cost(
                Some(row.cost_usd),
                row.priced_records as u64,
                row.event_count as u64,
                p.english,
            );
            let detail = format!(
                "{} · {} {} · {} {} · {price}",
                row.last_event_at,
                grouped(row.event_count as u64),
                p.tr(
                    "条记录",
                    if row.event_count == 1 {
                        "record"
                    } else {
                        "records"
                    }
                ),
                grouped(row.total_tokens as u64),
                p.tr(
                    "Token",
                    if row.total_tokens == 1 {
                        "token"
                    } else {
                        "tokens"
                    }
                )
            );
            let open = p.tr("打开最近会话", "Open recent session");
            let label = match name {
                Some(name) => format!("{open} {ordinal} · {key} · {name} · {detail}"),
                None => format!("{open} {ordinal} · {key} · {detail}"),
            };
            list = list.child(
                div()
                    .id(("recent-session", index))
                    .role(Role::Button)
                    .aria_label(label)
                    .track_focus(&target.focus)
                    .anchor_scroll(Some(target.anchor.clone()))
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .min_h(px(64.))
                    .p(px(8.))
                    .gap(px(4.))
                    .cursor_pointer()
                    .rounded(px(8.))
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
                    .focus(move |s| s.border_color(rgb(sky.focus)))
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.open_recent(index, window, cx)),
                    )
                    .child(div().min_w_0().truncate().child(title))
                    .child(div().text_color(rgb(sky.secondary)).child(detail)),
            );
        }
        body.child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use llmusage::query::RecentSession;

    #[test]
    fn failed_move_keeps_the_last_page_and_next_boundary_for_retry() {
        let scroll = ScrollHandle::default();
        let mut d = Directory::new(true);
        d.request.result = Some(Ok(RecentSessionPage {
            rows: vec![RecentSession {
                session_id: "codex:before".into(),
                session_label: None,
                source: None,
                project_label: None,
                last_event_at: "2026-11-01T00:00:00Z".into(),
                event_count: 1,
                total_tokens: 18,
                priced_records: 0,
                cost_usd: 0.,
            }],
            first_cursor: Some("first".into()),
            next_cursor: Some("next".into()),
        }));
        d.finish(&scroll);
        d.step = Step::Next;
        d.request.result = Some(Err(LoadError::Timeout));
        d.finish(&scroll);
        assert_eq!(d.starts, ["first"]);
        assert_eq!(d.error, Some(LoadError::Timeout));
        let page = d.page.unwrap();
        assert_eq!(page.rows[0].session_id, "codex:before");
        assert_eq!(page.next_cursor.as_deref(), Some("next"));
    }
}
