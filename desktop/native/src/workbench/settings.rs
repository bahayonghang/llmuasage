//! A separate settings surface. The workspace stays mounted in the model so
//! drafts, cutoff, cursor history, scroll handles and detail focus survive.
mod appearance;
mod catalog;
mod controls;
mod flow;
mod quota;
mod reading;
mod schedule;
mod sources;
mod ssh;
mod sync;
mod view;

use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

use gpui::{
    AppContext, Context, Div, Entity, FocusHandle, ScrollHandle, Subscription, Task,
    WeakFocusHandle, Window, div, prelude::*, px,
};

use super::{
    Control, Edit, Page, Preferences, Report, Save, Sky, Workbench, field::Field, live_status,
};
use catalog::{AppearanceSection, Category, DetailSlot, MaterialCard, Row};

pub(super) const RECOVER_ORDER: isize = 8 + Category::ALL.len() as isize;

/// 各业务表单逐帧画出的控件，用来发现随回执或冲突一起消失的焦点。
struct FormStops<T = FocusHandle> {
    drawn: RefCell<Vec<(Row, T)>>,
    previous: RefCell<Vec<(Row, T)>>,
}

impl<T> Default for FormStops<T> {
    fn default() -> Self {
        Self {
            drawn: RefCell::default(),
            previous: RefCell::default(),
        }
    }
}

impl<T: PartialEq> FormStops<T> {
    fn draw(&self, row: Row, control: T) {
        self.drawn.borrow_mut().push((row, control));
    }

    fn shows(&self, control: &T) -> bool {
        let drawn = self.drawn.borrow();
        drawn.iter().any(|(_, stop)| stop == control)
    }

    /// 焦点停在上一帧有、本帧没有的控件上时，返回原来的表单。用户已移走的焦点不在此列。
    fn lost(&self, focused: Option<&T>) -> Option<Row> {
        let focused = focused.filter(|focus| !self.shows(focus))?;
        let previous = self.previous.borrow();
        let (row, _) = previous.iter().find(|(_, stop)| stop == focused)?;
        Some(*row)
    }

