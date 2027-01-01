mod behavior;
mod caption;
mod controls;
mod export;
mod field;
mod filters;
mod icon;
mod insights;
mod navigation;
mod quota;
mod records;
mod schedule;
mod sessions;
mod settings;
mod shell;
mod slots;
mod startup;
pub(crate) mod status;
mod usage;

use std::{sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use filters::Editor;
use navigation::{Load, Page};
use slots::Slot;

use async_channel::{Receiver, Sender};
use gpui::{
    App, Context, Div, FocusHandle, Font, FontWeight, KeyBinding, Role, Task, Window, actions, div,
    prelude::*, px, rgb, text,
};
use llmusage::AppPaths;

use crate::{
    model::{Cancel, LoadError, Reader, Summary},
    platform,
    prefs::{Edit, Preferences, Profile, Schedule},
    scope::Scope,
    theme::{self, Chrome, Sky},
};

actions!(
    workbench,
    [
        Next, Previous, Refresh, Language, Theme, Filters, Dismiss, Back, Settings
    ]
);

pub enum Report {
    Saved(u64),
    Unsaved,
    Damaged,
    ScheduleConflict { unsaved: bool },
    ScheduleReloaded(crate::prefs::Schedule),
    Reloaded(Box<Profile>),
}

pub enum Save {
    ScheduleConflict,
    Reread,
    Preferences(Preferences, Vec<Edit>, u64),
    Csv {
        path: std::path::PathBuf,
        bytes: Vec<u8>,
        done: Sender<bool>,
    },
}

fn live_status(id: &'static str, label: impl Into<String>) -> gpui::Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(label.clone())
        .child(label)
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Next, None),
        KeyBinding::new("shift-tab", Previous, None),
        KeyBinding::new("ctrl-r", Refresh, None),
        KeyBinding::new("ctrl-l", Language, None),
        KeyBinding::new("ctrl-t", Theme, None),
        KeyBinding::new("ctrl-f", Filters, None),
        KeyBinding::new("escape", Dismiss, None),
        KeyBinding::new("alt-left", Back, None),
        KeyBinding::new("ctrl-,", Settings, None),
    ]);
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Rail,
    Refresh,
    Settings,
    Filters,
}

impl Control {
    const ALL: [Self; 4] = [Self::Rail, Self::Refresh, Self::Settings, Self::Filters];

    fn label(self, prefs: Preferences, folded: bool) -> &'static str {
        match self {
            Self::Rail if folded => prefs.tr("展开导航", "Show navigation"),
            Self::Rail => prefs.tr("收起导航", "Hide navigation"),
            Self::Refresh => prefs.tr("刷新", "Refresh"),
            Self::Filters => prefs.tr("筛选", "Filters"),
            Self::Settings => prefs.tr("设置", "Settings"),
        }
    }
}

impl Preferences {
    pub fn tr(self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }
}

// 只有已确认落盘的计划才交给计时器。草稿供设置页连续编辑，不能作为执行许可。
#[derive(Default)]
struct ScheduleDraft {
    pending: Option<Schedule>,
    revision: u64,
}

impl ScheduleDraft {
    fn edit(&mut self, expected: Schedule, value: Schedule) -> (Edit, Schedule) {
        if expected != value {
            self.revision += 1;
            self.pending = Some(value);
        }
        // 重选已保存的间隔可恢复暂停的计划，但不会推迟已有的截止时间。
        let active = if self.pending.is_some() {
            Schedule::default()
        } else {
            value
        };
        (Edit::Schedule { expected, value }, active)
    }

    fn saved(&mut self, revision: u64) -> Option<Schedule> {
        if revision != self.revision {
            return None;
        }
        self.pending.take()
    }
}

struct PendingSummary {
    cancel: Cancel,
    slow: bool,
    _alarm: Task<()>,
}

fn schedule_change_notice(p: Preferences) -> &'static str {
    p.tr(
        "计划已在别处更改，定时同步已暂停。请在设置中重新读取。",
        "Schedule changed elsewhere. Scheduled sync is paused. Read again in Settings.",
    )
}

