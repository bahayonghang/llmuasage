//! 计划仅属于窗口。每次只挂一个到期事件，与报表刷新、切页和绘制无关。
use chrono::{DateTime, Local, TimeDelta, Utc};
use gpui::{Context, Task};

use super::{Preferences, Workbench, startup::Startup};
use crate::{model::status::Phase, prefs::Schedule};

// 允许平台定时器和 UI 分发有少量抖动。过期事件只重排，不补跑。
const MAX_LATENESS: TimeDelta = TimeDelta::seconds(5);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Alarm {
    serial: u64,
    at: DateTime<Utc>,
}

enum ResultNote {
    Busy,
    Delayed,
    Finished(Phase),
}

#[derive(Default)]
pub(super) struct State {
    config: Schedule,
    serial: u64,
    alarm: Option<Alarm>,
    timer: Option<Task<()>>,
    running: Option<Alarm>,
    last: Option<(DateTime<Utc>, ResultNote)>,
}

impl State {
    pub(super) fn config(&self) -> Schedule {
        self.config
    }

    pub(super) fn next(&self, p: Preferences) -> String {
        match self.alarm {
            Some(alarm) => display_time(alarm.at),
            None if self.config.minutes.is_some() => p.tr("已暂停", "Paused").into(),
            None => p.tr("关闭", "Off").into(),
        }
    }

    pub(super) fn last(&self, p: Preferences) -> String {
        let Some((when, note)) = &self.last else {
            return p.tr("尚未运行", "Never").into();
        };
        let result = match note {
            ResultNote::Busy => p.tr("已跳过：同步忙", "Skipped: sync busy"),
            ResultNote::Delayed => p.tr("已跳过：计时延迟", "Skipped: timer delayed"),
            ResultNote::Finished(Phase::ScheduleBusy) => {
                p.tr("已跳过：同步锁忙", "Skipped: sync lock busy")
            }
            ResultNote::Finished(Phase::ScheduleInvalid) => p.tr(
                "请检查设置，修复后重新选择间隔",
                "Check settings and reselect the interval",
            ),
            ResultNote::Finished(phase) => phase.progress(p).0,
        };
        format!("{} · {result}", display_time(*when))
    }

    pub(super) fn close(&mut self) {
        self.timer = None;
        self.alarm = None;
        self.running = None;
    }

    fn configure(&mut self, config: Schedule, now: DateTime<Utc>) -> bool {
        // 运行中重复保存不推迟截止时间；暂停后显式重选同一间隔可恢复。
        if self.config == config && (config.minutes.is_none() || self.alarm.is_some()) {
            return false;
        }
        self.close();
        self.config = config;
        self.advance(now);
        true
    }

    fn advance(&mut self, now: DateTime<Utc>) {
        self.serial += 1;
        self.alarm = self.config.minutes.map(|minutes| Alarm {
            serial: self.serial,
            at: now + TimeDelta::minutes(i64::from(minutes)),
        });
    }

    // 先消费本轮，再决定是否执行。即使重排前后截止时间相同，旧回调也无权启动。
    fn wake(&mut self, alarm: Alarm, now: DateTime<Utc>, busy: bool) -> Option<Schedule> {
        if self.alarm != Some(alarm) || now < alarm.at {
            return None;
        }
        self.advance(now);
        if now - alarm.at > MAX_LATENESS {
            self.last = Some((now, ResultNote::Delayed));
        } else if busy {
            self.last = Some((now, ResultNote::Busy));
        } else {
            self.running = Some(alarm);
            return Some(self.config);
        }
        None
    }

    pub(super) fn finish(&mut self, alarm: Alarm, now: DateTime<Utc>, phase: &Phase) {
        if self.running != Some(alarm) {
            return;
        }
        self.running = None;
        if *phase == Phase::ScheduleInvalid {
            self.close();
        }
        self.last = Some((now, ResultNote::Finished(phase.clone())));
    }
}

fn display_time(time: DateTime<Utc>) -> String {
    time.with_timezone(&Local).format("%F %T").to_string()
}

impl Workbench {
    pub(super) fn reschedule_sync(&mut self, config: Schedule, cx: &mut Context<Self>) {
        let running = self.schedule_state.running.is_some();
        if self.schedule_state.configure(config, Utc::now()) {
            if running {
                self.cancel_import();
            }
            self.status.clear_schedule_pause();
            self.arm_sync(cx);
        }
    }