    fn finish(&self) {
        self.previous.replace(self.drawn.take());
    }
}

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
    places: [flow::Place; Category::ALL.len()],
    results: ScrollHandle,
    rows: [FocusHandle; Row::ALL.len()],
    stops: FormStops,
    font_picker: reading::FontPicker,
    number_picker: reading::FontPicker,
    sources: sources::SourcePane,
    ssh: ssh::SshPane,
    sync: sync::SyncPane,
    quota: quota::QuotaPane,
    reset_appearance: FocusHandle,
    reset_typography: FocusHandle,
    actions: super::controls::CommandStops,
    jump: Option<Row>,
    /// 搜索跳转后把目标行顶到列表上沿，本地配置读完后不再挪动滚动位置。
    landing: Cell<bool>,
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

    fn material_stop(&self, card: MaterialCard, cx: &gpui::App) -> FocusHandle {
        self.actions.focus(card.control(), card.order(), cx)
    }

    /// 这一项里唯一的控件，或整张表单的焦点。
    fn slot_focus(&self, slot: DetailSlot, cx: &gpui::App) -> Option<FocusHandle> {
        match slot {
            DetailSlot::Row(row) => Some(self.rows[row as usize].clone()),
            DetailSlot::Section(AppearanceSection::Material) => Some(self.reset_appearance.clone()),
            DetailSlot::Section(AppearanceSection::Typography) => {
                Some(self.reset_typography.clone())
            }
            DetailSlot::Material(card) => Some(self.material_stop(card, cx)),
            DetailSlot::Section(AppearanceSection::Theme) | DetailSlot::Auxiliary(_) => None,
        }
    }

    /// 表单控件共用固定顺序，在所属表单内按排列先后接受 Tab。
    fn form_stop(
        &self,
        row: Row,
        id: impl Into<gpui::ElementId>,
        order: isize,
        cx: &gpui::App,
    ) -> FocusHandle {
        let handle = self.actions.focus(id, order, cx);
        self.stops.draw(row, handle.clone());
        handle
    }

    fn composing(&self, cx: &Context<Workbench>) -> bool {
        self.search.read(cx).composing() || self.ssh.composing(cx) || self.sync.composing(cx)
    }

    /// 同类表单仍在读取本地配置，行高还会变化。
    fn loading(&self) -> bool {
        self.sources.loading() || self.ssh.loading() || self.sync.loading() || self.quota.loading()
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
        // 从浮层里进入设置时，返回后焦点应落在浮层的触发按钮上。
        self.close_popover(window, cx);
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
        let reset_appearance = handle(AppearanceSection::Material.reset_order());
        let reset_typography = handle(AppearanceSection::Typography.reset_order());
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
            places: Default::default(),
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
            actions: Default::default(),
            stops: FormStops::default(),
            jump: None,
            landing: Cell::default(),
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
        window.focus(&pane.categories[category as usize], cx);
        self.enter_category(category, cx);
        cx.notify();
    }

    /// 只有离开“数据与同步”才取消 SSH 测试或登记。类内操作不影响它们。
    fn enter_category(&mut self, category: Category, cx: &mut Context<Self>) {
        let Some(pane) = &mut self.settings else {
            return;
        };
        let previous = std::mem::replace(&mut pane.category, category);
        if previous == category {
            return;
        }
        if previous == Category::Data {
            pane.ssh.dismiss();
        }
        if category == Category::Data {
            self.load_ssh(cx);
        }
    }

    /// 各表单始终保留的重新读取或重试按钮，用来接替随回执或冲突消失的焦点。
    fn form_fallback(&self, pane: &Pane, row: Row, cx: &Context<Self>) -> Option<FocusHandle> {
        Some(match row {
            Row::Sources => pane.actions.focus("source-reload", 0, cx),
            Row::Ssh => pane.ssh.fallback(pane, cx),
            Row::Sync => pane.actions.focus("sync-reload", 0, cx),
            Row::Schedule => self.schedule_fallback(pane, cx),
            Row::Quota => pane.actions.focus("quota-reload", 0, cx),
            _ => return None,
        })
    }

    fn jump_to_setting(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = &mut self.settings else {
            return;
        };
        pane.jump = Some(row);
        pane.landing.set(true);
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
        window.focus(&pane.rows[row as usize], cx);
        self.enter_category(row.category(), cx);
        cx.notify();
    }

    /// 每次只退一层：输入法组字、搜索结果、SSH 确认或进行中的操作、搜索跳转、设置页。
    pub(super) fn back_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let narrow = self.reading.metrics().narrow(window.viewport_size().width);
        let Some(pane) = &mut self.settings else {
            return;
        };
        if pane.composing(cx) {
            cx.propagate();
            return;
        }
        if pane.searching(cx) || pane.show_search {
            pane.clear(window, cx);
            if narrow {
                window.focus(&pane.trigger, cx);
            } else {
                window.focus(&pane.search.read(cx).focus.clone(), cx);
            }
        } else if pane.ssh.interrupt(cx) {
            return;
        } else if pane.jump.take().is_some() {
            pane.highlight = None;
            pane.show_search = true;
            window.focus(&pane.search.read(cx).focus.clone(), cx);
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
            Row::Sources | Row::Ssh | Row::Sync | Row::Schedule | Row::Quota => return,
            Row::Language => return self.change_locale(index == 1, cx),
            Row::Theme => {
                if let Some(&choice) = appearance::ThemeChoice::ALL.get(index) {
                    return self.select_theme(choice, window, cx);
                }
                return;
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
                if let Some(&backdrop) = crate::prefs::Backdrop::ALL.get(index) {
                    return self.select_backdrop(backdrop, cx);
                }
                return;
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

#[cfg(test)]
mod tests {
    use super::{FormStops, Row};

    #[test]
    fn only_focus_left_on_a_removed_control_needs_a_replacement() {
        let stops = FormStops::default();
        let frame = |controls: &[&'static str], focused: Option<&'static str>| {
            for control in controls {
                stops.draw(Row::Quota, *control);
            }
            let lost = stops.lost(focused.as_ref());
            stops.finish();
            lost
        };
        // 表单刚出现时没有旧控件可以接替。
        assert_eq!(frame(&["reload", "toggle"], Some("search")), None);
        assert_eq!(frame(&["reload", "toggle"], Some("toggle")), None);
        assert_eq!(frame(&["reload"], Some("toggle")), Some(Row::Quota));
        // 控件消失前后，用户已经把焦点移到别处。
        for elsewhere in [Some("reload"), Some("search"), None] {
            frame(&["reload", "toggle"], Some("toggle"));
            assert_eq!(frame(&["reload"], elsewhere), None);
        }
        // 计划冲突时整组控件都会撤下。
        frame(&["interval"], Some("interval"));
        assert_eq!(frame(&[], Some("interval")), Some(Row::Quota));
    }
}
