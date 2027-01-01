//! A rail of exclusive choices above the trend.
use gpui::{AnyElement, Context, Div, Role, Stateful, div, prelude::*, px, rgb};

use super::{Sky, Workbench};
use crate::workbench::controls::{Reveal, Unavailable};

// After the range controls and before the chart.
const ORDER: isize = 39;

pub(super) struct Choice<T> {
    pub value: T,
    pub id: &'static str,
    pub name: &'static str,
    /// Why it cannot be chosen now.
    pub blocked: Option<String>,
}

impl Workbench {
    pub(super) fn choice_rail<T: Copy + PartialEq + 'static>(
        &self,
        (id, label): (&'static str, &'static str),
        selected: T,
        choices: impl IntoIterator<Item = Choice<T>>,
        select: fn(&mut Self, T, &mut Context<Self>),
        sky: Sky,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let mut focused = None;
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .p(px(4.))
            .rounded(px(8.))
            .bg(rgb(sky.rail));
        for (index, choice) in choices.into_iter().enumerate() {
            let Choice {
                value, id, name, ..
            } = choice;
            let focus = self.actions.focus(id, ORDER, cx);
            if self.reveal.targets(&focus) {
                focused = Some(index);
            }
            let control = sky
                .selection(
                    id,
                    name,
                    Role::RadioButton,
                    value == selected,
                    choice.blocked.is_some(),
                )
                .track_focus(&focus);
            let control: AnyElement = match choice.blocked {
                // Keep it focusable: the reason belongs to the control itself.
                Some(reason) => Unavailable::inline_control(control.aria_description(reason), sky)
                    .into_any_element(),
                None => control
                    .on_click(cx.listener(move |view, _, _, cx| select(view, value, cx)))
                    .into_any_element(),
            };
            row = row.child(control);
        }
        div()
            .id(id)
            .accessibility_id(id)
            .role(Role::RadioGroup)
            .aria_label(label)
            .max_w_full()
            .child(Reveal::child(row, focused, &self.insights.scroll))
    }
}
