use gpui::{Context, Div, Role, ScrollHandle, Window, div, prelude::*, px, rgb};
use llmusage::query::{RecentSession, RecentSessionPage};

use super::{
    Panel, State, Workbench,
    view::{PageButton, retry},
};
use crate::{
    model::{LoadError, records::PAGE_SIZE},
    prefs::Preferences,
    readings::{cost, grouped},
    theme::Sky,
    workbench::{controls::TabStop, live_status},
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
    returning_row: Option<usize>,
    retry: TabStop,
    prev: TabStop,
    next: TabStop,
}

impl Directory {
    pub(super) fn new(active: bool) -> Self {
        Self {
            active,
            ..Self::default()
        }
    }

    pub(super) fn needs_page(&self) -> bool {
        self.active && self.page.is_none()
    }

    pub(super) fn has_cursor(&self) -> bool {
        self.active && (!self.starts.is_empty() || self.returning_row.is_some())
    }

    pub(super) fn refresh_step(&self) -> Option<Step> {
        // Only explicit Retry repeats a failed move. Timers and completed
        // syncs revalidate the displayed page, even after a failed read.
        self.request.loading.is_none().then_some(Step::Current)
    }

    fn current_cursor(&self) -> Option<String> {
        self.starts.last().cloned()
    }

    fn drill(&mut self, index: usize) -> Option<RecentSession> {
        let rows = &mut self.page.as_mut()?.rows;
        if index >= rows.len() {
            return None;
        }
        let row = rows.swap_remove(index);
        // Keep the cursor and scroll position, not a page that could become
        // stale while members are open. Cancel any move from that page too.
        self.page = None;
        self.request = Panel::default();
        self.error = None;
        self.returning_row = Some(index);
        Some(row)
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
        self.returning_row = None;
        self.page = Some(page);
    }
}

