//! 计划仅属于窗口。每次只挂一个到期事件，与报表刷新、切页和绘制无关。
use std::time::Duration;

use chrono::{DateTime, Local, Utc};
use gpui::{Context, Task};
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTimePrecise;

use super::{Preferences, Workbench, startup::Startup};
use crate::{
    model::status::Phase,
    platform::{resume_events, uptime},
    prefs::Schedule,
};

// 允许平台定时器和 UI 分发有少量抖动。过期事件只重排，不补跑。
const MAX_LATENESS: Duration = Duration::from_secs(5);

#[derive(Clone, Copy)]
struct Clock {
    wall: DateTime<Utc>,
    uptime: Duration,
    min_sleep: Duration,
    max_sleep: Duration,
    crossed_deadline: Option<bool>,
}

impl Clock {
    fn now() -> Self {
        let before = uptime();
        let active = Duration::from_nanos(unsafe { QueryUnbiasedInterruptTimePrecise() } * 100);
        let after = uptime();
        Self::sample(Utc::now(), before, active, after)
    }

    fn sample(wall: DateTime<Utc>, before: Duration, active: Duration, after: Duration) -> Self {
        // 在活动时钟读数前后各取一次中断时间，夹住累计休眠量。
        // 仅当两次采样区间不再重叠才判定休眠，避免把读取开销当成休眠。
        Self {
            wall,
            uptime: after,
            min_sleep: before.saturating_sub(active),
            max_sleep: after.saturating_sub(active),
            crossed_deadline: None,
        }
    }

