use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, KeyDownEvent, MouseButton, Pixels, Point, Role, ShapedLine,
    TextRun, UTF16Selection, Window, canvas, div, fill, point, prelude::*, px, rgb, size,
};

use crate::theme::Sky;

/// A single editable value. Byte offsets stay at UTF-8 boundaries; Windows text
/// services express selection, marked text and composition in UTF-16 units.
pub(super) struct Field {
    pub value: String,
    pub focus: FocusHandle,
    id: &'static str,
    masked: bool,
    pub revision: u64,
    label: &'static str,
    hint: &'static str,
    anchor: usize,
    cursor: usize,
    mark: Option<Range<usize>>,
    layout: Option<(Point<Pixels>, ShapedLine)>,
}

impl Field {
    pub fn new(
        value: String,
        label: &'static str,
        hint: &'static str,
        order: isize,
        cx: &App,
    ) -> Self {
        Self {
            focus: cx.focus_handle().tab_index(order).tab_stop(true),
            id: "edit-value",
            masked: false,
            revision: 0,
            cursor: value.len(),
            anchor: 0,
            mark: None,
            layout: None,
            value,
            label,
            hint,
        }
    }

    pub fn named(mut self, id: &'static str, masked: bool) -> Self {
        self.id = id;
        self.masked = masked;
        self
    }

    // Preserve byte offsets in shaped text. Never pass the hidden target
    // to the accessibility tree or the clipboard.
    fn display_value(&self) -> String {
        if self.masked {
            "*".repeat(self.value.len())
        } else {
            self.value.clone()
        }
    }

    pub fn view(field: &Entity<Self>, sky: Sky) -> impl IntoElement + use<> {
        gpui::ViewElement::new(FieldView {
            field: field.clone(),
            sky,
        })
    }

    pub fn set_labels(&mut self, label: &'static str, hint: &'static str) {
        self.label = label;
        self.hint = hint;
    }

    pub fn clear(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.set("", window, cx);
    }

    /// 换掉全部内容，光标停在末尾，未完成的组字一并放弃。
    pub fn set(&mut self, value: &str, window: &Window, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.cursor = self.value.len();
        self.mark = None;
        self.replace(None, value, window, cx);
    }

