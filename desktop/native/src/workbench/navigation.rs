use gpui::{Context, Div, Role, Window, canvas, div, fill, prelude::*, px, rgb, text};

use super::{Chrome, Control, Preferences, Sky, Slot, Workbench, icon::Icon};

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

    fn identity(self) -> (&'static str, Icon) {
        match self {
            Self::Overview => ("nav-overview", Icon::Overview),
            Self::Records => ("nav-records", Icon::Records),
            Self::Sessions => ("nav-sessions", Icon::Sessions),
            Self::Behavior => ("nav-behavior", Icon::Behavior),
            Self::Usage => ("nav-usage", Icon::Usage),
            Self::Status => ("nav-status", Icon::Status),
            Self::Quota => ("nav-quota", Icon::Quota),
        }
    }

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

    fn tab(
        self,
        current: Page,
        prefs: Preferences,
        folded: bool,
        chrome: Chrome,
    ) -> gpui::Stateful<Div> {
        let selected = self == current;
        let (id, icon) = self.identity();
        chrome
            .selectable_button(id, self.label(prefs), icon, folded, selected)
            .role(Role::Tab)
            .aria_selected(selected)
            .w_full()
            .relative()
            .when(!folded, |row| row.justify_start().px(px(12.)))
            // Inherit the icon's ink on every state. The system may invert
            // the highlighted pair, even to black on white vs white on black.
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        if selected {
                            window.paint_quad(
                                fill(bounds, window.text_style().color).corner_radii(px(2.)),
                            );
                        }
                    },
                )
                .absolute()
                .left(px(0.))
                .top((chrome.sky.metrics.target() - px(24.)) / 2.)
                .w(px(3.))
                .h(px(20.)),
            )
    }
}

