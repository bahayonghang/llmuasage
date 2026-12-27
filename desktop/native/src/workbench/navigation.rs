use gpui::{Context, Div, FontWeight, Role, Window, div, prelude::*, px, rgb, text};

use super::{Control, Preferences, Sky, Workbench};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Load {
    Select,
    Manual,
    Automatic,
    Sync,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Overview,
    Records,
    Sessions,
    Behavior,
    Usage,
    Status,
    Quota,
}

impl Page {
    pub(super) const ALL: [Self; 7] = [
        Self::Overview,
        Self::Records,
        Self::Sessions,
        Self::Behavior,
        Self::Usage,
        Self::Status,
        Self::Quota,
    ];

    pub(super) fn label(self, p: Preferences) -> &'static str {
        match self {
            Self::Overview => p.tr("总览", "Overview"),
            Self::Records => p.tr("用量记录", "Usage records"),
            Self::Sessions => p.tr("会话", "Sessions"),
            Self::Behavior => p.tr("行为分析", "Behavior analysis"),
            Self::Usage => p.tr("用量分析", "Usage analysis"),
            Self::Status => p.tr("运行状态", "Status"),
            Self::Quota => p.tr("额度", "Quota"),
        }
    }
}

impl Workbench {
    pub(super) fn leave_page(&mut self) {
        self.export.clear();
        self.timer = None;
        match self.page {
            Page::Overview => {
                if let Some(cancel) = self.pending.take() {
                    cancel.cancel();
                }
                self.generation += 1;
                self.leave_insights();
                self.summary = None;
                self.stale = None;
            }
            Page::Records => self.leave_records(),
            Page::Sessions => self.leave_sessions(),
            Page::Behavior => self.leave_behavior(),
            Page::Usage => self.leave_usage(),
            Page::Status => self.leave_status(),
            Page::Quota => self.leave_quota(),
        }
    }

    fn navigate(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        window.focus(&self.tabs[page as usize], cx);
        if self.page != page {
            self.leave_page();
            self.page = page;
            self.load(cx);
        }
        cx.notify();
    }

    pub(super) fn reload(&mut self, manual: bool, cx: &mut Context<Self>) {
        self.show_page(
            if manual {
                Load::Manual
            } else {
                Load::Automatic
            },
            cx,
        );
    }

    pub(super) fn show_page(&mut self, cause: Load, cx: &mut Context<Self>) {
        self.timer = None;
        if cause != Load::Select {
            self.reader.invalidate_summaries();
            if self.page == Page::Quota {
                return;
            }
        }
        let manual = cause == Load::Manual;
        match self.page {
            Page::Overview => self.load_summary(cx),
            Page::Records => self.load_records(cause, cx),
            Page::Sessions => self.load_sessions(manual, cx),
            Page::Behavior => self.load_behavior(manual, cx),
            Page::Usage => self.load_usage(manual, cx),
            Page::Status => self.load_status(manual, cx),
            Page::Quota => self.load_quota(manual, cx),
        }
        if !matches!(self.page, Page::Overview | Page::Quota) {
            self.schedule(cx);
        }
    }

    fn tab(&self, page: Page, sky: Sky, cx: &Context<Self>) -> impl IntoElement + use<> {
        let selected = self.page == page;
        let title = page.label(self.prefs);
        div()
            .id(("destination", page as usize))
            .track_focus(&self.tabs[page as usize])
            .role(Role::Tab)
            .aria_label(title)
            .aria_selected(selected)
            .h(px(44.))
            .w_full()
            .flex()
            .items_center()
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .border_2()
            .border_color(gpui::transparent_black())
            .when(selected, |el| {
                el.font_weight(FontWeight::SEMIBOLD)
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
            .on_click(cx.listener(move |view, _, window, cx| view.navigate(page, window, cx)))
            .child(title)
    }

    pub(super) fn rail(&self, compact: bool, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let mut tabs = div()
            .id("navigation")
            .role(Role::TabList)
            .aria_label(p.tr("导航", "Navigation"))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for page in Page::ALL {
            let group = match page {
                Page::Overview => Some(p.tr("工作区", "Workspace")),
                Page::Records | Page::Sessions | Page::Usage | Page::Quota => None,
                Page::Behavior => Some(p.tr("分析", "Analysis")),
                Page::Status => Some(p.tr("运行", "Operations")),
            };
            if let Some(group) = group {
                tabs = tabs.child(
                    div()
                        .mt(px(24.))
                        .mb(px(8.))
                        .px(px(12.))
                        .text_color(rgb(sky.secondary))
                        .child(text!(id = group, group)),
                );
            }
            tabs = tabs.child(self.tab(page, sky, cx));
        }
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .h_full()
            .w(px(if compact { 168. } else { 216. }))
            .px(px(if compact { 12. } else { 20. }))
            .py(px(24.))
            .child(self.identity(sky))
            .child(tabs)
            .child(self.button(Control::Rail, sky, cx))
    }

    pub(super) fn applied_scope(&self, sky: Sky) -> impl IntoElement + use<> {
        use std::fmt::Write;
        let p = self.prefs;
        let s = &self.scope;
        let source = if s.source.is_empty() {
            p.tr("全部来源", "All sources")
        } else {
            &s.source
        };
        let zone = if s.timezone == "local" {
            p.tr("本地时区", "Local time")
        } else {
            &s.timezone
        };
        let mut label = format!("{source}  ·  {}  ·  {zone}", s.period_label(p));
        for (title, value) in [
            (p.tr("模型", "Model"), &s.model),
            (p.tr("主机", "Host"), &s.host_id),
            (p.tr("项目", "Project"), &s.project_hash),
        ] {
            if !value.is_empty() {
                let _ = write!(label, "  ·  {title}: {value}");
            }
        }
        if s.preset == "rolling24h" {
            let _ = write!(
                label,
                "  ·  {} {}",
                p.tr("截止", "Through"),
                self.cutoff.format("%F %T UTC")
            );
        }
        div()
            .id("applied-scope")
            .flex_shrink_0()
            .min_w_0()
            .overflow_x_scroll()
            .whitespace_nowrap()
            .text_color(rgb(sky.secondary))
            .child(text!(label))
    }
}
