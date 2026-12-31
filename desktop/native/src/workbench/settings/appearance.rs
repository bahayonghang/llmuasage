use gpui::{AnyElement, Context, Window, prelude::*};

use super::{
    Workbench,
    catalog::{AppearanceSection, DetailSlot, Row},
    controls::section_header,
};
use crate::{platform::Appearance, theme::Chrome, workbench::icon::Icon};

impl Workbench {
    pub(super) fn reset_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let edits = crate::prefs::Preferences::appearance_default_edits();
        self.prefs.light = false;
        self.prefs.follow_system = false;
        self.prefs.oled = false;
        self.prefs.backdrop = crate::prefs::Backdrop::Mica;
        self.prefs.surface_wash = crate::prefs::DEFAULT_SURFACE_WASH;
        self.prefs.reduce_transparency = false;
        self.prefs.solid_cleartype = false;
        if let Some(pane) = &mut self.settings {
            window.focus(&pane.reset_appearance, cx);
        }
        self.save_preferences(edits);
        cx.notify();
    }

    pub(super) fn appearance_entries(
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
                "appearance-reset",
                p.tr("重置毛玻璃与外观", "Reset appearance"),
                Icon::Refresh,
                false,
            )
            .accessibility_id("appearance-reset")
            .track_focus(&pane.reset_appearance)
            .on_click(cx.listener(|view, _, window, cx| view.reset_appearance(window, cx)))
            .into_any_element();
        vec![
            (
                DetailSlot::Section(AppearanceSection::Theme),
                section_header(
                    AppearanceSection::Theme.identity(),
                    AppearanceSection::Theme.title(p),
                    None,
                    sky,
                )
                .into_any_element(),
            ),
            (
                DetailSlot::Row(Row::Theme),
                self.setting_row(Row::Theme, appearance, chrome, stack, cx)
                    .into_any_element(),
            ),
            (
                DetailSlot::Section(AppearanceSection::Material),
                section_header(
                    AppearanceSection::Material.identity(),
                    AppearanceSection::Material.title(p),
                    Some(reset),
                    sky,
                )
                .into_any_element(),
            ),
            (
                DetailSlot::Row(Row::Material),
                self.setting_row(Row::Material, appearance, chrome, stack, cx)
                    .into_any_element(),
            ),
        ]
    }
}
