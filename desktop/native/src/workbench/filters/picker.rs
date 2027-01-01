use std::{ops::Range, sync::Arc};

use gpui::{
    Context, Div, Entity, FocusHandle, KeyDownEvent, Role, ScrollStrategy, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, rgb, uniform_list,
};

use super::{Dimension, Editor, Field, Options, Preferences, Sky, Workbench, first_body};
use crate::workbench::controls::CommandStops;

/// The worker folds each key and label once. Rendering only borrows the visible rows.
struct Choice {
    key: String,
    label: String,
    search: String,
}

impl Choice {
    fn name(&self) -> String {
        if self.key == self.label {
            self.label.clone()
        } else {
            format!("{} · {}", self.label, self.key)
        }
    }
}

#[derive(Default)]
pub(super) struct Catalog {
    pub(super) revision: String,
    sources: Arc<Vec<Choice>>,
    models: Arc<Vec<Choice>>,
    hosts: Arc<Vec<Choice>>,
    projects: Arc<Vec<Choice>>,
}

impl From<Options> for Catalog {
    fn from(options: Options) -> Self {
        let index = |values: Vec<(String, String)>| {
            Arc::new(
                values
                    .into_iter()
                    .map(|(key, label)| {
                        let mut search = key.to_lowercase();
                        if key != label {
                            search.push('\0');
                            search.push_str(&label.to_lowercase());
                        }
                        Choice { key, label, search }
                    })
                    .collect(),
            )
        };
        Self {
            revision: options.revision,
            sources: index(options.sources),
            models: index(options.models),
            hosts: index(options.hosts),
            projects: index(options.projects),
        }
    }
}

impl Dimension {
    fn has_choices(self) -> bool {
        matches!(
            self,
            Self::Source | Self::Model | Self::Host | Self::Project
        )
    }
}

impl Catalog {
    fn choices(&self, dim: Dimension) -> Option<&Arc<Vec<Choice>>> {
        match dim {
            Dimension::Source => Some(&self.sources),
            Dimension::Model => Some(&self.models),
            Dimension::Host => Some(&self.hosts),
            Dimension::Project => Some(&self.projects),
            _ => None,
        }
    }

    pub(super) fn name(&self, dim: Dimension, key: &str) -> Option<String> {
        if matches!(dim, Dimension::Model) {
            return Some(key.to_owned());
        }
        self.choices(dim)?
            .iter()
            .find(|row| row.key == key)
            .map(Choice::name)
    }
}

pub(super) fn hint(dim: Dimension, p: Preferences) -> &'static str {
    match dim {
        Dimension::Since | Dimension::Until => "YYYY-MM-DD",
        Dimension::Zone => "local, UTC, America/New_York…",
        _ => p.tr("搜索或输入精确值", "Search or enter exact value"),
    }
}

pub(super) struct Picker {
    actions: CommandStops,
    scroll: UniformListScrollHandle,
    list: FocusHandle,
    pub(super) dimension: Dimension,
    field: Entity<Field>,
    _observe: Subscription,
    choices: Arc<Vec<Choice>>,
    query: String,
    hits: Option<Arc<Vec<usize>>>,
    cursor: Option<usize>,
}

impl Picker {
    pub(super) fn composing(&self, cx: &Context<Workbench>) -> bool {
        self.field.read(cx).composing()
    }

    fn count(&self) -> usize {
        self.hits
            .as_ref()
            .map_or(self.choices.len(), |ranks| ranks.len())
    }

    fn item(&self, rank: usize) -> &Choice {
        &self.choices[self.hits.as_ref().map_or(rank, |ranks| ranks[rank])]
    }

    fn search(&mut self, catalog: Option<&Catalog>, cx: &Context<Workbench>) {
        let input = self.field.read(cx).value.trim();
        let Some(choices) = catalog.and_then(|data| data.choices(self.dimension)) else {
            return;
        };
        let same_query = self.query == input;
        if same_query && Arc::ptr_eq(choices, &self.choices) {
            return;
        }
        // A refresh may have re-ranked the selected key. Never carry its old index over.
        let selected = if same_query {
            self.cursor.map(|rank| self.item(rank).key.clone())
        } else {
            None
        };
        self.query = input.to_owned();
        self.choices = choices.clone();
        self.hits = (!input.is_empty()).then(|| {
            let needle = input.to_lowercase();
            Arc::new(
                choices
                    .iter()
                    .enumerate()
                    .filter_map(|(rank, item)| item.search.contains(&needle).then_some(rank))
                    .collect(),
            )
        });
        let key = selected.as_deref().unwrap_or(input);
        self.cursor = (!key.is_empty())
            .then(|| (0..self.count()).find(|&rank| self.item(rank).key == key))
            .flatten();
        self.scroll
            .scroll_to_item_strict(self.cursor.unwrap_or(0), ScrollStrategy::Top);
    }

