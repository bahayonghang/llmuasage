//! A separate settings surface. The workspace stays mounted in the model so
//! drafts, cutoff, cursor history, scroll handles and detail focus survive.
mod appearance;
mod catalog;
mod controls;
mod quota;
mod reading;
mod schedule;
mod sources;
mod ssh;
mod sync;
mod view;

use std::{cell::RefCell, time::Duration};

use gpui::{
    AppContext, Context, Div, Entity, FocusHandle, ScrollHandle, Subscription, Task,
    WeakFocusHandle, Window, div, prelude::*, px,
};

use super::{
    Control, Edit, Page, Preferences, Report, Save, Sky, Workbench, field::Field, live_status,
};
use catalog::{Category, Row};

const RESET_APPEARANCE_ORDER: isize = 8 + Category::ALL.len() as isize;
const RESET_TYPOGRAPHY_ORDER: isize = RESET_APPEARANCE_ORDER + 1;
pub(super) const RECOVER_ORDER: isize = RESET_TYPOGRAPHY_ORDER + 1;

pub(super) struct Pane {
    invoker: WeakFocusHandle,
    category: Category,
    categories: [FocusHandle; Category::ALL.len()],
    category_scroll: ScrollHandle,
    back: FocusHandle,
    search: Entity<Field>,
    _observe: Subscription,
    trigger: FocusHandle,
    clear_search: FocusHandle,
    show_search: bool,
    scroll: [ScrollHandle; Category::ALL.len()],
    results: ScrollHandle,
    rows: [FocusHandle; Row::ALL.len()],
    expanded: Option<Row>,
    font_picker: reading::FontPicker,
    number_picker: reading::FontPicker,
    sources: sources::SourcePane,
    ssh: ssh::SshPane,
    sync: sync::SyncPane,
    quota: quota::QuotaPane,
    reset_appearance: FocusHandle,
    reset_typography: FocusHandle,
    visible: RefCell<catalog::VisibleIndexMap>,
    actions: super::controls::CommandStops,
    jump: Option<Row>,
    highlight: Option<Task<()>>,
    hint: Option<&'static str>,
}

fn search_label(p: Preferences) -> &'static str {
    p.tr("搜索设置", "Search settings")
}

fn search_hint(p: Preferences) -> &'static str {
    p.tr("搜索设置  Ctrl+F", "Search  Ctrl+F")
}

impl Pane {
    fn searching(&self, cx: &Context<Workbench>) -> bool {
        self.jump.is_none() && !self.search.read(cx).value.trim().is_empty()
    }

    fn clear(&mut self, window: &Window, cx: &mut Context<Workbench>) {
        self.jump = None;
        self.highlight = None;
        self.hint = None;
        self.show_search = false;
        self.search.update(cx, |field, cx| field.clear(window, cx));
    }

    pub(super) fn hint(
        &self,
        p: Preferences,
        window: &Window,
        narrow: bool,
    ) -> Option<&'static str> {
        if !window.last_input_was_keyboard() {
            return self.hint;
        }
        if self.back.is_focused(window) {
            return Some(p.tr("返回", "Back"));
        }
        if self.clear_search.is_focused(window) {
            return Some(p.tr("清空搜索", "Clear search"));
        }
        if !narrow {
            return None;
        }
        if self.trigger.is_focused(window) {
            return Some(search_label(p));
        }
        Category::ALL
            .into_iter()
            .find(|c| self.categories[*c as usize].is_focused(window))
            .map(|c| c.label(p))
    }
}

