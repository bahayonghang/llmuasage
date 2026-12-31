use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext, Context, Div, FocusHandle, WeakFocusHandle, Window, div,
    prelude::*, px, rgb,
};

use super::controls::{Reveal, TabStop, Unavailable};
use super::{Cancel, Chrome, LoadError, Page, Preferences, Save, Workbench, icon::Icon};
use crate::{
    model::export::CsvReport,
    platform::csv::Owner,
    readings::{cost, grouped},
    theme::Sky,
};

#[derive(Default)]
pub(super) struct Export {
    pending: Option<Arc<Cancel>>,
    task: Option<gpui::Task<()>>,
    notice: Option<Notice>,
    report: Option<CsvReport>,
    save: TabStop,
    cancel: TabStop,
}

#[derive(Clone, Copy)]
enum Notice {
    Reading,
    Review,
    Writing,
    Saved,
    Cancelled,
    Read(LoadError),
    Dialog,
    Write,
}

impl Notice {
    fn message(self, p: Preferences) -> &'static str {
        match self {
            Self::Reading => p.tr("正在准备 CSV…", "Preparing CSV…"),
            Self::Review => p.tr("CSV · 全部已应用范围", "CSV · Entire applied scope"),
            Self::Writing => p.tr("正在保存 CSV…", "Saving CSV…"),
            Self::Saved => p.tr("CSV 已保存", "CSV saved"),
            Self::Cancelled => p.tr("已取消导出", "Export cancelled"),
            Self::Read(error) => error.message(p),
            Self::Dialog => p.tr("无法打开另存为窗口。", "Could not open Save As."),
            Self::Write => p.tr(
                "无法保存 CSV，请检查权限或另选位置。",
                "Could not save CSV. Check permissions or choose another location.",
            ),
        }
    }
}

impl Export {
    pub(super) fn previewing(&self) -> bool {
        matches!(self.notice, Some(Notice::Reading | Notice::Review))
    }

    pub(super) fn clear(&mut self) {
        if let Some(request) = self.pending.take() {
            request.cancel();
        }
        self.report = None;
        self.task = None;
        self.notice = None;
    }

    pub(super) fn preview(&self) -> Option<&CsvReport> {
        self.report.as_ref()
    }

    fn finish(&mut self, notice: Notice) {
        self.pending = None;
        self.report = None;
        self.notice = Some(notice);
    }

    fn receive_write(&mut self, request: &Arc<Cancel>, saved: bool) -> bool {
        if !self.current(request) {
            return false;
        }
        self.finish(if saved { Notice::Saved } else { Notice::Write });
        true
    }

    fn current(&self, request: &Arc<Cancel>) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, request))
    }
}

impl Workbench {
    pub(super) fn can_export(&self) -> bool {
        self.editor.is_none()
            && matches!(self.page, Page::Overview | Page::Records | Page::Sessions)
    }

    fn preview_has_focus(&self, window: &Window) -> bool {
        self.export.save.is_focused(window)
            || self.export.cancel.is_focused(window)
            || (self.page == Page::Overview && self.scope_focus.is_focused(window))
    }

