#![windows_subsystem = "windows"]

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
use workbench::{Save, Workbench};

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
        let mut pending: Vec<prefs::Edit> = Vec::new();
        let mut read_only = damaged;
        while let Ok(next) = changes.recv_blocking() {
            let result = match next {
                Save::Preferences(prefs, edits) => {
                    if read_only {
                        continue;
                    }
                    for edit in edits {
                        pending.retain(|old| {
                            std::mem::discriminant(old) != std::mem::discriminant(&edit)
                        });
                        pending.push(edit);
                    }
                    match prefs::update(&profile, prefs, &pending) {
                        Ok(()) => {
                            pending.clear();
                            workbench::Report::Saved
                        }
                        Err(error) if error.is::<prefs::InvalidDocument>() => {
                            read_only = true;
                            pending.clear();
                            workbench::Report::Damaged
                        }
                        Err(_) => workbench::Report::Unsaved,
                    }
                }
                Save::Reread => {
                    let restored = prefs::load(&profile);
                    read_only = restored.prefs.damaged;
                    workbench::Report::Reloaded(Box::new(restored))
                }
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
