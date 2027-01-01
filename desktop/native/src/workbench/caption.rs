use gpui::{
    AccessibleAction, ClickEvent, Div, Role, Window, WindowControlArea, div, prelude::*, px, rgb,
};

use super::{Chrome, Preferences, Workbench, icon::Icon};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Caption {
    Minimize,
    Maximize,
    Close,
}

impl Caption {
    pub(super) const ALL: [Self; 3] = [Self::Minimize, Self::Maximize, Self::Close];

    fn invoke(self, window: &mut Window) {
        match self {
            Self::Minimize => window.minimize_window(),
            Self::Maximize => crate::platform::toggle_maximize(window),
            Self::Close => window.remove_window(),
        }
    }

    fn button(self, prefs: Preferences, chrome: Chrome, maximized: bool) -> impl IntoElement {
        let sky = chrome.sky;
        let (id, name, icon, area) = match self {
            Self::Minimize => (
                "caption-minimize",
                prefs.tr("最小化", "Minimize"),
                Icon::Minimize,
                WindowControlArea::Min,
            ),
            Self::Maximize if maximized => (
                "caption-maximize",
                prefs.tr("还原", "Restore"),
                Icon::Restore,
                WindowControlArea::Max,
            ),
            Self::Maximize => (
                "caption-maximize",
                prefs.tr("最大化", "Maximize"),
                Icon::Maximize,
                WindowControlArea::Max,
            ),
            Self::Close => (
                "caption-close",
                prefs.tr("关闭", "Close"),
                Icon::Close,
                WindowControlArea::Close,
            ),
        };
        div()
            .id(id)
            .accessibility_id(id)
            .tab_index(super::Slot::Caption(self).order())
            .role(Role::Button)
            .aria_label(name)
            .when(matches!(self, Self::Close), |button| {
                button
                    .aria_keyshortcuts("Alt+F4")
                    .aria_description("Alt+F4")
            })
            .window_control_area(area)
            .w(px(46.))
            .h(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .border_2()
            .border_color(gpui::transparent_black())
            .when(sky.high_contrast, |el| {
                el.hover(|s| s.rounded(px(12.)).border_color(rgb(sky.focus)))
                    .active(|s| s.rounded(px(2.)))
            })
            .when(!sky.high_contrast, |el| {
                el.hover(move |s| s.bg(chrome.hover_wash).text_color(rgb(sky.ink)))
                    .active(move |s| s.bg(chrome.press_wash).text_color(rgb(sky.ink)))
            })
            .focus(move |style| sky.focus_outline(style))
            // GPUI's Windows backend owns WM_NCLBUTTONUP. UIA's default
            // simulated mouse click would lack that message, so handle it here.
            .on_a11y_action(AccessibleAction::Click, move |_, window, _| {
                self.invoke(window)
            })
            .on_click(move |event, window, _| {
                if !matches!(event, ClickEvent::Mouse(_)) {
                    self.invoke(window);
                }
            })
            .child(icon.draw())
    }
}

impl Workbench {
    pub(super) fn caption(&self, chrome: Chrome, window: &Window) -> Div {
        let sky = chrome.sky;
        let maximized = window.is_maximized();
        let active = window.is_window_active();
        let buttons = Caption::ALL;
        // Never cache or nest the hitboxes. The free strip continues under
        // the native buttons even when the work area reaches minimum width.
        div()
            .h(px(48.))
            .text_size(px(14.))
            .line_height(px(24.))
            .flex_shrink_0()
            .flex()
            .bg(chrome.strip)
            .text_color(rgb(if active { sky.ink } else { chrome.secondary }))
            .child(
                div()
                    .window_control_area(WindowControlArea::Drag)
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .pl(px(12.))
                    .child(self.identity(sky).pr(px(8.)))
                    .when_some(self.hint_name(window), |row, title| {
                        row.child(
                            div()
                                .ml(px(12.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .bg(rgb(sky.sheet))
                                .border_1()
                                .border_color(rgb(sky.divider))
                                .child(title),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h_full()
                    .child(
                        div().flex().children(
                            buttons.map(|item| item.button(self.prefs, chrome, maximized)),
                        ),
                    )
                    .child(
                        div()
                            .window_control_area(WindowControlArea::Drag)
                            .h(px(16.))
                            .w_full(),
                    ),
            )
    }
}