    fn rows(&self, sky: Sky, p: Preferences, cx: &Context<Workbench>) -> impl IntoElement + use<> {
        let count = self.count();
        let focus = self.list.clone();
        let choices = self.choices.clone();
        let hits = self.hits.clone();
        let cursor = self.cursor;
        let list = uniform_list(
            "filter-values",
            count,
            cx.processor(move |_, range: Range<usize>, window, cx| {
                let focused = focus.is_focused(window);
                let active = if focused {
                    cursor
                        .filter(|rank| range.contains(rank))
                        .or(Some(range.start))
                } else {
                    cursor
                };
                range
                    .map(|rank| {
                        let index = hits.as_ref().map_or(rank, |ranks| ranks[rank]);
                        let row = &choices[index];
                        let key = row.key.clone();
                        let name = row.name();
                        let selected = Some(rank) == active;
                        let underline = !selected && !sky.high_contrast;
                        div()
                            .when(selected && focused && cursor != active, |el| {
                                // A wheel can move focus without a key event. Record only
                                // the visible row, never the list's sizing probe.
                                el.on_children_prepainted(cx.processor(move |view, _, _, _| {
                                    if let Some(picker) =
                                        view.editor.as_mut().and_then(|e| e.picker.as_mut())
                                    {
                                        picker.cursor = Some(rank);
                                    }
                                }))
                            })
                            .id(("choice", index))
                            .accessibility_id(format!("filter-choice-{index}"))
                            .role(Role::ListBoxOption)
                            .aria_label(name)
                            .aria_position_in_set(rank + 1)
                            .aria_size_of_set(count)
                            .aria_selected(selected)
                            .when(selected, |el| el.aria_active_descendant())
                            .h(sky.metrics.target())
                            .w_full()
                            .min_w_0()
                            // 普通悬停只画下沿，给其余三边留出与焦点框相同的空间。
                            .when(underline, |el| {
                                el.border_b_2().pt(px(2.)).px(sky.metrics.gap(8.) + px(2.))
                            })
                            .when(!underline, |el| el.border_2().px(sky.metrics.gap(8.)))
                            .border_color(gpui::transparent_black())
                            .rounded(sky.metrics.gap(4.))
                            .flex()
                            .items_center()
                            .when(selected, |el| {
                                el.bg(rgb(sky.input_wash)).text_color(rgb(sky.input))
                            })
                            .when(selected && focused, |el| sky.focus_outline(el))
                            .hover(move |s| {
                                let s = s.rounded(sky.metrics.gap(12.));
                                if selected {
                                    s
                                } else if sky.high_contrast {
                                    s.border_color(rgb(sky.focus))
                                } else {
                                    s.bg(rgb(sky.rail)).border_color(rgb(sky.secondary))
                                }
                            })
                            .active(move |s| {
                                let s = s.rounded(sky.metrics.gap(2.));
                                if sky.high_contrast {
                                    s
                                } else {
                                    s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input))
                                }
                            })
                            .child(div().min_w_0().truncate().child(row.label.clone()))
                            .when(row.label != row.key, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .max_w(gpui::relative(0.45))
                                        .truncate()
                                        .child(format!(" · {key}")),
                                )
                            })
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.close_picker(Some(&key), window, cx)
                            }))
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        div()
            .id("filter-list")
            .accessibility_id("filter-list")
            .track_focus(&self.list)
            .role(Role::ListBox)
            .aria_label(self.dimension.label(p))
            .flex_1()
            .min_h_0()
            .child(list)
    }
}

impl Editor {
    pub(super) fn update_picker(&mut self, cx: &Context<Workbench>) {
        if let Some(picker) = &mut self.picker {
            picker.search(self.options.as_ref().and_then(|o| o.as_ref().ok()), cx);
        }
    }
}

impl Workbench {
    pub(in crate::workbench) fn localize_picker(&self, cx: &mut Context<Self>) {
        if let Some(picker) = self.editor.as_ref().and_then(|e| e.picker.as_ref()) {
            picker.field.update(cx, |field, _| {
                field.set_labels(
                    picker.dimension.label(self.prefs),
                    hint(picker.dimension, self.prefs),
                );
            });
        }
        if let Some(calendar) = &self.calendar {
            calendar.localize(self.prefs, cx);
        }
    }

    pub(super) fn edit_value(
        &mut self,
        dimension: Dimension,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let value = dimension.key()(&mut editor.draft).clone();
        let label = dimension.label(self.prefs);
        let hint = hint(dimension, self.prefs);
        let field = cx.new(|cx| Field::new(value, label, hint, first_body(), cx));
        let observe = cx.observe(&field, |view, _, cx| {
            if let Some(editor) = &mut view.editor {
                editor.update_picker(cx);
                cx.notify();
            }
        });
        window.focus(&field.read(cx).focus.clone(), cx);
        editor.picker = Some(Picker {
            actions: Default::default(),
            scroll: UniformListScrollHandle::new(),
            list: cx.focus_handle().tab_index(first_body() + 4).tab_stop(true),
            dimension,
            field,
            _observe: observe,
            choices: Default::default(),
            query: String::new(),
            hits: None,
            cursor: None,
        });
        // The form may stay open across commits or a database restore.
        // Join a pending prefetch or validate a completed one before reuse.
        if dimension.has_choices() && editor.options.is_some() {
            self.reload_options(cx);
        } else {
            editor.update_picker(cx);
            cx.notify();
        }
    }