impl Workbench {
    pub(super) fn leave_page(&mut self) {
        self.validation = None;
        self.expired = false;
        self.export.clear();
        self.timer = None;
        match self.page {
            Page::Overview => {
                self.pending = None;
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
            self.sheet_scroll.set_offset(Default::default());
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
        if self.settings.is_some() {
            self.expired |= cause == Load::Sync && self.page != Page::Quota;
            return;
        }
        self.validation = None;
        self.expired = false;
        if cause != Load::Select {
            self.reader.invalidate_summaries();
            self.reload_options(cx);
            if self.page == Page::Quota {
                return;
            }
        }
        let manual = cause == Load::Manual;
        match self.page {
            Page::Overview => self.load_summary(cx),
            Page::Records => self.load_records(cause, cx),
            Page::Sessions => self.load_sessions(self.sessions.restart_for(cause), cx),
            Page::Behavior => self.load_behavior(manual, cx),
            Page::Usage => self.load_usage(manual, cx),
            Page::Status => self.load_status(manual, cx),
            Page::Quota => self.load_quota(manual, cx),
        }
        if !matches!(self.page, Page::Overview | Page::Quota) {
            self.schedule(cx);
        }
    }

    fn tab(
        &self,
        page: Page,
        folded: bool,
        chrome: Chrome,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        page.tab(self.page, self.prefs, folded, chrome)
            .track_focus(&self.tabs[page as usize])
            .on_hover(cx.listener(move |view, hovered, _, cx| {
                view.set_hint(Slot::Destination(page), *hovered, cx)
            }))
            .on_click(cx.listener(move |view, _, window, cx| view.navigate(page, window, cx)))
    }

    pub(super) fn rail(&self, folded: bool, chrome: Chrome, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let sky = chrome.sky;
        let mut tabs = div()
            .id("navigation")
            .role(Role::TabList)
            .accessibility_id("navigation")
            .aria_label(p.tr("导航", "Navigation"))
            .flex_1()
            .min_h_0()
            .track_scroll(&self.nav_scroll)
            .overflow_y_scroll();
        for page in Page::ALL {
            let group = match page {
                Page::Overview => Some(p.tr("工作区", "Workspace")),
                Page::Behavior => Some(p.tr("分析", "Analysis")),
                Page::Status => Some(p.tr("运行", "Operations")),
                _ => None,
            };
            // Each destination is exactly one scroll item, with its heading.
            let item = div()
                .flex()
                .flex_col()
                .items_start()
                .when_some(group, |item, title| {
                    item.when(page != Page::Overview, |el| el.mt(px(16.)))
                        .when(!folded, |el| {
                            el.child(
                                div()
                                    .bg(chrome.label)
                                    .rounded(px(4.))
                                    .px(px(8.))
                                    .ml(px(4.))
                                    .mb(px(4.))
                                    .text_color(rgb(chrome.secondary))
                                    .child(text!(id = title, title)),
                            )
                        })
                })
                .child(self.tab(page, folded, chrome, cx));
            tabs = tabs.child(item);
        }
        let (status, icon) = self.progress();
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .h_full()
            .w(sky.metrics.rail(folded))
            .px(sky.metrics.px(if folded { 4. } else { 8. }))
            .pt(px(4.))
            .gap(px(8.))
            .border_r_1()
            .border_color(rgb(sky.divider))
            .child(
                div()
                    .flex()
                    .items_center()
                    .when(folded, |row| row.justify_center())
                    .child(self.command(Control::Rail, chrome, folded, cx)),
            )
            .child(tabs)
            .child(
                self.command(Control::Settings, chrome, folded, cx)
                    .when(!folded, |row| row.justify_start().px(px(12.))),
            )
            .child(
                chrome
                    .button("sync-status", status, icon, folded)
                    .track_focus(&self.progress_focus)
                    .on_hover(cx.listener(|view, hovered, _, cx| {
                        view.set_hint(Slot::Progress, *hovered, cx)
                    }))
                    .when(!folded, |row| row.justify_start().px(px(12.)))
                    .on_click(
                        cx.listener(|view, _, window, cx| view.navigate(Page::Status, window, cx)),
                    ),
            )
            .child(self.sync_button(chrome, folded, cx))
    }

    pub(super) fn applied_scope(&self, sky: Sky, cx: &Context<Self>) -> impl IntoElement + use<> {
        use std::fmt::Write;
        let p = self.prefs;
        let s = &self.scope;
        let source = if s.source.is_empty() {
            p.tr("全部来源", "All sources")
        } else {
            &s.source
        };
        // Use the dates and zone of the completed read. "Today" can already
        // mean a different day by the time the user opens the preview.
        let report = self.export.preview();
        let zone = if let Some(report) = report {
            &report.timezone
        } else if s.timezone == "local" {
            p.tr("本地时区", "Local time")
        } else {
            &s.timezone
        };
        let period = match report.and_then(|r| r.since.zip(r.until)) {
            Some((first, last)) if s.preset == "rolling24h" => {
                format!("{}  ·  {first} → {last}", s.period_label(p))
            }
            Some((first, last)) if first == last => first.to_string(),
            Some((first, last)) => format!("{first} → {last}"),
            None => s.period_label(p),
        };
        let mut label = format!("{source}  ·  {period}  ·  {zone}");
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
            .role(Role::Group)
            .accessibility_id("applied-scope")
            .aria_label(p.tr(
                "已应用范围，左右方向键滚动",
                "Applied scope, arrow keys to scroll",
            ))
            .track_focus(
                self.editor
                    .as_ref()
                    .map_or(&self.scope_focus, |editor| &editor.applied),
            )
            .border_2()
            .border_color(gpui::transparent_black())
            .rounded(px(4.))
            .focus(move |style| sky.focus_outline(style))
            .min_h(sky.metrics.target())
            .flex()
            .items_center()
            .max_w_full()
            .flex_shrink(1.)
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&self.scope_scroll)
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, _, cx| {
                let scroll = &view.scope_scroll;
                let mut offset = scroll.offset();
                match event.keystroke.key.as_str() {
                    "left" => offset.x += px(80.),
                    "right" => offset.x -= px(80.),
                    "home" => offset.x = px(0.),
                    "end" => offset.x = -scroll.max_offset().x,
                    _ => return,
                }
                scroll.set_offset(offset);
                cx.stop_propagation();
                cx.notify();
            }))
            .whitespace_nowrap()
            .text_color(rgb(sky.secondary))
            .child(div().flex_shrink_0().px(px(8.)).child(text!(label)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_tabs_keep_their_identity_when_selected_or_unselected() {
        let prefs = Preferences::default();
        let chrome = Sky::new(prefs.light, None).chrome(true);
        for folded in [false, true] {
            for current in [Page::Overview, Page::Records] {
                for (page, id) in [
                    (Page::Records, "nav-records"),
                    (Page::Overview, "nav-overview"),
                ] {
                    let mut tab = page.tab(current, prefs, folded, chrome);
                    assert_eq!(gpui::Element::id(&tab), Some(id.into()));
                    assert_eq!(gpui::Element::a11y_role(&tab), Some(Role::Tab));
                    assert_eq!(
                        tab.text_style().font_weight == Some(gpui::FontWeight::SEMIBOLD),
                        page == current
                    );
                }
            }
        }
    }
}
