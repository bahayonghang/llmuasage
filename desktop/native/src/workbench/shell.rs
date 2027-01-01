//! Common Windows shell primitives. Panels consume semantic roles, never
//! platform backdrop flags, hex colours or global destination offsets.
use gpui::{
    AnyElement, Context, Div, FontWeight, Pixels, Role, SharedString, Stateful, Window, canvas,
    div, fill, prelude::*, px, rgb,
};

use super::{Chrome, Control, Page, Slot, Workbench, icon::Icon};

impl Chrome {
    pub(super) fn button(
        self,
        id: &'static str,
        name: impl Into<SharedString>,
        icon: Icon,
        compact: bool,
    ) -> Stateful<Div> {
        self.selectable_button(id, name, icon, compact, false)
    }

    fn hover_style(self, selected: bool, style: gpui::StyleRefinement) -> gpui::StyleRefinement {
        // GPUI 0.3 retains hover_state across Unavailable swaps sharing an
        // ElementId and evaluates text colour during layout vs fill during
        // paint. Keep each high-contrast foreground/background pair intact.
        if self.sky.high_contrast {
            let style = style.rounded(px(12.));
            return if selected {
                style
            } else {
                style.border_color(rgb(self.sky.focus))
            };
        }
        // Selected and unselected chrome items stay harmonious with the continuous wash.
        if selected {
            style.bg(self.press_wash).text_color(rgb(self.sky.ink))
        } else {
            style.bg(self.hover_wash).text_color(rgb(self.sky.ink))
        }
    }

    fn active_style(self, style: gpui::StyleRefinement) -> gpui::StyleRefinement {
        if self.sky.high_contrast {
            return style.rounded(px(2.));
        }
        style
            .bg(self.press_wash)
            .text_color(rgb(self.sky.ink))
            .border_color(rgb(self.sky.focus))
    }

    pub(super) fn selectable_button(
        self,
        id: &'static str,
        name: impl Into<SharedString>,
        icon: Icon,
        compact: bool,
        selected: bool,
    ) -> Stateful<Div> {
        let (ink, _) = self.highlighted();
        let selected_wash = self.selected_wash;
        self.button_frame(id, name, icon, compact)
            .when(selected, |el| {
                el.font_weight(FontWeight::SEMIBOLD)
                    .bg(selected_wash)
                    .text_color(rgb(ink))
            })
            .hover(move |s| self.hover_style(selected, s))
            .active(move |s| self.active_style(s))
    }

    // Shared structure and focus ring, without hover, press or pointer affordances.
    pub(super) fn button_frame(
        self,
        id: &'static str,
        name: impl Into<SharedString>,
        icon: Icon,
        compact: bool,
    ) -> Stateful<Div> {
        let name = name.into();
        let sky = self.sky;
        div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Button)
            .aria_label(name.clone())
            .h(sky.metrics.target())
            .min_w(sky.metrics.target())
            .flex()
            .flex_shrink_0()
            .gap(sky.metrics.px(8.))
            .items_center()
            .justify_center()
            .px(sky.metrics.px(8.))
            .rounded(px(6.))
            .border_2()
            .border_color(gpui::transparent_black())
            .focus(move |s| sky.focus_outline(s))
            .child(icon.sized(sky.metrics.px(18.)))
            .when(!compact, |el| el.child(name))
    }

    pub(super) fn active_marker_top(target: Pixels) -> Pixels {
        // `button_frame` has a 2px border on top and bottom; `top` is measured
        // from the padding box, so subtract 4px before centering the 20px bar.
        (target - px(24.)) / 2.
    }

    pub(super) fn active_marker(self, selected: bool) -> impl IntoElement {
        let top = Self::active_marker_top(self.sky.metrics.target());
        // Inherit the button's resolved ink so High Contrast inversion stays accurate.
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                if selected {
                    window
                        .paint_quad(fill(bounds, window.text_style().color).corner_radii(px(1.5)));
                }
            },
        )
        .absolute()
        .left(px(0.))
        .top(top)
        .w(px(3.))
        .h(px(20.))
    }

    pub(super) fn heading(self, title: &'static str) -> Stateful<Div> {
        div()
            .id("page")
            .accessibility_id("page")
            .role(Role::Heading)
            .aria_level(1)
            .aria_label(title)
            .text_size(crate::theme::type_size(24.))
            .line_height(crate::theme::type_size(32.))
            .font_weight(FontWeight::SEMIBOLD)
            .min_w_0()
            .rounded(px(6.))
            .px(px(8.))
            .child(title)
    }
}