    fn picker_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self
            .editor
            .as_ref()
            .is_some_and(|e| matches!(e.options, Some(Ok(_))));
        let Some(picker) = self.editor.as_mut().and_then(|e| e.picker.as_mut()) else {
            return;
        };
        let field = picker.field.read(cx);
        let in_field = field.focus.is_focused(window);
        let in_list = picker.list.is_focused(window);
        if (!in_field && !in_list) || field.composing() || event.keystroke.modifiers.modified() {
            return;
        }
        let count = picker.count();
        let key = event.keystroke.key.as_str();
        if in_field && key == "enter" {
            let value = field.value.trim().to_owned();
            self.close_picker(Some(&value), window, cx);
        } else if ready && count > 0 {
            let (first, page) = {
                let scroll = picker.scroll.0.borrow();
                let height = self.reading.metrics().target();
                let offset = -scroll.base_handle.offset().y / height;
                let extent = scroll.base_handle.bounds().size.height / height;
                let first = (offset.floor() as usize).min(count - 1);
                let page = ((offset + extent).ceil() as usize)
                    .saturating_sub(first)
                    .max(1);
                (first, page)
            };
            let rank = picker
                .cursor
                .filter(|i| {
                    picker.scroll.0.borrow().deferred_scroll_to_item.is_some()
                        || (*i >= first && *i < first + page)
                })
                .unwrap_or(first);
            match key {
                "down" if in_field => picker.cursor = Some(rank),
                "up" if in_field => picker.cursor = Some(count - 1),
                "up" if rank == 0 => {
                    window.focus(&field.focus.clone(), cx);
                    picker.cursor = None;
                }
                "down" => picker.cursor = Some((rank + 1).min(count - 1)),
                "up" => picker.cursor = Some(rank - 1),
                "home" => picker.cursor = Some(0),
                "end" => picker.cursor = Some(count - 1),
                "pageup" => picker.cursor = Some(rank.saturating_sub(page)),
                "pagedown" => picker.cursor = Some((rank + page).min(count - 1)),
                "enter" | "space" if in_list => {
                    let key = picker.item(rank).key.clone();
                    self.close_picker(Some(&key), window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                _ => return,
            }
            if let Some(rank) = picker.cursor {
                picker.scroll.scroll_to_item(rank, ScrollStrategy::Nearest);
                window.focus(&picker.list, cx);
            }
            cx.notify();
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    pub(super) fn render_picker(
        p: Preferences,
        editor: &Editor,
        picker: &Picker,
        sky: Sky,
        cx: &Context<Self>,
    ) -> Div {
        let dimension = picker.dimension;
        let input = picker.field.read(cx).value.trim().to_owned();
        let multiple = dimension.has_choices();
        let count = picker.count();
        let status = match &editor.options {
            None => p.tr("正在读取可选值…", "Loading choices…").to_owned(),
            Some(Err(err)) => err.message(p).to_owned(),
            Some(Ok(_)) if count == 0 => p.tr("没有匹配项", "No matches").to_owned(),
            _ if p.english && count == 1 => "1 match".to_owned(),
            _ if p.english => format!("{count} matches"),
            _ => format!("找到 {count} 项"),
        };
        let controls = div()
            .flex()
            .flex_wrap()
            .gap(sky.metrics.gap(8.))
            .child(
                picker
                    .actions
                    .button(
                        cx,
                        "set",
                        p.tr("使用此值", "Use value"),
                        first_body() + 1,
                        false,
                        sky,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.close_picker(Some(&input), window, cx)
                    })),
            )
            .child(
                picker
                    .actions
                    .button(
                        cx,
                        "unset",
                        p.tr("清空", "Clear"),
                        first_body() + 2,
                        false,
                        sky,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let value = if matches!(dimension, Dimension::Zone) {
                            "local"
                        } else {
                            ""
                        };
                        view.close_picker(Some(value), window, cx)
                    })),
            )
            .child(
                picker
                    .actions
                    .button(
                        cx,
                        "go-back",
                        p.tr("返回", "Back"),
                        first_body() + 3,
                        false,
                        sky,
                    )
                    .on_click(cx.listener(|view, _, window, cx| view.dismiss(window, cx))),
            );
        div().flex_1().min_h_0().flex().flex_col().child(
            div()
                .id("value-picker")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(sky.metrics.gap(8.))
                .on_key_down(cx.listener(Self::picker_key))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(sky.section(dimension.label(p)))
                        .when(multiple, |el| {
                            el.child(super::super::live_status("filter-count", status))
                        }),
                )
                .child(Field::view(&picker.field, sky))
                .child(controls)
                .when(
                    multiple && count > 0 && matches!(editor.options, Some(Ok(_))),
                    |el| el.child(picker.rows(sky, p, cx)),
                ),
        )
    }
}
