use std::sync::Arc;

use async_channel::{Receiver, Sender};
use gpui::{
    App, Context, Div, FocusHandle, Font, FontWeight, KeyBinding, Role, Window, actions, div,
    prelude::*, px, rgb, text,
};
use llmusage::AppPaths;

use crate::{
    model::{self, LoadError, Summary},
    overview, platform,
    prefs::Preferences,
    theme::{self, Sky},
};

actions!(workbench, [Next, Previous, Refresh, Language, Theme]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Next, None),
        KeyBinding::new("shift-tab", Previous, None),
        KeyBinding::new("ctrl-r", Refresh, None),
        KeyBinding::new("ctrl-l", Language, None),
        KeyBinding::new("ctrl-t", Theme, None),
    ]);
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Overview,
    Refresh,
    Language,
    Theme,
}

impl Control {
    fn label(self, prefs: Preferences) -> &'static str {
        match self {
            Self::Overview => prefs.tr("总览", "Overview"),
            Self::Refresh => prefs.tr("刷新", "Refresh"),
            Self::Language => prefs.tr("English", "中文"),
            Self::Theme if prefs.light => prefs.tr("深色模式", "Dark mode"),
            Self::Theme => prefs.tr("浅色模式", "Light mode"),
        }
    }
}

impl Preferences {
    pub fn tr(self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }
}

pub struct Workbench {
    paths: Arc<AppPaths>,
    prefs: Preferences,
    save: Sender<Preferences>,
    save_failed: bool,
    summary: Option<Result<Summary, LoadError>>,
    focus: [FocusHandle; 4],
    font: Font,
}

impl Workbench {
    pub fn new(
        paths: Arc<AppPaths>,
        prefs: Preferences,
        save: Sender<Preferences>,
        reports: Receiver<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus =
            std::array::from_fn(|n| cx.focus_handle().tab_index(n as isize + 1).tab_stop(true));
        window.focus(&focus[0], cx);
        let mut view = Self {
            paths,
            prefs,
            save,
            save_failed: false,
            summary: None,
            focus,
            font: theme::body_font(),
        };
        cx.spawn(async move |this, cx| {
            while let Ok(saved) = reports.recv().await {
                if this
                    .update(cx, |view, cx| {
                        if view.save_failed == saved {
                            view.save_failed = !saved;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        view.load(cx);
        view
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.summary = None;
        let paths = self.paths.clone();
        let read = cx.background_spawn(async move { model::load(&paths) });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                view.summary = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    fn activate(&mut self, control: Control, cx: &mut Context<Self>) {
        match control {
            Control::Overview | Control::Refresh => {
                if self.summary.is_some() {
                    self.load(cx);
                    cx.notify();
                }
                return;
            }
            Control::Language => self.prefs.english = !self.prefs.english,
            Control::Theme => self.prefs.light = !self.prefs.light,
        }
        if !self.prefs.damaged && self.save.force_send(self.prefs).is_err() {
            self.save_failed = true;
        }
        cx.notify();
    }

    fn button(&self, control: Control, sky: Sky, cx: &Context<Self>) -> impl IntoElement + use<> {
        let label = control.label(self.prefs);
        let selected = control == Control::Overview;
        let (id, shortcut) = match control {
            Control::Overview => ("overview", None),
            Control::Refresh => ("refresh", Some("Control+R")),
            Control::Language => ("language", Some("Control+L")),
            Control::Theme => ("theme", Some("Control+T")),
        };
        div()
            .id(id)
            .track_focus(&self.focus[control as usize])
            .role(if selected { Role::Tab } else { Role::Button })
            .aria_label(label)
            .when_some(shortcut, |button, key| button.aria_keyshortcuts(key))
            .h(px(44.))
            .flex()
            .flex_shrink_0()
            .items_center()
            .px(px(12.))
            .gap(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .border_2()
            .border_color(gpui::transparent_black())
            .when(selected, |button| {
                button
                    .w_full()
                    .aria_selected(true)
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(rgb(sky.input_wash))
                    .text_color(rgb(sky.input))
                    .child(
                        div()
                            .w(px(4.))
                            .h(px(20.))
                            .rounded(px(2.))
                            .bg(rgb(sky.input)),
                    )
            })
            .hover(move |style| style.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
            .focus(move |style| style.border_color(rgb(sky.focus)))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus[control as usize], cx);
                this.activate(control, cx);
            }))
            .child(label)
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
                    .bg(rgb(sky.sheet))
                    .rounded(px(8.))
                    .p(px(8.))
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

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = self.prefs;
        let appearance = platform::appearance(window, prefs.light);
        let sky = Sky::new(prefs.light, appearance.contrast);
        let compact = window.viewport_size().width < px(900.);
        let gap = if compact { 16. } else { 32. };
        let notice = if prefs.damaged {
            Some(prefs.tr("无法读取偏好。原文件已保留，本次更改不会保存。", "Preferences could not be read. The original file is unchanged; these changes are temporary."))
        } else if self.save_failed {
            Some(prefs.tr(
                "未能保存偏好。请检查目录的写入权限。",
                "Preferences were not saved. Check folder permissions.",
            ))
        } else {
            None
        };
        let rail = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .h_full()
            .w(px(if compact { 156. } else { 216. }))
            .px(px(if compact { 12. } else { 20. }))
            .py(px(24.))
            .child(self.identity(sky))
            .child(
                div()
                    .mt(px(32.))
                    .mb(px(8.))
                    .px(px(12.))
                    .text_color(rgb(sky.secondary))
                    .child(text!(prefs.tr("工作区", "Workspace"))),
            )
            .child(
                div()
                    .id("navigation")
                    .role(Role::TabList)
                    .aria_label(prefs.tr("工作区", "Workspace"))
                    .child(self.button(Control::Overview, sky, cx)),
            );
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .id("page")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label(Control::Overview.label(prefs))
                    .text_size(px(24.))
                    .line_height(px(32.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Control::Overview.label(prefs)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(self.button(Control::Refresh, sky, cx))
                    .child(self.button(Control::Language, sky, cx))
                    .child(self.button(Control::Theme, sky, cx)),
            );
        let content = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(sky.sheet))
            .rounded(px(12.))
            .p(px(gap))
            .gap(px(16.))
            .child(header)
            .when_some(notice, |body, message| body.child(text!(message)))
            .child(overview::render(self.summary.as_ref(), prefs, sky, compact));
        div()
            .id("workbench")
            .role(Role::Application)
            .aria_label("llmusage")
            .on_action(cx.listener(|_, _: &Next, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Previous, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|view, _: &Refresh, _, cx| view.activate(Control::Refresh, cx)))
            .on_action(
                cx.listener(|view, _: &Language, _, cx| view.activate(Control::Language, cx)),
            )
            .on_action(cx.listener(|view, _: &Theme, _, cx| view.activate(Control::Theme, cx)))
            .size_full()
            .flex()
            .font(self.font.clone())
            .text_size(px(14.))
            .line_height(px(24.))
            .text_color(rgb(sky.ink))
            .bg(rgb(sky.rail).opacity(if appearance.mica { Sky::MICA_TINT } else { 1.0 }))
            .pr(px(12.))
            .py(px(12.))
            .child(rail)
            .child(content)
    }
}