    fn arm_sync(&mut self, cx: &mut Context<Self>) {
        let Some(alarm) = self.schedule_state.alarm else {
            return;
        };
        let delay = (alarm.at - Utc::now()).to_std().unwrap_or_default();
        let timer = cx.background_executor().timer(delay);
        self.schedule_state.timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |view, cx| {
                if view.schedule_state.alarm != Some(alarm) {
                    return;
                }
                let busy = !matches!(view.startup, Startup::Ready) || view.status.sync_busy();
                let now = Utc::now();
                let due = view.schedule_state.wake(alarm, now, busy);
                view.arm_sync(cx);
                if let Some(config) = due {
                    view.start_scheduled(alarm, config, cx);
                } else if now >= alarm.at && view.settings.is_some() {
                    cx.notify();
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LoadError;

    fn minute(offset: i64) -> DateTime<Utc> {
        "2026-04-01T12:00:00Z".parse::<DateTime<Utc>>().unwrap() + TimeDelta::minutes(offset)
    }

    fn every(minutes: u16) -> Schedule {
        Schedule {
            minutes: Some(minutes),
            ..Default::default()
        }
    }

    #[test]
    fn scheduled_sync_waits_a_full_interval_and_discards_old_wakeups() {
        let mut plan = State::default();
        assert!(plan.alarm.is_none());
        assert!(plan.configure(every(15), minute(0)));
        let first = plan.alarm.unwrap();
        assert_eq!(first.at, minute(15));
        assert!(!plan.configure(every(15), minute(7)));
        assert_eq!(plan.wake(first, minute(14), false), None);
        assert_eq!(plan.wake(first, minute(15), false), Some(every(15)));
        let old = plan.alarm.unwrap();
        assert_eq!(plan.wake(first, minute(15), false), None);
        assert!(plan.configure(every(30), minute(17)));
        assert_eq!(plan.wake(old, minute(30), false), None);
        let replacement = plan.alarm.unwrap();
        assert_eq!(replacement.at, minute(47));
        assert!(plan.configure(Schedule::default(), minute(31)));
        assert_eq!(plan.wake(replacement, minute(47), false), None);
        assert!(plan.alarm.is_none());
        assert!(plan.configure(every(60), minute(50)));
        let before_close = plan.alarm.unwrap();
        assert_eq!(before_close.at, minute(110));
        plan.close();
        assert_eq!(plan.wake(before_close, minute(110), false), None);
        assert!(plan.alarm.is_none());
    }

    #[test]
    fn scheduled_sync_skips_sleep_busy_and_replaced_grants_even_at_the_same_deadline() {
        let p = Preferences {
            english: true,
            ..Default::default()
        };
        let mut plan = State::default();
        plan.configure(every(30), minute(0));
        let stale = plan.alarm.unwrap();
        plan.configure(every(15), minute(15));
        let current = plan.alarm.unwrap();
        assert_eq!(plan.wake(stale, minute(30), false), None);
        assert_eq!(plan.wake(current, minute(30), true), None);
        assert!(plan.last(p).contains("Skipped: sync busy"));
        let missed = plan.alarm.unwrap();
        assert_eq!(missed.at, minute(45));
        assert_eq!(plan.wake(missed, minute(133), false), None);
        assert!(plan.last(p).contains("delayed"));
        let next = plan.alarm.unwrap();
        assert_eq!(next.at, minute(148));
        assert_eq!(plan.wake(next, minute(148), false), Some(every(15)));
        plan.finish(next, minute(149), &Phase::Failed(LoadError::Failed));
        assert!(plan.last(p).contains("Sync error"));
        assert_eq!(plan.alarm.unwrap().at, minute(163));
        plan.finish(current, minute(150), &Phase::ScheduleInvalid);
        assert!(plan.last(p).contains("Sync error"));
        let retry = plan.alarm.unwrap();
        assert_eq!(plan.wake(retry, minute(163), false), Some(every(15)));
        plan.finish(retry, minute(164), &Phase::ScheduleInvalid);
        assert!(plan.next(p).contains("Paused"));
        assert!(plan.alarm.is_none());
        assert!(plan.configure(every(15), minute(170)));
        assert!(!plan.configure(every(15), minute(171)));
        assert_eq!(plan.alarm.unwrap().at, minute(185));
    }
}
