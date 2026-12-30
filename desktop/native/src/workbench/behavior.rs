mod panels;

use super::{Page, Workbench};
use crate::{
    model::{
        Cancel, LoadError,
        behavior::{Report, Section, Snapshot},
    },
    prefs::Preferences,
    readings::cost,
    theme::Sky,
};
use gpui::{
    AnyElement, Context, Div, FontWeight, KeyDownEvent, Role, ScrollHandle, Window, div, point,
    prelude::*, px, rgb, text,
};
use llmusage::query::StatisticsSummary;

// Dashboard::tool_breakdown orders unlinked records last (src/query/tools.rs).
const TOOL_GROUP_LIMIT: usize = 50;
const PANELS: [Section; 4] = [
    Section::Activity,
    Section::Tools,
    Section::Suggestions,
    Section::Compare,
];
// Pricing coverage is optional context, not a prerequisite for the four queries.
const READS: [Section; 5] = [
    Section::Coverage,
    Section::Activity,
    Section::Tools,
    Section::Suggestions,
    Section::Compare,
];

#[derive(Default)]
struct Slot {
    request: u64,
    retry: bool,
    pending: Option<Cancel>,
    result: Option<Result<Report, LoadError>>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(cancel) = &self.pending {
            cancel.cancel();
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    serial: u64,
    version: Option<(String, String)>,
    // Local display number. The storage token includes the file identity.
    edition: u64,
    reconciling: bool,
    slots: [Slot; READS.len()],
    selected: usize,
    scroll: ScrollHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Loading,
    PendingTools,
    ToolCoverageUnknown,
    Observed,
    Empty,
    NoTurns,
    Limited,
    LowSample,
    TooFew,
    Missing,
    Failure(LoadError),
}

enum Finish {
    Ignored,
    Updated,
    ReloadPeers,
    ReloadAll,
}

impl State {
    pub(super) fn revision(&self) -> Option<String> {
        Some(self.version.as_ref()?.0.clone())
    }

    fn clear(&mut self) {
        self.version = None;
        self.reconciling = false;
        self.slots = Default::default();
    }

    fn start(&mut self, section: Section) -> (u64, Cancel) {
        self.serial += 1;
        let cancel = Cancel::default();
        self.slots[section as usize] = Slot {
            request: self.serial,
            retry: self.version.is_some()
                && matches!(self.slots[section as usize].result, Some(Err(_))),
            pending: Some(cancel.clone()),
            result: None,
        };
        (self.serial, cancel)
    }

    fn finish(&mut self, section: Section, id: u64, result: Result<Snapshot, LoadError>) -> Finish {
        let index = section as usize;
        let slot = &mut self.slots[index];
        if slot.request != id || slot.pending.take().is_none() {
            return Finish::Ignored;
        }
        // A user retry may observe a repaired database. Keep the new result
        // and reload its peers once, never auto-retrying an unstable read.
        let retry = slot.retry;
        let mut effect = Finish::Updated;
        let report = result.and_then(|snapshot| {
            let version = (snapshot.revision, snapshot.timezone);
            if self.version.as_ref().is_some_and(|old| *old != version) {
                if !retry {
                    // Independent readers may finish in either order. Neither
                    // token sorts by time, so restart once from a fresh fence.
                    if !self.reconciling {
                        effect = Finish::ReloadAll;
                    }
                    return Err(LoadError::Changed);
                }
                self.clear();
                self.reconciling = true;
                effect = Finish::ReloadPeers;
            }
            if self.version.is_none() {
                self.edition += 1;
                self.version = Some(version);
            }
            snapshot.report
        });
        if matches!(report, Err(LoadError::Changed)) {
            self.clear();
            self.reconciling = true;
            for slot in &mut self.slots {
                slot.result = Some(Err(LoadError::Changed));
            }
        } else {
            self.slots[index].result = Some(report);
        }
        effect
    }

    fn report(&self, section: Section) -> Option<&Report> {
        self.slots[section as usize].result.as_ref()?.as_ref().ok()
    }

    fn coverage(&self) -> Option<&StatisticsSummary> {
        match self.report(Section::Coverage)? {
            Report::Coverage(summary) => Some(summary),
            _ => None,
        }
    }

