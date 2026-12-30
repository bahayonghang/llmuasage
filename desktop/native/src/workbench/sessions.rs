use std::sync::Arc;

use gpui::{AppContext, Context, FocusHandle, ScrollAnchor, ScrollHandle, Subscription, Window};
use llmusage::query::{HourOfWeekCell, SessionAnalysis, TopSessionRow, TopSessionsSort};

use super::{Load, Page, Workbench, controls::TabStop};
use crate::model::{
    Cancel, LoadError,
    sessions::{MemberPage, Sessions},
};

#[path = "sessions/charts.rs"]
mod charts;
#[path = "sessions/members.rs"]
mod members;
mod recent;
#[path = "sessions/view.rs"]
mod view;

// Each panel can be retried or superseded without cancelling its siblings.
// Its token is also the generation: even a second visit to the same row gets
// a different allocation while the old reply is outstanding.
struct Panel<T> {
    loading: Option<Arc<Cancel>>,
    result: Option<Result<T, LoadError>>,
}

impl<T> Default for Panel<T> {
    fn default() -> Self {
        Self {
            loading: None,
            result: None,
        }
    }
}

impl<T> Drop for Panel<T> {
    fn drop(&mut self) {
        if let Some(cancel) = &self.loading {
            cancel.cancel();
        }
    }
}

enum Expired {
    Activity,
    Cursor,
}

#[derive(Default)]
pub(super) struct State {
    selection: Option<Arc<Sessions>>,
    analysis: Panel<SessionAnalysis>,
    ranking: Panel<Vec<TopSessionRow>>,
    directory: recent::Directory,
    expired: Option<Expired>,
    week: Panel<Vec<HourOfWeekCell>>,
    validation: Panel<()>,
    pub(super) sort: TopSessionsSort,
    metric: charts::Metric,
    weekly: bool,
    day: Option<usize>,
    cell: Option<usize>,
    targets: Vec<Target>,
    stops: Stops,
    transfer: Transfer,
    returning: bool,
    rank_return: Option<FocusHandle>,
    scroll: ScrollHandle,
    members: Option<members::Members>,
    events: Panel<MemberPage>,
}

// Fixed tab slots keep focus stable while a sibling loads, the UI language
// changes or a different sort replaces the ten rows.
const SORT: usize = 0;
const ROW: usize = SORT + 3;
const PERIOD: usize = ROW + 10;
const METRIC: usize = PERIOD + 2;
const DAY: usize = METRIC + 3;
const WEEK: usize = DAY + 1;
const PROJECTS: usize = WEEK + 1;
const MODELS: usize = PROJECTS + 1;

struct Target {
    focus: FocusHandle,
    anchor: ScrollAnchor,
    _reveal: Subscription,
}

// 换快照只移交控件和会话身份；旧行、游标和读取任务随快照丢弃。
#[derive(Default)]
enum Transfer {
    #[default]
    None,
    Replacing {
        ranks: Vec<String>,
        week_plot: bool,
    },
    FirstRow,
    Rank {
        key: String,
        slot: usize,
    },
    Control(usize),
    Reveal(usize),
}

#[derive(Default)]
struct Stops {
    tabs: [TabStop; 2],
    reload: TabStop,
    check: TabStop,
    activity_retry: TabStop,
    back: TabStop,
    members: PagerStops,
    recent: PagerStops,
}

#[derive(Default)]
struct PagerStops {
    prev: TabStop,
    next: TabStop,
    retry: TabStop,
}

impl PagerStops {
    fn focused(&self, window: &Window) -> bool {
        self.prev.is_focused(window)
            || self.next.is_focused(window)
            || self.retry.is_focused(window)
    }
}

impl State {
    pub(super) fn revision(&self) -> Option<String> {
        self.selection.as_ref()?.revision()
    }

    fn activity(&self) -> bool {
        self.members.is_none()
            && self.rank_return.is_none()
            && !self.directory.active
            && !matches!(self.expired, Some(Expired::Cursor))
    }

    // Initial activity and ranking share the two worker slots. A quick tab
    // change must wait for either one, including a failed sibling.
    fn needs_week(&self) -> bool {
        self.weekly
            && self.activity()
            && self.week.loading.is_none()
            && self.week.result.is_none()
            && (self.analysis.result.is_some() || self.ranking.result.is_some())
    }