impl Workbench {
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            return;
        }
        let invoker = self.panel_invoker(window, &self.focus[Control::Settings as usize], cx);
        self.export.clear();
        self.timer = None;
        self.validation = None;
        self.hint = None;
        if self.page == Page::Overview {
            self.suspend_overview();
        } else if self.page == Page::Quota {
            self.leave_quota();
        }
        let p = self.prefs;
        let search = cx.new(|cx| Field::new(String::new(), search_label(p), search_hint(p), 6, cx));
        let observe = cx.observe(&search, |view, _, cx| {
            if let Some(pane) = &mut view.settings {
                pane.jump = None;
                pane.highlight = None;
                pane.results.set_offset(Default::default());
                cx.notify();
            }
        });
        let handle = |order| cx.focus_handle().tab_index(order).tab_stop(true);
        let rows = Row::ALL.map(|row| handle(row.order()));
        let categories = Category::ALL.map(|c| handle(8 + c as isize));
        let back = handle(4);
        let trigger = handle(5);
        let clear_search = handle(7);
        let reset_appearance = handle(RESET_APPEARANCE_ORDER);
        let reset_typography = handle(RESET_TYPOGRAPHY_ORDER);
        let pane = Pane {
            invoker,
            category: Category::General,
            categories,
            category_scroll: ScrollHandle::default(),
            back,
            trigger,
            clear_search,
            search,
            _observe: observe,
            show_search: false,
            scroll: Default::default(),
            results: ScrollHandle::default(),
            rows,
            font_picker: reading::FontPicker::new(reading::FontKind::Body, p, cx),
            number_picker: reading::FontPicker::new(reading::FontKind::Number, p, cx),
            sources: Default::default(),
            ssh: ssh::SshPane::new(p, cx),
            sync: Default::default(),
            quota: Default::default(),
            reset_appearance,
            reset_typography,
            visible: RefCell::default(),
            actions: Default::default(),
            expanded: None,
            jump: None,
            highlight: None,
            hint: None,
        };
        window.focus(&pane.back, cx);
        self.settings = Some(pane);
        self.load_families(cx);
        self.request_sources(sources::Action::Reload, cx);
        self.sync_settings(false, cx);
        self.request_quota_setting(None, cx);
        cx.notify();
    }

    pub(super) fn search_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = &mut self.settings {
            if pane.jump.is_some() {
                pane.clear(window, cx);
            }
            pane.jump = None;
            pane.highlight = None;
            pane.show_search = true;
            window.focus(&pane.search.read(cx).focus.clone(), cx);
            cx.notify();
        }
    }

    fn select_category(&mut self, category: Category, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = &mut self.settings else {
            return;
        };
        pane.clear(window, cx);
        pane.category = category;
        pane.ssh.dismiss();
        pane.expanded = match category {
            Category::Sources => Some(Row::Sources),
            Category::Ssh => Some(Row::Ssh),
            Category::Sync => Some(Row::Sync),
            Category::Schedule => Some(Row::Schedule),
            Category::Quota => Some(Row::Quota),
            _ => None,
        };
        window.focus(&pane.categories[category as usize], cx);
        if category == Category::Ssh {
            self.load_ssh(cx);
        }
        cx.notify();
    }

    fn reveal_setting(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = &mut self.settings else {
            return;
        };
        let inline_row = matches!(
            row,
            Row::Language | Row::Refresh | Row::Size | Row::Scale | Row::Density
        );
        if pane.searching(cx) {
            pane.jump = Some(row);
            pane.category = row.category();
            pane.show_search = false;
            let delay = cx.background_executor().timer(Duration::from_millis(1800));
            pane.highlight = Some(cx.spawn(async move |this, cx| {
                delay.await;
                let _ = this.update(cx, |view, cx| {
                    if let Some(pane) = &mut view.settings {
                        pane.highlight = None;
                        cx.notify();
                    }
                });
            }));
            pane.expanded = (!inline_row).then_some(row);
        } else {
            pane.highlight = None;
            pane.expanded = if inline_row {
                None
            } else {
                (pane.expanded != Some(row)).then_some(row)
            };
        }
        if let Some(index) = pane.visible.borrow().index_of_row(row) {
            pane.scroll[pane.category as usize].scroll_to_top_of_item(index);
        }
        window.focus(&pane.rows[row as usize], cx);
        let expanded = pane.expanded;
        if expanded == Some(Row::Ssh) {
            self.load_ssh(cx);
        } else {
            pane.ssh.dismiss();
        }
        if matches!(expanded, Some(Row::Family | Row::NumberFont)) {
            self.prepare_font_picker(row, window, cx);
        }
        cx.notify();
    }

    pub(super) fn back_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let narrow = self.reading.metrics().narrow(window.viewport_size().width);
        let Some(pane) = &mut self.settings else {
            return;
        };
        if pane.expanded == Some(Row::Ssh) && !pane.searching(cx) && self.back_ssh(window, cx) {
            return;
        }
        let Some(pane) = &mut self.settings else {
            return;
        };
        if pane.search.read(cx).composing() || pane.font_filter_composing(cx) {
            cx.propagate();
            return;
        }
        if pane.jump.take().is_some() {
            pane.highlight = None;
            pane.expanded = None;
            pane.show_search = true;
            window.focus(&pane.search.read(cx).focus.clone(), cx);
        } else if pane.searching(cx) || pane.show_search {
            pane.clear(window, cx);
            if narrow {
                window.focus(&pane.trigger, cx);
            } else {
                window.focus(&pane.search.read(cx).focus.clone(), cx);
            }
        } else if let Some(row) = pane.expanded.take() {
            window.focus(&pane.rows[row as usize], cx);
        } else {
            let pane = self.settings.take().unwrap();
            let caller = pane.invoker.upgrade();
            window.focus(
                caller
                    .as_ref()
                    .unwrap_or(&self.focus[Control::Settings as usize]),
                cx,
            );
            self.reload_options(cx);
            // Compare the version of what will actually be shown. Data may
            // already have changed before Settings opened, and an in-flight
            // read may have finished while the report was hidden.
            let pinned = match self.page {
                Page::Overview => self
                    .summary
                    .as_ref()
                    .and_then(|s| s.as_ref().ok()?.revision.clone()),
                Page::Records => self.records.revision(),
                Page::Sessions => self.sessions.revision(),
                Page::Behavior => self.behavior.revision(),
                Page::Usage => self.usage.revision(),
                Page::Status => self.status.revision(),
                Page::Quota => None,
            };
            if self.page == Page::Overview && self.resume_overview() {
                self.load(cx);
            } else if let Some(revision) = pinned {
                let reader = self.reader.clone();
                let paths = self.paths.clone();
                let check = cx.background_spawn(async move {
                    reader.current_revision(&paths).ok() == Some(revision)
                });
                self.validation = Some(cx.spawn(async move |this, cx| {
                    let unchanged = check.await;
                    let _ = this.update(cx, |view, cx| {
                        view.expired |= !unchanged;
                        view.schedule(cx);
                        cx.notify();
                    });
                }));
            } else if self.page == Page::Quota {
                // Re-entering Quota starts from its current shared cache. The
                // previous request and disclosure state were dropped on exit.
                self.load_quota(false, cx);
            } else {
                self.schedule(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn reload_notice(&self, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let order = super::Slot::Body.order();
        let label = p.tr("重新加载", "Reload");
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(live_status(
                "workspace-expired",
                p.tr(
                    "数据已变化或无法核验，请重新加载。",
                    "Data changed or could not be verified. Reload to continue.",
                ),
            ))
            .child(
                super::filters::action("reload-workspace", label, order, false, sky)
                    .track_focus(self.reload_focus.handle(order, cx))
                    .on_click(cx.listener(|view, _, _, cx| view.reload(true, cx))),
            )
    }

    pub(super) fn handle_report(&mut self, report: Report, cx: &mut Context<Self>) {
        match report {
            Report::Saved(revision) => {
                if let Some(schedule) = self.schedule_draft.saved(revision) {
                    self.reschedule_sync(schedule, cx);
                } else if !self.save_failed {
                    return;
                }
                self.save_failed = false;
            }
            Report::Unsaved => self.save_failed = true,
            Report::ScheduleConflict { unsaved } => {
                self.schedule_draft.pending = None;
                self.save_failed = unsaved;
                // 到期核对发现冲突时，窗口已停表。保存回执不应清掉这次暂停原因。
                if !self.schedule_conflict {
                    self.schedule_conflict = true;
                    self.reschedule_sync(crate::prefs::Schedule::default(), cx);
                }
            }
            Report::ScheduleReloaded(schedule) => {
                self.schedule_conflict = false;
                self.reschedule_sync(schedule, cx);
            }
            Report::Damaged => {
                self.schedule_draft.pending = None;
                self.prefs.damaged = true;
                self.schedule_conflict = false;
                self.save_failed = false;
                self.reschedule_sync(crate::prefs::Schedule::default(), cx);
            }
            Report::Reloaded(profile) => {
                self.schedule_conflict = false;
                self.prefs = profile.prefs;
                self.reading = profile.reading;
                self.resolve_family(cx);
                self.resolve_number_family(cx);
                self.auto_refresh_ms = profile.auto_refresh_ms;
                self.reschedule_sync(profile.schedule, cx);
                self.save_failed = false;
                self.export.clear();
                self.localize_search(cx);
                self.schedule(cx);
            }
        }
        cx.notify();
    }

    fn localize_search(&self, cx: &mut Context<Self>) {
        self.localize_picker(cx);
        if let Some(pane) = &self.settings {
            pane.ssh.localize(self.prefs, cx);
            pane.sync.translate(self.prefs, cx);
            pane.font_picker.localize(self.prefs, cx);
            pane.number_picker.localize(self.prefs, cx);
            pane.search.update(cx, |field, _| {
                field.set_labels(search_label(self.prefs), search_hint(self.prefs))
            });
        }
    }

    pub(super) fn change_locale(&mut self, english: bool, cx: &mut Context<Self>) {
        self.prefs.english = english;
        self.export.clear();
        self.localize_search(cx);
        self.save_preferences(vec![Edit::Locale(english)]);
        cx.notify();
    }

    pub(super) fn switch_theme(&mut self, cx: &mut Context<Self>) {
        self.prefs.toggle_theme();
        self.save_theme(cx);
    }

    fn save_theme(&mut self, cx: &mut Context<Self>) {
        self.save_preferences(vec![Edit::Theme {
            light: self.prefs.light,
            follow: self.prefs.follow_system,
            oled: self.prefs.oled,
        }]);
        cx.notify();
    }

    fn choose(
        &mut self,
        row: Row,
        index: usize,
        choice: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let change = match row {
            Row::Sources | Row::Ssh | Row::Sync | Row::Quota => return,
            Row::Schedule => {
                let minutes = crate::prefs::Schedule::INTERVALS[index];
                return self.change_schedule(schedule::Change::Interval(minutes), cx);
            }
            Row::Language => return self.change_locale(index == 1, cx),
            Row::Theme => {
                self.prefs.oled = false;
                self.prefs.follow_system = index == 0;
                self.prefs.light = index == 1;
                self.prefs.system_changed(matches!(
                    window.appearance(),
                    gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
                ));
                return self.save_theme(cx);
            }
            Row::Family => {
                self.reading.family = choice.into();
                self.resolve_family(cx);
                Edit::FontFamily(choice.into())
            }
            Row::NumberFont => {
                self.reading.number_font = (index > 0).then(|| choice.into());
                self.resolve_number_family(cx);
                Edit::NumberFont(self.reading.number_font.clone())
            }
            Row::Size => {
                self.reading.text_size = catalog::SIZES[index];
                Edit::TextSize(self.reading.text_size)
            }
            Row::Scale => {
                self.reading.ui_scale = catalog::SCALES[index];
                Edit::UiScale(self.reading.ui_scale)
            }
            Row::Density => {
                self.reading.density = crate::prefs::Density::ALL[index];
                Edit::Density(self.reading.density)
            }
            Row::Material => {
                self.prefs.backdrop = if index == 1 {
                    crate::prefs::Backdrop::Solid
                } else {
                    crate::prefs::Backdrop::Mica
                };
                Edit::Backdrop(self.prefs.backdrop)
            }
            Row::Refresh => {
                self.auto_refresh_ms = crate::prefs::REFRESH_INTERVALS_MS[index];
                Edit::Refresh(self.auto_refresh_ms)
            }
        };
        self.save_preferences(vec![change]);
        cx.notify();
    }
}