impl Workbench {
    pub(super) fn command(
        &self,
        control: Control,
        chrome: Chrome,
        compact: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let label = control.label(self.prefs, compact);
        let (id, icon, shortcut) = match control {
            Control::Rail => ("toggle-navigation", Icon::Rail, None),
            Control::Refresh => ("refresh", Icon::Refresh, Some("Control+R")),
            Control::Settings => ("settings", Icon::Settings, Some("Control+,")),
            Control::Filters => ("filters", Icon::Filters, Some("Control+F")),
        };
        chrome
            .button(id, label, icon, compact || control == Control::Rail)
            .track_focus(&self.focus[control as usize])
            .when_some(shortcut, |button, key| {
                button.aria_keyshortcuts(key).aria_description(key)
            })
            .when(control == Control::Rail, |button| {
                button.aria_expanded(!compact)
            })
            .when(control == Control::Filters, |button| {
                button.aria_expanded(self.editor.is_some())
            })
            .on_hover(cx.listener(move |view, hovered, _, cx| {
                view.set_hint(Slot::Control(control), *hovered, cx)
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                if control != Control::Settings {
                    window.focus(&this.focus[control as usize], cx);
                }
                this.activate(control, window, cx);
            }))
    }

    pub(super) fn header(&self, chrome: Chrome, available: Pixels, cx: &Context<Self>) -> Div {
        let compact = available < chrome.sky.metrics.text(920.).max(px(920.));
        let commands = Slot::COMMANDS
            .into_iter()
            .filter_map(|slot| -> Option<AnyElement> {
                Some(match slot {
                    Slot::Control(Control::Filters) if self.page == Page::Quota => return None,
                    Slot::Control(control) => self
                        .command(control, chrome, compact, cx)
                        .into_any_element(),
                    Slot::Export if self.can_export() => {
                        self.export_button(chrome, cx).into_any_element()
                    }
                    _ => return None,
                })
            });
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .bg(chrome.strip)
            .pt(chrome.sky.metrics.px(4.))
            .pb(chrome.sky.metrics.px(8.))
            .px(chrome.sky.metrics.gap(8.))
            .gap(px(8.))
            .when(
                available < chrome.sky.metrics.text(552.).max(px(552.)),
                |row| row.flex_col().items_start(),
            )
            .child(chrome.heading(self.page.label(self.prefs)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .flex_wrap()
                    .children(commands),
            )
    }

    // Use the free caption area to the right of the rail for hover and
    // keyboard hints. No overlay can cover the icon or the next command.
    pub(super) fn set_hint(&mut self, target: Slot, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            self.hint = Some(target);
        } else if self.hint == Some(target) {
            self.hint = None;
        } else {
            return;
        }
        cx.notify();
    }

