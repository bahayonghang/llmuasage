//! Shared ordinary sync defaults, independent of the report scope.
use std::sync::Arc;

use gpui::{AppContext, Context, Div, Entity, Window, div, prelude::*, px, rgb};
use llmusage::{
    runtime::policy::{PolicyChange, SharedPolicy},
    sync::{MAX_RECENT_DAYS, MAX_SYNC_PARALLELISM},
};

use super::{Category, Field, Pane, Preferences, Row, Sky, Workbench, live_status};
use crate::workbench::{
    controls::{Reveal, Unavailable},
    filters::action,
};

#[derive(Default)]
pub(super) struct SyncPane {
    policy: Option<Arc<SharedPolicy>>,
    fields: Option<[Entity<Field>; 2]>,
    operation: Option<Arc<()>>,
    invalid: bool,
    saved: bool,
    conflict: bool,
}

fn inputs(p: Preferences) -> [(&'static str, &'static str); 2] {
    [
        (p.tr("最近天数", "Recent days"), p.tr("不限", "Unlimited")),
        (p.tr("并发数", "Concurrency"), p.tr("自动", "Automatic")),
    ]
}

fn actions(p: Preferences) -> [(&'static str, &'static str); 2] {
    [
        ("sync-save", p.tr("保存", "Save")),
        ("sync-reload", p.tr("重新读取", "Reload")),
    ]
}

pub(super) fn labels(p: Preferences) -> Vec<&'static str> {
    inputs(p)
        .into_iter()
        .flat_map(|(name, hint)| [name, hint])
        .chain(actions(p).into_iter().map(|(_, label)| label))
        .collect()
}

fn parse(value: &str, limit: u32) -> Result<Option<u32>, ()> {
    let input = value.trim();
    if input.is_empty() {
        return Ok(None);
    }
    if !input.bytes().all(|b| b.is_ascii_digit()) {
        return Err(());
    }
    input
        .parse::<u32>()
        .ok()
        .filter(|n| (1..=limit).contains(n))
        .map(Some)
        .ok_or(())
}

impl SyncPane {
    pub(super) fn translate(&self, p: Preferences, cx: &mut Context<Workbench>) {
        if let Some(fields) = &self.fields {
            for (field, (title, hint)) in fields.iter().zip(inputs(p)) {
                field.update(cx, |field, _| field.set_labels(title, hint));
            }
        }
    }

    fn changes(&self, cx: &Context<Workbench>) -> Result<Vec<PolicyChange>, ()> {
        let previous = self.policy.as_ref().ok_or(())?;
        let [days, workers] = self.fields.as_ref().ok_or(())?;
        let days = parse(&days.read(cx).value, MAX_RECENT_DAYS)?;
        let workers =
            parse(&workers.read(cx).value, MAX_SYNC_PARALLELISM as u32)?.map(|n| n as usize);
        let mut changes = Vec::new();
        if days != previous.recent_days() {
            changes.push(PolicyChange::RecentDays(days));
        }
        if workers != previous.parallelism() {
            changes.push(PolicyChange::Parallelism(workers));
        }
        Ok(changes)
    }
}

