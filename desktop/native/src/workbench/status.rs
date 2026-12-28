mod details;

use std::cell::OnceCell;

use chrono::{DateTime, Utc};
use gpui::{
    AnyElement, Context, Div, FocusHandle, FontWeight, Role, ScrollHandle, Window, div, prelude::*,
    px, rgb, text,
};

pub(crate) use crate::model::status::SyncLife;
use crate::{
    model::{
        Cancel, LoadError,
        status::{Phase, Report, Section, import_options},
    },
    prefs::Preferences,
    scope::Scope,
    theme::Sky,
};

use super::{Chrome, Load, Page, Workbench, icon::Icon};

pub(super) struct State {
    sync: SyncLife,
    phase: Phase,
    import: Option<llmusage::SyncOptions>,
    toolbar_focus: OnceCell<FocusHandle>,
    center_focus: OnceCell<FocusHandle>,
    scope: Option<(Scope, DateTime<Utc>)>,
    section: Section,
    page: usize,
    generation: u64,
    pending: Option<Cancel>,
    report: Option<Report>,
    error: Option<LoadError>,
    scroll: ScrollHandle,
}

impl State {
    pub(super) fn revision(&self) -> Option<String> {
        self.report.as_ref()?.revision.clone()
    }

    pub(super) fn new(sync: SyncLife) -> Self {
        Self {
            sync,
            phase: Phase::Idle,
            import: None,
            toolbar_focus: OnceCell::new(),
            center_focus: OnceCell::new(),
            scope: None,
            section: Section::Sync,
            page: 0,
            generation: 0,
            pending: None,
            report: None,
            error: None,
            scroll: ScrollHandle::new(),
        }
    }

    fn invalidate(&mut self) {
        if let Some(cancel) = self.pending.take() {
            cancel.cancel();
        }
        self.generation += 1;
    }

    fn select(&mut self, section: Section, page: usize) {
        self.section = section;
        self.page = page;
        self.report = None;
        self.error = None;
        self.scroll.set_offset(Default::default());
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.invalidate();
    }
}

impl Phase {
    fn progress(&self, p: Preferences) -> (&'static str, Icon) {
        match self {
            Phase::Idle => (p.tr("同步空闲", "Sync idle"), Icon::Idle),
            Phase::Waiting(_) => (p.tr("等待同步", "Sync waiting"), Icon::Waiting),
            Phase::Cancelling => (p.tr("正在取消同步", "Sync stopping"), Icon::Stopping),
            Phase::Completed { .. } => (p.tr("同步完成", "Sync complete"), Icon::Done),
            Phase::Failed(_) => (p.tr("同步出错", "Sync error"), Icon::Warning),
            Phase::Cancelled => (p.tr("同步已取消", "Sync cancelled"), Icon::Close),
            _ => (p.tr("正在同步", "Sync running"), Icon::Sync),
        }
    }

    fn active(&self) -> bool {
        !matches!(self, Self::Idle) && !self.terminal()
    }

    fn label(&self, p: Preferences) -> String {
        let tr = |zh, en| p.tr(zh, en);
        match self {
            Self::Idle => tr("空闲", "Idle").into(),
            Self::Starting => tr("正在启动同步…", "Starting sync…").into(),
            Self::Waiting(Some(owner)) => format!("{} · {owner}", tr("工作锁已占用，正在等待", "Waiting for worker lock")),
            Self::Waiting(None) => tr("正在等待工作锁…", "Waiting for worker lock…").into(),
            Self::Acquired => tr("已取得工作锁，正在同步…", "Worker lock acquired · Syncing…").into(),
            Self::Source { source, files } => format!("{} · {} · {files} {}", tr("正在同步", "Syncing"), source.as_str(), tr("个文件", "files")),
            Self::Progress { source, files, imported } => format!("{} · {} · {} {files} · {} {imported}", tr("正在同步", "Syncing"), source.as_str(), tr("已扫描", "Scanned"), tr("已导入", "Imported")),
            Self::Remote => tr("正在导入远程主机…", "Importing remote usage…").into(),
            Self::Cancelling => tr("正在取消，等待已启动的读取结束…", "Cancelling · Waiting for readers to stop…").into(),
            Self::Completed { seen, inserted, stored } => format!("{} · {} {seen} · {} {inserted} · {} {stored}", tr("同步完成", "Sync complete"), tr("发现", "Seen"), tr("新增", "Added"), tr("已存", "Stored")),
            Self::Cancelled => tr("同步已取消，已提交记录保留。", "Sync cancelled. Committed records were kept.").into(),
            Self::Failed(LoadError::Failed) => tr("同步失败。请检查来源状态、诊断和目录权限后重试。", "Sync failed. Check source status, diagnostics and folder permissions before retrying.").into(),
            Self::Failed(error) => format!("{} · {}", tr("同步失败", "Sync failed"), error.message(p)),
        }
    }
}

