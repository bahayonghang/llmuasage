//! 定时同步只保存桌面偏好。执行结果来自窗口调度器，不跟随报表刷新。
use gpui::{Context, Div, Role, Window, div, prelude::*, px, rgb};

use super::{Category, Edit, Pane, Preferences, Row, Save, Sky, Workbench, live_status};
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

impl Workbench {
    pub(super) fn change_schedule(&mut self, change: Change, cx: &mut Context<Self>) {
        if self.prefs.damaged || self.schedule_conflict {
            return;
        }
        let expected = self.schedule_state.config();
        let schedule = change.apply(expected);
        // 先使旧计时事件失效。执行前还须核对已落盘的计划，保存失败不能扩大授权。
        self.reschedule_sync(schedule, cx);
        self.save(Save::Preferences(
            self.prefs,
            vec![Edit::Schedule {
                expected,
                value: schedule,
            }],
        ));
        cx.notify();
    }

    pub(super) fn schedule_status(&self) -> Div {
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

    pub(super) fn schedule_permissions(&self, pane: &Pane, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let schedule = self.schedule_state.config();
        let mut focused = None;
        let mut buttons = div().flex().flex_wrap().gap(sky.metrics.gap(8.));
        let first = Row::Schedule.order() + Schedule::INTERVALS.len() as isize + 1;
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
                    .selection(id, label, Role::CheckBox, enabled, disabled)
                    .min_h(px(45.))
                    .gap(sky.metrics.gap(8.))
                    .child(state);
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
            let handle = pane.actions.focus(id, order, cx);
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
                &pane.scroll[Category::Schedule as usize],
            ))
    }
}
