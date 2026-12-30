//! Controls on the opaque reading sheet. They share the shell's Sky roles.
use gpui::{
    App, Bounds, Div, Element, ElementId, FocusHandle, FontWeight, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, Role, Stateful, Window, accesskit, canvas, div, fill,
    prelude::*, px, rgb,
};

use super::Sky;

/// Pan a long identifier without moving its row's value or changing the filter.
pub(super) fn scroll_identifier(scroll: &gpui::ScrollHandle, key: &str) -> bool {
    let mut offset = scroll.offset();
    match key {
        "left" => offset.x += px(80.),
        "right" => offset.x -= px(80.),
        "home" => offset.x = px(0.),
        "end" => offset.x = -scroll.max_offset().x,
        _ => return false,
    }
    scroll.set_offset(offset);
    true
}

/// Reveal a nested control when focus or layout changes. Keep wheel/trackpad
/// scrolling free while focus stays on the same item. GPUI's scroll_to_item
/// covers direct children only, so use the measured bounds of wrapped options.
#[derive(Default)]
pub(super) struct Reveal {
    last: Option<(FocusHandle, gpui::Size<Pixels>, crate::theme::Metrics)>,
    changed: bool,
}

impl Reveal {
    pub(super) fn update(&mut self, window: &Window, cx: &App, metrics: crate::theme::Metrics) {
        let focus = window
            .focused(cx)
            .map(|f| (f, window.viewport_size(), metrics));
        self.changed = self.last != focus;
        self.last = focus;
    }

    pub(super) fn targets(&self, focus: &FocusHandle) -> bool {
        self.changed
            && self
                .last
                .as_ref()
                .is_some_and(|(current, ..)| current == focus)
    }

    pub(super) fn child(parent: Div, index: Option<usize>, scroll: &gpui::ScrollHandle) -> Div {
        let Some(index) = index else { return parent };
        let scroll = scroll.clone();
        parent.on_children_prepainted(move |children, window, _| {
            let Some(bounds) = children.get(index) else {
                return;
            };
            let viewport = scroll.bounds();
            // Keep the two-pixel ring clear of fractional DPI rounding at
            // either edge of the nested scroll viewport.
            let margin = px(4.);
            let delta = if bounds.top() < viewport.top() + margin
                || bounds.size.height > viewport.size.height
            {
                viewport.top() + margin - bounds.top()
            } else if bounds.bottom() > viewport.bottom() - margin {
                viewport.bottom() - margin - bounds.bottom()
            } else {
                return;
            };
            let scroll = scroll.clone();
            let mut offset = scroll.offset();
            offset.y += delta;
            window.on_next_frame(move |window, _| {
                scroll.set_offset(offset);
                window.refresh();
            });
        })
    }
}

// Element-local handles disappear when Settings replaces the workspace.
// Keep each optional control's tab stop with the state that owns the control.
#[derive(Default)]
pub(super) struct TabStop(std::cell::OnceCell<FocusHandle>);

impl TabStop {
    pub(super) fn is_focused(&self, window: &Window) -> bool {
        self.0.get().is_some_and(|handle| handle.is_focused(window))
    }

    pub(super) fn handle(&self, order: isize, cx: &App) -> &FocusHandle {
        self.0
            .get_or_init(|| cx.focus_handle().tab_index(order).tab_stop(true))
    }
}

// Key by stable control identity, never by a translated label or data value.
// A picker owns its own collection so temporary choices die with the picker.
#[derive(Default)]
pub(super) struct CommandStops(
    std::cell::RefCell<std::collections::HashMap<(ElementId, isize), FocusHandle>>,
);

impl CommandStops {
    pub(super) fn focus(&self, id: impl Into<ElementId>, order: isize, cx: &App) -> FocusHandle {
        self.0
            .borrow_mut()
            .entry((id.into(), order))
            .or_insert_with(|| cx.focus_handle().tab_index(order).tab_stop(true))
            .clone()
    }

    pub(super) fn button(
        &self,
        cx: &App,
        id: impl Into<ElementId>,
        label: impl Into<gpui::SharedString>,
        order: isize,
        active: bool,
        sky: Sky,
    ) -> Stateful<Div> {
        let id = id.into();
        let focus = self.focus(id.clone(), order, cx);
        super::filters::action(id, label, order, active, sky).track_focus(&focus)
    }
}