    pub fn composing(&self) -> bool {
        self.mark.is_some()
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn bytes(&self, index: usize) -> usize {
        let mut units = 0;
        for (byte, ch) in self.value.char_indices() {
            units += ch.len_utf16();
            if units > index {
                return byte;
            }
        }
        self.value.len()
    }

    fn units(&self, index: usize) -> usize {
        self.value[..index].encode_utf16().count()
    }

    fn to_units(&self, range: Range<usize>) -> Range<usize> {
        self.units(range.start)..self.units(range.end)
    }

    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Range<usize> {
        let range = range
            .map(|r| self.bytes(r.start)..self.bytes(r.end))
            .or_else(|| self.mark.take())
            .unwrap_or_else(|| self.selection());
        let start = range.start;
        let inserted = text.lines().next().unwrap_or_default();
        self.value.replace_range(range, inserted);
        self.revision = self.revision.wrapping_add(1);
        self.cursor = start + inserted.len();
        self.anchor = self.cursor;
        self.mark = None;
        self.layout = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
        start..self.cursor
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.mark.is_some() || event.keystroke.modifiers.alt {
            return;
        }
        let mods = event.keystroke.modifiers;
        let selection = self.selection();
        let key = event.keystroke.key.as_str();
        let previous = || {
            self.value[..self.cursor]
                .char_indices()
                .next_back()
                .map_or(0, |(n, _)| n)
        };
        let next = || {
            self.cursor
                + self.value[self.cursor..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8)
        };
        match (mods.control, key) {
            (true, "a") => {
                self.anchor = 0;
                self.cursor = self.value.len();
            }
            (true, "v") => {
                if let Some(s) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace(None, &s, window, cx);
                }
            }
            (true, "x" | "c") if !selection.is_empty() => {
                if !self.masked {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.value[selection].to_owned(),
                    ));
                }
                if key == "x" {
                    self.replace(None, "", window, cx);
                }
            }
            (false, "backspace" | "delete") => {
                if selection.is_empty() {
                    self.anchor = if key == "backspace" {
                        previous()
                    } else {
                        next()
                    };
                }
                self.replace(None, "", window, cx);
            }
            (false, "left" | "right" | "home" | "end") => {
                self.cursor = match key {
                    "home" => 0,
                    "end" => self.value.len(),
                    "left" if !mods.shift && !selection.is_empty() => selection.start,
                    "right" if !mods.shift && !selection.is_empty() => selection.end,
                    "left" => previous(),
                    _ => next(),
                };
                if !mods.shift {
                    self.anchor = self.cursor;
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.bytes(r.start)..self.bytes(r.end);
        *adjusted = Some(self.to_units(bytes.clone()));
        if self.masked {
            Some("*".repeat(self.value[bytes].encode_utf16().count()))
        } else {
            Some(self.value[bytes].to_owned())
        }
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.to_units(self.selection()),
            reversed: self.cursor < self.anchor,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.mark.clone().map(|r| self.to_units(r))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.mark = None;
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(r, text, window, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inserted = self.replace(r, text, window, cx);
        if inserted.is_empty() {
            return;
        }
        if let Some(s) = selected {
            let base = self.units(inserted.start);
            self.anchor = self.bytes(base + s.start).min(inserted.end);
            self.cursor = self.bytes(base + s.end).min(inserted.end);
        }
        self.mark = Some(inserted);
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (origin, line) = self.layout.as_ref()?;
        let x = line.x_for_index(self.bytes(r.start));
        let w = line.x_for_index(self.bytes(r.end)) - x;
        Some(Bounds::new(
            point(origin.x + x, origin.y),
            size(w.max(px(1.)), bounds.size.height),
        ))
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (origin, line) = self.layout.as_ref()?;
        let index = line.closest_index_for_x(point.x - origin.x);
        Some(self.units(self.value.floor_char_boundary(index)))
    }
}

struct FieldView {
    field: Entity<Field>,
    sky: Sky,
}

impl gpui::View for FieldView {
    fn entity_id(&self) -> Option<gpui::EntityId> {
        Some(self.field.entity_id())
    }

    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let sky = self.sky;
        let entity = self.field;
        let field = entity.read(cx);
        div()
            .id(field.id)
            .accessibility_id(field.id)
            .role(Role::TextInput)
            .aria_label(field.label)
            .aria_value(field.display_value())
            .aria_placeholder(field.hint)
            .track_focus(&field.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .h(sky.metrics.target())
            .flex_shrink_0()
            .px(px(12.))
            .py(((sky.metrics.target() - sky.metrics.text(24.) - px(4.)) / 2.).max(px(2.)))
            .rounded(px(8.))
            .bg(rgb(sky.sheet))
            .border_2()
            .border_color(rgb(sky.control_edge))
            .focus(move |s| sky.focus_outline(s))
            .on_key_down(window.listener_for(&entity, Field::key))
            .on_mouse_down(
                MouseButton::Left,
                window.listener_for(&entity, |this, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if let Some((origin, line)) = &this.layout {
                        this.cursor = this.value.floor_char_boundary(
                            line.closest_index_for_x(event.position.x - origin.x),
                        );
                        if !event.modifiers.shift {
                            this.anchor = this.cursor;
                        }
                        window.notify_text_selection_changed(&this.focus);
                        cx.notify();
                    }
                }),
            )
            .child(
                div().size_full().overflow_hidden().child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, cx| {
                            let field = entity.read(cx);
                            let focused = field.focus.is_focused(window);
                            window.handle_input(
                                &field.focus,
                                ElementInputHandler::new(bounds, entity.clone()),
                                cx,
                            );
                            let empty = field.value.is_empty();
                            let value = if empty {
                                field.hint.into()
                            } else {
                                gpui::SharedString::from(field.display_value())
                            };
                            let run = TextRun {
                                len: value.len(),
                                font: window.text_style().font(),
                                color: rgb(if empty { sky.secondary } else { sky.ink }).into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            let line = window.text_system().shape_line(
                                value,
                                sky.metrics.text(14.),
                                &[run],
                                None,
                            );
                            let caret = line.x_for_index(field.cursor);
                            let left =
                                bounds.left() - (caret - bounds.size.width + px(2.)).max(px(0.));
                            let origin = point(left, bounds.top());
                            if focused {
                                let selected = field.selection();
                                let start = line.x_for_index(selected.start);
                                let width = line.x_for_index(selected.end) - start;
                                let ink = if selected.is_empty() {
                                    rgb(sky.focus).opacity(1.)
                                } else {
                                    rgb(sky.focus).opacity(0.25)
                                };
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(left + start, bounds.top()),
                                        size(width.max(px(2.)), bounds.size.height),
                                    ),
                                    ink,
                                ));
                            }
                            let _ = line.paint(
                                origin,
                                bounds.size.height,
                                gpui::TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                            entity.update(cx, |field, _| field.layout = Some((origin, line)));
                        },
                    )
                    .size_full(),
                ),
            )
    }
}
