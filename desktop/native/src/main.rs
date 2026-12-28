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
    let (report, results) = async_channel::bounded(1);
    let flush = save.clone();
    let profile = paths.clone();
    let writer = std::thread::Builder::new().spawn(move || {
        while let Ok(next) = changes.recv_blocking() {
            let result = match next {
                Save::Appearance(prefs) => prefs::save_appearance(&profile, prefs),
                Save::Profile(snapshot) => prefs::save(&profile, *snapshot),
                Save::Csv { path, bytes, done } => {
                    let _ = done.try_send(platform::csv::persist(&path, &bytes).is_ok());
                    continue;
                }
            };
            let _ = report.force_send(result.is_ok());
        }
    })?;
    let sync = workbench::status::SyncLife::default();
    let shutdown = sync.clone();
    gpui_platform::application().run(move |cx| {
        workbench::bind_keys(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let opened = cx.open_window(options(cx), move |window, cx| {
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
