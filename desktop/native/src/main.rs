#![windows_subsystem = "windows"]

mod calendar;
mod model;
mod overview;
mod platform;
mod prefs;
mod readings;
mod scope;
mod theme;
mod workbench;

use std::sync::Arc;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use llmusage::AppPaths;
use platform::Instance;
use prefs::{Edit, Preferences};
use workbench::{Report, Save, Workbench};

fn options(cx: &App) -> WindowOptions {
    let preferred = size(px(1280.), px(800.));
    let bounds = if let Some(display) = cx.primary_display() {
        let work = display.visible_bounds();
        Bounds::centered_at(
            work.center(),
            size(
                preferred.width.min(work.size.width),
                preferred.height.min(work.size.height),
            ),
        )
    } else {
        Bounds::centered(None, preferred, cx)
    };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // Let the native shell activate after GPUI attaches its UIA adapter.
        focus: false,
        window_min_size: Some(size(
            px(668.).min(bounds.size.width),
            px(480.).min(bounds.size.height),
        )),
        titlebar: Some(TitlebarOptions {
            title: Some("llmusage".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        app_id: Some("com.bahayonghang.llmusage".into()),
        ..Default::default()
    }
}

#[derive(Default)]
struct PreferenceWriter {
    pending: Vec<Edit>,
    read_only: bool,
    schedule_conflict: bool,
}

impl PreferenceWriter {
    fn pause_schedule(&mut self) -> Report {
        // 定时读取和保存都能发现冲突。后续重试其他偏好时不能带回旧授权。
        self.schedule_conflict = true;
        self.pending
            .retain(|edit| !matches!(edit, Edit::Schedule { .. }));
        Report::ScheduleConflict {
            unsaved: !self.pending.is_empty(),
        }
    }

    fn damaged(&mut self) -> Report {
        self.read_only = true;
        self.schedule_conflict = false;
        self.pending.clear();
        Report::Damaged
    }

    fn save(
        &mut self,
        paths: &AppPaths,
        prefs: Preferences,
        edits: Vec<Edit>,
        revision: u64,
    ) -> Report {
        for edit in edits {
            // 冲突通知到达窗口前可能还有旧计划排队；重新读取之前一律丢弃。
            if self.schedule_conflict && matches!(edit, Edit::Schedule { .. }) {
                continue;
            }
            if let Some(old) = self
                .pending
                .iter_mut()
                .find(|old| std::mem::discriminant(*old) == std::mem::discriminant(&edit))
            {
                match (old, edit) {
                    // 保存失败后继续编辑，保留首次修改前的磁盘基准。
                    (Edit::Schedule { value, .. }, Edit::Schedule { value: next, .. }) => {
                        *value = next;
                    }
                    (old, edit) => *old = edit,
                }
            } else {
                self.pending.push(edit);
            }
        }
        if self.pending.is_empty() {
            return if self.schedule_conflict {
                Report::ScheduleConflict { unsaved: false }
            } else {
                Report::Saved(revision)
            };
        }
        let mut result = prefs::update(paths, prefs, &self.pending);
        let conflict = result
            .as_ref()
            .is_err_and(|error| error.is::<prefs::ScheduleConflict>());
        if conflict {
            let report = self.pause_schedule();
            if self.pending.is_empty() {
                return report;
            }
            result = prefs::update(paths, prefs, &self.pending);
        }
        if result.is_ok() {
            self.pending.clear();
        } else if result.is_err_and(|error| error.is::<prefs::InvalidDocument>()) {
            return self.damaged();
        }
        let unsaved = !self.pending.is_empty();
        if conflict {
            Report::ScheduleConflict { unsaved }
        } else if unsaved {
            Report::Unsaved
        } else {
            Report::Saved(revision)
        }
    }

    fn reread(&mut self, paths: &AppPaths) -> Report {
        if self.read_only {
            let restored = prefs::load(paths);
            self.read_only = restored.prefs.damaged;
            return Report::Reloaded(Box::new(restored));
        }
        match prefs::try_load_schedule(paths) {
            Ok(Some(schedule)) => {
                self.schedule_conflict = false;
                Report::ScheduleReloaded(schedule)
            }
            Err(error) if error.is::<prefs::InvalidDocument>() => self.damaged(),
            // 共享占用或读取失败并不代表文件损坏，保留暂停状态和待保存的编辑。
            Ok(None) | Err(_) => Report::ScheduleConflict {
                unsaved: !self.pending.is_empty(),
            },
        }
    }
}

fn start() -> anyhow::Result<()> {
    let paths = Arc::new(AppPaths::discover()?);
    let Some(instance) = Instance::claim(&paths.root_dir)? else {
        return Ok(());
    };
    let initial = prefs::load(&paths);
    // Appearance-only changes must merge with the latest on-disk filters;
    // never drop an earlier scope update when a theme change follows it.
    let (save, changes) = async_channel::unbounded();
    let (report, results) = async_channel::unbounded();
    let flush = save.clone();
    let profile = paths.clone();
    let damaged = initial.prefs.damaged;
    let writer = std::thread::Builder::new().spawn(move || {
        let mut preferences = PreferenceWriter {
            read_only: damaged,
            ..Default::default()
        };
        while let Ok(next) = changes.recv_blocking() {
            let result = match next {
                Save::Preferences(..) | Save::ScheduleConflict if preferences.read_only => continue,
                Save::Preferences(prefs, edits, revision) => {
                    preferences.save(&profile, prefs, edits, revision)
                }
                Save::ScheduleConflict => preferences.pause_schedule(),
                Save::Reread if preferences.read_only || preferences.schedule_conflict => {
                    preferences.reread(&profile)
                }
                // 成功重读后，忽略窗口收到回执前重复排队的请求。
                Save::Reread => continue,
                Save::Csv { path, bytes, done } => {
                    let _ = done.try_send(platform::csv::persist(&path, &bytes).is_ok());
                    continue;
                }
            };
            let _ = report.try_send(result);
        }
    })?;
    let sync = workbench::status::SyncLife::default();
    let shutdown = sync.clone();
    gpui_platform::application().run(move |cx| {
        workbench::bind_keys(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = options(cx);
        let initial_size = platform::initial_size::InitialSize::prepare(&options);
        let opened = cx.open_window(options, move |window, cx| {
            drop(initial_size);
            if instance.attach(window).is_err() {
                startup_error();
                cx.quit();
            }
            cx.new(|cx| Workbench::new(paths, initial, save, results, sync, window, cx))
        });
        cx.spawn(async move |cx| {
            if opened.await.is_err() {
                startup_error();
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    flush.close();
    // Drain off the UI loop; always join both workers, even if one failed.
    let imported = shutdown.shutdown();
    writer
        .join()
        .map_err(|_| anyhow::anyhow!("File writer failed"))?;
    imported
}

fn startup_error() {
    use windows::{
        Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW},
        core::w,
    };
    unsafe {
        let _ = MessageBoxW(
            None,
            w!(
                "无法打开用量窗口。请检查本地目录和显示设备。\nCannot open the usage window. Check the local folder and display device."
            ),
            w!("llmusage"),
            MB_ICONERROR,
        );
    }
}

fn main() -> std::process::ExitCode {
    match start() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => {
            startup_error();
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::prefs::Schedule;

    #[test]
    fn stale_schedule_writer_discards_queued_grants_but_saves_other_edits() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        fs::write(&file, r#"{"schedule_minutes":15,"schedule_pricing":true}"#)?;
        let window = prefs::load(&paths);
        let mut writer = PreferenceWriter::default();
        fs::write(&file, r#"{"schedule_minutes":15}"#)?;
        let revoked = Schedule {
            minutes: Some(15),
            ..Schedule::default()
        };
        let first = Edit::Schedule {
            expected: window.schedule,
            value: revoked,
        };
        assert!(matches!(
            writer.save(&paths, window.prefs, vec![first, Edit::Locale(true)], 1),
            Report::ScheduleConflict { unsaved: false }
        ));
        // 第一笔恰巧与外部修改相同，也不能让已经排队的下一笔重新授权。
        let queued = Edit::Schedule {
            expected: revoked,
            value: window.schedule,
        };
        writer.save(&paths, window.prefs, vec![queued], 2);
        writer.save(&paths, window.prefs, vec![Edit::Refresh(60_000)], 2);
        let saved = prefs::load(&paths);
        assert_eq!(saved.schedule, revoked);
        assert!(saved.prefs.english);
        assert_eq!(saved.auto_refresh_ms, 60_000);
        let Report::ScheduleReloaded(expected) = writer.reread(&paths) else {
            panic!("expected to recover the saved schedule");
        };
        assert_eq!(expected, revoked);
        let retry = Edit::Schedule {
            expected,
            value: window.schedule,
        };
        assert!(matches!(
            writer.save(&paths, window.prefs, vec![retry], 3),
            Report::Saved(_)
        ));
        assert_eq!(prefs::load(&paths).schedule, window.schedule);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn schedule_writer_retries_locale_after_a_blocked_conflict_reload() -> anyhow::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        fs::write(&file, br#"{"schedule_minutes":15,"schedule_ssh":true}"#)?;
        let window = prefs::load(&paths);
        let mut writer = PreferenceWriter::default();
        fs::write(&file, br#"{"schedule_minutes":15}"#)?;
        let stale = Edit::Schedule {
            expected: window.schedule,
            value: Schedule {
                minutes: Some(30),
                ..window.schedule
            },
        };
        assert!(matches!(
            writer.save(&paths, window.prefs, vec![stale], 1),
            Report::ScheduleConflict { unsaved: false }
        ));

        let exclusive = fs::File::options().read(true).share_mode(0).open(&file)?;
        assert!(matches!(
            writer.save(&paths, window.prefs, vec![Edit::Locale(true)], 1),
            Report::Unsaved
        ));
        let blocked = writer.reread(&paths);
        drop(exclusive);

        let restored = writer.reread(&paths);
        assert!(matches!(
            writer.save(&paths, window.prefs, Vec::new(), 1),
            Report::Saved(_)
        ));
        let saved = prefs::load(&paths);
        assert!(saved.prefs.english);
        assert_eq!(
            saved.schedule,
            Schedule {
                minutes: Some(15),
                ..Schedule::default()
            }
        );
        assert!(matches!(
            blocked,
            Report::ScheduleConflict { unsaved: true }
        ));
        assert!(matches!(restored, Report::ScheduleReloaded(s) if s == saved.schedule));
        Ok(())
    }

    #[test]
    fn schedule_writer_drops_only_the_uncommitted_grant_on_tick_conflict() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        let mut writer = PreferenceWriter::default();
        let prefs = Preferences::default();
        let local = Schedule {
            minutes: Some(15),
            ..Schedule::default()
        };
        let grant = Edit::Schedule {
            expected: local,
            value: Schedule { ssh: true, ..local },
        };
        fs::create_dir(&file)?;
        assert!(matches!(
            writer.save(&paths, prefs, vec![grant, Edit::Locale(true)], 1),
            Report::Unsaved
        ));
        fs::remove_dir(&file)?;
        fs::write(&file, br#"{"schedule_minutes":15}"#)?;
        // 一旦运行中的任务确实报告冲突，重读后不能再提交排队的过期授权。
        assert!(matches!(
            writer.pause_schedule(),
            Report::ScheduleConflict { unsaved: true }
        ));
        assert!(matches!(writer.reread(&paths), Report::ScheduleReloaded(s) if s == local));
        assert!(matches!(
            writer.save(&paths, prefs, Vec::new(), 1),
            Report::Saved(_)
        ));
        let saved = prefs::load(&paths);
        assert_eq!(saved.schedule, local);
        assert!(saved.prefs.english);
        Ok(())
    }

    #[test]
    fn schedule_writer_discards_pending_grants_on_external_change() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        let mut writer = PreferenceWriter::default();
        let prefs = Preferences::default();
        let online = Schedule {
            minutes: Some(15),
            ssh: true,
            ..Schedule::default()
        };
        let edit = Edit::Schedule {
            expected: online,
            value: Schedule {
                minutes: Some(30),
                ..online
            },
        };
        fs::create_dir(&file)?;
        assert!(matches!(
            writer.save(&paths, prefs, vec![edit], 1),
            Report::Unsaved
        ));
        fs::remove_dir(&file)?;
        fs::write(&file, br#"{"schedule_minutes":15,"schedule_ssh":false}"#)?;
        // 重试前外部已撤销 SSH。后续偏好仍能写入，但不能恢复旧授权。
        assert!(matches!(
            writer.save(&paths, prefs, vec![Edit::Locale(true)], 1),
            Report::ScheduleConflict { unsaved: false }
        ));
        let saved = prefs::load(&paths);
        assert_eq!(saved.schedule.minutes, Some(15));
        assert!(!saved.schedule.ssh);
        assert!(
            matches!(writer.reread(&paths), Report::ScheduleReloaded(s) if s == saved.schedule)
        );
        assert!(saved.prefs.english);

        writer.pause_schedule();
        let invalid = br#"{"schedule_minutes":5}"#;
        fs::write(&file, invalid)?;
        assert!(matches!(writer.reread(&paths), Report::Damaged));
        assert_eq!(fs::read(&file)?, invalid);
        Ok(())
    }

    #[test]
    fn schedule_writer_retries_consecutive_edits_and_reopens_offline() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let paths = AppPaths::with_root(home.path().to_owned())?;
        let file = home.path().join("desktop.json");
        let mut writer = PreferenceWriter::default();
        let prefs = Preferences::default();
        let off = Schedule::default();
        let local = Schedule {
            minutes: Some(30),
            ..off
        };
        let online = Schedule {
            ssh: true,
            pricing: true,
            ..local
        };
        let edit = |expected, value| vec![Edit::Schedule { expected, value }];
        fs::create_dir(&file)?;
        assert!(matches!(
            writer.save(&paths, prefs, edit(off, local), 1),
            Report::Unsaved
        ));
        assert!(matches!(
            writer.save(&paths, prefs, edit(local, online), 2),
            Report::Unsaved
        ));
        fs::remove_dir(&file)?;
        assert!(matches!(
            writer.save(&paths, prefs, Vec::new(), 2),
            Report::Saved(_)
        ));
        assert_eq!(prefs::load(&paths).schedule, online);
        writer.save(&paths, prefs, edit(online, off), 3);
        assert_eq!(prefs::load(&paths).schedule, off);
        writer.save(&paths, prefs, edit(off, local), 4);
        assert_eq!(prefs::load(&paths).schedule, local);
        Ok(())
    }
}