    fn slept_through(self, alarm: Alarm) -> bool {
        // 无电源消息时仍由双时钟识别短休眠；已知均在截止之外则不跳过。
        self.min_sleep > alarm.max_sleep && self.crossed_deadline != Some(false)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Alarm {
    serial: u64,
    at: DateTime<Utc>,
    due: Duration,
    max_sleep: Duration,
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
            ResultNote::Finished(Phase::SchedulePreferencesBusy) => {
                p.tr("已跳过：偏好锁忙", "Skipped: preferences lock busy")
            }
            ResultNote::Finished(Phase::ScheduleChanged) => p.tr(
                "计划已在别处更改，本轮未运行",
                "Schedule changed elsewhere. Run skipped.",
            ),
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

    fn configure(&mut self, config: Schedule, now: Clock) -> bool {
        // 运行中重复保存不推迟截止时间；暂停后显式重选同一间隔可恢复。
        if self.config == config && (config.minutes.is_none() || self.alarm.is_some()) {
            return false;
        }
        self.close();
        self.config = config;
        self.advance(now);
        true
    }

    fn advance(&mut self, now: Clock) {
        self.serial += 1;
        self.alarm = self.config.minutes.map(|minutes| {
            let interval = Duration::from_secs(u64::from(minutes) * 60);
            Alarm {
                serial: self.serial,
                at: now.wall + interval,
                due: now.uptime + interval,
                max_sleep: now.max_sleep,
            }
        });
    }

    // 先消费本轮，再决定是否执行。即使重排前后截止时间相同，旧回调也无权启动。
    fn wake(&mut self, alarm: Alarm, now: Clock, busy: bool) -> Option<Schedule> {
        if self.alarm != Some(alarm) {
            return None;
        }
        if now.uptime < alarm.due {
            // 提前恢复：保留原截止，只从这次取样重新计算休眠增量和剩余等待。
            self.alarm = Some(Alarm {
                max_sleep: now.max_sleep,
                ..alarm
            });
            return None;
        }
        self.advance(now);
        if now.slept_through(alarm)
            || now.uptime - alarm.due > MAX_LATENESS
            || now.wall > alarm.at + MAX_LATENESS
            || now.wall + MAX_LATENESS < alarm.at
        {
            self.last = Some((now.wall, ResultNote::Delayed));
        } else if busy {
            self.last = Some((now.wall, ResultNote::Busy));
        } else {
            self.running = Some(alarm);
            return Some(self.config);
        }
        None
    }

    pub(super) fn finish(&mut self, alarm: Alarm, now: DateTime<Utc>, phase: &Phase) -> bool {
        if self.running != Some(alarm) {
            return false;
        }
        self.running = None;
        if phase.pauses_schedule() {
            self.close();
        }
        self.last = Some((now, ResultNote::Finished(phase.clone())));
        true
    }
}

fn display_time(time: DateTime<Utc>) -> String {
    time.with_timezone(&Local).format("%F %T").to_string()
}

impl Workbench {
    pub(super) fn reschedule_sync(&mut self, config: Schedule, cx: &mut Context<Self>) {
        let running = self.schedule_state.running.is_some();
        if self.schedule_state.configure(config, Clock::now()) {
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
        let delay = alarm.due.saturating_sub(uptime());
        let timer = cx.background_executor().timer(delay);
        let mut resumes = resume_events(alarm.due);
        self.schedule_state.timer = Some(cx.spawn(async move |this, cx| {
            tokio::select! {
                biased;
                Ok(()) = resumes.changed() => {},
                _ = timer => {},
            }
            let _ = this.update(cx, |view, cx| {
                if view.schedule_state.alarm != Some(alarm) {
                    return;
                }
                let busy = !matches!(view.startup, Startup::Ready) || view.status.sync_busy();
                let now = Clock {
                    crossed_deadline: resumes.borrow().crossed_deadline(),
                    ..Clock::now()
                };
                let due = view.schedule_state.wake(alarm, now, busy);
                view.arm_sync(cx);
                if let Some(config) = due {
                    view.start_scheduled(alarm, config, cx);
                } else if now.uptime >= alarm.due && view.settings.is_some() {
                    cx.notify();
                }
            });
        }));
    }
}

#[cfg(test)]
#[path = "../../../../tests/support/scheduled_writer.rs"]
mod scheduled_writer;

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;
    use crate::{model::LoadError, platform::simulate_sleep};

    fn wall(offset: i64) -> DateTime<Utc> {
        "2026-04-01T12:00:00Z".parse::<DateTime<Utc>>().unwrap() + TimeDelta::minutes(offset)
    }

    fn minute(offset: i64) -> Clock {
        let elapsed = TimeDelta::minutes(offset).to_std().unwrap();
        Clock::sample(wall(offset), elapsed, elapsed, elapsed)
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
        assert_eq!(first.at, wall(15));
        assert!(!plan.configure(every(15), minute(7)));
        assert_eq!(plan.wake(first, minute(14), false), None);
        assert_eq!(plan.wake(first, minute(15), false), Some(every(15)));
        let old = plan.alarm.unwrap();
        assert_eq!(plan.wake(first, minute(15), false), None);
        assert!(plan.configure(every(30), minute(17)));
        assert_eq!(plan.wake(old, minute(30), false), None);
        let replacement = plan.alarm.unwrap();
        assert_eq!(replacement.at, wall(47));
        assert!(plan.configure(Schedule::default(), minute(31)));
        assert_eq!(plan.wake(replacement, minute(47), false), None);
        assert!(plan.alarm.is_none());
        assert!(plan.configure(every(60), minute(50)));
        let before_close = plan.alarm.unwrap();
        assert_eq!(before_close.at, wall(110));
        plan.close();
        assert_eq!(plan.wake(before_close, minute(110), false), None);
        assert!(plan.alarm.is_none());
    }

    #[test]
    fn scheduled_clock_runs_on_time_after_early_resume() {
        let mut plan = State::default();
        plan.configure(every(15), minute(0));
        let elapsed = Duration::from_secs(62);
        let resumed = Clock::sample(
            wall(1) + TimeDelta::seconds(2),
            elapsed,
            Duration::from_secs(60),
            elapsed,
        );
        for _ in 0..2 {
            assert_eq!(plan.wake(plan.alarm.unwrap(), resumed, false), None);
            assert_eq!(plan.alarm.unwrap().at, wall(15));
        }
        let current = plan.alarm.unwrap();
        let due = Clock::sample(
            wall(15),
            Duration::from_secs(900),
            Duration::from_secs(898),
            Duration::from_secs(900),
        );
        assert_eq!(plan.wake(current, due, false), Some(every(15)));
        assert_eq!(plan.wake(current, due, false), None);
        assert_eq!(plan.alarm.unwrap().at, wall(30));
    }

    #[test]
    fn scheduled_clock_distinguishes_sleep_windows_when_dispatch_is_late() {
        // 三次采样同为迟到 4 秒、累计休眠 3 秒，只有中间一次睡过了截止。
        for (start, end, expected) in [
            (896, 899, Some(every(15))),
            (899, 902, None),
            (901, 904, Some(every(15))),
        ] {
            let mut plan = State::default();
            plan.configure(every(15), minute(0));
            let elapsed = Duration::from_secs(904);
            let mut now = Clock::sample(
                wall(15) + TimeDelta::seconds(4),
                elapsed,
                Duration::from_secs(901),
                elapsed,
            );
            let alarm = plan.alarm.unwrap();
            let resumes = resume_events(alarm.due);
            simulate_sleep(Duration::from_secs(start), Duration::from_secs(end));
            now.crossed_deadline = resumes.borrow().crossed_deadline();
            assert_eq!(plan.wake(alarm, now, false), expected);
        }
    }

    #[test]
    fn scheduled_clock_coalesces_sleep_cycles_without_losing_a_missed_deadline() {
        // 两组都在截止后 4 秒分发，累计休眠 3 秒；仅第一组睡过截止。
        for (cycles, expected) in [
            ([(899, 901), (902, 903)], None),
            ([(897, 899), (902, 903)], Some(every(15))),
        ] {
            let mut plan = State::default();
            plan.configure(every(15), minute(0));
            let alarm = plan.alarm.unwrap();
            let resumes = resume_events(alarm.due);
            for (start, end) in cycles {
                simulate_sleep(Duration::from_secs(start), Duration::from_secs(end));
            }
            let elapsed = Duration::from_secs(904);
            let mut now = Clock::sample(
                wall(15) + TimeDelta::seconds(4),
                elapsed,
                Duration::from_secs(901),
                elapsed,
            );
            now.crossed_deadline = resumes.borrow().crossed_deadline();
            assert_eq!(plan.wake(alarm, now, false), expected, "{cycles:?}");
        }
    }

    #[test]
    fn scheduled_clock_skips_resume_two_seconds_after_deadline() {
        let mut plan = State::default();
        plan.configure(every(15), minute(0));
        let first = plan.alarm.unwrap();
        let elapsed = Duration::from_secs(902);
        let active = Duration::from_secs(899);
        let resumed = Clock::sample(wall(15) + TimeDelta::seconds(2), elapsed, active, elapsed);
        assert_eq!(plan.wake(first, resumed, false), None);
        let next = plan.alarm.unwrap();
        assert_eq!(next.at, resumed.wall + TimeDelta::minutes(15));
        assert_eq!(plan.wake(first, resumed, false), None);
        let due = Clock::sample(
            next.at,
            next.due,
            active + Duration::from_secs(900),
            next.due,
        );
        assert_eq!(plan.wake(next, due, false), Some(every(15)));
    }

    #[test]
    fn scheduled_clock_accepts_two_seconds_of_dispatch_jitter_without_sleep() {
        let mut plan = State::default();
        let elapsed = Duration::from_secs(902);
        let skew = Duration::from_micros(1);
        let prior_sleep = Duration::from_secs(17);
        let start = Clock::sample(wall(0), prior_sleep, skew, prior_sleep + 2 * skew);
        plan.configure(every(15), start);
        let late = Clock::sample(
            wall(15) + TimeDelta::seconds(2),
            prior_sleep + elapsed,
            elapsed + skew,
            prior_sleep + elapsed + 5 * skew,
        );
        assert_eq!(plan.wake(plan.alarm.unwrap(), late, false), Some(every(15)));
    }

    #[test]
    fn scheduled_clock_rebases_after_wall_clock_rollback() {
        let mut plan = State::default();
        plan.configure(every(15), minute(0));
        let first = plan.alarm.unwrap();
        let rollback = Clock {
            wall: wall(-45),
            ..minute(15)
        };
        assert_eq!(plan.wake(first, rollback, false), None);
        let next = plan.alarm.unwrap();
        assert_eq!(next.at, wall(-30));
        let due = Clock {
            wall: wall(-30),
            ..minute(30)
        };
        assert_eq!(plan.wake(next, due, false), Some(every(15)));
    }

    #[test]
    fn adjacent_ticks_skip_external_writer_until_the_next_interval() -> anyhow::Result<()> {
        use std::{fs, sync::Arc};

        use crate::model::status::{Receipt, SyncLife};

        scheduled_writer::exercise(
            "workbench::schedule::tests::adjacent_ticks_skip_external_writer_until_the_next_interval",
            |store, release| {
                let paths = Arc::new(store.paths.clone());
                fs::write(
                    paths.root_dir.join("desktop.json"),
                    br#"{"schedule_minutes":15}"#,
                )?;
                let sessions = paths.root_dir.join("codex/sessions/2026");
                fs::create_dir_all(&sessions)?;
                fs::write(
                    sessions.join("rollout-usage.jsonl"),
                    concat!(
                        r#"{"timestamp":"2026-01-02T00:00:00Z","type":"event_msg","payload":{"type":"token_count","#,
                        r#""info":{"last_token_usage":{"input_tokens":10,"output_tokens":3,"total_tokens":13}}}}"#,
                        "\n"
                    ),
                )?;
                let mut plan = State::default();
                let life = SyncLife::default();
                plan.configure(every(15), minute(0));
                for offset in [15, 30] {
                    let now = minute(offset);
                    let alarm = plan.alarm.unwrap();
                    assert_eq!(alarm.at, now.wall);
                    let config = plan.wake(alarm, now, false).unwrap();
                    let events = life.scheduled(paths.clone(), config).unwrap();
                    let skipped = events.recv_blocking()?;
                    assert_eq!(skipped, Phase::ScheduleBusy);
                    assert!(events.recv_blocking().is_err());
                    plan.finish(alarm, now.wall, &skipped);
                    assert!(store.current_worker_lock()?.is_some());
                }

                release()?;
                let next = plan.alarm.unwrap();
                assert_eq!(next.at, wall(45));
                assert_eq!(plan.wake(next, minute(44), false), None);
                assert!(store.current_worker_lock()?.is_none());
                let config = plan.wake(next, minute(45), false).unwrap();
                let events = life.scheduled(paths, config).unwrap();
                let outcome = loop {
                    let phase = events.recv_blocking()?;
                    assert!(!matches!(phase, Phase::Waiting(_)));
                    if phase.terminal() {
                        break phase;
                    }
                };
                assert!(matches!(
                    outcome,
                    Phase::Completed(Receipt { inserted: 1, .. })
                ));
                life.shutdown()
            },
        )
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
        assert_eq!(missed.at, wall(45));
        assert_eq!(plan.wake(missed, minute(133), false), None);
        assert!(plan.last(p).contains("delayed"));
        let next = plan.alarm.unwrap();
        assert_eq!(next.at, wall(148));
        assert_eq!(plan.wake(next, minute(148), false), Some(every(15)));
        plan.finish(next, wall(149), &Phase::Failed(LoadError::Failed));
        assert!(plan.last(p).contains("Sync error"));
        assert_eq!(plan.alarm.unwrap().at, wall(163));
        plan.finish(current, wall(150), &Phase::ScheduleInvalid);
        assert!(plan.last(p).contains("Sync error"));
        let retry = plan.alarm.unwrap();
        assert_eq!(plan.wake(retry, minute(163), false), Some(every(15)));
        plan.finish(retry, wall(164), &Phase::ScheduleInvalid);
        assert!(plan.next(p).contains("Paused"));
        assert!(plan.alarm.is_none());
        assert!(plan.configure(every(15), minute(170)));
        assert!(!plan.configure(every(15), minute(171)));
        assert_eq!(plan.alarm.unwrap().at, wall(185));
    }

    #[test]
    fn scheduled_reason_identifies_the_preferences_lock_and_keeps_the_next_run()
    -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = llmusage::AppPaths::with_root(home.path().to_owned())?;
        std::fs::write(
            home.path().join("desktop.json"),
            br#"{"schedule_minutes":15}"#,
        )?;
        let writer = std::fs::File::create(home.path().join(".desktop.json.lock"))?;
        writer.try_lock()?;
        let mut plan = State::default();
        plan.configure(every(15), minute(0));
        let alarm = plan.alarm.unwrap();
        let config = plan.wake(alarm, minute(15), false).unwrap();
        let life = crate::model::status::SyncLife::default();
        let events = life.scheduled(paths.into(), config).unwrap();
        let skipped = events.recv_blocking()?;
        life.shutdown()?;
        plan.finish(alarm, wall(15), &skipped);
        for english in [false, true] {
            let p = Preferences {
                english,
                ..Default::default()
            };
            let last = plan.last(p);
            assert!(
                last.contains(p.tr("偏好锁忙", "preferences lock busy")),
                "{last}"
            );
        }
        assert_eq!(plan.alarm.unwrap().at, wall(30));
        Ok(())
    }

    #[test]
    fn scheduled_reason_revocation_pauses_until_the_saved_schedule_is_read() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = std::sync::Arc::new(llmusage::AppPaths::with_root(home.path().to_owned())?);
        let file = home.path().join("desktop.json");
        std::fs::write(&file, br#"{"schedule_minutes":15,"schedule_ssh":true}"#)?;
        let mut plan = State::default();
        plan.configure(crate::prefs::load(&paths).schedule, minute(0));
        let alarm = plan.alarm.unwrap();
        std::fs::write(&file, br#"{"schedule_minutes":15}"#)?;
        let config = plan.wake(alarm, minute(15), false).unwrap();
        assert!(config.ssh);
        let queued = plan.alarm.unwrap();
        let life = crate::model::status::SyncLife::default();
        let events = life.scheduled(paths.clone(), config).unwrap();
        let changed = events.recv_blocking()?;
        life.shutdown()?;
        plan.finish(alarm, wall(15), &changed);
        for english in [false, true] {
            let p = Preferences {
                english,
                ..Default::default()
            };
            assert_eq!(plan.next(p), p.tr("已暂停", "Paused"));
            let last = plan.last(p);
            assert!(
                last.contains(p.tr("计划已在别处更改", "Schedule changed elsewhere")),
                "{last}"
            );
        }
        assert_eq!(plan.wake(queued, minute(30), false), None);
        let fresh = crate::prefs::load(&paths).schedule;
        assert!(plan.configure(fresh, minute(31)));
        let next = plan.alarm.unwrap();
        plan.finish(alarm, wall(32), &changed);
        assert_eq!(plan.wake(next, minute(46), false), Some(every(15)));
        Ok(())
    }
}