impl Workbench {
    pub(super) fn syncing(&self) -> bool {
        self.status.phase.active()
    }

    pub(super) fn stop_sync(&mut self) {
        self.status.sync.cancel();
    }

    // Project the same phase that drives the status center, including
    // updates received after the user leaves that page. Never start a job here.
    pub(super) fn progress(&self) -> (&'static str, Icon) {
        self.status.phase.progress(self.prefs)
    }

    pub(super) fn sync_button(
        &self,
        chrome: Chrome,
        folded: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.import_button(false, folded, chrome, cx)
    }

    pub(super) fn sync_focused(&self, window: &Window) -> bool {
        self.status
            .toolbar_focus
            .get()
            .is_some_and(|focus| focus.is_focused(window))
    }

    pub(super) fn sync_label(&self) -> &'static str {
        self.import_label(false)
    }

    fn import_label(&self, center: bool) -> &'static str {
        let p = self.prefs;
        match self.status.phase {
            Phase::Cancelling => p.tr("取消中", "Stopping"),
            _ if self.syncing() && center => p.tr("取消同步", "Cancel sync"),
            _ if self.syncing() => p.tr("取消", "Cancel"),
            _ if center => p.tr("立即同步", "Sync now"),
            Phase::Failed(_) => p.tr("重试同步", "Retry sync"),
            Phase::Cancelled => p.tr("继续同步", "Resume"),
            Phase::Completed { .. } => p.tr("再次同步", "Sync again"),
            _ => p.tr("同步", "Sync"),
        }
    }

    fn import_button(
        &self,
        center: bool,
        folded: bool,
        chrome: Chrome,
        cx: &Context<Self>,
    ) -> AnyElement {
        let sky = chrome.sky;
        let cancel = self.syncing();
        let label = self.import_label(center);
        let (id, order, focus) = if center {
            ("sync-center-action", 40, &self.status.center_focus)
        } else {
            (
                "toolbar-sync",
                super::Slot::Sync.order(),
                &self.status.toolbar_focus,
            )
        };
        // Reuse the same focus handle as the action changes from Start to
        // Cancel. Only the initiating click focuses it, never a worker update.
        let focus = focus
            .get_or_init(|| cx.focus_handle().tab_index(order).tab_stop(true))
            .clone();
        chrome
            .button(
                id,
                label,
                if cancel { Icon::Close } else { Icon::Sync },
                folded,
            )
            .track_focus(&focus)
            .when(!center && !folded, |row| row.justify_start().px(px(12.)))
            .when(folded, |button| {
                button.on_hover(cx.listener(|view, hovered, _, cx| {
                    view.set_hint(super::Slot::Sync, *hovered, cx)
                }))
            })
            .when(center, |button| {
                button.bg(rgb(sky.input_wash)).text_color(rgb(sky.input))
            })
            .on_click(cx.listener(move |view, _, window, cx| {
                window.focus(&focus, cx);
                if cancel != view.status.phase.active() || view.status.phase == Phase::Cancelling {
                    return;
                }
                if cancel {
                    view.status.phase = Phase::Cancelling;
                    view.status.sync.cancel();
                    cx.notify();
                } else {
                    view.start_import(cx);
                }
            }))
            .into_any_element()
    }

    fn start_import(&mut self, cx: &mut Context<Self>) {
        let options = import_options(&self.scope);
        let result = self
            .status
            .sync
            .start(&self.reader, self.paths.clone(), options.clone());
        self.status.import = Some(options);
        let events = match result {
            Ok(events) => events,
            Err(error) => {
                self.status.phase = Phase::Failed(error);
                self.show_page(Load::Sync, cx);
                cx.notify();
                return;
            }
        };
        self.status.phase = Phase::Starting;
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                let phase = events
                    .recv()
                    .await
                    .unwrap_or(Phase::Failed(LoadError::Failed));
                let terminal = phase.terminal();
                if this
                    .update(cx, |view, cx| {
                        let current = &mut view.status.phase;
                        if !terminal && *current == Phase::Cancelling {
                            return;
                        }
                        *current = phase;
                        if terminal {
                            view.show_page(Load::Sync, cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                    || terminal
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn leave_status(&mut self) {
        self.status.invalidate();
        self.status.report = None;
        self.status.error = None;
        // Navigation cancels reads only. Import belongs to the whole window.
    }

    pub(super) fn load_status(&mut self, manual: bool, cx: &mut Context<Self>) {
        let state = &mut self.status;
        state.invalidate();
        if state
            .scope
            .as_ref()
            .is_none_or(|(scope, cutoff)| scope != &self.scope || *cutoff != self.cutoff)
        {
            state.select(state.section, 0);
            state.scope = Some((self.scope.clone(), self.cutoff));
        } else if manual {
            state.error = None;
        }
        let (generation, section, page) = (state.generation, state.section, state.page);
        let cancel = Cancel::default();
        state.pending = Some(cancel.clone());
        let reader = self.reader.clone();
        let paths = self.paths.clone();
        let scope = self.scope.clone();
        let cutoff = self.cutoff;
        let task = cx.background_spawn(async move {
            reader.status(&paths, &scope, cutoff, section, page, &cancel)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                let state = &mut view.status;
                if view.page != Page::Status || state.generation != generation {
                    return;
                }
                state.pending = None;
                match result {
                    Ok(report) => {
                        state.page = report.page;
                        state.error = None;
                        state.report = Some(report);
                    }
                    Err(error) => state.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_section(&mut self, section: Section, page: usize, cx: &mut Context<Self>) {
        self.status.select(section, page);
        self.load_status(false, cx);
    }

    pub(super) fn render_status(
        &mut self,
        sky: Sky,
        compact: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = &self.status;
        let p = self.prefs;
        let nav = div()
            .id("status-sections")
            .role(Role::TabList)
            .aria_label(p.tr("运行状态", "Status"))
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .gap(px(4.))
            .children(
                [
                    (Section::Sync, p.tr("同步中心", "Sync center")),
                    (Section::Diagnostics, p.tr("诊断", "Diagnostics")),
                    (Section::Trends, p.tr("趋势", "Trends")),
                    (Section::Models, p.tr("模型", "Models")),
                    (Section::Sources, p.tr("来源", "Sources")),
                    (Section::Hosts, p.tr("主机", "Hosts")),
                    (Section::Projects, p.tr("项目", "Projects")),
                    (Section::Costs, p.tr("费用明细", "Cost details")),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (section, name))| {
                    self.actions
                        .button(
                            cx,
                            ("status-section", i),
                            name,
                            30 + i as isize,
                            state.section == section,
                            sky,
                        )
                        .role(Role::Tab)
                        .aria_selected(state.section == section)
                        .on_click(
                            cx.listener(move |view, _, _, cx| view.choose_section(section, 0, cx)),
                        )
                }),
            );
        let mut content = div().flex().flex_col().gap(px(16.)).pb(px(24.));
        if state.section == Section::Sync || !matches!(state.phase, Phase::Idle) {
            let label = state.phase.label(p);
            let mut line = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .id("sync-progress")
                        .role(Role::Status)
                        .aria_label(label.clone())
                        .flex_1()
                        .min_w_0()
                        .text_size(crate::theme::type_size(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(text!(label)),
                );
            if state.section == Section::Sync {
                line = line.child(self.import_button(true, false, sky.chrome(false), cx));
            }
            content = content.child(line);
        }
        if state.section == Section::Sync {
            content = content.child(self.import_scope(sky));
        }
        if state.pending.is_some() {
            content = content.child(text!(if state.report.is_some() {
                p.tr(
                    "正在更新，暂时显示上次结果…",
                    "Updating · Showing previous results…",
                )
            } else {
                p.tr("正在读取…", "Loading…")
            }));
        } else if let Some(error) = state.error {
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(text!(error.message(p)))
                            .when(state.report.is_some(), |el| {
                                el.child(text!(p.tr("显示上次结果。", "Showing stale results.")))
                            }),
                    )
                    .child(
                        self.actions
                            .button(cx, "status-retry", p.tr("重试", "Retry"), 41, false, sky)
                            .on_click(cx.listener(|view, _, _, cx| view.load_status(true, cx))),
                    ),
            );
        }
        if let Some(report) = &state.report {
            content = content.child(self.status_detail(report, sky, compact, cx));
        }
        let scroll = state.scroll.clone();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(nav)
            .child(
                div()
                    .id("status-data")
                    .track_focus(&self.actions.focus("status-data", 39, cx))
                    .role(Role::Region)
                    .aria_label(p.tr("状态明细", "Status details"))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .focus(move |s| s.border_color(rgb(sky.focus)))
                    .on_key_down(move |event, window, cx| {
                        let mut offset = scroll.offset();
                        match event.keystroke.key.as_str() {
                            "up" => offset.y += px(48.),
                            "down" => offset.y -= px(48.),
                            "pageup" => offset.y += px(192.),
                            "pagedown" => offset.y -= px(192.),
                            "home" => offset.y = px(0.),
                            "end" => offset.y = -scroll.max_offset().y,
                            _ => return,
                        }
                        scroll.set_offset(offset);
                        window.refresh();
                        cx.stop_propagation();
                    })
                    .child(content),
            )
            .into_any_element()
    }

    fn import_scope(&self, sky: Sky) -> Div {
        let p = self.prefs;
        let describe = |options: &llmusage::SyncOptions| {
            let source = options
                .source
                .as_deref()
                .unwrap_or(p.tr("全部来源", "All sources"));
            let range = match options.recent_days {
                Some(1) => p.tr("最近 1 天", "Last day"),
                Some(7) => p.tr("最近 7 天", "Last 7 days"),
                Some(30) => p.tr("最近 30 天", "Last 30 days"),
                _ => p.tr("不限天数", "All dates"),
            };
            format!("{source} · {range}")
        };
        let selected = import_options(&self.scope);
        let current = self.status.import.as_ref().filter(|options| {
            self.status.phase.active()
                || options.source != selected.source
                || options.recent_days != selected.recent_days
        });
        div().flex().flex_col().gap(px(4.))
            .when_some(current, |el, options| {
                let title = if self.status.phase.active() { p.tr("本次导入", "Importing") } else { p.tr("上次导入", "Previous import") };
                el.child(text!(format!("{title} · {}", describe(options))))
            })
            .when(!self.status.phase.active(), |el| el.child(text!(format!("{} · {}", p.tr("导入范围", "Import scope"), describe(&selected)))))
            .child(div().text_color(rgb(sky.secondary)).child(text!(p.tr(
                "同步只按来源和预设天数导入，不受模型、项目、主机或自定义日期限制。旧口径来源会跳过，历史保留，不执行重建。",
                "Only source and preset lookback affect sync. Model, project, host and custom dates do not restrict imports. Legacy sources are skipped without rebuilding history.",
            ))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_sync_status_has_distinct_icons_even_without_a_caption() {
        let phases = [
            Phase::Idle,
            Phase::Waiting(None),
            Phase::Acquired,
            Phase::Cancelling,
            Phase::Completed {
                seen: 1,
                inserted: 1,
                stored: 1,
            },
            Phase::Cancelled,
            Phase::Failed(LoadError::Failed),
        ];
        for (i, phase) in phases.iter().enumerate() {
            let (label, icon) = phase.progress(Preferences::default());
            for earlier in &phases[..i] {
                let (other_label, other_icon) = earlier.progress(Preferences::default());
                assert_ne!(icon, other_icon, "{label} and {other_label}");
            }
        }
    }
}
