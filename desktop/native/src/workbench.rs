mod field;
mod filters;
mod insights;

use std::{sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use filters::Editor;

use async_channel::{Receiver, Sender};
use gpui::{
    App, Context, Div, FocusHandle, Font, FontWeight, KeyBinding, Role, Task, Window, actions, div,
    prelude::*, px, rgb, text,
};
use llmusage::AppPaths;

use crate::{
    model::{Cancel, LoadError, Reader, Summary},
    platform,
    prefs::{Preferences, Profile},
    scope::Scope,
    theme::{self, Sky},
};

actions!(
    workbench,
    [Next, Previous, Refresh, Language, Theme, Filters, Dismiss]
);

pub enum Save {
    Appearance(Preferences),
    Profile(Box<Profile>),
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
    ]);
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Overview,
    Refresh,
    Language,
    Theme,
    Filters,
}

impl Control {
    fn label(self, prefs: Preferences) -> &'static str {
        match self {
            Self::Overview => prefs.tr("总览", "Overview"),
            Self::Refresh => prefs.tr("刷新", "Refresh"),
            Self::Filters => prefs.tr("筛选", "Filters"),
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
    save: Sender<Save>,
    save_failed: bool,
    scope: Scope,
    cutoff: DateTime<Utc>,
    auto_refresh_ms: u64,
    timer: Option<Task<()>>,
    editor: Option<Editor>,
    reader: Reader,
    generation: u64,
    pending: Option<Cancel>,
    summary: Option<Result<Summary, LoadError>>,
    insights: insights::State,
    stale: Option<LoadError>,
    focus: [FocusHandle; 5],
    font: Font,
}

impl Workbench {
    pub fn new(
        paths: Arc<AppPaths>,
        initial: Profile,
        save: Sender<Save>,
        reports: Receiver<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus =
            std::array::from_fn(|n| cx.focus_handle().tab_index(n as isize + 1).tab_stop(true));
        window.focus(&focus[0], cx);
        let mut view = Self {
            paths,
            prefs: initial.prefs,
            save,
            save_failed: false,
            scope: initial.scope,
            auto_refresh_ms: initial.auto_refresh_ms,
            cutoff: Utc::now(),
            timer: None,
            editor: None,
            reader: Reader::default(),
            generation: 0,
            pending: None,
            summary: None,
            insights: insights::State::default(),
            stale: None,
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

    fn save(&mut self, change: Save) {
        if !self.prefs.damaged && self.save.try_send(change).is_err() {
            self.save_failed = true;
        }
    }

    // Schedule from completion, not dispatch. No overlapping periodic reads,
    // polling when disabled, or outstanding timer retaining a closed window.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        if self.auto_refresh_ms == 0 || self.pending.is_some() {
            return;
        }
        let pause = cx
            .background_executor()
            .timer(Duration::from_millis(self.auto_refresh_ms));
        self.timer = Some(cx.spawn(async move |this, cx| {
            pause.await;
            let _ = this.update(cx, |view, cx| view.load(cx));
        }));
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        self.leave_insights();
        if let Some(previous) = self.pending.take() {
            previous.cancel();
        }
        self.generation += 1;
        let generation = self.generation;
        let cancel = Cancel::default();
        self.pending = Some(cancel.clone());
        let reader = self.reader.clone();
        let paths = self.paths.clone();
        let scope = self.scope.clone();
        let cutoff = self.cutoff;
        let read =
            cx.background_spawn(async move { reader.summary(&paths, &scope, cutoff, &cancel) });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                if generation != view.generation {
                    return;
                }
                view.pending = None;
                if let Err(error) = &result
                    && matches!(view.summary, Some(Ok(_)))
                {
                    view.stale = Some(*error);
                } else {
                    view.stale = None;
                    view.summary = Some(result);
                }
                view.schedule(cx);
                cx.notify();
                if view.stale.is_none() && matches!(view.summary, Some(Ok(_))) {
                    view.load_insights(false, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn apply(&mut self, scope: Scope, cadence: u64, cx: &mut Context<Self>) {
        let changed = self.scope != scope;
        self.scope = scope;
        self.auto_refresh_ms = cadence;
        self.save(Save::Profile(Box::new(Profile {
            prefs: self.prefs,
            scope: self.scope.clone(),
            auto_refresh_ms: cadence,
        })));
        if changed {
            self.summary = None;
            self.stale = None;
            self.load(cx);
        } else {
            self.schedule(cx);
            cx.notify();
        }
    }

    fn activate(&mut self, control: Control, window: &mut Window, cx: &mut Context<Self>) {
        match control {
            Control::Filters => {
                if self.editor.is_some() {
                    self.close_editor(window, cx);
                } else {
                    self.open_editor(window, cx);
                }
                return;
            }
            Control::Overview => {
                if self.editor.is_some() {
                    self.close_editor(window, cx);
                }
                return;
            }
            Control::Refresh => {
                self.cutoff = Utc::now();
                if self.scope.preset != "all" {
                    self.summary = None;
                    self.stale = None;
                }
                self.load(cx);
                return;
            }
            Control::Language => self.prefs.english = !self.prefs.english,
            Control::Theme => self.prefs.light = !self.prefs.light,
        }
        self.save(Save::Appearance(self.prefs));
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
            Control::Filters => ("filters", Some("Control+F")),
        };
        div()
            .id(id)
            .track_focus(&self.focus[control as usize])
            .role(if selected { Role::Tab } else { Role::Button })
            .aria_label(label)
            .when_some(shortcut, |button, key| button.aria_keyshortcuts(key))
            .when(control == Control::Filters, |button| {
                button.aria_expanded(self.editor.is_some())
            })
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
                this.activate(control, window, cx);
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

impl Drop for Workbench {
    fn drop(&mut self) {
        self.leave_insights();
        if let Some(cancel) = self.pending.take() {
            cancel.cancel();
        }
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
                    .child(self.button(Control::Theme, sky, cx))
                    .child(self.button(Control::Filters, sky, cx)),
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
            .when(self.editor.is_some(), |body| {
                body.child(self.filter_editor(sky, cx))
            })
            .when(self.editor.is_none(), |body| {
                let notice = if self.pending.is_some() && self.summary.is_some() {
                    Some(prefs.tr("正在更新…", "Updating…").to_owned())
                } else {
                    self.stale.map(|error| {
                        format!(
                            "{} · {}",
                            prefs.tr("显示上次结果", "Showing stale results"),
                            error.message(prefs)
                        )
                    })
                };
                body.child(self.quick_ranges(sky, cx))
                    .when_some(notice, |body, msg| {
                        body.child(
                            div()
                                .id("refresh-status")
                                .role(Role::Status)
                                .aria_label(msg.clone())
                                .child(text!(msg)),
                        )
                    })
                    .child(self.render_insights(sky, compact, window, cx))
            });
        div()
            .id("workbench")
            .role(Role::Application)
            .aria_label("llmusage")
            .on_action(cx.listener(|_, _: &Next, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Previous, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|view, _: &Refresh, window, cx| {
                view.activate(Control::Refresh, window, cx)
            }))
            .on_action(cx.listener(|view, _: &Language, window, cx| {
                view.activate(Control::Language, window, cx)
            }))
            .on_action(
                cx.listener(|view, _: &Theme, window, cx| {
                    view.activate(Control::Theme, window, cx)
                }),
            )
            .on_action(cx.listener(|view, _: &Filters, window, cx| {
                view.activate(Control::Filters, window, cx)
            }))
            .on_action(cx.listener(|view, _: &Dismiss, window, cx| view.dismiss(window, cx)))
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
