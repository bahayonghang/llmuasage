//! 定时同步只保存桌面偏好。执行结果来自窗口调度器，不跟随报表刷新。
use gpui::{Context, Div, FocusHandle, Role, Window, div, prelude::*, px, rgb};

use super::{
    Form, Pane, Preferences, Row, Sky, Workbench,
    controls::{FocusScroll, SegmentedSpec, segmented_control},
    live_status,
};
use crate::{
    prefs::Schedule,
    workbench::{
        controls::{Reveal, Unavailable},
        filters::action,
    },
};

pub(super) fn interval(p: Preferences, minutes: Option<u16>) -> String {
    match minutes {
        None => p.tr("关", "Off").into(),
        Some(n) => format!("{n} {}", p.tr("分钟", "min")),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    Interval(Option<u16>),
    Ssh,
    Pricing,
}

impl Change {
    fn apply(self, mut current: Schedule) -> Schedule {
        match self {
            Self::Interval(None) => return Schedule::default(),
            Self::Interval(minutes) => current.minutes = minutes,
            Self::Ssh => current.ssh = !current.ssh,
            Self::Pricing => current.pricing = !current.pricing,
        }
        current
    }
}

pub(super) fn actions(p: Preferences) -> [(&'static str, &'static str, Change); 3] {
    [
        ("schedule-ssh", p.tr("允许 SSH", "Allow SSH"), Change::Ssh),
        (
            "schedule-pricing",
            p.tr("允许在线更新价格", "Allow online price updates"),
            Change::Pricing,
        ),
        (
            "schedule-reset",
            p.tr("重置计划", "Reset schedule"),
            Change::Interval(None),
        ),
    ]
}

fn interval_index(schedule: Schedule) -> usize {
    let same = |minutes: &Option<u16>| *minutes == schedule.minutes;
    Schedule::INTERVALS.iter().position(same).unwrap_or(0)
}

impl Workbench {
    pub(super) fn selected_schedule(&self) -> Schedule {
        self.schedule_draft
            .pending
            .unwrap_or_else(|| self.schedule_state.config())
    }

    pub(super) fn change_schedule(&mut self, change: Change, cx: &mut Context<Self>) {
        if self.schedule_paused() {
            return;
        }
        let expected = self.selected_schedule();
        let (edit, active) = self.schedule_draft.edit(expected, change.apply(expected));
        self.reschedule_sync(active, cx);
        self.save_preferences(vec![edit]);
        cx.notify();
    }

    pub(super) fn schedule_paused(&self) -> bool {
        self.prefs.damaged || self.schedule_conflict
    }

    /// 计划控件消失后接替焦点的按钮。暂停时只剩重新读取，否则回到选中的间隔。
    pub(super) fn schedule_fallback(&self, pane: &Pane, cx: &Context<Self>) -> FocusHandle {
        if self.schedule_paused() {
            return pane
                .actions
                .focus("recover-preferences", super::RECOVER_ORDER, cx);
        }
        let index = interval_index(self.selected_schedule());
        let (id, _) = Row::Schedule.identity();
        pane.actions.focus((id, index), index as isize, cx)
    }

    pub(super) fn schedule_form(&self, pane: &Pane, sky: Sky, cx: &Context<Self>) -> Div {
        if self.schedule_paused() {
            return self.schedule_status();
        }
        let (id, _) = Row::Schedule.identity();
        let choices = Row::Schedule.choices(self.prefs);
        for index in 0..choices.len() {
            pane.form_stop(Form::Schedule, (id, index), index as isize, cx);
        }
        let intervals = segmented_control(
            SegmentedSpec {
                id,
                labels: &choices,
                selected: interval_index(self.selected_schedule()),
                base_order: 0,
            },
            &pane.actions,
            FocusScroll {
                reveal: &self.reveal,
                scroll: &pane.scroll[Row::Schedule.category() as usize],
            },
            sky,
            cx,
            move |view, index, window, cx| {
                if let Some(pane) = &view.settings {
                    window.focus(&pane.actions.focus((id, index), index as isize, cx), cx);
                }
                view.change_schedule(Change::Interval(Schedule::INTERVALS[index]), cx);
            },
        );
        div()
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(8.))
            .child(intervals)
            .child(self.schedule_permissions(pane, sky, cx))
    }

    fn schedule_status(&self) -> Div {
        let p = self.prefs;
        let next = if p.damaged {
            p.tr(
                "下次运行：偏好损坏，已暂停",
                "Next run: Paused, damaged preferences",
            )
            .to_owned()
        } else if self.schedule_conflict {
            p.tr("下次运行：等待重新读取", "Next run: Waiting for reload")
                .to_owned()
        } else if self.schedule_draft.pending.is_some() {
            p.tr("下次运行：等待保存", "Next run: Waiting for save")
                .to_owned()
        } else {
            format!(
                "{}{}",
                p.tr("下次运行：", "Next run: "),
                self.schedule_state.next(p)
            )
        };
        let last = format!(
            "{}{}",
            p.tr("最近结果：", "Last run: "),
            self.schedule_state.last(p)
        );
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(live_status("schedule-next", next).accessibility_id("schedule-next"))
            .child(live_status("schedule-last", last).accessibility_id("schedule-last"))
    }

    fn schedule_permissions(&self, pane: &Pane, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let schedule = self.selected_schedule();
        let mut focused = None;
        let mut buttons = div().flex().flex_wrap().gap(sky.metrics.gap(8.));
        let first = Schedule::INTERVALS.len() as isize;
        for (index, (id, label, change)) in actions(p).into_iter().enumerate() {
            let order = first + index as isize;
            let permission = match change {
                Change::Ssh => Some(schedule.ssh),
                Change::Pricing => Some(schedule.pricing),
                Change::Interval(_) => None,
            };
            let button = if let Some(enabled) = permission {
                let disabled = schedule.minutes.is_none();
                let state = if enabled {
                    p.tr("开", "On")
                } else {
                    p.tr("关", "Off")
                };
                let button = sky
                    .selection_with_suffix(
                        id,
                        label,
                        Some(state),
                        Role::CheckBox,
                        enabled,
                        disabled,
                    )
                    .min_h(px(45.))
                    .gap(sky.metrics.gap(8.));
                if disabled {
                    buttons = buttons.child(Unavailable(button, false));
                    continue;
                }
                button
            } else {
                action(id, label, order, false, sky)
                    .accessibility_id(id)
                    .min_h(px(45.))
            };
            let handle = pane.form_stop(Form::Schedule, id, order, cx);
            if self.reveal.targets(&handle) {
                focused = Some(index);
            }
            buttons = buttons.child(button.track_focus(&handle).on_click(cx.listener(
                move |view, _, window: &mut Window, cx| {
                    window.focus(&handle, cx);
                    view.change_schedule(change, cx);
                },
            )));
        }
        div()
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(12.))
            .child(self.schedule_status())
            .child(
                div()
                    .text_color(rgb(sky.secondary))
                    .child(p.tr(
                        "默认仅同步本地。SSH 仅联系已启用的主机，价格更新仍受禁网设置限制。关闭或重置计划会撤销两项授权。",
                        "Local only by default. SSH contacts enabled hosts only. Network restrictions still apply to pricing. Turning off or resetting the schedule clears both permissions.",
                    )),
            )
            .child(Reveal::child(
                buttons,
                focused,
                &pane.scroll[Row::Schedule.category() as usize],
            ))
    }
}