    fn estimate(&self, amount: f64, prefs: Preferences) -> String {
        let Some(summary) = self.coverage() else {
            return prefs.tr("计价未知", "Unknown").into();
        };
        let priced = summary.priced_records;
        let events = summary.event_count;
        if priced == 0 {
            return prefs.tr("未计价", "Unpriced").into();
        }
        // Attributed costs are non-optional in the shared payload. A zero in
        // a partly priced selection cannot be asserted to be free.
        if amount == 0.0 && priced < events {
            return prefs.tr("计价不全", "Incomplete").into();
        }
        cost(Some(amount), priced as u64, events as u64, prefs.english)
    }

    fn no_turns(&self) -> Status {
        match self.coverage() {
            Some(s) if s.event_count == 0 => Status::Empty,
            None if self.status(Section::Coverage) == Status::Loading => Status::Loading,
            _ => Status::NoTurns,
        }
    }

    fn status(&self, section: Section) -> Status {
        let data = match &self.slots[section as usize].result {
            None => return Status::Loading,
            Some(Err(error)) => return Status::Failure(*error),
            Some(Ok(data)) => data,
        };
        match data {
            Report::Coverage(_) => Status::Observed,
            Report::Tools(t) if !t.support.supported => Status::Empty,
            Report::Tools(t)
                if t.breakdown.is_empty() || t.breakdown.iter().any(|r| r.calls == 0) =>
            {
                Status::Limited
            }
            // A full table cannot distinguish a complete result from one
            // where the zero-call group fell beyond the shared query limit.
            Report::Tools(t) if t.breakdown.len() >= TOOL_GROUP_LIMIT => {
                Status::ToolCoverageUnknown
            }
            Report::Tools(_) => Status::Observed,
            Report::Compare(pair, _) if pair.candidates.is_empty() => Status::Empty,
            Report::Compare(pair, _) => match pair.support.level.as_str() {
                "insufficient_models" => Status::TooFew,
                "missing_model" => Status::Missing,
                "low_sample" => Status::LowSample,
                _ => Status::Observed,
            },
            Report::Activity(a) if !a.support.supported => self.no_turns(),
            Report::Suggestions(s) if !s.support.supported => self.no_turns(),
            Report::Activity(a) if a.breakdown.iter().any(|r| r.category == "general") => {
                Status::Limited
            }
            Report::Activity(_) | Report::Suggestions(_) => match self.status(Section::Tools) {
                Status::Loading => Status::PendingTools,
                status @ (Status::Observed | Status::ToolCoverageUnknown) => status,
                _ => Status::Limited,
            },
        }
    }
}

impl Section {
    fn title(self, p: Preferences) -> &'static str {
        match self {
            Self::Activity => p.tr("活动分类", "Activity"),
            Self::Tools => p.tr("工具使用", "Tools"),
            Self::Suggestions => p.tr("优化建议", "Suggestions"),
            Self::Compare => p.tr("模型比较", "Compare"),
            Self::Coverage => p.tr("计价覆盖", "Pricing"),
        }
    }
}

const TAB_IDS: [&str; 4] = [
    "behavior-tab-activity",
    "behavior-tab-tools",
    "behavior-tab-suggestions",
    "behavior-tab-compare",
];

impl Workbench {
    pub(super) fn leave_behavior(&mut self) {
        self.behavior.clear();
    }

    pub(super) fn load_behavior(&mut self, _manual: bool, cx: &mut Context<Self>) {
        self.behavior.clear();
        for section in READS {
            self.read_behavior(section, cx);
        }
        cx.notify();
    }