impl Workbench {
    pub(super) fn read_recent(&mut self, step: Step, cx: &mut Context<Self>) {
        let directory = &mut self.sessions.directory;
        let cursor = match step {
            Step::Current => directory.current_cursor(),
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
        let Some(row) = state.directory.drill(index) else {
            return;
        };
        let invoker = state.targets[index].focus.clone();
        self.open_members(
            row.session_id,
            row.event_count as usize,
            invoker,
            window,
            cx,
        );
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
        // Keep the invoking handle mounted across the asynchronous recheck.
        let returning = d.returning_row.map(|index| &self.targets[index].focus);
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
                    .track_focus(returning.unwrap_or_else(|| d.retry.handle(37, cx)))
                    .on_click(cx.listener(move |view, _, _, cx| view.read_recent(step, cx))),
            );
        }
        if d.request.loading.is_some() {
            controls = controls.child(
                live_status(
                    "recent-loading",
                    p.tr("正在读取最近会话…", "Loading recent sessions…"),
                )
                .when_some(returning, |label, focus| label.track_focus(focus)),
            );
        }
        let Some(page) = &d.page else {
            return body.child(controls);
        };
        if page.rows.is_empty() {
            return body.child(controls).child(live_status(
                "recent-empty",
                p.tr("当前范围内没有会话。", "No sessions in this selection."),
            ));
        }
        let number = d.starts.len();
        let count = page.rows.len();
        let position = if p.english && count == 1 {
            format!("Page {number} · 1 session")
        } else if p.english {
            format!("Page {number} · {count} sessions")
        } else {
            format!("第 {number} 页 · {count} 个会话")
        };
        controls = controls.child(live_status("recent-position", position));
        for (step, enabled, slot, order, id) in [
            (Step::Previous, number > 1, &d.prev, 38, "recent-prev"),
            (
                Step::Next,
                page.next_cursor.is_some(),
                &d.next,
                39,
                "recent-next",
            ),
        ] {
            let button = PageButton {
                id,
                next: step == Step::Next,
                enabled,
                busy: d.request.loading.is_some(),
            };
            controls = controls.child(button.render(p, sky, |el| {
                el.track_focus(slot.handle(order, cx)).on_click(cx.listener(
                    move |view, _, window, cx| {
                        if view.sessions.directory.request.loading.is_none() {
                            window.focus(&view.sessions.targets[0].focus, cx);
                            view.read_recent(step, cx);
                        }
                    },
                ))
            }));
        }
        body = body.child(controls);
        let mut list = div()
            .id("recent-list")
            .accessibility_id("recent-list")
            .role(Role::Group)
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
            let coverage = format!(
                "{} {}/{}",
                p.tr("已计价", "Priced"),
                grouped(row.priced_records as u64),
                grouped(row.event_count as u64)
            );
            let detail = format!(
                "{} · {} {} · {} {} · {price} · {coverage}",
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
                    .accessibility_id(format!("recent-session-{index}"))
                    .aria_value(key.clone())
                    .role(Role::Button)
                    .aria_label(label)
                    .track_focus(&target.focus)
                    .anchor_scroll(Some(target.anchor.clone()))
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .min_h(sky.metrics.row())
                    .min_w_0()
                    .px(px(8.))
                    .py(sky.metrics.gap(4.))
                    .gap(sky.metrics.gap(4.))
                    .cursor_pointer()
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
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.open_recent(index, window, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_between()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().truncate().child(title))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(sky.numbers)
                                    .text_right()
                                    .child(format!(
                                        "{} {}",
                                        grouped(row.total_tokens as u64),
                                        p.tr("Token", "tokens")
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_between()
                            .gap(px(8.))
                            .when(!sky.high_contrast, |el| el.text_color(rgb(sky.secondary)))
                            .child(row.last_event_at.replace(".000000000Z", "Z"))
                            .child(
                                div()
                                    .font_family(sky.numbers)
                                    .text_right()
                                    .child(format!("{price} · {coverage}")),
                            ),
                    ),
            );
        }
        body.child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_return_rechecks_page_two_before_showing_rows() -> anyhow::Result<()> {
        use crate::{
            model::{Cancel, Reader, sessions::Sessions},
            scope::Scope,
        };
        use llmusage::{AppPaths, Store};
        use std::sync::Arc;

        let home = tempfile::tempdir()?;
        let paths = Arc::new(AppPaths::with_root(home.path().to_owned())?);
        let store = Store::new(&paths)?;
        store.bootstrap()?;
        let writer = store.open_connection()?;
        writer.execute_batch(
            "WITH RECURSIVE ids(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM ids WHERE i<20)
             INSERT INTO usage_event(event_key,source,model,session_id,event_at,hour_start,
             input_tokens,cache_read_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
             SELECT i,'codex','m',printf('s%02d',i),'2026-11-01T10:00:00Z','',1,0,0,0,1,'' FROM ids;",
        )?;
        let sessions = Sessions::new(
            Reader::default(),
            paths,
            Scope {
                timezone: "UTC".into(),
                ..Scope::default()
            },
            "2026-11-02T00:00:00Z".parse()?,
        );
        let cancel = Cancel::default();
        let scroll = ScrollHandle::default();
        let mut d = Directory::new(true);
        d.request.result = Some(Err(LoadError::Locked));
        d.finish(&scroll);
        assert!(matches!(d.refresh_step(), Some(Step::Current)));
        assert!(d.current_cursor().is_none());
        d.request.result = Some(sessions.recent(d.current_cursor(), &cancel));
        d.finish(&scroll);
        let next = d.page.as_ref().unwrap().next_cursor.clone().unwrap();
        d.step = Step::Next;
        d.request.result = Some(sessions.recent(Some(next), &cancel));
        d.finish(&scroll);

        d.step = Step::Previous;
        d.request.loading = Some(Arc::new(Cancel::default()));
        assert!(d.refresh_step().is_none());
        d.request.loading = None;
        d.request.result = Some(Err(LoadError::Timeout));
        d.finish(&scroll);
        d.step = d.refresh_step().unwrap();
        d.request.result = Some(sessions.recent(d.current_cursor(), &cancel));
        d.finish(&scroll);
        assert_eq!(d.starts.len(), 2);

        for changed in [false, true] {
            let row = d.drill(0).unwrap();
            assert_eq!(row.session_id, "codex:s20");
            assert!(d.page.is_none());
            let members = sessions.members(row.session_id, None, &cancel).unwrap();
            assert_eq!(members.records[0].event_key, "20");
            if changed {
                writer.execute_batch(
                    "UPDATE usage_event SET event_at='2026-11-01T12:00:00Z' WHERE event_key='20'",
                )?;
            }
            let result = sessions.recent(d.current_cursor(), &cancel);
            if changed {
                assert_eq!(result.unwrap_err(), LoadError::Changed);
            } else {
                d.step = Step::Current;
                d.request.result = Some(result);
                d.finish(&scroll);
                assert_eq!(d.starts.len(), 2);
                assert_eq!(d.page.as_ref().unwrap().rows.len(), 1);
            }
        }
        Ok(())
    }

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
