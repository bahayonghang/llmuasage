//! The application owns one opening task. A page timeout, automatic timer
//! or impatient Ctrl+R must never replace a writer that is still running.
use gpui::{Context, Div, div, prelude::*, rgb};

use super::{Chrome, Control, LoadError, Preferences, Workbench, filters, live_status};
use crate::model::startup::Progress;

pub(super) enum Startup {
    Waiting(Option<Progress>),
    Failed(Option<Progress>, LoadError),
    Ready,
}

impl Startup {
    pub(super) fn waiting(&self) -> bool {
        matches!(self, Self::Waiting(_))
    }

    pub(super) fn panel(&self, p: Preferences, chrome: Chrome) -> Option<Div> {
        let sky = chrome.sky;
        let Self::Waiting(progress) = self else {
            return None;
        };
        let status = match progress {
            None => p
                .tr("正在检查本地数据库…", "Checking the local database…")
                .to_owned(),
            Some(step) => {
                let action = if step.committed == 0 {
                    p.tr("正在初始化数据库", "Initializing database")
                } else if step.committed < step.target {
                    p.tr("正在升级数据库", "Upgrading database")
                } else {
                    p.tr("正在检查计价数据", "Checking pricing data")
                };
                let stage = match step.applying {
                    Some(version) => format!(" · v{version}"),
                    None => String::new(),
                };
                format!(
                    "{action}{stage} · {} v{} / v{}",
                    p.tr("已提交", "Committed"),
                    step.committed,
                    step.target
                )
            }
        };
        Some(
            div()
                .flex_1()
                .p(sky.metrics.gap(20.))
                .bg(chrome.content)
                .border_t_1()
                .border_color(rgb(sky.divider))
                .child(live_status("database-startup", status))
                .child(
                    div()
                        .mt(sky.metrics.gap(8.))
                        .text_color(rgb(sky.secondary))
                        .child(p.tr(
                            "准备完成后将自动读取总览。",
                            "Overview loads automatically when setup finishes.",
                        )),
                ),
        )
    }
}

impl Workbench {
    // A failed setup still owns the window. No ordinary page command may
    // re-enter migration with its shorter read budget and no progress sink.
    pub(super) fn setup_failure(&self, chrome: Chrome, cx: &Context<Self>) -> Option<Div> {
        let sky = chrome.sky;
        let Startup::Failed(step, error) = &self.startup else {
            return None;
        };
        let p = self.prefs;
        let failure = p.tr("数据库准备失败", "Database setup failed");
        let status = match step {
            None => failure.to_owned(),
            Some(step) => format!(
                "{failure} · {} v{} / v{}",
                p.tr("最后提交", "Last committed"),
                step.committed,
                step.target,
            ),
        };
        let detail = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .role(gpui::Role::Label)
                .aria_value(text)
                .text_color(rgb(sky.secondary))
                .child(text)
        };
        let retry = filters::action(
            "retry-setup",
            p.tr("重试数据库准备", "Retry database setup"),
            1,
            false,
            sky,
        )
        .track_focus(&self.focus[Control::Refresh as usize])
        .accessibility_id("retry-setup")
        .aria_keyshortcuts("Control+R")
        .aria_description("Control+R")
        .on_click(cx.listener(|view, _, window, cx| {
            view.activate(Control::Refresh, window, cx);
        }));
        Some(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_start()
                .gap(sky.metrics.gap(12.))
                .p(sky.metrics.gap(20.))
                .bg(chrome.content)
                .border_t_1()
                .border_color(rgb(sky.divider))
                .child(live_status("database-startup", status))
                .child(detail("database-startup-reason", error.message(p)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(sky.metrics.gap(12.))
                        .child(retry)
                        .child(detail("retry-setup-shortcut", "Ctrl+R")),
                ),
        )
    }

    pub(super) fn prepare_profile(&mut self, cx: &mut Context<Self>) {
        if self.startup.waiting() {
            return;
        }
        self.timer = None;
        self.startup = Startup::Waiting(None);
        let reader = self.reader.clone();
        let paths = self.paths.clone();
        let (send, progress) = async_channel::unbounded();
        let read = cx.background_spawn(async move {
            reader.startup(&paths, |step| {
                let _ = send.try_send(step);
            })
        });
        cx.spawn(async move |this, cx| {
            let mut last = None;
            while let Ok(mut step) = progress.recv().await {
                // Do not request one frame per completed migration on a fast disk.
                while let Ok(newer) = progress.try_recv() {
                    step = newer;
                }
                last = Some(step);
                if this
                    .update(cx, |view, cx| {
                        view.startup = Startup::Waiting(last);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                if let Err(error) = result {
                    view.startup = Startup::Failed(last, error);
                    cx.notify();
                } else {
                    view.startup = Startup::Ready;
                    view.load(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }
}