    fn read_behavior(&mut self, section: Section, cx: &mut Context<Self>) {
        let (id, cancel) = self.behavior.start(section);
        let paths = self.paths.clone();
        let reader = self.reader.clone();
        let scope = self.scope.clone();
        let cutoff = self.cutoff;
        let task = cx.background_spawn(async move {
            reader.behavior(&paths, &scope, cutoff, section, &cancel)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                if view.page != Page::Behavior {
                    return;
                }
                match view.behavior.finish(section, id, result) {
                    Finish::Ignored => return,
                    Finish::Updated => {}
                    reload @ (Finish::ReloadPeers | Finish::ReloadAll) => {
                        let all = matches!(reload, Finish::ReloadAll);
                        for peer in READS.into_iter().filter(|peer| all || *peer != section) {
                            view.read_behavior(peer, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn behavior_failure(
        &self,
        section: Section,
        error: LoadError,
        sky: Sky,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.prefs;
        let retry = if error == LoadError::Changed {
            p.tr("全部重读", "Reload all").to_owned()
        } else {
            format!("{} · {}", p.tr("重试", "Retry"), section.title(p))
        };
        let message = match error {
            LoadError::Timeout => p.tr(
                "读取超时。可重试本区。",
                "Read timed out. Retry this section.",
            ),
            LoadError::Failed => p.tr(
                "读取失败。请检查本地数据后重试。",
                "Read failed. Check local data and retry.",
            ),
            _ => error.message(p),
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .id(("behavior-error", section as usize))
                    .role(Role::Status)
                    .aria_label(message)
                    .child(text!(message)),
            )
            .child(
                self.actions
                    .button(
                        cx,
                        ("retry-behavior", section as usize),
                        retry,
                        if section == Section::Coverage {
                            110
                        } else {
                            111
                        },
                        false,
                        sky,
                    )
                    .accessibility_id(if section == Section::Coverage {
                        "retry-behavior-coverage"
                    } else {
                        "retry-behavior"
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        // The retry button disappears while the read is pending.
                        let selected = view.behavior.selected;
                        window.focus(
                            &view
                                .actions
                                .focus(TAB_IDS[selected], 100 + selected as isize, cx),
                            cx,
                        );
                        view.behavior.scroll.set_offset(Default::default());
                        if error == LoadError::Changed {
                            view.load_behavior(false, cx);
                        } else {
                            view.read_behavior(section, cx);
                            cx.notify();
                        }
                    })),
            )
    }

    pub(super) fn render_behavior(
        &mut self,
        sky: Sky,
        compact: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.prefs;
        let state = &self.behavior;
        let current = PANELS[state.selected];
        let status = state.status(current);
        let tabs = div()
            .id("behavior-sections")
            .role(Role::TabList)
            .aria_label(p.tr("行为分析", "Behavior analysis"))
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .gap(sky.metrics.gap(4.))
            .children(PANELS.into_iter().enumerate().map(|(index, section)| {
                let active = current == section;
                let title = section.title(p);
                let status = state.status(section);
                let id = TAB_IDS[index];
                let focus = self.actions.focus(id, 100 + index as isize, cx);
                let suffix = match status {
                    Status::Failure(_) => Some(" !"),
                    Status::Loading => Some("…"),
                    _ => None,
                };
                sky.selection_with_suffix(id, title, suffix, Role::Tab, active, false)
                    .track_focus(&focus)
                    .cursor_pointer()
                    .aria_label(format!("{title} · {}", status.label(p)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.behavior.selected = index;
                        view.behavior.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }))
            }));
        let mut content = div()
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(12.))
            .child(state.legend(current, p, sky));
        if let Status::Failure(error) = state.status(Section::Coverage)
            && error != LoadError::Changed
        {
            content = content.child(self.behavior_failure(Section::Coverage, error, sky, cx));
        }
        if let Status::Failure(error) = status {
            content = content.child(self.behavior_failure(current, error, sky, cx));
        } else {
            content = content.child(state.panel(current, p, sky, compact));
        }
        div()
            .id("behavior")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(16.))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                if event.keystroke.modifiers.control || event.keystroke.modifiers.alt {
                    return;
                }
                let scroll = &view.behavior.scroll;
                let old = scroll.offset().y;
                let bottom = -scroll.max_offset().y;
                let line = view.reading.metrics().text(24.);
                let step = (scroll.bounds().size.height - line).max(line);
                let next = match event.keystroke.key.as_str() {
                    "up" => old + line,
                    "down" => old - line,
                    "pageup" => old + step,
                    "pagedown" => old - step,
                    "home" => px(0.),
                    "end" => bottom,
                    _ => return,
                };
                scroll.set_offset(point(px(0.), next.clamp(bottom, px(0.))));
                cx.stop_propagation();
                cx.notify();
            }))
            .child(tabs)
            .child(
                div()
                    .id("behavior-detail")
                    .accessibility_id("behavior-detail")
                    .role(Role::TabPanel)
                    .aria_label(current.title(p))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&state.scroll)
                    .child(content),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
