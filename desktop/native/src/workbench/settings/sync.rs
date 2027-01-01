//! Shared ordinary sync defaults, independent of the report scope.
use std::sync::Arc;

use gpui::{AppContext, Context, Div, Entity, Window, div, prelude::*, px, rgb};
use llmusage::{
    runtime::policy::{PolicyChange, SharedPolicy},
    sync::{MAX_RECENT_DAYS, MAX_SYNC_PARALLELISM},
};

use super::{Field, Form, Pane, Preferences, Row, Sky, Workbench, live_status};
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
    failed: Option<SettingsFailure>,
}

#[derive(Clone, Copy)]
pub(super) enum SettingsFailure {
    Busy { saving: bool },
    Conflict,
    Write,
    Damaged,
}

impl SettingsFailure {
    pub(super) fn from_error(error: anyhow::Error, saving: bool) -> Self {
        use llmusage::runtime::policy::PolicyWriteError;
        if let Some(io) = error.downcast_ref::<std::io::Error>() {
            return if io.kind() == std::io::ErrorKind::WouldBlock {
                Self::Busy { saving }
            } else {
                Self::Write
            };
        }
        match error.downcast_ref::<PolicyWriteError>() {
            Some(PolicyWriteError::Conflict) => Self::Conflict,
            Some(_) => Self::Write,
            None => Self::Damaged,
        }
    }
    pub(super) fn message(self, p: Preferences) -> &'static str {
        match self {
            Self::Busy { saving: false } => p.tr(
                "共享设置正忙，请稍后重新读取。",
                "Shared settings are busy. Reload when ready.",
            ),
            Self::Busy { saving: true } => p.tr(
                "未保存。共享设置正忙，请稍后重新读取。",
                "Not saved. Shared settings are busy. Reload when ready.",
            ),
            Self::Conflict => p.tr(
                "未保存。其他客户端已更改设置，请重新读取后重试。",
                "Not saved. Settings changed in another client. Reload and retry.",
            ),
            Self::Write => p.tr(
                "请检查共享设置的访问权限后重新读取。",
                "Check access to shared settings and reload.",
            ),
            Self::Damaged => p.tr(
                "请还原有效的 sync-policy.json 后重新读取。",
                "Restore a valid sync-policy.json and reload.",
            ),
        }
    }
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
    pub(super) fn loading(&self) -> bool {
        self.operation.is_some()
    }

    pub(super) fn composing(&self, cx: &Context<Workbench>) -> bool {
        let mut fields = self.fields.iter().flatten();
        fields.any(|field| field.read(cx).composing())
    }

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
                Some(items) if !items.is_empty() => {
                    prior.ok_or(SettingsFailure::Conflict)?.try_save(&items)
                }
                _ => SharedPolicy::try_load(&paths),
            }
            .map_err(|error| SettingsFailure::from_error(error, save))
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
                state.failed = result.as_ref().err().copied();
                state.saved = save && result.is_ok();
                let titles = inputs(view.prefs);
                if let Ok(policy) = result {
                    let values = [policy.recent_days(), policy.parallelism().map(|n| n as u32)];
                    let previous = state.fields.take();
                    state.fields = Some(std::array::from_fn(|i| {
                        // 换上读到的值时沿用原焦点，正停在输入框里的焦点不会丢失。
                        let focus = previous.as_ref().map(|f| f[i].read(cx).focus.clone());
                        cx.new(|cx| {
                            let value = values[i].map(|n| n.to_string()).unwrap_or_default();
                            let (title, hint) = titles[i];
                            let mut field = Field::new(value, title, hint, 0, cx)
                                .named(["sync-days", "sync-workers"][i], false);
                            if let Some(focus) = focus {
                                field.focus = focus;
                            }
                            field
                        })
                    }));
                    state.policy = Some(Arc::new(policy));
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
                let focus = &field.read(cx).focus;
                pane.stops.draw(Form::Sync, focus.clone());
                if self.reveal.targets(focus) {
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
        } else if let Some(failure) = state.failed {
            failure.message(p)
        } else if state.saved {
            p.tr("已保存，下次同步生效。", "Saved for the next sync.")
        } else {
            p.tr(
                "此运行目录内的客户端共用设置。",
                "Shared by clients in this runtime directory.",
            )
        };
        let mut buttons = div().flex().flex_wrap().gap(px(8.));
        for (id, label) in actions(p) {
            let save = id == "sync-save";
            let focus = pane.form_stop(Form::Sync, id, 0, cx);
            if self.reveal.targets(&focus) {
                focused = Some(if state.fields.is_some() { 2 } else { 0 });
            }
            let disabled = busy || (save && (state.policy.is_none() || state.failed.is_some()));
            let control = if save && disabled {
                // 保留原焦点和按钮尺寸，不继承主按钮的悬停、按压和点击聚焦。
                div()
                    .id(id)
                    .accessibility_id(id)
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .track_focus(&focus)
                    .capture_any_mouse_down(|_, window, _| window.prevent_default())
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .h(sky.metrics.target())
                    .px(px(12.))
                    .rounded(px(4.))
                    .bg(rgb(sky.rail))
                    .text_color(rgb(sky.secondary))
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .focus(move |s| sky.focus_outline(s))
                    .child(label)
            } else if save {
                sky.primary(id, label, &focus)
            } else {
                action(id, label, 0, false, sky)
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
            if disabled {
                buttons = buttons.child(Unavailable(control.cursor_not_allowed(), busy));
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
        Reveal::child(form, focused, &pane.scroll[Row::Sync.category() as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_and_damaged_policy_have_distinct_recovery_in_both_languages() -> anyhow::Result<()> {
        use gpui::{Element, accesskit};
        use std::fs;
        let home = tempfile::tempdir()?;
        let paths = llmusage::AppPaths::with_root(home.path().to_owned())?;
        let original = SharedPolicy::try_load(&paths)?;
        let lock = fs::File::create(home.path().join("sync-policy.lock"))?;
        let notice = |attempt: anyhow::Result<SharedPolicy>, saving: bool, english: bool| {
            let error = attempt.err().expect("settings should not be accepted");
            let p = Preferences {
                english,
                ..Default::default()
            };
            let mut node = accesskit::Node::new(accesskit::Role::Status);
            let message = SettingsFailure::from_error(error, saving).message(p);
            live_status("sync-feedback", message).write_a11y_info(&mut node);
            node.label().unwrap().to_owned()
        };
        let change = [PolicyChange::RecentDays(Some(14))];
        lock.lock()?;
        for english in [true, false] {
            let busy = if english {
                "settings are busy"
            } else {
                "共享设置正忙"
            };
            let read = notice(SharedPolicy::try_load(&paths), false, english);
            assert!(read.contains(busy), "{read}");
            let save = notice(original.try_save(&change), true, english);
            assert!(save.contains(busy), "{save}");
        }
        drop(lock);
        let current = original.try_save(&change)?;
        for english in [true, false] {
            let conflict = notice(
                original.try_save(&[PolicyChange::RecentDays(Some(2))]),
                true,
                english,
            );
            assert!(
                conflict.contains(if english { "changed" } else { "已更改" }),
                "{conflict}"
            );
        }
        fs::write(home.path().join("sync-policy.json"), "{")?;
        for english in [true, false] {
            for (attempt, save) in [
                (SharedPolicy::try_load(&paths), false),
                (current.try_save(&change), true),
            ] {
                let damaged = notice(attempt, save, english);
                assert!(
                    damaged.contains(if english { "Restore" } else { "还原" }),
                    "{damaged}"
                );
            }
        }
        Ok(())
    }
}