    // A read can finish on a background task without an active Window borrow.
    // Reconcile focus before the next frame unmounts the temporary tab stops.
    pub(super) fn recover_preview_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_none()
            && self.can_export()
            && !self.export.previewing()
            && self.preview_has_focus(window)
        {
            window.focus(&self.export_focus, cx);
        }
    }

    // A panel replaces the preview. Its persistent tab stops can still upgrade
    // from a weak handle, but only the original command will be mounted on return.
    pub(super) fn panel_invoker(
        &self,
        window: &Window,
        fallback: &FocusHandle,
        cx: &App,
    ) -> WeakFocusHandle {
        if self.preview_has_focus(window) {
            self.export_focus.downgrade()
        } else {
            window.focused(cx).as_ref().unwrap_or(fallback).downgrade()
        }
    }

    pub(super) fn export_button(&self, chrome: Chrome, cx: &Context<Self>) -> AnyElement {
        let p = self.prefs;
        let retry = matches!(
            self.export.notice,
            Some(Notice::Read(_) | Notice::Dialog | Notice::Write)
        );
        let label = if retry {
            p.tr("重试导出", "Retry export")
        } else {
            p.tr("导出 CSV", "Export CSV")
        };
        let pending = self.export.pending.is_some();
        let button = if pending {
            chrome
                .button_frame("export", label, Icon::Export, false)
                // 保留已有焦点，只阻止 GPUI 在鼠标按下的冒泡阶段自动移焦。
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
                .text_color(rgb(chrome.secondary))
                .cursor_not_allowed()
        } else {
            chrome.button("export", label, Icon::Export, false)
        }
        .aria_value(p.tr(
            "保存前核对全部已应用范围和计价覆盖。",
            "Review the applied scope and price coverage before saving.",
        ))
        .track_focus(&self.export_focus);
        if pending {
            Unavailable(button, self.export.report.is_none()).into_any_element()
        } else {
            button
                .on_click(cx.listener(|view, _, window, cx| {
                    window.focus(&view.export_focus, cx);
                    view.start_export(cx);
                }))
                .into_any_element()
        }
    }

    pub(super) fn cancel_export(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.export.previewing() {
            return false;
        }
        self.export.clear();
        self.finish_export(Notice::Cancelled, cx);
        window.focus(&self.export_focus, cx);
        true
    }

    pub(super) fn export_notice(&self, sky: Sky, cx: &Context<Self>) -> Option<Div> {
        let p = self.prefs;
        let notice = self.export.notice?;
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(sky.metrics.gap(8.))
            .child(
                super::live_status("csv-status", notice.message(p)).accessibility_id("csv-status"),
            );
        if !self.export.previewing() {
            return Some(panel);
        }
        let order = super::filters::scope_order() + 1;
        let mut actions = div().flex().flex_wrap().gap(px(8.));
        if let Some(report) = &self.export.report {
            let amount = cost(report.cost, report.priced, report.events, p.english);
            let coverage = format!(
                "{} {} · {amount} · {} {}/{}",
                grouped(report.tokens),
                p.unit(report.tokens, "Token", "token", "tokens"),
                p.tr("已计价", "Priced"),
                grouped(report.priced),
                grouped(report.events)
            );
            panel = panel.child(super::live_status("csv-coverage", coverage)
                    .accessibility_id("csv-coverage").font_family(sky.numbers))
                .child(p.tr("六段报表包含所有分页，不受临时钻取或会话详情影响。",
                    "All six sections use the full range, regardless of page, drill-down or open session."));
            if report.priced == 0 {
                panel = panel.child(p.tr(
                    "未计价的汇总费用在 CSV 中记为 0。",
                    "The CSV encodes an unpriced summary cost as 0.",
                ));
            }
            if report.tokens > 9_007_199_254_740_991 {
                panel = panel.child(p.tr(
                    "CSV 沿用浏览器数值精度，大整数可能舍入。",
                    "CSV uses browser number precision. Large integers may be rounded.",
                ));
            }
            actions = actions.child(
                super::filters::action("csv-save", p.tr("另存为…", "Save As…"), order, false, sky)
                    .accessibility_id("csv-save")
                    .track_focus(self.export.save.handle(order, cx))
                    .on_click(cx.listener(|view, _, window, cx| view.choose_export(window, cx))),
            );
        }
        actions = actions.child(
            super::filters::action("csv-cancel", p.tr("取消", "Cancel"), order + 1, false, sky)
                .accessibility_id("csv-cancel")
                .track_focus(self.export.cancel.handle(order + 1, cx))
                .on_click(cx.listener(|view, _, window, cx| {
                    view.cancel_export(window, cx);
                })),
        );
        let focus = if self
            .reveal
            .targets(self.export.cancel.handle(order + 1, cx))
        {
            Some(usize::from(self.export.report.is_some()))
        } else if self.reveal.targets(self.export.save.handle(order, cx)) {
            Some(0)
        } else {
            None
        };
        let actions = Reveal::child(actions, focus, &self.sheet_scroll);
        Some(
            panel
                .bg(rgb(sky.rail))
                .rounded(px(8.))
                .p(sky.metrics.gap(12.))
                .child(actions),
        )
    }

    fn finish_export(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.export.finish(notice);
        cx.notify();
    }

    fn start_export(&mut self, cx: &mut Context<Self>) {
        if !self.can_export() || self.export.pending.is_some() {
            return;
        }
        self.sheet_scroll.set_offset(Default::default());
        let request = Arc::new(Cancel::default());
        self.export.pending = Some(request.clone());
        self.export.notice = Some(Notice::Reading);
        cx.notify();
        // Never take a temporary record drill, session member, or page cursor.
        let (reader, paths) = (self.reader.clone(), self.paths.clone());
        let (scope, cutoff, sort, english) = (
            self.scope.clone(),
            self.cutoff,
            self.sessions.sort,
            self.prefs.english,
        );
        let cancel = request.clone();
        let read = cx.background_spawn(async move {
            reader.export_csv(&paths, &scope, cutoff, sort, english, &cancel)
        });
        self.export.task = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                if !view.export.current(&request) {
                    return;
                }
                match result {
                    Err(error) => view.finish_export(Notice::Read(error), cx),
                    Ok(report) => {
                        view.export.report = Some(report);
                        view.export.notice = Some(Notice::Review);
                        cx.notify();
                    }
                }
            });
        }));
    }

    fn choose_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(request), Some(report)) =
            (self.export.pending.clone(), self.export.report.take())
        else {
            return;
        };
        window.focus(&self.export_focus, cx);
        let Some(dialog) = Owner::for_window(window).and_then(|owner| owner.prompt().ok()) else {
            return self.finish_export(Notice::Dialog, cx);
        };
        self.export.notice = Some(Notice::Reading);
        cx.notify();
        let (reader, paths) = (self.reader.clone(), self.paths.clone());
        self.export.task = Some(cx.spawn(async move |this, cx| {
            let chosen = dialog.recv().await;
            // A separate process can replace the database while Save As is
            // open. Revalidate away from the UI thread before handing off.
            let validation = if matches!(chosen, Ok(Ok(Some(_)))) {
                let revision = report.revision;
                Some(
                    cx.background_spawn(async move {
                        reader.current_revision(&paths).and_then(|now| {
                            (now == revision).then_some(()).ok_or(LoadError::Changed)
                        })
                    })
                    .await,
                )
            } else {
                None
            };
            let Ok(Some(written)) = this.update(cx, |view, cx| {
                if !view.export.current(&request) {
                    return None;
                }
                if let Some(Err(error)) = validation {
                    view.finish_export(Notice::Read(error), cx);
                    return None;
                }
                let bytes = report.bytes;
                let notice = match chosen {
                    Ok(Ok(Some(path))) => {
                        let (done, written) = async_channel::bounded(1);
                        if view.save.try_send(Save::Csv { path, bytes, done }).is_ok() {
                            view.export.notice = Some(Notice::Writing);
                            cx.notify();
                            return Some(written);
                        }
                        Notice::Write
                    }
                    Ok(Ok(None)) => Notice::Cancelled,
                    _ => Notice::Dialog,
                };
                view.finish_export(notice, cx);
                None
            }) else {
                return;
            };
            let saved = matches!(written.recv().await, Ok(true));
            let _ = this.update(cx, |view, cx| {
                if view.export.receive_write(&request, saved) {
                    cx.notify();
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delayed_write_receipt_never_settles_a_later_selection() {
        for success in [true, false] {
            let old = Arc::new(Cancel::default());
            let mut export = Export {
                pending: Some(old.clone()),
                notice: Some(Notice::Writing),
                ..Export::default()
            };
            // Changing the selection after handoff leaves the original writer running.
            export.clear();
            assert!(!export.receive_write(&old, success));
            assert!(export.notice.is_none());

            let new = Arc::new(Cancel::default());
            export.pending = Some(new.clone());
            export.notice = Some(Notice::Writing);
            assert!(!export.receive_write(&old, success));
            assert!(export.current(&new));
            assert!(matches!(export.notice, Some(Notice::Writing)));
            assert!(export.receive_write(&new, !success));
            assert!(export.pending.is_none());
            assert!(!export.receive_write(&old, success));
            assert!(matches!(
                (success, export.notice),
                (true, Some(Notice::Write)) | (false, Some(Notice::Saved))
            ));
        }
    }
}