    pub(super) fn restart_for(&self, cause: Load) -> bool {
        match cause {
            Load::Manual => true,
            // Supersede even in-flight activity reads when the writer finishes.
            Load::Sync => self.activity(),
            Load::Automatic => matches!(self.expired, Some(Expired::Activity)),
            Load::Select => false,
        }
    }

    fn replace(&mut self, selection: Option<Arc<Sessions>>, expired: Option<Expired>) {
        // 连续重读时，标签暂收的首行焦点仍要交给新结果。失效或换页则重新判定归属。
        let transfer = if expired.is_none()
            && !matches!(self.transfer, Transfer::None | Transfer::Reveal(_))
        {
            std::mem::take(&mut self.transfer)
        } else {
            let ranks = self
                .ranking
                .result
                .take()
                .and_then(Result::ok)
                .unwrap_or_default()
                .into_iter()
                .map(|row| row.session_id)
                .collect();
            Transfer::Replacing {
                ranks,
                week_plot: matches!(self.week.result, Some(Ok(_))),
            }
        };
        *self = State {
            selection,
            expired,
            directory: recent::Directory::new(self.directory.active),
            sort: self.sort,
            metric: self.metric,
            weekly: self.weekly,
            stops: std::mem::take(&mut self.stops),
            targets: std::mem::take(&mut self.targets),
            scroll: std::mem::take(&mut self.scroll),
            transfer,
            ..State::default()
        };
    }

    fn expire(&mut self) {
        // Remember the cursor boundary even after dropping the member panel.
        let expired = if self.activity() {
            Expired::Activity
        } else {
            Expired::Cursor
        };
        let selection = self.selection.take();
        self.replace(selection, Some(expired));
    }

    fn prepare_targets(&mut self, window: &mut Window, cx: &mut Context<Workbench>) {
        let count = if self.directory.active {
            crate::model::records::PAGE_SIZE as usize
        } else {
            MODELS + 1
        };
        for index in self.targets.len()..count {
            let focus = cx
                .focus_handle()
                .tab_index(40 + index as isize)
                .tab_stop(true);
            let anchor = ScrollAnchor::for_handle(self.scroll.clone());
            let reveal = anchor.clone();
            let subscription = cx.on_focus(&focus, window, move |view, window, cx| {
                // The list scroll handle already holds the exact pre-drill offset.
                if !std::mem::take(&mut view.sessions.returning) && window.last_input_was_keyboard()
                {
                    reveal.scroll_to(window, cx);
                    window.on_next_frame(|window, _| window.refresh());
                }
            });
            self.targets.push(Target {
                focus,
                anchor,
                _reveal: subscription,
            });
        }
    }
}

impl Workbench {
    pub(super) fn leave_sessions(&mut self) {
        self.sessions = State {
            sort: self.sessions.sort,
            ..State::default()
        };
    }

    pub(super) fn load_sessions(&mut self, restart: bool, cx: &mut Context<Self>) {
        let state = &self.sessions;
        if !restart && state.expired.is_some() {
            return;
        }
        if !restart
            && state
                .selection
                .as_ref()
                .is_some_and(|s| s.matches(&self.scope, self.cutoff))
        {
            if state.directory.needs_page() && state.members.is_none() {
                if let Some(step) = state.directory.refresh_step() {
                    self.read_recent(step, cx);
                }
            } else if state.validation.loading.is_none() {
                self.session_read(|s| &mut s.validation, Sessions::check, cx);
            }
            return;
        }
        if !restart
            && (state.members.is_some()
                || state.rank_return.is_some()
                || state.directory.has_cursor())
        {
            // The scope changed under a drill or an existing page. An automatic
            // refresh must not silently replace it with the new selection.
            self.sessions.expire();
            cx.notify();
            return;
        }
        let selection = Sessions::new(
            self.reader.clone(),
            self.paths.clone(),
            self.scope.clone(),
            self.cutoff,
        );
        self.sessions.replace(Some(selection), None);
        if self.sessions.directory.active {
            self.read_recent(recent::Step::Current, cx);
        } else {
            self.load_activity(cx);
            self.sort_sessions(self.sessions.sort, cx);
        }
    }