impl Workbench {
    pub(super) fn sync_settings(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(pane) = &mut self.settings else {
            return;
        };
        let state = &mut pane.sync;
        if state.operation.is_some() {
            return;
        }
        let changes = if save {
            let Ok(changes) = state.changes(cx) else {
                state.invalid = true;
                cx.notify();
                return;
            };
            Some(changes)
        } else {
            None
        };
        let operation = Arc::new(());
        state.operation = Some(operation.clone());
        let paths = self.paths.clone();
        let prior = state.policy.clone();
        let job = cx.background_spawn(async move {
            match changes {
                Some(items) if !items.is_empty() => prior?.try_save(&items).ok(),
                _ => SharedPolicy::try_load(&paths).ok(),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                let Some(pane) = &mut view.settings else {
                    return;
                };
                let state = &mut pane.sync;
                if !state
                    .operation
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &operation))
                {
                    return;
                }
                state.operation = None;
                state.invalid = false;
                state.conflict = save && result.is_none();
                state.saved = save && result.is_some();
                let titles = inputs(view.prefs);
                if !state.conflict {
                    state.fields = result.as_ref().map(|policy| {
                        let values = [policy.recent_days(), policy.parallelism().map(|n| n as u32)];
                        std::array::from_fn(|i| {
                            cx.new(|cx| {
                                let value = values[i].map(|n| n.to_string()).unwrap_or_default();
                                let (title, hint) = titles[i];
                                let mut field = Field::new(
                                    value,
                                    title,
                                    hint,
                                    Row::Sync.order() + 1 + i as isize,
                                    cx,
                                );
                                field.id = ["sync-days", "sync-workers"][i];
                                field
                            })
                        })
                    });
                    state.policy = result.map(Arc::new);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn sync_form(&self, pane: &Pane, sky: Sky, cx: &Context<Self>) -> Div {
        let state = &pane.sync;
        let busy = state.operation.is_some();
        let p = self.prefs;
        let titles = inputs(p);
        let mut focused = None;
        let mut form = div().flex().flex_col().gap(sky.metrics.gap(12.)).py(px(8.));
        if let Some(fields) = &state.fields {
            for (i, field) in fields.iter().enumerate() {
                if self.reveal.targets(&field.read(cx).focus) {
                    focused = Some(i);
                }
                let hint = if i == 0 {
                    p.tr(
                        "1–3650 天，留空不限。按滚动 UTC 时间计算。",
                        "1–3650 days in UTC. Leave blank for all time.",
                    )
                } else {
                    p.tr(
                        "1–32 个工作线程，留空自动。",
                        "1–32 workers. Leave blank for automatic.",
                    )
                };
                form = form.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(titles[i].0)
                        .child(
                            div()
                                .id(("sync-hint", i))
                                .role(gpui::Role::Label)
                                .aria_value(hint)
                                .text_color(rgb(sky.secondary))
                                .child(hint),
                        )
                        .child(Field::view(field, sky)),
                );
            }
        }
        let message = if busy {
            p.tr("正在处理同步设置…", "Updating sync settings…")
        } else if state.invalid {
            p.tr(
                "请填有效整数或留空。",
                "Enter whole numbers in range or leave blank.",
            )
        } else if state.conflict {
            p.tr(
                "未保存。请重新读取设置后重试。",
                "Not saved. Reload settings and try again.",
            )
        } else if state.policy.is_none() {
            p.tr(
                "请还原有效的 sync-policy.json 后重新读取。",
                "Restore a valid sync-policy.json and reload.",
            )
        } else if state.saved {
            p.tr("已保存，下次同步生效。", "Saved for the next sync.")
        } else {
            p.tr(
                "此运行目录内的客户端共用设置。",
                "Shared by clients in this runtime directory.",
            )
        };
        let mut buttons = div().flex().flex_wrap().gap(px(8.));
        for (index, (id, label)) in actions(p).into_iter().enumerate() {
            let save = id == "sync-save";
            let order = Row::Sync.order() + 3 + index as isize;
            let focus = pane.actions.focus(id, order, cx);
            if self.reveal.targets(&focus) {
                focused = Some(if state.fields.is_some() { 2 } else { 0 });
            }
            let control = if save {
                sky.primary(id, label, &focus)
            } else {
                action(id, label, order, false, sky)
                    .track_focus(&focus)
                    .accessibility_id(id)
                    .when(!sky.high_contrast, |el| {
                        el.active(move |s| {
                            s.bg(rgb(sky.rail)).text_color(rgb(sky.ink)).rounded(px(2.))
                        })
                    })
            }
            .min_h(px(45.))
            .min_w(px(45.));
            if busy || (save && (state.policy.is_none() || state.conflict)) {
                buttons = buttons.child(Unavailable(control.cursor_not_allowed(), true));
            } else {
                buttons = buttons.child(control.on_click(cx.listener(
                    move |view, _, window: &mut Window, cx| {
                        window.focus(&focus, cx);
                        view.sync_settings(save, cx);
                    },
                )));
            }
        }
        form = form.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(buttons)
                .child(live_status("sync-feedback", message)),
        );
        Reveal::child(form, focused, &pane.scroll[Category::Sync as usize])
    }
}