impl Sky {
    pub(super) fn section(self, title: &'static str) -> Stateful<Div> {
        div()
            .id(title)
            .role(Role::Heading)
            .aria_level(2)
            .aria_label(title)
            .text_size(crate::theme::type_size(16.))
            .line_height(crate::theme::type_size(24.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(self.ink))
            .child(title)
    }

    pub(super) fn selection(
        self,
        id: &'static str,
        name: &'static str,
        role: Role,
        selected: bool,
        busy: bool,
    ) -> Stateful<Div> {
        self.selection_with_suffix(id, name, None, role, selected, busy)
    }

    pub(super) fn selection_with_suffix(
        self,
        id: &'static str,
        name: &'static str,
        suffix: Option<&'static str>,
        role: Role,
        selected: bool,
        busy: bool,
    ) -> Stateful<Div> {
        let tab = role == Role::Tab;
        // GPUI 按上次鼠标移动排版文字，却按当前命中绘制底色。键盘接管或
        // 布局移动时，用同一控件的绘制期命中切换字色，避免系统色对错位。
        let label = |text: &'static str| {
            if !self.high_contrast || selected || busy {
                return text.into_any_element();
            }
            div()
                .relative()
                .child(
                    div()
                        .text_color(rgb(self.ink))
                        .group_hover(id, |s| s.invisible())
                        .child(text),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .text_color(rgb(self.input))
                        .invisible()
                        .group_hover(id, |s| s.visible())
                        .child(text),
                )
                .into_any_element()
        };
        let active = (self.input, self.input_wash);
        let neutral = (self.ink, self.rail);
        let (hover_ink, hover_fill) = if selected { neutral } else { active };
        let (press_ink, press_fill) = if selected { active } else { neutral };
        div()
            .id(id)
            .accessibility_id(id)
            .role(role)
            .aria_label(name)
            .when(tab, |el| el.aria_selected(selected))
            .when(!tab, |el| el.aria_toggled(selected.into()))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(self.metrics.target())
            .min_w(self.metrics.target())
            .px(px(8.))
            .border_2()
            .border_color(gpui::transparent_black())
            .rounded(px(4.))
            .when(selected, |el| {
                el.font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(self.input))
                    .when(!tab || self.high_contrast, |el| el.bg(rgb(self.input_wash)))
            })
            .when(busy, |el| {
                el.cursor_not_allowed()
                    .when(!selected || !self.high_contrast, |el| {
                        el.text_color(rgb(self.secondary))
                    })
            })
            .when(!busy, |el| {
                if self.high_contrast {
                    return el
                        .when(!selected, |el| el.group(id))
                        .hover(move |s| s.bg(rgb(self.input_wash)).rounded(px(10.)))
                        .active(|s| s.rounded(px(2.)));
                }
                el.hover(move |s| s.bg(rgb(hover_fill)).text_color(rgb(hover_ink)))
                    .active(move |s| {
                        s.bg(rgb(press_fill))
                            .text_color(rgb(press_ink))
                            .border_color(rgb(self.focus))
                    })
            })
            .focus(move |s| self.focus_outline(s))
            .child(label(name))
            .when_some(suffix, |el, text| el.child(label(text)))
            .when(selected && (tab || self.high_contrast), |el| {
                el.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            window.paint_quad(
                                fill(bounds, window.text_style().color).corner_radii(px(2.)),
                            );
                        },
                    )
                    .absolute()
                    .h(px(3.))
                    .bottom(px(4.))
                    .when(tab, |line| line.left(px(8.)).right(px(8.)))
                    .when(!tab, |line| line.w(px(12.))),
                )
            })
    }

    pub(super) fn primary(
        self,
        id: &'static str,
        label: &'static str,
        focus: &FocusHandle,
    ) -> Stateful<Div> {
        // GPUI 0.3 排版时已写入字色，绘制时才按当前命中确定底色。
        // 各状态共用字色；高对比始终保留系统选中色对，用圆角反馈指针状态。
        let (text, fill, hover) = if self.high_contrast {
            (self.input, self.input_wash, self.input_wash)
        } else {
            (self.input_wash, self.input, self.ink)
        };
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .accessibility_id(id)
            .track_focus(focus)
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .min_w(self.metrics.target())
            .h(self.metrics.target())
            .px(px(12.))
            .bg(rgb(fill))
            .text_color(rgb(text))
            .rounded(px(4.))
            .border_2()
            .border_color(gpui::transparent_black())
            .when(self.high_contrast, |el| el.border_color(rgb(self.ink)))
            .hover(move |s| s.bg(rgb(hover)).rounded(px(10.)))
            .active(move |s| s.bg(rgb(fill)).rounded(px(2.)))
            .focus(move |s| {
                let outline = self.focus_outline(s);
                if self.high_contrast {
                    return outline;
                }
                // 常规主题的焦点框和主按钮同色，给 2 px 边框内侧再留 2 px 实色间隔。
                outline.shadow(vec![
                    gpui::BoxShadow::new(px(0.), px(0.), rgb(self.sheet).into())
                        .spread_radius(px(4.))
                        .inset(),
                ])
            })
            .child(label)
    }
}

// GPUI 0.3.0 exposes neither disabled nor busy on Div. Preserve the exact
// painted bounds and ID. Busy controls keep existing focus but cannot activate.
pub(super) struct Unavailable(pub Stateful<Div>, pub bool);

impl Unavailable {
    pub(super) fn pager(button: Stateful<Div>, busy: bool, sky: Sky) -> Self {
        let button = button
            .cursor_not_allowed()
            .text_color(rgb(sky.secondary))
            .when(sky.high_contrast, |el| {
                // 文字删除线覆盖不到画布箭头。横线随内容居中，不占布局或焦点框空间。
                el.relative().child(
                    div()
                        .absolute()
                        .left(px(10.))
                        .right(px(10.))
                        .h(px(2.))
                        .bg(rgb(sky.secondary)),
                )
            });
        Self(button, busy)
    }
}

impl Element for Unavailable {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = <Stateful<Div> as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.0)
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.0.source_location()
    }
    fn a11y_role(&self) -> Option<Role> {
        Element::a11y_role(&self.0).or(Some(Role::Button))
    }
    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.0.write_a11y_info(node);
        node.set_disabled();
        if self.1 {
            node.set_busy();
        }
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.0.request_layout(id, inspector, window, cx)
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.0.prepaint(id, inspector, bounds, state, window, cx)
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0
            .paint(id, inspector, bounds, state, prepaint, window, cx);
    }
}
