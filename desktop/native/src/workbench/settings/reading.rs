use gpui::{AnyElement, Context, Div, Window, div, prelude::*, px, rgb, text};

use super::{
    Pane, Row, Sky, Workbench,
    catalog::{AppearanceSection, DetailSlot},
    controls::{section_header, setting_card},
};
use crate::{platform::Appearance, prefs::Reading, theme, theme::Chrome, workbench::icon::Icon};

const PAGE: usize = 4;

impl Workbench {
    pub(super) fn load_families(&mut self, cx: &mut Context<Self>) {
        if self.families.is_some() {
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
            names
        });
        cx.spawn(async move |this, cx| {
            let names = enumerate.await;
            let _ = this.update(cx, |view, cx| {
                view.families = Some(names);
                if view.settings.is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn resolve_family(&mut self, cx: &Context<Self>) {
        self.font = theme::body_font(cx.text_system(), &self.reading.family);
    }

    pub(super) fn reset_typography(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reading = Reading::default();
        self.resolve_family(cx);
        if let Some(pane) = &mut self.settings {
            pane.font_page = 0;
            window.focus(&pane.reset_typography, cx);
        }
        self.save_preferences(self.reading.edits());
        cx.notify();
    }

    pub(super) fn typography_entries(
        &self,
        chrome: Chrome,
        appearance: Appearance,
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
        for row in [Row::Family, Row::Size, Row::Scale, Row::Density] {
            entries.push((
                DetailSlot::Row(row),
                self.setting_row(row, appearance, chrome, stack, cx)
                    .into_any_element(),
            ));
        }
        entries.push((
            DetailSlot::Auxiliary("typography-preview"),
            setting_card(chrome, false)
                .id("typography-preview")
                .accessibility_id("typography-preview")
                .px(sky.metrics.gap(16.))
                .py(sky.metrics.gap(8.))
                .child(self.reading_preview(sky))
                .into_any_element(),
        ));
        entries
    }

    pub(super) fn matches_setting(&self, row: Row, query: &str) -> bool {
        row.matches(query) || (row == Row::Family && !self.matching_families(query).is_empty())
    }

    fn matching_families(&self, query: &str) -> Vec<&String> {
        let needle = query.trim().to_lowercase();
        self.families
            .iter()
            .flatten()
            .filter(|name| needle.is_empty() || name.to_lowercase().contains(&needle))
            .collect()
    }

    pub(super) fn font_options(&self, pane: &Pane, cx: &Context<Self>) -> (Vec<String>, usize) {
        let query = &pane.search.read(cx).value;
        let mut names = self.matching_families(query);
        if names.is_empty() {
            names = self.matching_families("");
        }
        let count = names.len().div_ceil(PAGE);
        let choices = names
            .into_iter()
            .skip(pane.font_page * PAGE)
            .take(PAGE)
            .cloned()
            .collect();
        (choices, count)
    }

    pub(super) fn font_pager(&self, pages: usize, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let pane = self.settings.as_ref().unwrap();
        let current = pane.font_page;
        let mut bar = div().flex().items_center().flex_wrap().gap(px(8.));
        if pages == 0 {
            return bar.child(if self.families.is_none() {
                p.tr("正在读取本机字体…", "Reading local fonts…")
            } else {
                p.tr("无法列出本机字体。", "Local fonts unavailable.")
            });
        }
        if pages == 1 {
            return bar;
        }
        bar = bar.child(text!(format!("{} / {pages}", current + 1)));
        let mut child_index = 0;
        let mut focused = None;
        for (id, label, order, page) in [
            (
                "font-previous",
                p.tr("上一组", "Previous fonts"),
                10,
                current.checked_sub(1),
            ),
            (
                "font-next",
                p.tr("下一组", "Next fonts"),
                11,
                (current + 1 < pages).then_some(current + 1),
            ),
        ] {
            if let Some(page) = page {
                child_index += 1;
                let handle = pane.actions.focus(id, Row::Family.order() + order, cx);
                if self.reveal.targets(&handle) {
                    focused = Some(child_index);
                }
                bar = bar.child(
                    super::super::filters::action(
                        id,
                        label,
                        Row::Family.order() + order,
                        false,
                        sky,
                    )
                    .accessibility_id(id)
                    .track_focus(&handle)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(pane) = &mut view.settings {
                            pane.font_page = page;
                            window.focus(&pane.rows[Row::Family as usize], cx);
                            cx.notify();
                        }
                    })),
                );
            }
        }
        crate::workbench::controls::Reveal::child(
            bar,
            focused,
            &pane.scroll[Row::Family.category() as usize],
        )
    }

    pub(super) fn fallback_notice(&self) -> Option<String> {
        let active = &self.font.family;
        (!active.as_ref().eq_ignore_ascii_case(&self.reading.family)).then(|| {
            format!(
                "{} {active}",
                self.prefs.tr("字体不可用，暂用", "Font unavailable. Using")
            )
        })
    }

    pub(super) fn reading_preview(&self, sky: Sky) -> Div {
        let label = self
            .fallback_notice()
            .unwrap_or_else(|| self.prefs.tr("预览", "Preview").to_owned());
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(12.))
            .py(px(8.))
            .child(div().text_color(rgb(sky.secondary)).child(text!(label)))
            .child(text!("用量 · Usage"))
            .child(
                div()
                    .font_family(sky.numbers)
                    .whitespace_nowrap()
                    .child(text!("123,456 Token")),
            )
    }
}