    fn load_activity(&mut self, cx: &mut Context<Self>) {
        self.session_read(|s| &mut s.analysis, Sessions::analysis, cx);
    }

    fn sort_sessions(&mut self, sort: TopSessionsSort, cx: &mut Context<Self>) {
        if self.sessions.sort != sort {
            self.export.clear();
        }
        self.sessions.sort = sort;
        self.session_read(
            |s| &mut s.ranking,
            move |selected, cancel| selected.ranking(sort, cancel),
            cx,
        );
    }

    fn load_week(&mut self, cx: &mut Context<Self>) {
        self.session_read(|s| &mut s.week, Sessions::week, cx);
    }

    fn session_read<T: Send + 'static>(
        &mut self,
        panel: fn(&mut State) -> &mut Panel<T>,
        fetch: impl FnOnce(&Arc<Sessions>, &Cancel) -> Result<T, LoadError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(selection) = self.sessions.selection.clone() else {
            return;
        };
        let token = Arc::new(Cancel::default());
        *panel(&mut self.sessions) = Panel {
            loading: Some(token.clone()),
            result: None,
        };
        let cancel = token.clone();
        let read = cx.background_spawn(async move { fetch(&selection, &cancel) });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                if view.page != Page::Sessions {
                    return;
                }
                let state = &mut view.sessions;
                let validating = state
                    .validation
                    .loading
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(t, &token));
                let target = panel(state);
                if !target
                    .loading
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    return;
                }
                target.loading = None;
                if matches!(result, Err(LoadError::Changed)) {
                    // Never restart an expired member cursor or append fresh
                    // rows to old totals. A timer may refresh an idle overview.
                    if validating && state.activity() {
                        view.load_sessions(true, cx);
                    } else {
                        state.expire();
                    }
                } else {
                    let checked = validating && result.is_ok();
                    target.result = Some(result);
                    if checked {
                        state.rank_return = None;
                    }
                    if state.directory.active {
                        state.directory.finish(&state.scroll);
                    }
                    if state.needs_week() {
                        view.load_week(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekly_waits_for_a_slot_and_does_not_reload_on_focus() {
        let mut state = State::default();
        assert!(!state.needs_week());
        state.weekly = true;
        assert!(!state.needs_week());
        state.analysis.result = Some(Err(LoadError::Failed));
        assert!(state.needs_week());
        state.week.loading = Some(Arc::new(Cancel::default()));
        assert!(!state.needs_week());
        state.week.loading = None;
        state.week.result = Some(Ok(Vec::new()));
        assert!(!state.needs_week());
        state.week = Panel::default();
        state.weekly = false;
        assert!(!state.needs_week());
    }

    #[test]
    fn superseding_a_first_page_read_keeps_its_focus_handoff_until_expiry() {
        for recent in [false, true] {
            let mut state = State {
                directory: recent::Directory::new(recent),
                transfer: Transfer::FirstRow,
                ..State::default()
            };
            state.replace(None, None);
            assert!(matches!(state.transfer, Transfer::FirstRow));
            state.expire();
            assert!(!matches!(state.transfer, Transfer::FirstRow));
        }
    }

    #[test]
    fn sync_after_a_version_race_reloads_activity_but_never_restarts_a_cursor() {
        let mut activity = State::default();
        assert!(activity.restart_for(Load::Sync));
        assert!(!activity.restart_for(Load::Automatic));
        activity.expire();
        assert!(activity.restart_for(Load::Sync));
        assert!(activity.restart_for(Load::Automatic));

        let mut recent = State {
            directory: recent::Directory::new(true),
            ..State::default()
        };
        recent.expire();
        assert!(!recent.restart_for(Load::Sync));
        assert!(!recent.restart_for(Load::Automatic));
        assert!(recent.restart_for(Load::Manual));

        // An expired ranking drill no longer has a member panel or directory.
        let drill = State {
            expired: Some(Expired::Cursor),
            ..State::default()
        };
        assert!(!drill.restart_for(Load::Sync));
        assert!(!drill.restart_for(Load::Automatic));
        assert!(drill.restart_for(Load::Manual));
    }
}
