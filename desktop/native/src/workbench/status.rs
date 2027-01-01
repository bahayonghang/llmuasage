mod confirm;
mod details;

use std::cell::OnceCell;

use chrono::{DateTime, Utc};
use gpui::{
    AnyElement, Context, Div, FocusHandle, Role, ScrollHandle, Window, div, prelude::*, px, rgb,
    text,
};

pub(crate) use crate::model::status::SyncLife;
use crate::{
    model::{
        Cancel, LoadError,
        status::{Phase, Receipt, Report, Section},
    },
    prefs::Preferences,
    scope::Scope,
    theme::Sky,
};

use super::{Chrome, Load, Page, Workbench, icon::Icon, schedule::Alarm};

enum Trigger {
    Manual(FocusHandle),
    Scheduled(Alarm),
}

pub(super) struct State {
    sync: SyncLife,
    task: CurrentTask,
    review: Option<confirm::Review>,
    toolbar_focus: OnceCell<FocusHandle>,
    scope: Option<(Scope, DateTime<Utc>)>,
    section: Section,
    page: usize,
    // Pin the ordering across page turns, including a return to page zero.
    page_revision: Option<String>,
    expanded: Option<usize>,
    generation: u64,
    pending: Option<Cancel>,
    report: Option<Report>,
    error: Option<LoadError>,
    scroll: ScrollHandle,
}

impl State {
    pub(super) fn sync_busy(&self) -> bool {
        self.review.is_some() || self.task.phase.active()
    }

    pub(super) fn importing_overview(&self) -> bool {
        self.task.admitted
    }

    pub(super) fn clear_schedule_pause(&mut self) {
        if self.task.phase.pauses_schedule() {
            self.task.phase = Phase::Idle;
        }
    }

    fn needs_restart(&self) -> bool {
        self.error == Some(LoadError::Changed)
            && !matches!(self.section, Section::Sync | Section::Diagnostics)
    }

    pub(super) fn revision(&self) -> Option<String> {
        self.report.as_ref()?.revision.clone()
    }