impl Drop for PendingSummary {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub struct Workbench {
    paths: Arc<AppPaths>,
    prefs: Preferences,
    save: Sender<Save>,
    save_failed: bool,
    schedule_conflict: bool,
    schedule_draft: ScheduleDraft,
    settings: Option<settings::Pane>,
    validation: Option<Task<()>>,
    expired: bool,
    reload_focus: controls::TabStop,
    export: export::Export,
    scope: Scope,
    cutoff: DateTime<Utc>,
    auto_refresh_ms: u64,
    timer: Option<Task<()>>,
    schedule_state: schedule::State,
    editor: Option<Editor>,
    reader: Reader,
    startup: startup::Startup,
    generation: u64,
    pending: Option<PendingSummary>,
    summary: Option<Result<Summary, LoadError>>,
    insights: insights::State,
    records: records::State,
    sessions: sessions::State,
    behavior: behavior::State,
    usage: usage::State,
    status: status::State,
    quota: quota::State,
    page: Page,
    tabs: [FocusHandle; Page::ALL.len()],
    folded: Option<bool>,
    reveal: controls::Reveal,
    sheet_scroll: gpui::ScrollHandle,
    nav_scroll: gpui::ScrollHandle,
    scope_scroll: gpui::ScrollHandle,
    scope_focus: FocusHandle,
    export_focus: FocusHandle,
    actions: controls::CommandStops,
    last_tab: Option<(usize, bool, gpui::Pixels)>,
    hint: Option<Slot>,
    progress_focus: FocusHandle,
    stale: Option<LoadError>,
    focus: [FocusHandle; Control::ALL.len()],
    range_focus: filters::RangeFocus,
    font: Font,
    numbers: &'static str,
    reading: crate::prefs::Reading,
    families: Option<Vec<String>>,
    number_families: Option<Vec<String>>,
    _appearance_watch: gpui::Subscription,
}

fn apply_scope(
    current: &mut Scope,
    next: Scope,
    cutoff: &mut DateTime<Utc>,
    now: impl FnOnce() -> DateTime<Utc>,
) -> bool {
    if *current == next {
        return false;
    }
    if current.preset != next.preset {
        *cutoff = now();
    }
    *current = next;
    true
}

impl Workbench {
    pub fn new(
        paths: Arc<AppPaths>,
        initial: Profile,
        save: Sender<Save>,
        reports: Receiver<Report>,
        sync: status::SyncLife,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let handle = |slot: Slot| cx.focus_handle().tab_index(slot.order()).tab_stop(true);
        let tabs = Page::ALL.map(|page| handle(Slot::Destination(page)));
        let focus = Control::ALL.map(|control| handle(Slot::Control(control)));
        let progress_focus = handle(Slot::Progress);
        let export_focus = handle(Slot::Export);
        window.focus(&tabs[0], cx);
        let initial_request = platform::MaterialRequest {
            light: initial.prefs.light,
            oled: initial.prefs.oled,
            preferred: initial.prefs.backdrop,
            reduce_transparency: initial.prefs.reduce_transparency,
            solid_cleartype: initial.prefs.solid_cleartype,
            damaged: initial.prefs.damaged,
        };
        let _ = platform::appearance(window, initial_request);
        let appearance_watch = window.observe_window_appearance(|window, _| {
            platform::invalidate_appearance(window);
            window.refresh();
        });
        let mut view = Self {
            paths,
            prefs: initial.prefs,
            save,
            save_failed: false,
            schedule_conflict: false,
            schedule_draft: ScheduleDraft::default(),
            settings: None,
            validation: None,
            expired: false,
            reload_focus: Default::default(),
            export: export::Export::default(),
            scope: initial.scope,
            auto_refresh_ms: initial.auto_refresh_ms,
            cutoff: Utc::now(),
            timer: None,
            schedule_state: schedule::State::default(),
            editor: None,
            reader: Reader::default(),
            startup: startup::Startup::Ready,
            generation: 0,
            pending: None,
            summary: None,
            insights: insights::State::default(),
            records: records::State::default(),
            sessions: sessions::State::default(),
            behavior: behavior::State::default(),
            usage: usage::State::default(),
            status: status::State::new(sync),
            quota: quota::State::default(),
            page: Page::Overview,
            tabs,
            folded: None,
            reveal: controls::Reveal::default(),
            sheet_scroll: gpui::ScrollHandle::new(),
            nav_scroll: gpui::ScrollHandle::new(),
            scope_scroll: gpui::ScrollHandle::new(),
            scope_focus: cx
                .focus_handle()
                .tab_index(filters::scope_order())
                .tab_stop(true),
            export_focus,
            actions: Default::default(),
            last_tab: None,
            hint: None,
            progress_focus,
            stale: None,
            focus,
            range_focus: filters::RangeFocus::new(cx),
            font: theme::body_font(cx.text_system(), &initial.reading.family),
            numbers: theme::resolve_number_family(
                cx.text_system(),
                initial.reading.number_font.as_deref(),
            ),
            reading: initial.reading,
            families: None,
            number_families: None,
            _appearance_watch: appearance_watch,
        };
        cx.spawn(async move |this, cx| {
            while let Ok(saved) = reports.recv().await {
                if this
                    .update(cx, |view, cx| {
                        view.handle_report(saved, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        view.prepare_profile(cx);
        view.reschedule_sync(initial.schedule, cx);
        view
    }

    fn save_preferences(&mut self, edits: Vec<Edit>) {
        // 写入线程按序合并待存编辑，重试和其他偏好也可能一并提交计划。
        self.save(Save::Preferences(
            self.prefs,
            edits,
            self.schedule_draft.revision,
        ));
    }

    fn save(&mut self, change: Save) {
        if !self.prefs.damaged && self.save.try_send(change).is_err() {
            self.save_failed = true;
        }
    }

    // Schedule from completion, not dispatch. No overlapping periodic reads,
    // polling when disabled, or outstanding timer retaining a closed window.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        if self.settings.is_some()
            || self.reviewing_sync()
            || !matches!(self.startup, startup::Startup::Ready)
            || self.expired
            || self.page == Page::Quota
            || self.auto_refresh_ms == 0
            || self.pending.is_some()
            || self.insights.pending()
        {
            return;
        }
        let pause = cx
            .background_executor()
            .timer(Duration::from_millis(self.auto_refresh_ms));
        self.timer = Some(cx.spawn(async move |this, cx| {
            pause.await;
            let _ = this.update(cx, |view, cx| view.reload(false, cx));
        }));
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.show_page(Load::Select, cx);
    }

    fn load_summary(&mut self, cx: &mut Context<Self>) {
        if self.summary.is_none() {
            self.leave_insights();
        } else {
            self.insights.stop();
        }
        self.generation += 1;
        let generation = self.generation;
        let cancel = Cancel::default();
        let delay = cx.background_executor().timer(Duration::from_secs(2));
        self.pending = Some(PendingSummary {
            cancel: cancel.clone(),
            slow: false,
            _alarm: cx.spawn(async move |this, cx| {
                delay.await;
                let _ = this.update(cx, |view, cx| {
                    if view.generation == generation
                        && let Some(pending) = &mut view.pending
                    {
                        pending.slow = true;
                        cx.notify();
                    }
                });
            }),
        });
        let reader = self.reader.clone();
        let paths = self.paths.clone();
        let scope = self.scope.clone();
        let cutoff = self.cutoff;
        let importing = self.status.importing_overview();
        let read = cx.background_spawn(async move {
            if importing {
                reader.import_summary(&paths, scope, cutoff, &cancel)
            } else {
                reader.summary(&paths, &scope, cutoff, &cancel)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                use insights::Update;
                let update = Update::plan(
                    view.generation,
                    generation,
                    &view.scope,
                    view.cutoff,
                    view.summary.as_ref().and_then(|s| s.as_ref().ok()),
                    &result,
                );
                if update == Update::Discard {
                    return;
                }
                view.pending = None;
                if let Update::Stale(error) = update {
                    if matches!(view.summary, Some(Ok(_))) {
                        view.stale = Some(error);
                        // A granularity chosen during this refresh still applies
                        // to the readings that stay on screen.
                        if view.insights.outdated() {
                            view.load_insights(false, cx);
                        }
                    } else {
                        view.summary = Some(Err(error));
                    }
                } else {
                    view.stale = None;
                    view.summary = Some(result);
                    if update == Update::Replace || !view.insights.complete() {
                        view.insights.reset_distribution();
                        if !importing {
                            view.load_insights(false, cx);
                        }
                    }
                }
                view.schedule(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let changed = apply_scope(&mut self.scope, scope, &mut self.cutoff, Utc::now);
        self.save_preferences(vec![Edit::Filters(self.scope.clone())]);
        if changed {
            self.scope_scroll.set_offset(Default::default());
            self.export.clear();
            self.summary = None;
            self.stale = None;
            self.load(cx);
        } else {
            self.schedule(cx);
            cx.notify();
        }
    }

    fn activate(&mut self, control: Control, window: &mut Window, cx: &mut Context<Self>) {
        if self.reviewing_sync() {
            return;
        }
        if !matches!(self.startup, startup::Startup::Ready) {
            if control == Control::Refresh && matches!(self.startup, startup::Startup::Failed(..)) {
                window.focus(&self.focus[Control::Refresh as usize], cx);
                self.prepare_profile(cx);
            }
            return;
        }
        match control {
            Control::Settings => self.open_settings(window, cx),
            Control::Filters if self.settings.is_some() => self.search_settings(window, cx),
            _ if self.settings.is_some() => (),
            Control::Filters if self.page == Page::Quota => (),
            Control::Filters => {
                if self.editor.is_some() {
                    self.close_editor(window, cx);
                } else {
                    self.open_editor(window, cx);
                }
            }
            Control::Rail => {
                self.folded = Some(!self.collapsed(window));
                cx.notify();
            }
            Control::Refresh if self.page == Page::Quota => self.load_quota(true, cx),
            Control::Refresh => {
                self.export.clear();
                // A refresh keeps the complete old pair until Update::plan
                // accepts a new summary. Only relative dates need a new anchor.
                if self.page != Page::Overview
                    || !matches!(self.scope.preset.as_str(), "all" | "custom")
                {
                    self.cutoff = Utc::now();
                }
                self.reload(true, cx);
            }
        }
    }

    fn refresh_notice(&self) -> Option<String> {
        let p = self.prefs;
        let previous = self.summary.as_ref().and_then(|s| s.as_ref().ok());
        let message = match &self.pending {
            Some(pending) if pending.slow => p.tr(
                "读取总览比平时慢，仍在等待数据…",
                "Overview is taking longer than usual…",
            ),
            Some(_) if previous.is_some() => p.tr("正在更新…", "Updating…"),
            Some(_) => return None,
            None => self.stale?.message(p),
        };
        let Some(previous) = previous else {
            return Some(message.to_owned());
        };
        let stale = p.tr("显示上次结果", "Showing stale results");
        if previous.cutoff != self.cutoff {
            return Some(format!(
                "{stale} · {} {} · {message}",
                p.tr("上次截止", "Previous cutoff"),
                previous.cutoff.format("%F %T UTC"),
            ));
        }
        Some(format!("{stale} · {message}"))
    }

    fn root_element(
        &self,
        chrome: Chrome,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let sky = chrome.sky;
        div()
            .id("workbench")
            .role(Role::Application)
            .aria_label("llmusage")
            .on_action(cx.listener(|_, _: &Next, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Previous, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|view, _: &Refresh, window, cx| {
                view.activate(Control::Refresh, window, cx)
            }))
            .on_action(
                cx.listener(|view, _: &Language, _, cx| {
                    view.change_locale(!view.prefs.english, cx)
                }),
            )
            .on_action(cx.listener(|view, _: &Theme, _, cx| view.switch_theme(cx)))
            .on_action(cx.listener(|view, _: &Filters, window, cx| {
                view.activate(Control::Filters, window, cx)
            }))
            .on_action(cx.listener(|view, _: &Settings, window, cx| {
                view.activate(Control::Settings, window, cx)
            }))
            .on_action(cx.listener(|view, _: &Back, window, cx| {
                if view.reviewing_sync() {
                    view.exit_sync_review(window, cx);
                } else if view.settings.is_some() {
                    view.back_settings(window, cx);
                } else if !view.cancel_export(window, cx) && !view.back_records(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|view, _: &Dismiss, window, cx| {
                if view.reviewing_sync() {
                    view.exit_sync_review(window, cx);
                } else if view.settings.is_some() {
                    view.back_settings(window, cx);
                } else if !view.cancel_export(window, cx) && !view.back_records(window, cx) {
                    view.dismiss(window, cx);
                }
            }))
            .size_full()
            .flex()
            .font(self.font.clone())
            .text_size(crate::theme::type_size(14.))
            .line_height(crate::theme::type_size(24.))
            .text_color(rgb(sky.ink))
            .bg(chrome.root)
            .flex_col()
            .child(self.caption(chrome, window))
    }

    fn identity(&self, sky: Sky) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(44.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .p(px(4.))
                    .child(
                        div()
                            .w(px(6.))
                            .h(px(20.))
                            .bg(rgb(sky.focus))
                            .rounded(px(2.)),
                    )
                    .child(div().w(px(6.)).h(px(12.)).bg(rgb(sky.ink)).rounded(px(2.))),
            )
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text!("llmusage")),
            )
    }
}

impl Drop for Workbench {
    fn drop(&mut self) {
        self.schedule_state.close();
        self.stop_sync();
        self.leave_page();
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prefs.system_changed(matches!(
            window.appearance(),
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
        ));
        let prefs = self.prefs;
        let appearance = platform::appearance(
            window,
            platform::MaterialRequest {
                light: prefs.light,
                oled: prefs.oled,
                preferred: prefs.backdrop,
                reduce_transparency: prefs.reduce_transparency,
                solid_cleartype: prefs.solid_cleartype,
                damaged: prefs.damaged,
            },
        );
        let metrics = self.reading.metrics();
        window.set_rem_size(metrics.text(16.));
        let mut sky = Sky::new(prefs.light, prefs.oled, appearance.contrast);
        sky.metrics = metrics;
        sky.numbers = self.numbers;
        let chrome = sky.chrome(appearance.effective, prefs.surface_wash);
        // 点击、快捷键或同步都可能撤下重载提示，只接回仍在该按钮上的焦点。
        if !self.expired && self.reload_focus.is_focused(window) {
            window.focus(&self.focus[Control::Refresh as usize], cx);
        }
        self.recover_preview_focus(window, cx);
        self.reveal.update(window, cx, metrics);
        let root = self.root_element(chrome, window, cx);
        if let Some(panel) = self.startup.panel(prefs, chrome) {
            return root.child(panel);
        }
        if let Some(failure) = self.setup_failure(chrome, cx) {
            if window.focused(cx).is_none() || self.tabs[0].is_focused(window) {
                window.focus(&self.focus[Control::Refresh as usize], cx);
            }
            return root.child(failure);
        }
        if self.reviewing_sync() {
            return root.child(self.sync_review(chrome, window, cx));
        }
        if self.settings.is_some() {
            return root.child(self.settings_panel(chrome, appearance, window, cx));
        }
        let width = window.viewport_size().width;
        let folded = self.collapsed(window);
        // Keep keyboard and UIA focus in view even on an inactive desktop.
        // Don't pin the item across manual wheel/trackpad scrolls.
        let target = self
            .tabs
            .iter()
            .position(|tab| tab.is_focused(window))
            .map(|index| (index, folded, window.viewport_size().height));
        if self.last_tab != target {
            if let Some((index, ..)) = target {
                self.nav_scroll.scroll_to_item(index);
            }
            self.last_tab = target;
        }
        if folded == metrics.narrow(width) {
            self.folded = None;
        }
        let available = width - metrics.rail(folded);
        let compact = available < metrics.text(720.).max(px(720.));
        let gap = if compact { 12. } else { 20. };
        let notice = if prefs.damaged {
            Some(prefs.tr("无法读取偏好。原文件已保留，本次更改不会保存。", "Preferences could not be read. The original file is unchanged; these changes are temporary."))
        } else if self.schedule_conflict {
            Some(schedule_change_notice(prefs))
        } else if self.save_failed && self.schedule_draft.pending.is_some() {
            Some(prefs.tr(
                "计划未保存，定时同步已暂停。请在设置中重试保存。",
                "Schedule not saved. Scheduled sync is paused. Retry saving in Settings.",
            ))
        } else if self.save_failed {
            Some(prefs.tr(
                "更改仅本次生效。请在设置中重试保存。",
                "Changes apply to this session only. Retry saving in Settings.",
            ))
        } else {
            None
        };
        if self.range_focus.revealed(&self.reveal) || self.reveal.targets(&self.scope_focus) {
            self.sheet_scroll.set_offset(Default::default());
        }
        let header = self.header(chrome, available, cx);
        let content = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(chrome.content)
            .border_t_1()
            .border_l_1()
            .border_color(rgb(sky.divider))
            .rounded_tl(px(8.))
            .id("reading-sheet")
            .track_scroll(&self.sheet_scroll)
            .accessibility_id("reading-sheet")
            .role(Role::Group)
            .aria_label(prefs.tr("报表", "Report"))
            .overflow_y_scroll()
            .p(metrics.gap(gap))
            .gap(metrics.gap(12.))
            .when_some(notice, |body, message| body.child(text!(message)))
            .when(self.expired, |body| body.child(self.reload_notice(sky, cx)))
            .when(self.editor.is_some(), |body| {
                body.child(self.filter_editor(sky, cx))
            })
            .when(self.editor.is_none(), |body| {
                // Preview the same scrollable scope even if the overview read failed.
                let scope_by_ranges = self.page == Page::Records || self.export.previewing();
                let body = body
                    .when(self.page != Page::Quota, |body| {
                        let ranges = self.quick_ranges(sky, cx);
                        if scope_by_ranges {
                            body.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .gap(px(8.))
                                    .when(compact, |row| row.flex_col().items_stretch())
                                    .child(ranges)
                                    .child(self.applied_scope(sky, cx)),
                            )
                        } else {
                            body.child(ranges)
                        }
                    })
                    .when_some(self.export_notice(sky, cx), |body, message| {
                        body.child(message)
                    });
                let panel = match self.page {
                    Page::Overview => None,
                    Page::Records => Some(self.render_records(sky, compact, window, cx)),
                    Page::Sessions => Some(self.render_sessions(sky, compact, window, cx)),
                    Page::Behavior => Some(self.render_behavior(sky, compact, window, cx)),
                    Page::Usage => Some(self.render_usage(sky, compact, window, cx)),
                    Page::Status => Some(self.render_status(sky, compact, window, cx)),
                    Page::Quota => Some(self.render_quota(sky, compact, window, cx)),
                };
                if let Some(panel) = panel {
                    return body
                        .when(!scope_by_ranges && self.page != Page::Quota, |body| {
                            body.child(self.applied_scope(sky, cx))
                        })
                        .child(panel);
                }
                let notice = self.refresh_notice();
                body.when_some(notice, |body, msg| {
                    body.child(live_status("refresh-status", msg).text_color(rgb(sky.secondary)))
                })
                .child(self.render_insights(sky, compact, window, cx))
            });
        root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(self.rail(folded, chrome, cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(header)
                        .child(content),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn schedule_writer_retries_revocation_after_a_failed_save_and_tick() -> anyhow::Result<()> {
        use std::{fs, os::windows::fs::OpenOptionsExt};

        use crate::{
            PreferenceWriter,
            model::status::{Phase, SyncLife},
            prefs,
        };

        let home = tempfile::tempdir()?;
        let paths = Arc::new(AppPaths::with_root(home.path().to_owned())?);
        let file = home.path().join("desktop.json");
        fs::write(&file, br#"{"schedule_minutes":15,"schedule_ssh":true}"#)?;
        fs::write(
            home.path().join("sync-policy.json"),
            include_bytes!("../../../tests/fixtures/policy/all-disabled.json"),
        )?;
        let initial = prefs::load(&paths);
        let revoked = Schedule {
            minutes: Some(15),
            ..Schedule::default()
        };
        let mut writer = PreferenceWriter::default();
        let mut draft = ScheduleDraft::default();
        let exclusive = fs::File::options().read(true).share_mode(0).open(&file)?;
        let (edit, active) = draft.edit(initial.schedule, revoked);
        assert!(matches!(
            writer.save(&paths, initial.prefs, vec![edit], draft.revision),
            Report::Unsaved
        ));
        drop(exclusive);

        // 解锁后到期，磁盘仍是原始基准，不能误报外部冲突而清掉撤权请求。
        assert_eq!(prefs::try_load_schedule(&paths)?, Some(initial.schedule));
        assert_eq!(active, Schedule::default());
        let Report::Saved(revision) =
            writer.save(&paths, initial.prefs, Vec::new(), draft.revision)
        else {
            panic!("expected to retry the pending revocation");
        };
        assert_eq!(prefs::load(&paths).schedule, revoked);
        let confirmed = draft.saved(revision).unwrap();
        assert_eq!(confirmed, revoked);
        let life = SyncLife::default();
        let tick = life.scheduled(paths, confirmed).unwrap();
        assert_eq!(tick.recv_blocking()?, Phase::ScheduleNoTargets);
        life.shutdown()
    }

    #[test]
    fn schedule_writer_ignores_early_receipts_even_when_the_selection_repeats() {
        let mut draft = ScheduleDraft::default();
        let off = Schedule::default();
        let selected = Schedule {
            minutes: Some(30),
            ..off
        };
        let (_, active) = draft.edit(off, selected);
        assert_eq!(active, off);
        let early = draft.revision;
        draft.edit(selected, off);
        draft.edit(off, selected);
        assert_eq!(draft.saved(early), None);
        let (_, active) = draft.edit(selected, selected);
        assert_eq!(active, off);
        assert_eq!(draft.saved(draft.revision), Some(selected));
        let (_, active) = draft.edit(selected, selected);
        assert_eq!(active, selected);
        assert_eq!(draft.saved(draft.revision), None);
    }

    #[test]
    fn new_presets_start_now_but_filtering_keeps_the_rolling_boundary() -> anyhow::Result<()> {
        let mut scope = Scope {
            timezone: "America/New_York".into(),
            ..Scope::default()
        };
        let mut cutoff = "2026-05-08T03:59:00Z".parse()?;
        let today = Scope {
            preset: "today".into(),
            ..scope.clone()
        };
        let midnight = "2026-05-08T04:00:00Z".parse()?;
        assert!(apply_scope(&mut scope, today, &mut cutoff, || midnight));
        let selected = scope.resolve(cutoff)?;
        assert_eq!(selected.filter.since, Some("2026-05-08".parse()?));
        assert_eq!(selected.filter.until, Some("2026-05-08".parse()?));

        let rolling = Scope {
            preset: "rolling24h".into(),
            ..scope.clone()
        };
        let now = "2026-05-08T05:10:00Z".parse()?;
        assert!(apply_scope(&mut scope, rolling, &mut cutoff, || now));
        let filtered = Scope {
            model: "gpt-5".into(),
            ..scope.clone()
        };
        assert!(apply_scope(&mut scope, filtered, &mut cutoff, || {
            now + chrono::Duration::hours(1)
        }));
        let selected = scope.resolve(cutoff)?;
        assert_eq!(selected.filter.model.as_deref(), Some("gpt-5"));
        assert_eq!(
            selected.window.rolling_bounds(),
            Some(("2026-05-07T05:10:00Z".parse()?, now))
        );
        Ok(())
    }
}