    pub(super) fn hint_name(&self, window: &Window) -> Option<&'static str> {
        if let Some(pane) = &self.settings {
            return pane.hint(
                self.prefs,
                window,
                self.reading.metrics().narrow(window.viewport_size().width),
            );
        }
        let folded = self.collapsed(window);
        if !window.last_input_was_keyboard() {
            return match self.hint {
                Some(Slot::Destination(page)) if folded => Some(page.label(self.prefs)),
                Some(Slot::Progress) if folded => Some(self.progress().0),
                Some(Slot::Sync) if folded => Some(self.sync_label()),
                Some(Slot::Control(control)) => Some(control.label(self.prefs, folded)),
                _ => None,
            };
        }
        if folded {
            for page in Page::ALL {
                if self.tabs[page as usize].is_focused(window) {
                    return Some(page.label(self.prefs));
                }
            }
            if self.sync_focused(window) {
                return Some(self.sync_label());
            }
            if self.progress_focus.is_focused(window) {
                return Some(self.progress().0);
            }
        }
        Control::ALL
            .into_iter()
            .find(|key| self.focus[*key as usize].is_focused(window))
            .map(|key| key.label(self.prefs, folded))
    }

    pub(super) fn collapsed(&self, window: &Window) -> bool {
        self.folded
            .unwrap_or(self.reading.metrics().narrow(window.viewport_size().width))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Contrast;
    use crate::theme::Sky;

    fn hc_chrome(background: u32, text: u32) -> Chrome {
        Sky::new(
            false,
            false,
            Some(Contrast {
                background,
                text,
                highlight: text,
                selected_text: background,
            }),
        )
        .chrome(crate::platform::EffectiveMaterial::Solid, 50)
    }

    #[test]
    fn high_contrast_hover_and_active_preserve_colour_pair() {
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let chrome = hc_chrome(background, text);
            for selected in [false, true] {
                let hovered = chrome.hover_style(selected, gpui::StyleRefinement::default());
                assert!(
                    hovered.background.is_none(),
                    "HC hover must not swap background (selected={selected})"
                );
                assert!(
                    hovered.text.color.is_none(),
                    "HC hover must not swap text colour (selected={selected})"
                );
                assert_eq!(
                    hovered.corner_radii.top_left,
                    Some(gpui::AbsoluteLength::Pixels(px(12.)))
                );
                if selected {
                    assert!(hovered.border_color.is_none());
                } else {
                    assert_eq!(hovered.border_color, Some(rgb(chrome.sky.focus).into()));
                }
            }
            let active = chrome.active_style(gpui::StyleRefinement::default());
            assert!(
                active.background.is_none(),
                "HC active must not swap background"
            );
            assert!(
                active.text.color.is_none(),
                "HC active must not swap text colour"
            );
            assert_eq!(
                active.corner_radii.top_left,
                Some(gpui::AbsoluteLength::Pixels(px(2.)))
            );
        }
    }

    #[test]
    fn standard_themes_keep_paired_hover_and_active_colours() {
        for light in [false, true] {
            for material in [
                crate::platform::EffectiveMaterial::Mica,
                crate::platform::EffectiveMaterial::Acrylic,
                crate::platform::EffectiveMaterial::Solid,
            ] {
                let chrome = Sky::new(light, false, None).chrome(material, 50);
                let unselected = chrome.hover_style(false, gpui::StyleRefinement::default());
                assert_eq!(unselected.background, Some(chrome.hover_wash.into()));
                assert_eq!(unselected.text.color, Some(rgb(chrome.sky.ink).into()));
                let selected = chrome.hover_style(true, gpui::StyleRefinement::default());
                assert_eq!(selected.background, Some(chrome.press_wash.into()));
                assert_eq!(selected.text.color, Some(rgb(chrome.sky.ink).into()));
                let active = chrome.active_style(gpui::StyleRefinement::default());
                assert_eq!(active.background, Some(chrome.press_wash.into()));
                assert_eq!(active.text.color, Some(rgb(chrome.sky.ink).into()));
                assert_eq!(active.border_color, Some(rgb(chrome.sky.focus).into()));
            }
        }
    }

    #[test]
    fn active_marker_centers_inside_two_pixel_button_border() {
        for target in [44., 52., 66.] {
            let top = Chrome::active_marker_top(px(target));
            let outer_top = top + px(2.);
            let outer_bottom = outer_top + px(20.);
            assert_eq!(outer_top, px(target) - outer_bottom);
        }
    }
}
