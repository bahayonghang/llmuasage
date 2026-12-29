mod controls;
mod results;

use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, FocusHandle, KeyDownEvent, Role, ScrollHandle, Window, div,
    prelude::*, px, rgb, text,
};
use llmusage::query::ExplorerQuery;

use super::{Dismiss, Page, Workbench, filters::action};
use crate::{
    model::{Cancel, LoadError, usage::Usage},
    prefs::Preferences,
    theme::Sky,
};
use controls::Picker;

#[derive(Default)]
pub(super) struct State {
    query: ExplorerQuery,
    // Identity of this cancel token is the request generation. A callback
    // can't own the next generation, even across a leave and immediate return.
    pending: Option<Arc<Cancel>>,
    result: Option<Result<Usage, LoadError>>,
    picker: Option<Picker>,
    filters_open: bool,
    selected: Option<(usize, usize)>,
    triggers: Vec<FocusHandle>,
    scroll: ScrollHandle,
    pages: [usize; 2],
}

impl State {
    pub(super) fn revision(&self) -> Option<String> {
        Some(self.result.as_ref()?.as_ref().ok()?.revision.clone())
    }

    fn cancel(&mut self) {
        if let Some(previous) = self.pending.take() {
            previous.cancel();
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Workbench {
    pub(super) fn leave_usage(&mut self) {
        self.usage.cancel();
        self.usage.result = None;
        self.usage.picker = None;
    }

    pub(super) fn load_usage(&mut self, manual: bool, cx: &mut Context<Self>) {
        let state = &mut self.usage;
        state.cancel();
        if manual {
            state.pages = [0; 2];
        }
        state.result = None;
        state.selected = None;
        let token = Arc::new(Cancel::default());
        state.pending = Some(token.clone());
        let query = state.query.clone();
        let reader = self.reader.clone();
        let paths = self.paths.clone();
        let scope = self.scope.clone();
        let cutoff = self.cutoff;
        let cancel = token.clone();
        let job =
            cx.background_spawn(async move { reader.usage(&paths, scope, cutoff, query, &cancel) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                let state = &mut view.usage;
                if view.page != Page::Usage
                    || !state
                        .pending
                        .as_ref()
                        .is_some_and(|id| Arc::ptr_eq(id, &token))
                {
                    return;
                }
                state.pending = None;
                state.result = Some(result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn rerun_usage(&mut self, cx: &mut Context<Self>) {
        self.usage.pages = [0; 2];
        self.usage.scroll.set_offset(Default::default());
        self.load_usage(false, cx);
    }

    pub(super) fn render_usage(
        &mut self,
        sky: Sky,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.prefs;
        let width = window.viewport_size().width;
        let narrow = compact || width < sky.metrics.text(1140.);
        let columns = if width < sky.metrics.text(680.) {
            1
        } else if narrow {
            2
        } else {
            4
        };
        let controls = self.usage_controls(sky, columns, cx);
        let content = match &self.usage.result {
            None => status(p.tr("正在读取用量…", "Loading usage…")),
            Some(Err(error)) => div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(sky.metrics.gap(12.))
                .child(status(error.message(p)))
                .child(
                    self.actions
                        .button(cx, "usage-retry", p.tr("重试", "Retry"), 130, false, sky)
                        .on_click(cx.listener(|view, _, window, cx| {
                            window.focus(&view.usage.triggers[0], cx);
                            view.load_usage(false, cx)
                        })),
                ),
            Some(Ok(data)) => self.usage_results(data, sky, narrow, cx),
        };
        div()
            .id("usage-analysis")
            .accessibility_id("usage-analysis")
            .role(Role::Group)
            .aria_label(p.tr("用量分析工作区", "Usage analysis workspace"))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.usage.scroll)
            .on_action(cx.listener(|view, _: &Dismiss, window, cx| {
                if view.usage.picker.is_some() {
                    view.close_usage_picker(window, cx);
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let mut offset = view.usage.scroll.offset();
                let step = window.viewport_size().height * 0.45;
                match event.keystroke.key.as_str() {
                    "pageup" => offset.y += step,
                    "pagedown" => offset.y -= step,
                    _ => return,
                }
                view.usage.scroll.set_offset(offset);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(sky.metrics.gap(16.))
                    .child(controls)
                    .child(content),
            )
            .into_any_element()
    }
}

fn status(label: impl Into<String>) -> Div {
    let label = label.into();
    div().child(
        div()
            .id("usage-status")
            .role(Role::Status)
            .aria_label(label.clone())
            .child(text!(label)),
    )
}
