use std::sync::Arc;

use gpui::{AppContext, Context, FocusHandle, ScrollHandle, SharedString, Subscription, Window};

use super::{Load, Page, Workbench, controls::TabStop};
use crate::model::{
    Cancel, LoadError,
    records::{Drill, Page as RecordPage, Position, Request, Selection},
};

#[path = "records/explore.rs"]
mod explore;
use explore::{Explorer, Panel};
#[path = "records/view.rs"]
mod view;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    First,
    Next,
    Previous,
    Check,
}

// Only the view owns Flight. Its token doubles as a non-reusable generation,
// even if we leave, return and open exactly the same event again.
struct Flight(Arc<Cancel>);

impl Flight {
    fn matches(&self, token: &Arc<Cancel>) -> bool {
        Arc::ptr_eq(&self.0, token)
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct Detail {
    retry: TabStop,
    index: usize,
    flight: Flight,
    archive: Option<Result<Option<SharedString>, LoadError>>,
    scroll: ScrollHandle,
}

// Returning via a cursor is legal only while its selection is still pinned.
// A refresh discards cursor history but keeps the local drill and presentation.
struct Return {
    panel: Panel,
    label: String,
    position: Option<Position>,
    history: Vec<Position>,
    scroll: ScrollHandle,
}

enum Origin {
    Child(Arc<Selection>),
    Parent(Position),
}

#[derive(Default)]
pub(super) struct State {
    page: Option<RecordPage>,
    history: Vec<Position>,
    loading: Option<(Step, Flight)>,
    error: Option<(Step, LoadError)>,
    detail: Option<Detail>,
    scroll: ScrollHandle,
    focus: Vec<(FocusHandle, Subscription)>,
    previous: TabStop,
    next: TabStop,
    retry: TabStop,
    scope: Option<crate::scope::Scope>,
    explorer: Explorer,
    trail: Vec<Return>,
    origin: Option<Origin>,
}

impl State {
    pub(super) fn revision(&self) -> Option<String> {
        Some(self.page.as_ref()?.position.selection.revision.clone())
    }

    fn refresh(&mut self) {
        self.loading = None;
        self.detail = None;
        self.history.clear();
        self.page = None;
        self.explorer.clear_data();
        self.origin = None;
        for entry in &mut self.trail {
            entry.position = None;
            entry.history.clear();
            entry.scroll = ScrollHandle::default();
        }
    }

    fn invalidate(&mut self) {
        self.refresh();
        self.error = Some((Step::First, LoadError::Changed));
    }

    fn next_read(&mut self, scope: &crate::scope::Scope, cause: Load) -> Option<Step> {
        if self.scope.as_ref() != Some(scope) {
            *self = Self {
                scope: Some(scope.clone()),
                ..Self::default()
            };
            return Some(Step::First);
        }
        if cause == Load::Manual {
            self.refresh();
            return Some(Step::First);
        }
        if cause == Load::Sync {
            // A pre-sync reply can still be queued on the UI thread. Replace
            // its flight without changing the requested cursor or drill.
            if let Some((step, _)) = &self.loading {
                return Some(*step);
            }
            return Some(if self.page.is_some() {
                Step::Check
            } else {
                Step::First
            });
        }
        (self.page.is_some() && self.loading.is_none() && self.error.is_none())
            .then_some(Step::Check)
    }

    fn navigating(&self) -> bool {
        self.loading
            .as_ref()
            .is_some_and(|(step, _)| *step != Step::Check)
    }
}

impl Workbench {
    pub(super) fn leave_records(&mut self) {
        self.records = State::default();
    }

    pub(super) fn load_records(&mut self, cause: Load, cx: &mut Context<Self>) {
        if let Some(step) = self.records.next_read(&self.scope, cause) {
            self.browse(step, cx);
        }
    }

    fn enter_drill(
        &mut self,
        drill: Drill,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.records;
        let Some(page) = state.page.take() else {
            return;
        };
        state.origin = Some(Origin::Child(page.position.selection.clone()));
        let panel = state.explorer.enter(drill, window, cx);
        state.trail.push(Return {
            panel,
            label,
            position: Some(page.position),
            history: std::mem::take(&mut state.history),
            scroll: std::mem::take(&mut state.scroll),
        });
        self.browse(Step::First, cx);
    }

    pub(super) fn back_records(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Records || self.editor.is_some() {
            return false;
        }
        if let Some(index) = self.records.detail.as_ref().map(|detail| detail.index) {
            self.toggle_record(index, window, cx);
        } else if !self.records.trail.is_empty() {
            self.undo_drill(window, cx);
        } else {
            return false;
        }
        true
    }

    fn undo_drill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.records;
        let Some(entry) = state.trail.pop() else {
            return;
        };
        state.origin = entry.position.map(Origin::Parent);
        state.history = entry.history;
        state.scroll = entry.scroll;
        state.explorer.restore(entry.panel, window, cx);
        self.browse(Step::First, cx);
    }

    fn browse(&mut self, step: Step, cx: &mut Context<Self>) {
        let syncing = self.syncing();
        let state = &mut self.records;
        let request = match step {
            Step::First => {
                state.page = None;
                let drill = &state.explorer.panel.drill;
                Some(match &state.origin {
                    Some(Origin::Child(parent)) => Request::Drill(parent.clone(), drill.clone()),
                    Some(Origin::Parent(at)) => Request::At(at.clone()),
                    None => Request::First(self.scope.clone(), self.cutoff, drill.clone()),
                })
            }
            Step::Next => {
                let Some(at) = state.page.as_ref().and_then(RecordPage::next) else {
                    return;
                };
                Some(Request::At(at))
            }
            Step::Previous => {
                let Some(at) = state.history.last() else {
                    return;
                };
                Some(Request::At(at.clone()))
            }
            Step::Check => None,
        };
        if step != Step::Check {
            state.detail = None;
        }
        state.error = None;
        let token = Arc::new(Cancel::default());
        state.loading = Some((step, Flight(token.clone())));
        let reader = self.reader.clone();
        let paths = self.paths.clone();
        let cancel = token.clone();
        let read = if let Some(request) = request {
            cx.background_spawn(async move {
                if syncing {
                    reader.import_records(&paths, request, &cancel)
                } else {
                    reader.records(&paths, request, &cancel)
                }
                .map(Some)
            })
        } else {
            let selection = state.page.as_ref().unwrap().position.selection.clone();
            cx.background_spawn(async move {
                reader
                    .check_records(&paths, selection, &cancel)
                    .map(|()| None)
            })
        };
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                let state = &mut view.records;
                if view.page != Page::Records
                    || !state
                        .loading
                        .as_ref()
                        .is_some_and(|(_, flight)| flight.matches(&token))
                {
                    return;
                }
                state.loading = None;
                match result {
                    Ok(None) => (),
                    Ok(Some(page)) => {
                        // Commit cursor history only after a successful replacement.
                        // A failed Next can be retried without skipping a page.
                        if step == Step::Next {
                            state.history.push(state.page.take().unwrap().position);
                        } else if step == Step::Previous {
                            state.history.pop();
                        }
                        if !matches!(state.origin.take(), Some(Origin::Parent(_))) {
                            state.scroll.set_offset(Default::default());
                        }
                        state.page = Some(page);
                        if step == Step::First {
                            view.load_explorer(cx);
                        }
                    }
                    Err(LoadError::Changed)
                        if step == Step::Check
                            && state.history.is_empty()
                            && state.trail.is_empty()
                            && state.detail.is_none() =>
                    {
                        state.refresh();
                        view.browse(Step::First, cx)
                    }
                    Err(LoadError::Changed) => state.invalidate(),
                    Err(error) => state.error = Some((step, error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_record(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.records;
        if state.navigating() {
            return;
        }
        let Some(page) = &state.page else { return };
        let Some(row) = page.rows.get(index) else {
            return;
        };
        window.focus(&state.focus[index].0, cx);
        if state
            .detail
            .take()
            .is_some_and(|detail| detail.index == index)
        {
            state.scroll.scroll_to_item(index);
            cx.notify();
            return;
        }
        let token = Arc::new(Cancel::default());
        state.detail = Some(Detail {
            retry: TabStop::default(),
            index,
            flight: Flight(token.clone()),
            archive: None,
            scroll: ScrollHandle::default(),
        });
        state.scroll.scroll_to_top_of_item(index);
        let paths = self.paths.clone();
        let reader = self.reader.clone();
        let selection = page.position.selection.clone();
        let key = row.event_key.clone();
        let cancel = token.clone();
        let read =
            cx.background_spawn(
                async move { reader.record_archive(&paths, selection, key, &cancel) },
            );
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                let state = &mut view.records;
                if view.page != Page::Records {
                    return;
                }
                let Some(detail) = state.detail.as_mut().filter(|d| d.flight.matches(&token))
                else {
                    return;
                };
                match result {
                    Err(LoadError::Changed) => state.invalidate(),
                    other => detail.archive = Some(other.map(|raw| raw.map(SharedString::from))),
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
    use crate::{model::Reader, scope::Scope};
    use llmusage::{Fixture, HolderKind, SeedEvent};

    #[test]
    fn sync_retries_a_failed_first_page_and_validates_visible_records() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        for n in 0..=crate::model::records::PAGE_SIZE {
            fixture.seed_event(SeedEvent {
                event_key: &format!("before-{n}"),
                ..SeedEvent::default()
            })?;
        }
        let reader = Reader::default();
        let scope = Scope::default();
        let mut state = State::default();
        let cancel = Cancel::default();
        let cutoff = "2026-05-08T01:00:00Z".parse()?;
        let first = || {
            reader.records(
                fixture.paths(),
                Request::First(scope.clone(), cutoff, Drill::default()),
                &cancel,
            )
        };
        assert_eq!(state.next_read(&scope, Load::Select), Some(Step::First));
        let lock = fixture
            .store()
            .acquire_worker_lock_with(std::time::Duration::ZERO, HolderKind::Library)?;
        let Err(error) = first() else {
            panic!("first read must not bootstrap through a held worker lock");
        };
        assert_eq!(error, LoadError::Locked);
        state.error = Some((Step::First, error));
        drop(lock);
        assert_eq!(state.next_read(&scope, Load::Sync), Some(Step::First));
        let page = first().unwrap();
        assert!(page.has_next());
        let selection = page.position.selection.clone();
        state.page = Some(page);
        state.error = None;
        state.loading = Some((Step::Next, Flight(Arc::default())));
        assert_eq!(state.next_read(&scope, Load::Automatic), None);
        assert_eq!(state.next_read(&scope, Load::Sync), Some(Step::Next));
        state.loading = None;
        state.error = Some((Step::Check, LoadError::Timeout));
        fixture.seed_event(SeedEvent {
            event_key: "imported",
            ..SeedEvent::default()
        })?;
        assert_eq!(state.next_read(&scope, Load::Sync), Some(Step::Check));
        assert_eq!(
            reader.check_records(fixture.paths(), selection, &cancel),
            Err(LoadError::Changed)
        );
        Ok(())
    }
}
