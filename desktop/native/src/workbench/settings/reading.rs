use std::ops::Range;

use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, Pixels, Role,
    ScrollStrategy, SharedString, Size, Subscription, UniformListScrollHandle, Window, div,
    prelude::*, px, rgb, size, text, uniform_list,
};

use super::{
    Field, Pane, Preferences, Row, Sky, Workbench,
    catalog::{AppearanceSection, DetailSlot},
    controls::{reset_height, section_header, setting_card, value_button, value_hover_style},
};
use crate::{
    prefs::Reading,
    theme,
    theme::{Chrome, Metrics},
    workbench::{controls::Reveal, icon::Icon, live_status, popover::Surface},
};

const MAX_LIST_HEIGHT: f32 = 264.;

fn font_list_visible_rows(row_h: Pixels) -> usize {
    ((MAX_LIST_HEIGHT / f32::from(row_h).max(1.)).floor() as usize).clamp(3, 6)
}

/// 浮层内容的期望尺寸。与匹配数量无关，搜索和加载都不会让浮层变高变矮。
fn font_picker_size(metrics: Metrics) -> Size<Pixels> {
    let row_h = metrics.target();
    size(
        metrics.text(360.).max(px(360.)),
        // 搜索框占一行，列表另有上下各 1 px 的边框。
        row_h * (font_list_visible_rows(row_h) + 1) as f32 + metrics.gap(8.) + px(2.),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FontKind {
    Body,
    Number,
}

impl FontKind {
    pub(super) fn of(row: Row) -> Option<Self> {
        match row {
            Row::Family => Some(Self::Body),
            Row::NumberFont => Some(Self::Number),
            _ => None,
        }
    }

    fn row(self) -> Row {
        match self {
            Self::Body => Row::Family,
            Self::Number => Row::NumberFont,
        }
    }

    fn popover(self) -> &'static str {
        match self {
            Self::Body => "font-picker",
            Self::Number => "number-font-picker",
        }
    }

    fn picker_mut(self, pane: &mut Pane) -> &mut FontPicker {
        match self {
            Self::Body => &mut pane.font_picker,
            Self::Number => &mut pane.number_picker,
        }
    }

    fn picker(self, pane: &Pane) -> &FontPicker {
        match self {
            Self::Body => &pane.font_picker,
            Self::Number => &pane.number_picker,
        }
    }

    fn filter_labels(self, p: Preferences) -> (&'static str, &'static str) {
        match self {
            Self::Body => (
                p.tr("筛选正文字体", "Filter body fonts"),
                p.tr("输入字体名称筛选…", "Filter by font name…"),
            ),
            Self::Number => (
                p.tr("筛选等宽数字字体", "Filter number fonts"),
                p.tr("输入等宽字体名称筛选…", "Filter monospace fonts…"),
            ),
        }
    }

    fn list_label(self, p: Preferences) -> &'static str {
        match self {
            Self::Body => p.tr("本机正文字体列表", "Local body fonts"),
            Self::Number => p.tr("本机等宽数字字体列表", "Local monospace number fonts"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListMove {
    Up,
    Down,
    Home,
    End,
    PageUp(usize),
    PageDown(usize),
}

pub(super) fn clamp_active_index(current: usize, count: usize) -> usize {
    if count == 0 {
        0
    } else {
        current.min(count - 1)
    }
}

pub(super) fn move_active_index(current: usize, count: usize, action: ListMove) -> usize {
    if count == 0 {
        return 0;
    }
    let cur = current.min(count - 1);
    match action {
        ListMove::Up => cur.saturating_sub(1),
        ListMove::Down => (cur + 1).min(count - 1),
        ListMove::Home => 0,
        ListMove::End => count - 1,
        ListMove::PageUp(page) => cur.saturating_sub(page.max(1)),
        ListMove::PageDown(page) => (cur + page.max(1)).min(count - 1),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum NumberFontChoice {
    Auto,
    Family(String),
}

pub(super) struct FontPicker {
    pub(super) filter: Entity<Field>,
    _observe: Subscription,
    pub(super) list: FocusHandle,
    pub(super) scroll: UniformListScrollHandle,
    pub(super) active: usize,
    pub(super) last_query: String,
    kind: FontKind,
}

impl FontPicker {
    pub(super) fn new(kind: FontKind, p: Preferences, cx: &mut Context<Workbench>) -> Self {
        let filter_id = match kind {
            FontKind::Body => "font-filter",
            FontKind::Number => "number-font-filter",
        };
        let (label, hint) = kind.filter_labels(p);
        let filter =
            cx.new(|cx| Field::new(String::new(), label, hint, 0, cx).named(filter_id, false));
        let observe = cx.observe(&filter, move |view, field, cx| {
            let query = field.read(cx).value.clone();
            if let Some(pane) = &mut view.settings {
                let picker = kind.picker_mut(pane);
                if picker.last_query != query {
                    picker.last_query = query;
                    picker.active = 0;
                    picker.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
                cx.notify();
            }
        });
        Self {
            filter,
            _observe: observe,
            list: cx.focus_handle().tab_index(1).tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            active: 0,
            last_query: String::new(),
            kind,
        }
    }

    pub(super) fn localize(&self, p: Preferences, cx: &mut Context<Workbench>) {
        let (label, hint) = self.kind.filter_labels(p);
        self.filter
            .update(cx, |field, _| field.set_labels(label, hint));
    }

    pub(super) fn reset(&mut self, window: &Window, cx: &mut Context<Workbench>) {
        self.active = 0;
        self.last_query.clear();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.filter.update(cx, |field, cx| field.clear(window, cx));
    }

    fn page_size(&self, row_height: gpui::Pixels) -> usize {
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        ((height / row_height).floor() as usize).max(1)
    }
}

fn typography_reset_reading(reading: &mut Reading) {
    *reading = Reading::default();
}

impl Workbench {
    pub(super) fn load_families(&mut self, cx: &mut Context<Self>) {
        if self.families.is_some() && self.number_families.is_some() {
            return;
        }
        let system = cx.text_system().clone();
        let enumerate = cx.background_spawn(async move {
            let mut names = system.all_font_names();
            let fonts = theme::LocalFonts::installed();
            names.retain(|name| {
                !name.trim().is_empty()
                    && !name.starts_with('@')
                    && !name.chars().any(char::is_control)
                    && fonts.readable(name)
            });
            names.sort_by_cached_key(|name| (name != "Segoe UI", name.to_lowercase()));
            names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            let mono_names = theme::enumerate_number_fonts(&system);
            (names, mono_names)
        });
        cx.spawn(async move |this, cx| {
            let (names, mono_names) = enumerate.await;
            let _ = this.update(cx, |view, cx| {
                view.families = Some(names);
                view.number_families = Some(mono_names);
                if view.settings.is_some() {
                    // 列表可能在读完之前就已打开，这时才知道当前字体排在第几。
                    for kind in [FontKind::Body, FontKind::Number] {
                        view.aim_font_picker(kind, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn resolve_family(&mut self, cx: &Context<Self>) {
        self.font = theme::body_font(cx.text_system(), &self.reading.family);
    }

    pub(super) fn resolve_number_family(&mut self, cx: &Context<Self>) {
        self.numbers =
            theme::resolve_number_family(cx.text_system(), self.reading.number_font.as_deref());
    }

    /// 没有筛选词时，把高亮移到当前字体并滚动到可见处。
    fn aim_font_picker(&mut self, kind: FontKind, cx: &Context<Self>) {
        let active = match kind {
            FontKind::Body => self
                .matching_families("")
                .iter()
                .position(|name| name.eq_ignore_ascii_case(&self.reading.family)),
            FontKind::Number => self.reading.number_font.as_deref().and_then(|saved| {
                self.matching_number_choices("")
                    .iter()
                    .position(|choice| match choice {
                        NumberFontChoice::Auto => false,
                        NumberFontChoice::Family(name) => name.eq_ignore_ascii_case(saved),
                    })
            }),
        }
        .unwrap_or(0);
        if let Some(pane) = &mut self.settings {
            let picker = kind.picker_mut(pane);
            if picker.filter.read(cx).value.trim().is_empty() {
                picker.active = active;
                picker.scroll.scroll_to_item(active, ScrollStrategy::Center);
            }
        }
    }

    fn open_font_picker(&mut self, kind: FontKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = &mut self.settings else {
            return;
        };
        let trigger = pane.rows[kind.row() as usize].clone();
        let picker = kind.picker_mut(pane);
        picker.reset(window, cx);
        let filter = picker.filter.clone();
        self.aim_font_picker(kind, cx);
        let first = filter.read(cx).focus.clone();
        self.open_popover(kind.popover(), &trigger, &first, vec![filter], window, cx);
    }

    pub(super) fn font_picker_open(&self, row: Row) -> bool {
        FontKind::of(row).is_some_and(|kind| self.popover_open(kind.popover()))
    }

    /// 设置行右侧的当前字体按钮，点开后在浮层里搜索和试用字体。
    pub(super) fn font_button(&self, kind: FontKind, sky: Sky, cx: &Context<Self>) -> Div {
        let pane = self.settings.as_ref().unwrap();
        let row = kind.row();
        let label = row.title(self.prefs);
        let focus = &pane.rows[row as usize];
        let button = value_button(
            row.identity().0,
            label,
            self.setting_summary(row),
            self.popover_open(kind.popover()),
            focus,
            sky,
        )
        .on_click(cx.listener(move |view, _, window, cx| view.open_font_picker(kind, window, cx)));
        let surface = Surface {
            id: kind.popover(),
            label,
            content: font_picker_size(sky.metrics),
        };
        let host = self.with_popover(button, surface, sky, cx, move |view, room, cx| {
            view.render_font_picker(kind, room, sky, cx)
        });
        // 只在按钮本身露不全时滚动。关闭浮层、焦点回来时页面因此不动。
        Reveal::child(
            div().min_w_0().max_w_full().child(host),
            self.reveal.targets(focus).then_some(0),
            &pane.scroll[row.category() as usize],
        )
    }

    pub(super) fn reset_typography(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        typography_reset_reading(&mut self.reading);
        self.resolve_family(cx);
        self.resolve_number_family(cx);
        if let Some(pane) = &mut self.settings {
            pane.font_picker.reset(window, cx);
            pane.number_picker.reset(window, cx);
            window.focus(&pane.reset_typography, cx);
        }
        self.save_preferences(self.reading.edits());
        cx.notify();
    }

    pub(super) fn typography_entries(
        &self,
        chrome: Chrome,
        stack: bool,
        cx: &Context<Self>,
    ) -> Vec<(DetailSlot, AnyElement)> {
        let p = self.prefs;
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let reset = chrome
            .button(
                "typography-reset",
                p.tr("重置排版默认", "Reset typography"),
                Icon::Refresh,
                false,
            )
            .accessibility_id("typography-reset")
            .h(reset_height(sky))
            .track_focus(&pane.reset_typography)
            .on_click(cx.listener(|view, _, window, cx| view.reset_typography(window, cx)))
            .into_any_element();
        let mut entries = vec![(
            DetailSlot::Section(AppearanceSection::Typography),
            section_header(
                AppearanceSection::Typography.identity(),
                AppearanceSection::Typography.title(p),
                Some(reset),
                sky,
            )
            .into_any_element(),
        )];
        for row in [
            Row::Family,
            Row::NumberFont,
            Row::Size,
            Row::Scale,
            Row::Density,
        ] {
            entries.push((
                DetailSlot::Row(row),
                self.setting_row(row, chrome, stack, cx).into_any_element(),
            ));
        }
        entries.push((
            DetailSlot::Auxiliary("typography-preview"),
            setting_card(chrome, false)
                .id("typography-preview")
                .accessibility_id("typography-preview")
                .role(Role::Group)
                .aria_label(p.tr("排版实时预览", "Live typography preview"))
                .px(sky.metrics.gap(16.))
                .py(sky.metrics.gap(12.))
                .child(self.reading_preview(sky))
                .into_any_element(),
        ));
        entries
    }

    pub(super) fn matches_setting(&self, row: Row, query: &str) -> bool {
        row.matches(query)
            || (row == Row::Family && !self.matching_families(query).is_empty())
            || (row == Row::NumberFont && !self.matching_number_families(query).is_empty())
    }

    fn matching_families(&self, query: &str) -> Vec<&String> {
        let needle = query.trim().to_lowercase();
        self.families
            .iter()
            .flatten()
            .filter(|name| needle.is_empty() || name.to_lowercase().contains(&needle))
            .collect()
    }

    fn matching_number_families(&self, query: &str) -> Vec<&String> {
        let needle = query.trim().to_lowercase();
        self.number_families
            .iter()
            .flatten()
            .filter(|name| needle.is_empty() || name.to_lowercase().contains(&needle))
            .collect()
    }

    fn auto_number_font_name(&self) -> &str {
        if self.reading.number_font.is_none() {
            self.numbers
        } else {
            self.number_families
                .as_ref()
                .and_then(|list| list.first())
                .map(String::as_str)
                .unwrap_or(self.numbers)
        }
    }

    fn matching_number_choices(&self, query: &str) -> Vec<NumberFontChoice> {
        let needle = query.trim().to_lowercase();
        let auto_name = self.auto_number_font_name();
        let auto_label = self.prefs.tr("自动", "Auto");
        let include_auto = needle.is_empty()
            || "auto".contains(&needle)
            || "自动".contains(&needle)
            || auto_label.to_lowercase().contains(&needle)
            || auto_name.to_lowercase().contains(&needle);
        let mut choices = Vec::new();
        if include_auto {
            choices.push(NumberFontChoice::Auto);
        }
        choices.extend(
            self.matching_number_families(query)
                .into_iter()
                .cloned()
                .map(NumberFontChoice::Family),
        );
        choices
    }

    fn commit_font_choice(
        &mut self,
        kind: FontKind,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = &self.settings else {
            return;
        };
        let query = kind.picker(pane).filter.read(cx).value.clone();
        match kind {
            FontKind::Body => {
                let names = self.matching_families(&query);
                let Some(name) = names.get(clamp_active_index(index, names.len())) else {
                    return;
                };
                let selected = (*name).clone();
                self.choose(Row::Family, 0, &selected, window, cx);
            }
            FontKind::Number => {
                let choices = self.matching_number_choices(&query);
                let Some(choice) = choices.get(clamp_active_index(index, choices.len())) else {
                    return;
                };
                match choice {
                    NumberFontChoice::Auto => self.choose(Row::NumberFont, 0, "", window, cx),
                    NumberFontChoice::Family(name) => {
                        let selected = name.clone();
                        self.choose(Row::NumberFont, 1, &selected, window, cx);
                    }
                }
            }
        }
    }

    fn handle_font_filter_key(
        &mut self,
        kind: FontKind,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let Some(pane) = self.settings.as_ref() else {
            return;
        };
        let picker = kind.picker(pane);
        let field = picker.filter.read(cx);
        if field.composing() {
            return;
        }
        let query = field.value.clone();
        let active_raw = picker.active;
        let count = match kind {
            FontKind::Body => self.matching_families(&query).len(),
            FontKind::Number => self.matching_number_choices(&query).len(),
        };
        if count == 0 {
            return;
        }
        let active = clamp_active_index(active_raw, count);
        match event.keystroke.key.as_str() {
            "down" => {
                if let Some(pane) = &mut self.settings {
                    let picker = kind.picker_mut(pane);
                    picker.active = active;
                    let list_focus = picker.list.clone();
                    picker
                        .scroll
                        .scroll_to_item(active, ScrollStrategy::Nearest);
                    window.focus(&list_focus, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "enter" => {
                self.commit_font_choice(kind, active, window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn handle_font_list_key(
        &mut self,
        kind: FontKind,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let Some(pane) = self.settings.as_ref() else {
            return;
        };
        let picker = kind.picker(pane);
        let query = picker.filter.read(cx).value.clone();
        let active_raw = picker.active;
        let row_h = self.reading.metrics().target();
        let page = picker.page_size(row_h);
        let count = match kind {
            FontKind::Body => self.matching_families(&query).len(),
            FontKind::Number => self.matching_number_choices(&query).len(),
        };
        if count == 0 {
            return;
        }
        let key = event.keystroke.key.as_str();
        let current = clamp_active_index(active_raw, count);
        if key == "enter" || key == "space" {
            self.commit_font_choice(kind, current, window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if key == "up" && current == 0 {
            let Some(pane) = self.settings.as_ref() else {
                return;
            };
            let filter_focus = kind.picker(pane).filter.read(cx).focus.clone();
            window.focus(&filter_focus, cx);
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let action = match key {
            "up" => ListMove::Up,
            "down" => ListMove::Down,
            "home" => ListMove::Home,
            "end" => ListMove::End,
            "pageup" => ListMove::PageUp(page),
            "pagedown" => ListMove::PageDown(page),
            _ => return,
        };
        if let Some(pane) = &mut self.settings {
            let picker = kind.picker_mut(pane);
            let next = move_active_index(current, count, action);
            picker.active = next;
            picker.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn render_font_picker(
        &self,
        kind: FontKind,
        room: Size<Pixels>,
        sky: Sky,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = self.prefs;
        let Some(pane) = &self.settings else {
            return div().into_any_element();
        };
        let picker = kind.picker(pane);
        let query = picker.filter.read(cx).value.clone();
        let (list_id, item_prefix, count_num, count_unit, loaded) = match kind {
            FontKind::Body => {
                let names = self.matching_families(&query);
                let count = names.len();
                let unit = if p.english { "fonts" } else { "个字体" };
                (
                    "font-list",
                    "font-option",
                    count.to_string(),
                    unit,
                    self.families.is_some(),
                )
            }
            FontKind::Number => {
                let choices = self.matching_number_choices(&query);
                let count = choices.len();
                let unit = if p.english { "options" } else { "项" };
                (
                    "number-font-list",
                    "number-font-option",
                    count.to_string(),
                    unit,
                    self.number_families.is_some(),
                )
            }
        };
        let list_focus = picker.list.clone();
        let scroll = picker.scroll.clone();
        let row_h = sky.metrics.target();

        let body_names: Vec<String> = if kind == FontKind::Body {
            self.matching_families(&query)
                .into_iter()
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let number_choices: Vec<NumberFontChoice> = if kind == FontKind::Number {
            self.matching_number_choices(&query)
        } else {
            Vec::new()
        };
        let count = match kind {
            FontKind::Body => body_names.len(),
            FontKind::Number => number_choices.len(),
        };
        let active = clamp_active_index(picker.active, count);
        let current_body = self.reading.family.clone();
        let current_number = self.reading.number_font.clone();
        let auto_name = self.auto_number_font_name().to_owned();
        let auto_label = p.tr("自动", "Auto");

        // 空列表与有内容时占同样的位置，高度由浮层决定。
        let list_frame = div()
            .id(list_id)
            .w_full()
            .flex_1()
            .min_h(row_h * 2.)
            .flex()
            .flex_col()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(sky.divider));
        let list = if count == 0 {
            let empty_text = if !loaded {
                match kind {
                    FontKind::Body => p.tr("正在读取本机字体…", "Reading local fonts…"),
                    FontKind::Number => p.tr("正在读取等宽数字字体…", "Reading monospace fonts…"),
                }
            } else if query.trim().is_empty() {
                match kind {
                    FontKind::Body => p.tr("无法列出本机字体。", "Local fonts unavailable."),
                    FontKind::Number => {
                        p.tr("未检测到等宽数字字体。", "No monospace number fonts found.")
                    }
                }
            } else {
                p.tr("没有匹配的字体。", "No matching fonts.")
            };
            list_frame.p(px(12.)).child(
                live_status("font-list-status", empty_text)
                    .accessibility_id("font-list-status")
                    .text_color(rgb(sky.secondary)),
            )
        } else {
            let focus_for_rows = list_focus.clone();
            let uniform = uniform_list(
                (list_id, 1usize),
                count,
                cx.processor(move |_, range: Range<usize>, window, cx| {
                    let focused = focus_for_rows.is_focused(window);
                    range
                        .map(|rank| {
                            let is_active = rank == active;
                            let (label, sample_font, sample_text, is_applied, aria_label) =
                                match kind {
                                    FontKind::Body => {
                                        let name = body_names[rank].clone();
                                        let applied = name.eq_ignore_ascii_case(&current_body);
                                        (
                                            name.clone(),
                                            SharedString::from(name.clone()),
                                            "Aa 0123",
                                            applied,
                                            name,
                                        )
                                    }
                                    FontKind::Number => match &number_choices[rank] {
                                        NumberFontChoice::Auto => {
                                            let title = format!("{auto_label} ({auto_name})");
                                            let applied = current_number.is_none();
                                            (
                                                title.clone(),
                                                SharedString::from(auto_name.clone()),
                                                "0123456789",
                                                applied,
                                                title,
                                            )
                                        }
                                        NumberFontChoice::Family(name) => {
                                            let applied =
                                                current_number.as_deref().is_some_and(|saved| {
                                                    saved.eq_ignore_ascii_case(name)
                                                });
                                            (
                                                name.clone(),
                                                SharedString::from(name.clone()),
                                                "0123456789",
                                                applied,
                                                name.clone(),
                                            )
                                        }
                                    },
                                };
                            let row_list_focus = focus_for_rows.clone();
                            div()
                                .id((item_prefix, rank))
                                .accessibility_id(format!("{item_prefix}-{rank}"))
                                .role(Role::ListBoxOption)
                                .aria_label(aria_label)
                                .aria_position_in_set(rank + 1)
                                .aria_size_of_set(count)
                                .aria_selected(if focused { is_active } else { is_applied })
                                .when(is_active, |el| el.aria_active_descendant())
                                .h(row_h)
                                .w_full()
                                .min_w_0()
                                .px(px(12.))
                                .rounded(px(4.))
                                .border_2()
                                .border_color(gpui::transparent_black())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.))
                                .when(is_applied, |el| {
                                    el.bg(rgb(sky.input_wash))
                                        .text_color(rgb(sky.input))
                                        .font_weight(FontWeight::SEMIBOLD)
                                })
                                .when(!is_applied, |el| el.text_color(rgb(sky.ink)))
                                // 焦点在搜索框时也标出高亮项，回车应用的就是它。
                                .when(is_active, |el| {
                                    if focused {
                                        sky.focus_outline(el)
                                    } else {
                                        el.border_color(rgb(sky.control_edge))
                                    }
                                })
                                .hover(move |s| value_hover_style(sky, s))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .when(is_applied, |el| {
                                            el.child(Icon::Done.sized(sky.metrics.px(16.)))
                                        })
                                        .child(div().min_w_0().truncate().child(label)),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_family(sample_font)
                                        .text_color(rgb(if is_applied {
                                            sky.input
                                        } else {
                                            sky.secondary
                                        }))
                                        .child(sample_text),
                                )
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if let Some(pane) = &mut view.settings {
                                        kind.picker_mut(pane).active = rank;
                                    }
                                    window.focus(&row_list_focus, cx);
                                    view.commit_font_choice(kind, rank, window, cx);
                                }))
                        })
                        .collect()
                }),
            )
            .track_scroll(&scroll)
            .w_full()
            .flex_1()
            .min_h_0();
            list_frame
                .accessibility_id(list_id)
                .role(Role::ListBox)
                .aria_label(kind.list_label(p))
                .track_focus(&list_focus)
                .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    view.handle_font_list_key(kind, event, window, cx);
                }))
                .child(uniform)
        };
        let notices = self
            .font_notice(kind)
            .into_iter()
            .chain((kind == FontKind::Number && !loaded && count > 0).then(|| {
                p.tr("正在读取等宽数字字体…", "Reading monospace fonts…")
                    .to_owned()
            }))
            .chain(self.unsaved_notice().map(str::to_owned));

        div()
            .w_full()
            .min_h(room.height)
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .on_key_down(cx.listener(
                                move |view, event: &KeyDownEvent, window, cx| {
                                    view.handle_font_filter_key(kind, event, window, cx);
                                },
                            ))
                            .child(Field::view(&picker.filter, sky)),
                    )
                    .child(
                        div()
                            .id("font-count")
                            .accessibility_id("font-count")
                            .role(Role::Status)
                            .aria_label(format!("{count_num} {count_unit}"))
                            .flex_shrink_0()
                            .flex()
                            .items_baseline()
                            .gap(px(4.))
                            .text_color(rgb(sky.secondary))
                            .child(div().font_family(sky.numbers).child(count_num))
                            .child(count_unit),
                    ),
            )
            .child(list)
            .children(notices.map(|message| {
                div()
                    .flex_shrink_0()
                    .text_color(rgb(sky.secondary))
                    .child(text!(message))
            }))
            .into_any_element()
    }

    pub(super) fn font_notice(&self, kind: FontKind) -> Option<String> {
        match kind {
            FontKind::Body => self.fallback_notice(),
            FontKind::Number => self.number_fallback_notice(),
        }
    }

    /// 选择已经生效却没有存下来时，就在浮层里说明，不必先关掉它去看页面顶部。
    fn unsaved_notice(&self) -> Option<&'static str> {
        if self.prefs.damaged {
            Some(self.prefs.tr(
                "偏好只读，更改仅本次生效。",
                "Preferences are read-only. Changes apply to this session only.",
            ))
        } else if self.save_failed {
            Some(self.prefs.tr(
                "保存失败，更改仅本次生效。",
                "Not saved. Changes apply to this session only.",
            ))
        } else {
            None
        }
    }

    fn fallback_notice(&self) -> Option<String> {
        let active = &self.font.family;
        (!active.as_ref().eq_ignore_ascii_case(&self.reading.family)).then(|| {
            format!(
                "{} {active}",
                self.prefs.tr("字体不可用，暂用", "Font unavailable. Using")
            )
        })
    }

    fn number_fallback_notice(&self) -> Option<String> {
        let saved = self.reading.number_font.as_deref()?;
        let active = self.numbers;
        (!active.eq_ignore_ascii_case(saved)).then(|| {
            format!(
                "{} {active}",
                self.prefs.tr(
                    "数字字体不可用或非等宽，暂用",
                    "Number font unavailable or not monospace. Using"
                )
            )
        })
    }

    pub(super) fn reading_preview(&self, sky: Sky) -> Div {
        let p = self.prefs;
        let header = p.tr("排版实时预览", "Live typography preview");
        let notice = self
            .fallback_notice()
            .or_else(|| self.number_fallback_notice());
        div()
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(sky.ink))
                            .child(text!(header)),
                    )
                    .child(div().text_color(rgb(sky.secondary)).child(text!(
                        notice.unwrap_or_else(|| {
                            format!(
                                "{} · {} px · {}%",
                                self.font.family, self.reading.text_size, self.reading.ui_scale
                            )
                        })
                    ))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_color(rgb(sky.ink))
                                    .child(text!("中文正文与英文混排 · Usage Overview")),
                            )
                            .child(div().text_color(rgb(sky.secondary)).child(text!(p.tr(
                                "次要说明随字号、缩放与密度即时更新",
                                "Secondary captions update with size, scale and density"
                            )))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap(px(4.))
                            .text_color(rgb(sky.ink))
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(px(4.))
                                    .child(div().font_family(sky.numbers).child(text!("123,456")))
                                    .child(text!("Token")),
                            )
                            .child(
                                div()
                                    .font_family(sky.numbers)
                                    .text_color(rgb(sky.secondary))
                                    .child(text!("0123456789")),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::Density;

    #[test]
    fn active_index_roaming_and_filter_clamping_stay_within_bounds() {
        assert_eq!(clamp_active_index(5, 0), 0);
        assert_eq!(clamp_active_index(5, 3), 2);
        assert_eq!(clamp_active_index(1, 3), 1);

        assert_eq!(move_active_index(0, 0, ListMove::Down), 0);
        assert_eq!(move_active_index(0, 10, ListMove::Up), 0);
        assert_eq!(move_active_index(0, 10, ListMove::Down), 1);
        assert_eq!(move_active_index(9, 10, ListMove::Down), 9);
        assert_eq!(move_active_index(4, 10, ListMove::Home), 0);
        assert_eq!(move_active_index(4, 10, ListMove::End), 9);
        assert_eq!(move_active_index(7, 10, ListMove::PageUp(4)), 3);
        assert_eq!(move_active_index(2, 10, ListMove::PageUp(4)), 0);
        assert_eq!(move_active_index(3, 10, ListMove::PageDown(4)), 7);
        assert_eq!(move_active_index(8, 10, ListMove::PageDown(4)), 9);
        assert_eq!(move_active_index(9, 3, ListMove::Up), 1);
    }

    #[test]
    fn typography_reset_restores_only_reading_defaults() {
        let prefs = Preferences {
            light: true,
            follow_system: false,
            oled: false,
            backdrop: crate::prefs::Backdrop::Solid,
            surface_wash: 72,
            reduce_transparency: true,
            solid_cleartype: true,
            ..Preferences::default()
        };
        let mut reading = Reading {
            family: "Georgia".into(),
            number_font: Some("Cascadia Mono".into()),
            text_size: 20,
            ui_scale: 150,
            density: Density::Relaxed,
        };
        let before_prefs = prefs;
        typography_reset_reading(&mut reading);
        assert_eq!(reading, Reading::default());
        assert_eq!(reading.number_font, None);
        assert_eq!(reading.text_size, 14);
        assert_eq!(reading.ui_scale, 100);
        assert_eq!(reading.density, Density::Standard);
        // Appearance prefs remain completely untouched.
        assert_eq!(prefs, before_prefs);
    }

    #[test]
    fn font_picker_keeps_whole_rows_at_every_reading_size() {
        for (text_size, ui_scale, rows) in [(14, 100, 6), (14, 125, 4), (20, 150, 4)] {
            let metrics = Reading {
                text_size,
                ui_scale,
                ..Reading::default()
            }
            .metrics();
            let row_h = metrics.target();
            let list = font_picker_size(metrics).height - row_h - metrics.gap(8.) - px(2.);
            assert_eq!(list, row_h * rows as f32, "{text_size} px at {ui_scale}%");
        }
        // 行再高也留三行，能看出这是一个列表。
        assert_eq!(font_list_visible_rows(px(120.)), 3);
    }
}
