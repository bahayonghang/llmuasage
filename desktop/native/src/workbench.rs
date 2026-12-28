mod behavior;
mod caption;
mod export;
mod field;
mod filters;
mod icon;
mod insights;
mod navigation;
mod quota;
mod records;
mod sessions;
pub(crate) mod status;
mod usage;

use std::{sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use filters::Editor;
use navigation::{Load, Page};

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
    ]);
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Rail,
    Refresh,
    Language,
    Theme,
    Filters,
}

impl Control {
    fn label(self, prefs: Preferences, folded: bool) -> &'static str {
        match self {
            Self::Rail if folded => prefs.tr("展开导航", "Show navigation"),
            Self::Rail => prefs.tr("收起导航", "Hide navigation"),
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

struct PendingSummary {
    cancel: Cancel,
    slow: bool,
    _alarm: Task<()>,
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
    export: export::Export,
    scope: Scope,
    cutoff: DateTime<Utc>,
    auto_refresh_ms: u64,
    timer: Option<Task<()>>,
    editor: Option<Editor>,
    reader: Reader,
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
    folded: bool,
    stale: Option<LoadError>,
    focus: [FocusHandle; 5],
    range_focus: filters::RangeFocus,
    font: Font,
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
        reports: Receiver<bool>,
        sync: status::SyncLife,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tabs =
            std::array::from_fn(|n| cx.focus_handle().tab_index(n as isize + 1).tab_stop(true));
        let focus = std::array::from_fn(|n| {
            cx.focus_handle()
                .tab_index(
                    (Page::ALL.len() + n + 1 + usize::from(n != Control::Rail as usize)) as isize,
                )
                .tab_stop(true)
        });
        window.focus(&tabs[0], cx);
        let mut view = Self {
            paths,
            prefs: initial.prefs,
            save,
            save_failed: false,
            export: export::Export::default(),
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
            records: records::State::default(),
            sessions: sessions::State::default(),
            behavior: behavior::State::default(),
            usage: usage::State::default(),
            status: status::State::new(sync),
            quota: quota::State::default(),
            page: Page::Overview,
            tabs,
            folded: false,
            stale: None,
            focus,
            range_focus: filters::RangeFocus::new(cx),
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
        if self.page == Page::Quota || self.auto_refresh_ms == 0 || self.pending.is_some() {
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
        self.leave_insights();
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
        let importing = self.syncing();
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
                if !importing && view.stale.is_none() && matches!(view.summary, Some(Ok(_))) {
                    view.load_insights(false, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn apply(&mut self, scope: Scope, cadence: u64, cx: &mut Context<Self>) {
        let changed = apply_scope(&mut self.scope, scope, &mut self.cutoff, Utc::now);
        self.auto_refresh_ms = cadence;
        self.save(Save::Profile(Box::new(Profile {
            prefs: self.prefs,
            scope: self.scope.clone(),
            auto_refresh_ms: cadence,
        })));
        if changed {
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
        match control {
            Control::Filters if self.page == Page::Quota => return,
            Control::Filters => {
                if self.editor.is_some() {
                    self.close_editor(window, cx);
                } else {
                    self.open_editor(window, cx);
                }
                return;
            }
            Control::Rail => {
                self.folded = !self.folded;
                cx.notify();
                return;
            }
            Control::Refresh if self.page == Page::Quota => return self.load_quota(true, cx),
            Control::Refresh => {
                self.export.clear();
                self.cutoff = Utc::now();
                if self.scope.preset != "all" {
                    self.summary = None;
                    self.stale = None;
                }
                self.reload(true, cx);
                return;
            }
            Control::Language => {
                self.export.clear();
                self.prefs.english = !self.prefs.english;
            }
            Control::Theme => self.prefs.light = !self.prefs.light,
        }
        self.save(Save::Appearance(self.prefs));
        cx.notify();
    }

    fn button(&self, control: Control, sky: Sky, cx: &Context<Self>) -> impl IntoElement + use<> {
        let label = control.label(self.prefs, self.folded);
        let (id, shortcut) = match control {
            Control::Rail => ("toggle-navigation", None),
            Control::Refresh => ("refresh", Some("Control+R")),
            Control::Language => ("language", Some("Control+L")),
            Control::Theme => ("theme", Some("Control+T")),
            Control::Filters => ("filters", Some("Control+F")),
        };
        div()
            .id(id)
            .track_focus(&self.focus[control as usize])
            .role(Role::Button)
            .when(control == Control::Rail, |button| {
                button.aria_expanded(!self.folded)
            })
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
            .hover(move |style| style.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
            .focus(move |style| sky.focus_outline(style))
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
        self.stop_sync();
        self.leave_page();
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
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .when(compact, |row| row.flex_col().items_start())
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(self.folded, |row| {
                        row.child(self.button(Control::Rail, sky, cx))
                    })
                    .child(
                        div()
                            .id("page")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label(self.page.label(prefs))
                            .text_size(px(24.))
                            .line_height(px(32.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.page.label(prefs)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .flex_wrap()
                    .child(self.sync_button(sky, cx))
                    .child(self.button(Control::Refresh, sky, cx))
                    .child(self.button(Control::Language, sky, cx))
                    .child(self.button(Control::Theme, sky, cx))
                    .when(self.page != Page::Quota, |row| {
                        row.child(self.button(Control::Filters, sky, cx))
                    })
                    .when(self.can_export(), |row| {
                        row.child(self.export_button(sky, cx))
                    }),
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
                let body = body
                    .when(self.page != Page::Quota, |body| {
                        body.child(self.quick_ranges(sky, cx))
                    })
                    .when_some(self.export_notice(), |body, message| body.child(message));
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
                        .when(self.page != Page::Quota, |body| {
                            body.child(self.applied_scope(sky))
                        })
                        .child(panel);
                }
                let notice = if self.pending.as_ref().is_some_and(|pending| pending.slow) {
                    Some(
                        prefs
                            .tr(
                                "读取总览比平时慢，仍在等待数据…",
                                "Overview is taking longer than usual…",
                            )
                            .to_owned(),
                    )
                } else if self.pending.is_some() && self.summary.is_some() {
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
                body.when_some(notice, |body, msg| {
                    body.child(live_status("refresh-status", msg))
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
            .flex_col()
            .child(self.caption(sky, window))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .pr(px(12.))
                    .pb(px(12.))
                    .when(!self.folded, |body| body.child(self.rail(compact, sky, cx)))
                    .child(content),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
