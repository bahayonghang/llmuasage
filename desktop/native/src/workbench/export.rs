use std::sync::Arc;

use gpui::{AppContext, Context, Div, Role, Window, div, prelude::*};

use super::{Cancel, Chrome, LoadError, Page, Preferences, Save, Workbench, icon::Icon};
use crate::platform::csv::Owner;

#[derive(Default)]
pub(super) struct Export {
    pending: Option<Arc<Cancel>>,
    task: Option<gpui::Task<()>>,
    notice: Option<Notice>,
}

#[derive(Clone, Copy)]
enum Notice {
    Reading,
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
    pub(super) fn clear(&mut self) {
        if let Some(request) = self.pending.take() {
            request.cancel();
        }
        self.task = None;
        self.notice = None;
    }

    fn current(&self, request: &Arc<Cancel>) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, request))
    }
}

impl Workbench {
    pub(super) fn can_export(&self) -> bool {
        self.export.pending.is_none()
            && self.editor.is_none()
            && matches!(self.page, Page::Overview | Page::Records | Page::Sessions)
    }

    pub(super) fn export_button(
        &self,
        chrome: Chrome,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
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
        chrome
            .button("export", label, Icon::Export, false)
            .tab_index(super::Slot::Export.order())
            .on_click(cx.listener(|view, _, window, cx| view.start_export(window, cx)))
    }

    pub(super) fn export_notice(&self) -> Option<Div> {
        let label = self.export.notice?.message(self.prefs);
        Some(
            div().flex_shrink_0().child(
                div()
                    .id("csv-status")
                    .role(Role::Status)
                    .aria_label(label)
                    .child(label),
            ),
        )
    }

    fn finish_export(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.export.pending = None;
        self.export.notice = Some(notice);
        cx.notify();
    }

    fn start_export(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.can_export() {
            return;
        }
        let Some(owner) = Owner::for_window(window) else {
            return self.finish_export(Notice::Dialog, cx);
        };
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
            let data = read.await;
            let Ok(Some((bytes, dialog))) = this.update(cx, |view, cx| {
                if !view.export.current(&request) {
                    return None;
                }
                match data {
                    Err(error) => view.finish_export(Notice::Read(error), cx),
                    Ok(bytes) => match owner.prompt() {
                        Ok(dialog) => return Some((bytes, dialog)),
                        Err(_) => view.finish_export(Notice::Dialog, cx),
                    },
                }
                None
            }) else {
                return;
            };
            let chosen = dialog.recv().await;
            let Ok(Some(written)) = this.update(cx, |view, cx| {
                if !view.export.current(&request) {
                    return None;
                }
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
                if view.export.current(&request) {
                    view.finish_export(if saved { Notice::Saved } else { Notice::Write }, cx);
                }
            });
        }));
    }
}
