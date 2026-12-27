use std::sync::Arc;

use gpui::{AppContext, Context, FocusHandle, ScrollHandle, SharedString, Subscription, Window};

use super::{Page, Workbench};
use crate::model::{
    Cancel, LoadError,
    records::{Page as RecordPage, Position, Request},
};

#[path = "records/view.rs"]
mod view;

#[derive(Clone, Copy, PartialEq)]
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
    index: usize,
    flight: Flight,
    archive: Option<Result<Option<SharedString>, LoadError>>,
    scroll: ScrollHandle,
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
}

impl State {
    fn invalidate(&mut self) {
        self.loading = None;
        self.detail = None;
        self.history.clear();
        self.page = None;
        self.error = Some((Step::First, LoadError::Changed));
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

    pub(super) fn load_records(&mut self, manual: bool, cx: &mut Context<Self>) {
        let state = &self.records;
        if manual
            || state.page.as_ref().is_none_or(|page| {
                let selection = &page.position.selection;
                selection.scope != self.scope || selection.cutoff != self.cutoff
            })
        {
            self.browse(Step::First, cx);
        } else if state.loading.is_none() && state.error.is_none() {
            self.browse(Step::Check, cx);
        }
    }

    fn browse(&mut self, step: Step, cx: &mut Context<Self>) {
        let state = &mut self.records;
        let request = match step {
            Step::First => {
                state.history.clear();
                state.page = None;
                Some(Request::First(self.scope.clone(), self.cutoff))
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
            cx.background_spawn(async move { reader.records(&paths, request, &cancel).map(Some) })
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
                        state.page = Some(page);
                        state.scroll.set_offset(Default::default());
                    }
                    Err(LoadError::Changed)
                        if step == Step::Check
                            && state.history.is_empty()
                            && state.detail.is_none() =>
                    {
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
            state.scroll.scroll_to_item(index + 1);
            cx.notify();
            return;
        }
        let token = Arc::new(Cancel::default());
        state.detail = Some(Detail {
            index,
            flight: Flight(token.clone()),
            archive: None,
            scroll: ScrollHandle::default(),
        });
        // The first scroll child is the table header.
        state.scroll.scroll_to_top_of_item(index + 1);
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