    pub(super) fn new(sync: SyncLife) -> Self {
        Self {
            sync,
            task: CurrentTask::default(),
            review: None,
            toolbar_focus: OnceCell::new(),
            scope: None,
            section: Section::Sync,
            page: 0,
            page_revision: None,
            expanded: None,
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

    fn open_section(&mut self, section: Section) {
        self.section = section;
        self.page_revision = None;
        self.select_page(0);
    }

    fn select_page(&mut self, page: usize) {
        self.page = page;
        self.expanded = None;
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

// A status read has its own generation and can be discarded on navigation.
// The window owns exactly one task projection, independent of those reads.
#[derive(Default)]
struct CurrentTask {
    generation: u64,
    phase: Phase,
    admitted: bool,
}

impl CurrentTask {
    fn begin(&mut self) -> u64 {
        self.generation += 1;
        self.phase = Phase::Starting;
        self.admitted = false;
        self.generation
    }

    fn publish(&mut self, generation: u64, phase: Phase) -> bool {
        if generation != self.generation
            || !self.phase.active()
            || (self.phase == Phase::Cancelling && !phase.terminal())
        {
            return false;
        }
        // 预检跳过不会刷新报表，不能提前切换到无版本摘要。进度可能合并，
        // 任一入场事件都有效；窗口发起的取消不改变入场状态。
        self.admitted = match phase {
            Phase::Cancelling => self.admitted,
            Phase::Waiting(_)
            | Phase::Acquired
            | Phase::Source { .. }
            | Phase::Progress { .. }
            | Phase::Remote => true,
            _ => false,
        };
        self.phase = phase;
        true
    }
}

impl Phase {
    pub(super) fn pauses_schedule(&self) -> bool {
        matches!(self, Self::ScheduleInvalid | Self::ScheduleChanged)
    }

    // 入场前跳过不改变报表。入场后即使失败也可能已提交部分分片。
    pub(crate) fn refreshes_reports_on_finish(&self) -> bool {
        !self.pauses_schedule()
            && !matches!(
                self,
                Self::ScheduleNoTargets | Self::ScheduleBusy | Self::SchedulePreferencesBusy
            )
    }

    pub(super) fn progress(&self, p: Preferences) -> (&'static str, Icon) {
        match self {
            Phase::Idle => (p.tr("同步空闲", "Sync idle"), Icon::Idle),
            Phase::Waiting(_) => (p.tr("等待同步", "Sync waiting"), Icon::Waiting),
            Phase::Cancelling => (p.tr("正在取消同步", "Sync stopping"), Icon::Stopping),
            Phase::Completed(_) => (p.tr("同步完成", "Sync complete"), Icon::Done),
            Phase::Partial(_) => (p.tr("部分成功", "Partial success"), Icon::Status),
            Phase::Skipped
            | Phase::ScheduleNoTargets
            | Phase::ScheduleBusy
            | Phase::SchedulePreferencesBusy => (p.tr("已跳过同步", "Sync skipped"), Icon::Next),
            Phase::ScheduleChanged | Phase::ScheduleInvalid => {
                (p.tr("计划已暂停", "Schedule paused"), Icon::Warning)
            }
            Phase::Protected => (p.tr("已保护旧账", "History protected"), Icon::Next),
            Phase::SourceFailed | Phase::RemoteFailed(_) | Phase::Unverified | Phase::Failed(_) => {
                (p.tr("同步出错", "Sync error"), Icon::Warning)
            }
            Phase::Cancelled => (p.tr("同步已取消", "Sync cancelled"), Icon::Close),
            _ => (p.tr("正在同步", "Sync running"), Icon::Sync),
        }
    }

    fn changed_notice(p: Preferences) -> &'static str {
        p.tr(
            "范围或权限已改变。已提交记录保留。请核对路径和主机后重新确认。",
            "Scope or permissions changed. Committed records were kept. Review paths and hosts before starting.",
        )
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
            Self::Source { source, files } => format!("{} · {} · {files} {}", tr("正在同步", "Syncing"), source.as_str(), p.unit(*files, "个文件", "file", "files")),
            Self::Progress { source, files, imported } => format!("{} · {} · {} {files} · {} {imported}", tr("正在同步", "Syncing"), source.as_str(), tr("已扫描", "Scanned"), tr("已导入", "Imported")),
            Self::Remote => tr("正在导入远程主机…", "Importing remote usage…").into(),
            Self::Cancelling => tr("正在取消，等待已启动的读取结束…", "Cancelling · Waiting for readers to stop…").into(),
            Self::Completed(receipt) | Self::Partial(receipt) => {
                let Receipt { seen, inserted, stored, affected, remote, issues } = receipt;
                let status = if matches!(self, Self::Partial(_)) {
                    tr("部分成功", "Partial success")
                } else {
                    tr("同步完成", "Sync complete")
                };
                let mut values = vec![
                    status.to_owned(),
                    format!("{} {seen} · {} {inserted}", tr("本地发现", "Local seen"), tr("本地新增", "Local added")),
                ];
                if remote.expected != 0 {
                    values.push(format!("{} {}/{} · {} {}", tr("远端完成", "Hosts completed"),
                        remote.finished, remote.expected, tr("远端报告发现", "Remote reported"), remote.seen));
                    if remote.retained_shards > 0 {
                        values.push(format!("{} {}", tr("未完成主机已提交分片", "Shards kept from interrupted hosts"), remote.retained_shards));
                    }
                }
                if *affected != 0 {
                    values.push(format!("{affected} {}", p.unit(*affected as u64, "个本地来源需要检查", "local source needs attention", "local sources need attention")));
                }
                if *issues != 0 {
                    values.push(format!("{} {issues}", tr("解析异常", "Parse issues")));
                }
                values.push(format!("{} {stored}", tr("总计已存", "Total stored")));
                values.join(" · ")
            }
            Self::Skipped | Self::ScheduleNoTargets => tr("已跳过同步。未找到可用输入，请检查来源设置和文件位置。", "Sync skipped. No inputs found. Check source settings and file locations.").into(),
            Self::ScheduleBusy => tr("已跳过定时同步：同步锁忙。", "Scheduled sync skipped: sync lock busy.").into(),
            Self::SchedulePreferencesBusy => tr("已跳过定时同步：偏好锁忙。", "Scheduled sync skipped: preferences lock busy.").into(),
            Self::ScheduleChanged => super::schedule_change_notice(p).into(),
            Self::ScheduleInvalid => tr("计划已暂停。请检查同步策略和桌面设置，修复后重新选择间隔。", "Schedule paused. Check the sync policy and desktop settings, then reselect the interval.").into(),
            Self::Protected => tr("已跳过旧口径来源并保留历史。修复前请核对文件诊断。", "Legacy sources skipped. History kept. Check file diagnostics before repair.").into(),
            Self::SourceFailed => tr("来源读取失败。请检查来源文件和读取权限后重试。", "Could not read source data. Check the files and read permissions, then retry.").into(),
            Self::RemoteFailed(expected) => format!("{} 0/{expected} · {}", tr("远端完成", "Hosts completed"), tr("远端同步失败。请检查主机诊断后重试。", "Remote sync failed. Check host diagnostics and retry.")),
            Self::Cancelled => tr("同步已取消，已提交记录保留。", "Sync cancelled. Committed records were kept.").into(),
            Self::Unverified => tr("无法核对范围。同步未启动，请重试。", "Cannot verify scope. Sync did not start. Please retry.").into(),
            Self::Failed(LoadError::Changed) => Self::changed_notice(p).into(),
            Self::Failed(LoadError::Failed) => tr("同步失败。请检查来源状态、诊断和目录权限后重试。", "Sync failed. Check source status, diagnostics and folder permissions before retrying.").into(),
            Self::Failed(error) => format!("{} · {}", tr("同步失败", "Sync failed"), error.message(p)),
        }
    }
}

impl Workbench {
    pub(super) fn syncing(&self) -> bool {
        self.status.task.phase.active()
    }

    pub(super) fn stop_sync(&mut self) {
        self.status.sync.cancel();
    }

    pub(super) fn cancel_import(&mut self) {
        let task = &mut self.status.task;
        if task.publish(task.generation, Phase::Cancelling) {
            self.status.sync.cancel();
        }
    }

    // Project the same phase that drives the status center, including
    // updates received after the user leaves that page. Never start a job here.
    pub(super) fn progress(&self) -> (&'static str, Icon) {
        self.status.task.phase.progress(self.prefs)
    }

    pub(super) fn sync_button(
        &self,
        chrome: Chrome,
        folded: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.import_button(folded, chrome, cx)
    }

    pub(super) fn sync_focused(&self, window: &Window) -> bool {
        self.status
            .toolbar_focus
            .get()
            .is_some_and(|focus| focus.is_focused(window))
    }

    pub(super) fn sync_label(&self) -> &'static str {
        let p = self.prefs;
        match self.status.task.phase {
            Phase::Cancelling => p.tr("取消中", "Stopping"),
            _ if self.syncing() => p.tr("取消", "Cancel"),
            Phase::Partial(_)
            | Phase::SourceFailed
            | Phase::RemoteFailed(_)
            | Phase::Unverified
            | Phase::Failed(_) => p.tr("重试同步", "Retry sync"),
            Phase::Cancelled => p.tr("继续同步", "Resume"),
            Phase::Completed(_) => p.tr("再次同步", "Sync again"),
            _ => p.tr("同步", "Sync"),
        }
    }

    fn import_button(&self, folded: bool, chrome: Chrome, cx: &Context<Self>) -> AnyElement {
        let cancel = self.syncing();
        let generation = self.status.task.generation;
        let label = self.sync_label();
        let id = "toolbar-sync";
        let order = super::Slot::Sync.order();
        let focus = &self.status.toolbar_focus;
        // Reuse the same focus handle as the action changes from Start to
        // Cancel. Only the initiating click focuses it, never a worker update.
        let focus = focus
            .get_or_init(|| cx.focus_handle().tab_index(order).tab_stop(true))
            .clone();
        let stopping = self.status.task.phase == Phase::Cancelling;
        let button = if stopping {
            chrome
                .button_frame(id, label, Icon::Stopping, folded)
                .cursor_not_allowed()
                .text_color(rgb(chrome.secondary))
        } else {
            chrome.button(
                id,
                label,
                if cancel { Icon::Close } else { Icon::Sync },
                folded,
            )
        }
        .track_focus(&focus)
        .when(!folded, |row| row.justify_start().px(px(12.)))
        .when(folded, |button| {
            button.on_hover(
                cx.listener(|view, hovered, _, cx| view.set_hint(super::Slot::Sync, *hovered, cx)),
            )
        });
        if stopping {
            return super::controls::Unavailable(button, true).into_any_element();
        }
        button
            .on_click(cx.listener(move |view, _, window, cx| {
                window.focus(&focus, cx);
                if generation != view.status.task.generation
                    || cancel != view.status.task.phase.active()
                    || view.status.task.phase == Phase::Cancelling
                {
                    return;
                }
                if cancel {
                    view.cancel_import();
                    cx.notify();
                } else {
                    view.review_sync(focus.clone(), confirm::Preview::Checking, cx);
                }
            }))
            .into_any_element()
    }

    fn start_import(
        &mut self,
        preview: llmusage::sync::SyncPreview,
        invoker: FocusHandle,
        cx: &mut Context<Self>,
    ) {
        match self
            .status
            .sync
            .start(&self.reader, self.paths.clone(), preview)
        {
            Ok(events) => self.observe_import(events, Trigger::Manual(invoker), cx),
            Err(error) => {
                let task_id = self.status.task.begin();
                self.status.task.publish(task_id, Phase::Failed(error));
                self.show_page(Load::Sync, cx);
                cx.notify();
            }
        }
    }

    pub(super) fn start_scheduled(
        &mut self,
        alarm: Alarm,
        config: crate::prefs::Schedule,
        cx: &mut Context<Self>,
    ) {
        match self.status.sync.scheduled(self.paths.clone(), config) {
            Ok(events) => self.observe_import(events, Trigger::Scheduled(alarm), cx),
            Err(error) => {
                let phase = match error {
                    LoadError::Locked => Phase::ScheduleBusy,
                    LoadError::Cancelled => Phase::Cancelled,
                    _ => Phase::Failed(error),
                };
                self.schedule_state.finish(alarm, Utc::now(), &phase);
                if self.settings.is_some() {
                    cx.notify();
                }
            }
        }
    }

    fn observe_import(
        &mut self,
        events: async_channel::Receiver<Phase>,
        trigger: Trigger,
        cx: &mut Context<Self>,
    ) {
        // 仅取得同一执行槽的任务可更新侧栏、状态页及取消目标。
        let task_id = self.status.task.begin();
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
                        let stopping = view.status.task.phase == Phase::Cancelling;
                        if !view.status.task.publish(task_id, phase) {
                            return;
                        }
                        if terminal {
                            let phase = &view.status.task.phase;
                            let refresh_reports = phase.refreshes_reports_on_finish();
                            if let Trigger::Scheduled(alarm) = &trigger {
                                let current = view.schedule_state.finish(*alarm, Utc::now(), phase);
                                if !current && !refresh_reports {
                                    // 改计划时已取消的旧任务不能暂停新计划，也不能误报其状态。
                                    view.status.task.phase = Phase::Cancelled;
                                } else if *phase == Phase::ScheduleChanged {
                                    // 先封住窗口编辑，再让保存队列丢弃过期授权，不能等用户点重新读取。
                                    view.schedule_conflict = true;
                                    view.save(super::Save::ScheduleConflict);
                                }
                            }
                            if refresh_reports {
                                view.show_page(Load::Sync, cx);
                            }
                            if let Trigger::Manual(invoker) = &trigger
                                && !stopping
                                && view.settings.is_none()
                                && view.editor.is_none()
                                && !view.export.previewing()
                            {
                                let review = match view.status.task.phase {
                                    Phase::Failed(LoadError::Changed) => {
                                        Some(confirm::Preview::Checking)
                                    }
                                    Phase::Unverified => Some(confirm::Preview::Unverified),
                                    _ => None,
                                };
                                if let Some(preview) = review {
                                    view.review_sync(invoker.clone(), preview, cx);
                                }
                            }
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
        self.status.expanded = None;
        self.status.error = None;
        // Navigation cancels reads only. Import belongs to the whole window.
    }

    pub(super) fn load_status(&mut self, manual: bool, cx: &mut Context<Self>) {
        let state = &mut self.status;
        state.invalidate();
        if state.scope.as_ref().is_none_or(|(scope, cutoff)| {
            scope != &self.scope
                || (*cutoff != self.cutoff && !matches!(scope.preset.as_str(), "all" | "custom"))
        }) {
            state.open_section(state.section);
            state.scope = Some((self.scope.clone(), self.cutoff));
        } else if manual {
            state.error = None;
        } else if state.needs_restart() {
            // Keep the explicit restart visible across automatic refreshes.
            return;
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
                    Ok(report)
                        if state.page_revision.is_none()
                            || state.page_revision == report.revision =>
                    {
                        if state.revision() != report.revision {
                            state.expanded = None;
                        }
                        state.page = report.page;
                        state.error = None;
                        // After a successful return, ordinary first-page
                        // refreshes can read the latest data again.
                        if report.page == 0 {
                            state.page_revision = None;
                        }
                        state.report = Some(report);
                    }
                    Ok(_) | Err(LoadError::Changed) => {
                        // A new sort order invalidates every offset, even if
                        // the reader clamped the requested page after a delete.
                        state.open_section(section);
                        state.error = Some(LoadError::Changed);
                    }
                    Err(error) => state.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn status_data_focus(&self, cx: &Context<Self>) -> FocusHandle {
        self.actions.focus("status-data", 39, cx)
    }

    fn turn_status_page(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(revision) = self.status.revision() else {
            return;
        };
        // The page buttons disappear while reading. Keep keyboard actions
        // on the details region, which remains mounted through the transition.
        window.focus(&self.status_data_focus(cx), cx);
        self.status.page_revision = Some(revision);
        self.status.select_page(page);
        self.load_status(false, cx);
    }

    fn page_status(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(report) = self.status.report.as_ref() else {
            return false;
        };
        let page = match key {
            "pageup" if report.page > 0 => report.page - 1,
            "pagedown"
                if report.page + 1 < report.count.div_ceil(crate::model::status::PAGE_SIZE) =>
            {
                report.page + 1
            }
            _ => return false,
        };
        self.turn_status_page(page, window, cx);
        true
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
                    (
                        "status-sync",
                        Section::Sync,
                        p.tr("同步中心", "Sync center"),
                    ),
                    (
                        "status-diagnostics",
                        Section::Diagnostics,
                        p.tr("诊断", "Diagnostics"),
                    ),
                    ("status-trends", Section::Trends, p.tr("趋势", "Trends")),
                    ("status-models", Section::Models, p.tr("模型", "Models")),
                    ("status-sources", Section::Sources, p.tr("来源", "Sources")),
                    ("status-hosts", Section::Hosts, p.tr("主机", "Hosts")),
                    (
                        "status-projects",
                        Section::Projects,
                        p.tr("项目", "Projects"),
                    ),
                    (
                        "status-costs",
                        Section::Costs,
                        p.tr("费用明细", "Cost details"),
                    ),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (id, section, name))| {
                    let focus = self.actions.focus(id, 30 + i as isize, cx);
                    sky.selection(id, name, Role::Tab, state.section == section, false)
                        .track_focus(&focus)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            window.focus(&focus, cx);
                            view.status.open_section(section);
                            view.load_status(false, cx);
                        }))
                }),
            );
        let mut content = div().flex().flex_col().gap(px(16.)).pb(px(24.));
        let show_progress = match state.section {
            Section::Sync => true,
            Section::Diagnostics => !matches!(state.task.phase, Phase::Idle),
            _ => self.syncing(),
        };
        let progress = show_progress.then(|| {
            let label = state.task.phase.label(p);
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(12.))
                .child(sky.section(p.tr("当前任务", "Current task")))
                .child(
                    div()
                        .id("sync-progress")
                        .accessibility_id("sync-progress")
                        .role(Role::Status)
                        .aria_label(label.clone())
                        .min_w_0()
                        .child(label),
                )
        });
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
            let (message, retry) = if state.needs_restart() {
                (
                    p.tr(
                        "数据已更改，请从第一页重新查看明细。",
                        "Data changed. Reload the first page to review the updated results.",
                    ),
                    p.tr("重新加载第一页", "Reload first page"),
                )
            } else {
                (error.message(p), p.tr("重试", "Retry"))
            };
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(super::live_status("status-error", message))
                            .when(state.report.is_some(), |el| {
                                el.child(text!(p.tr("显示上次结果。", "Showing stale results.")))
                            }),
                    )
                    .child(
                        self.actions
                            .button(cx, "status-retry", retry, 41, false, sky)
                            .on_click(cx.listener(|view, _, window, cx| {
                                window.focus(&view.status_data_focus(cx), cx);
                                view.load_status(true, cx);
                            })),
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
            .children(progress)
            .child(
                div()
                    .id("status-data")
                    .accessibility_id("status-data")
                    .track_focus(&self.status_data_focus(cx))
                    .role(Role::Region)
                    .aria_label(p.tr("状态明细", "Status details"))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .focus(move |s| s.border_color(rgb(sky.focus)))
                    .on_key_down(cx.listener(
                        move |view, event: &gpui::KeyDownEvent, window, cx| {
                            if view.page_status(&event.keystroke.key, window, cx) {
                                cx.stop_propagation();
                                return;
                            }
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
                        },
                    ))
                    .child(content),
            )
            .into_any_element()
    }

    fn import_scope(&self, sky: Sky) -> Div {
        let p = self.prefs;
        div().text_color(rgb(sky.secondary)).child(text!(p.tr(
            "同步采用此运行目录的共享设置，不受报表筛选影响。",
            "Sync uses this profile’s shared settings. Report filters do not affect imports.",
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduled_preflight_keeps_overview_trend_and_rankings() -> anyhow::Result<()> {
        use std::{fs, sync::Arc};

        use crate::{model::Reader, prefs::Schedule};
        use llmusage::{Fixture, SeedEvent};

        let db = Fixture::new()?;
        db.seed_event(SeedEvent {
            event_at: "2026-11-01T00:30:00Z",
            model: "history",
            ..Default::default()
        })?;
        let paths = db.paths();
        fs::write(
            paths.root_dir.join("sync-policy.json"),
            include_bytes!("../../../../tests/fixtures/policy/all-disabled.json"),
        )?;
        fs::write(
            paths.root_dir.join("desktop.json"),
            br#"{"schedule_minutes":15}"#,
        )?;
        let config = Schedule {
            minutes: Some(15),
            ..Default::default()
        };
        let reader = Reader::default();
        let scope = Scope {
            preset: "rolling24h".into(),
            timezone: "UTC".into(),
            ..Default::default()
        };
        let cutoff = "2026-11-01T01:00:00Z".parse()?;
        let cancel = Cancel::default();
        let mut state = State::new(SyncLife::default());
        let events = state
            .sync
            .scheduled(Arc::new(paths.clone()), config)
            .unwrap();
        let id = state.task.begin();
        // 先捕获预检时的读取模式，等后台退出再开库，避免夹具争锁。
        // 暂缓发布终态，让两次读取分别在窗口收到终态的前后完成。
        let first_mode = state.importing_overview();
        let delayed = state.importing_overview();
        let skipped = events.recv_blocking()?;
        state.sync.shutdown()?;
        assert_eq!(skipped, Phase::ScheduleNoTargets);
        assert!(!skipped.refreshes_reports_on_finish());
        let read = |importing| {
            if importing {
                reader.import_summary(paths, scope.clone(), cutoff, &cancel)
            } else {
                reader.summary(paths, &scope, cutoff, &cancel)
            }
            .unwrap()
        };
        let first = read(first_mode);
        assert!(state.task.publish(id, skipped));

        for summary in [first, read(delayed)] {
            assert_eq!(summary.tokens, 1);
            let chart = reader
                .insights(
                    paths,
                    scope.clone(),
                    cutoff,
                    Default::default(),
                    summary,
                    &cancel,
                )
                .expect("预检跳过后无需手动刷新即可读取趋势和排行");
            assert_eq!(chart.bands[0].reading.unwrap().total, 1);
            assert_eq!(chart.models[0].name.as_deref(), Some("history"));
        }
        Ok(())
    }

    #[test]
    fn scheduled_preflight_preserves_committed_browsing_after_admission() {
        let mut state = State::new(SyncLife::default());
        for phase in [
            Phase::Acquired,
            Phase::Progress {
                source: llmusage::SourceKind::Codex,
                files: 1,
                imported: 1,
            },
            Phase::Remote,
        ] {
            let id = state.task.begin();
            assert!(state.task.publish(id, phase));
            assert!(state.importing_overview());
            assert!(state.task.publish(id, Phase::Cancelling));
            assert!(state.importing_overview());
            assert!(state.task.publish(id, Phase::Cancelled));
            assert!(!state.importing_overview());
        }
        let id = state.task.begin();
        assert!(state.task.publish(id, Phase::Cancelling));
        assert!(state.sync_busy());
        assert!(!state.importing_overview());
    }

    #[test]
    fn scheduled_tick_preserves_the_manual_progress_id_and_cancel_target() {
        let mut state = State::new(SyncLife::default());
        let manual = state.task.begin();
        let progress = Phase::Progress {
            source: llmusage::SourceKind::Codex,
            files: 9,
            imported: 7,
        };
        assert!(state.task.publish(manual, progress.clone()));
        assert!(state.sync_busy());
        assert_eq!(state.task.phase, progress);
        assert!(state.task.publish(manual, Phase::Cancelling));
        assert!(state.sync_busy());
        assert!(state.task.publish(manual, Phase::Cancelled));
        assert!(!state.sync_busy());
        let scheduled = state.task.begin();
        assert!(!state.task.publish(manual, Phase::Failed(LoadError::Failed)));
        assert!(state.task.publish(scheduled, Phase::Acquired));
        assert_eq!(state.task.phase, Phase::Acquired);
    }

    #[test]
    fn remote_only_failure_offers_diagnostics_and_a_new_attempt() {
        let mut task = CurrentTask::default();
        let failed = task.begin();
        assert!(task.publish(failed, Phase::RemoteFailed(1)));
        for english in [true, false] {
            let p = Preferences {
                english,
                ..Default::default()
            };
            assert_eq!(task.phase.progress(p).0, p.tr("同步出错", "Sync error"));
            let detail = task.phase.label(p);
            assert!(detail.contains("0/1"));
            assert!(detail.contains(p.tr("主机诊断", "host diagnostics")));
        }
        assert!(!task.phase.active());
        let retry = task.begin();
        assert!(!task.publish(failed, Phase::RemoteFailed(1)));
        assert!(task.publish(retry, Phase::Acquired));
    }

    #[test]
    fn task_projection_shares_safe_progress_and_rejects_late_messages() {
        use llmusage::parsers::{SourceSyncStats, SyncSummaryEvent};
        use llmusage::sync::{JobSourceCounts, SyncSummary};

        let mut task = CurrentTask::default();
        let p = Preferences::default();
        let old = task.begin();
        assert!(task.publish(old, Phase::Waiting(None)));
        assert_eq!(task.phase.progress(p).0, "等待同步");
        assert!(task.publish(old, Phase::Acquired));
        assert!(task.publish(old, Phase::Cancelling));
        assert!(!task.publish(old, Phase::Acquired));
        assert_eq!(task.phase.progress(p).0, "正在取消同步");
        assert!(task.publish(old, Phase::Cancelled));
        assert!(!task.publish(old, Phase::Acquired));

        let next = task.begin();
        assert!(!task.publish(old, Phase::Failed(LoadError::Timeout)));
        let summary = SyncSummary {
            sources: vec![
                SourceSyncStats::default(),
                SourceSyncStats {
                    source: llmusage::SourceKind::Claude,
                    last_error: Some("sensitive-synthetic".into()),
                    ..Default::default()
                },
            ],
            total_seen: 9,
            total_inserted: 7,
            stored_events: 11,
        };
        let counts = JobSourceCounts::from(&summary);
        let summary = SyncSummaryEvent {
            sources: 2,
            total_seen: 9,
            total_inserted: 7,
            stored_events: 11,
        };
        assert!(task.publish(next, Phase::finish(&summary, counts)));
        assert_eq!(task.phase.progress(p).0, "部分成功");
        assert!(task.phase.label(p).contains("新增 7"));
        assert!(!task.phase.label(p).contains("sensitive"));
        let last = task.begin();
        let empty = SyncSummaryEvent {
            sources: 0,
            total_seen: 0,
            total_inserted: 0,
            stored_events: 11,
        };
        assert!(task.publish(last, Phase::finish(&empty, JobSourceCounts::default())));
        assert_eq!(task.phase.progress(p).0, "已跳过同步");
        assert!(!task.phase.active());
    }

    #[test]
    fn missing_input_failed_open_and_clean_empty_have_distinct_outcomes() {
        use llmusage::parsers::{SourceSyncStats, SyncSummaryEvent};
        use llmusage::sync::{JobSourceCounts, SyncSummary};

        let finish = |absent, error: Option<&str>| {
            let summary = SyncSummary {
                sources: vec![SourceSyncStats {
                    source: llmusage::SourceKind::Opencode,
                    absent,
                    last_error: error.map(str::to_owned),
                    ..Default::default()
                }],
                total_seen: 0,
                total_inserted: 0,
                stored_events: 0,
            };
            Phase::finish(
                &SyncSummaryEvent {
                    sources: 1,
                    total_seen: 0,
                    total_inserted: 0,
                    stored_events: 0,
                },
                JobSourceCounts::from(&summary),
            )
        };
        let p = Preferences::default();
        let missing = finish(true, Some("sensitive-missing-path"));
        assert_eq!(missing.progress(p).0, "已跳过同步");
        let empty = finish(false, None);
        assert_eq!(empty.progress(p).0, "同步完成");
        assert!(empty.label(p).contains("新增 0"));
        let failed = finish(false, Some("sensitive-unreadable-path"));
        assert_eq!(failed.progress(p).0, "同步出错");
        assert!(failed.label(p).contains("读取"));
        assert!(!failed.label(p).contains("sensitive"));
        assert!(failed.terminal());
    }

    #[test]
    fn compact_sync_status_has_distinct_icons_even_without_a_caption() {
        let phases = [
            Phase::Idle,
            Phase::Waiting(None),
            Phase::Acquired,
            Phase::Cancelling,
            Phase::Completed(Receipt {
                seen: 1,
                inserted: 1,
                stored: 1,
                issues: 0,
                remote: Default::default(),
                affected: 0,
            }),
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
