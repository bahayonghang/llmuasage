//! 时间范围栏的“自定义”浮层。输入框、月历和按钮只改草稿，
//! 只有“应用”会换掉报表的范围并触发一次查询。
use std::cell::Cell;

use chrono::{DateTime, NaiveDate, Utc};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, KeyDownEvent, Pixels, Role,
    ScrollHandle, Size, Stateful, Subscription, Window, div, prelude::*, px, rgb, size, text,
};

use super::{Dimension, Field, InvalidFilter, Preferences, Scope, Sky, Workbench, action, picker};
use crate::{
    calendar::{self, Range, Step, WEEKDAYS, WEEKS},
    platform::EffectiveMaterial,
    scope,
    theme::Metrics,
    workbench::{
        controls::{CommandStops, Reveal},
        icon::Icon,
        live_status,
        popover::Surface,
    },
};

const POPOVER: &str = "range-calendar";

/// 浮层内的 Tab 次序。两个输入框在最前，打开后可以直接键入。
const PREVIOUS: isize = 2;
const NEXT: isize = 3;
const DAYS: isize = 4;
const CANCEL: isize = 5;
const APPLY: isize = 6;

/// 范围的两端，依次对应两个输入框。
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Since,
    Until,
}

impl End {
    const ALL: [Self; 2] = [Self::Since, Self::Until];

    fn dimension(self) -> Dimension {
        match self {
            Self::Since => Dimension::Since,
            Self::Until => Dimension::Until,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Since => "range-since",
            Self::Until => "range-until",
        }
    }

    /// 这一端的日期读不出时报的错。
    fn error(self) -> InvalidFilter {
        match self {
            Self::Since => InvalidFilter::Since,
            Self::Until => InvalidFilter::Until,
        }
    }

    /// 出错后要回到的输入框。起止颠倒时改结束日期。
    fn invalid(error: InvalidFilter) -> Option<Self> {
        let dimension = Dimension::invalid(error)?;
        Self::ALL
            .into_iter()
            .find(|end| end.dimension() == dimension)
    }

    fn label(self, p: Preferences) -> &'static str {
        self.dimension().label(p)
    }

    fn hint(self, p: Preferences) -> &'static str {
        picker::hint(self.dimension(), p)
    }
}

/// 每次打开都重新建立，关闭后的草稿不再使用。
pub(in crate::workbench) struct Calendar {
    fields: [Entity<Field>; 2],
    _observe: [Subscription; 2],
    stops: CommandStops,
    scroll: ScrollHandle,
    today: NaiveDate,
    /// 键盘所在的日期，它所在的月份就是显示的月份。
    cursor: NaiveDate,
    /// 键盘移动后要把所在的一周滚动到可见处。
    follow: Cell<bool>,
    /// 出错的原因与当时两个输入框的版本，改动任何一个后提示随之撤下。
    invalid: Option<(InvalidFilter, [u64; 2])>,
}

impl Calendar {
    fn new(scope: &Scope, now: DateTime<Utc>, p: Preferences, cx: &mut Context<Workbench>) -> Self {
        let saved = if scope.preset == "custom" {
            [scope.since.clone(), scope.until.clone()]
        } else {
            Default::default()
        };
        let mut saved = saved.into_iter();
        let fields = End::ALL.map(|end| {
            let value = saved.next().unwrap_or_default();
            let (label, hint, order) = (end.label(p), end.hint(p), end as isize);
            cx.new(|cx| Field::new(value, label, hint, order, cx).named(end.id(), false))
        });
        let observe = fields
            .each_ref()
            .map(|field| cx.observe(field, |_, _, cx| cx.notify()));
        let today = scope.today(now);
        let mut view = Self {
            fields,
            _observe: observe,
            stops: CommandStops::default(),
            scroll: ScrollHandle::new(),
            today,
            cursor: today,
            follow: Cell::default(),
            invalid: None,
        };
        let (since, until) = view.range(cx);
        if let Some(day) = since.or(until) {
            view.cursor = calendar::bounded(day);
        }
        view
    }

    /// 输入框里能读出的日期。写错或空白的一端按没有处理。
    fn range(&self, cx: &App) -> Range {
        let read = |end: End| {
            let text = &self.fields[end as usize].read(cx).value;
            scope::date(text, end.error()).ok().flatten()
        };
        (read(End::Since), read(End::Until))
    }

    fn versions(&self, cx: &App) -> [u64; 2] {
        self.fields.each_ref().map(|field| field.read(cx).revision)
    }

    fn reject(&mut self, error: InvalidFilter, window: &mut Window, cx: &mut App) {
        self.invalid = Some((error, self.versions(cx)));
        if let Some(end) = End::invalid(error) {
            window.focus(&self.fields[end as usize].read(cx).focus.clone(), cx);
        }
    }

    fn days(&self, cx: &App) -> FocusHandle {
        self.stops.focus("range-days", DAYS, cx)
    }

    pub(super) fn localize(&self, p: Preferences, cx: &mut App) {
        for (end, field) in End::ALL.into_iter().zip(&self.fields) {
            field.update(cx, |field, _| {
                field.set_labels(end.label(p), end.hint(p));
            });
        }
    }
}

/// 期望尺寸按提示占两行、月历占六周计算，换月和出错都不会改变浮层的位置。
fn preferred(metrics: Metrics) -> Size<Pixels> {
    let target = metrics.target();
    let line = metrics.text(24.);
    let gaps = metrics.gap(4.) + metrics.gap(8.) * 3.;
    size(
        (target * WEEKDAYS as f32).max(metrics.text(308.)),
        line * 4. + target * (WEEKS as f32 + 3.) + gaps,
    )
}

fn month_name(day: NaiveDate, p: Preferences) -> String {
    day.format(p.tr("%Y 年 %-m 月", "%B %Y")).to_string()
}

fn day_name(day: NaiveDate, notes: &[&str], p: Preferences) -> String {
    use chrono::Datelike;
    let mut name = if p.english {
        day.format("%A, %B %-d, %Y").to_string()
    } else {
        let weekday = WEEKDAY_NAMES[day.weekday().num_days_from_monday() as usize].0;
        format!("{} 星期{weekday}", day.format("%Y 年 %-m 月 %-d 日"))
    };
    for note in notes {
        name.push_str(p.tr("，", ", "));
        name.push_str(note);
    }
    name
}

/// 七列等宽。空格子和带边框的日期都按同一宽度排，上下才能对齐。
fn column() -> gpui::Div {
    div().flex_none().w(gpui::relative(1. / WEEKDAYS as f32))
}

const WEEKDAY_NAMES: [(&str, &str); WEEKDAYS] = [
    ("一", "Mo"),
    ("二", "Tu"),
    ("三", "We"),
    ("四", "Th"),
    ("五", "Fr"),
    ("六", "Sa"),
    ("日", "Su"),
];

impl Workbench {
    /// 给时间范围栏的“自定义”按钮接上日历浮层。
    pub(super) fn calendar_trigger(
        &self,
        trigger: Stateful<gpui::Div>,
        focus: &FocusHandle,
        sky: Sky,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = self.prefs;
        let surface = Surface {
            id: POPOVER,
            label: p.tr("自定义时间范围", "Custom time range"),
            content: preferred(sky.metrics),
        };
        let trigger = trigger.when(self.scope.preset == "custom", |el| {
            el.aria_value(self.scope.period_label(p))
        });
        self.with_popover(trigger, focus, surface, sky, cx, move |view, room, cx| {
            view.render_calendar(room, sky, cx)
        })
        .into_any_element()
    }

    pub(super) fn open_calendar(
        &mut self,
        trigger: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let calendar = Calendar::new(&self.scope, Utc::now(), self.prefs, cx);
        let fields = calendar.fields.to_vec();
        let first = fields[0].read(cx).focus.clone();
        self.calendar = Some(calendar);
        self.open_popover(POPOVER, trigger, &first, fields, window, cx);
    }

    /// 输入框里的 Enter 只核对这一个日期，并让月历显示它所在的月份。
    fn check_date(
        &mut self,
        end: End,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(calendar) = &mut self.calendar else {
            return;
        };
        let field = calendar.fields[end as usize].read(cx);
        if event.keystroke.key != "enter"
            || event.keystroke.modifiers.modified()
            || field.composing()
        {
            return;
        }
        match scope::date(&field.value, end.error()) {
            Ok(day) => {
                calendar.invalid = None;
                if let Some(day) = day {
                    calendar.cursor = calendar::bounded(day);
                }
            }
            Err(error) => calendar.reject(error, window, cx),
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn move_day(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(calendar) = &mut self.calendar else {
            return;
        };
        let Some(step) = Step::from_key(&event.keystroke.key) else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        calendar.cursor = step.from(calendar.cursor);
        calendar.follow.set(true);
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn pick_day(&mut self, day: NaiveDate, window: &mut Window, cx: &mut Context<Self>) {
        let Some(calendar) = &mut self.calendar else {
            return;
        };
        let (since, until) = calendar::pick(calendar.range(cx), day);
        for (field, end) in calendar.fields.iter().zip([since, until]) {
            let text = end.map_or_else(String::new, |day| day.to_string());
            field.update(cx, |field, cx| field.set(&text, window, cx));
        }
        calendar.cursor = day;
        window.focus(&calendar.days(cx), cx);
        cx.notify();
    }

    fn apply_calendar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(calendar) = &mut self.calendar else {
            return;
        };
        let [since, until] = calendar
            .fields
            .each_ref()
            .map(|field| field.read(cx).value.clone());
        match self.scope.with_dates(&since, &until) {
            Ok(scope) => {
                self.close_popover(window, cx);
                self.apply(scope, cx);
            }
            Err(error) => {
                calendar.reject(error, window, cx);
                cx.notify();
            }
        }
    }

    fn render_calendar(&self, room: Size<Pixels>, sky: Sky, cx: &Context<Self>) -> AnyElement {
        let Some(calendar) = &self.calendar else {
            return div().into_any_element();
        };
        let p = self.prefs;
        let focuses = calendar
            .fields
            .each_ref()
            .map(|field| field.read(cx).focus.clone());
        let fields = div().flex().gap(sky.metrics.gap(8.)).children(
            End::ALL
                .into_iter()
                .zip(&calendar.fields)
                .map(|(end, field)| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(sky.metrics.gap(4.))
                        .on_key_down(cx.listener(move |view, event, window, cx| {
                            view.check_date(end, event, window, cx)
                        }))
                        .child(text!(id = ("range-label", end as usize), end.label(p)))
                        .child(Field::view(field, sky))
                }),
        );
        let invalid = calendar
            .invalid
            .filter(|(_, versions)| *versions == calendar.versions(cx))
            .map(|(error, _)| error.advice(p));
        let message = live_status(
            "range-message",
            invalid.unwrap_or(p.tr(
                "起止当天都包含在内，留空表示不限。",
                "Both days included. Blank means no limit.",
            )),
        )
        .accessibility_id("range-message")
        .when(invalid.is_some(), |el| el.font_weight(FontWeight::SEMIBOLD))
        .when(invalid.is_none(), |el| el.text_color(rgb(sky.secondary)));

        let turn = |id: &'static str, label: &'static str, order, icon: Icon, step: Step| {
            sky.chrome(EffectiveMaterial::Solid, 50)
                .button(id, label, icon, true)
                .track_focus(&calendar.stops.focus(id, order, cx))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(calendar) = &mut view.calendar {
                        calendar.cursor = step.from(calendar.cursor);
                        cx.notify();
                    }
                }))
        };
        let months = div()
            .flex()
            .items_center()
            .justify_between()
            .child(turn(
                "range-previous-month",
                p.tr("上个月", "Previous month"),
                PREVIOUS,
                Icon::Previous,
                Step::Months(-1),
            ))
            .child(
                live_status("range-month", month_name(calendar.cursor, p))
                    .accessibility_id("range-month")
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(turn(
                "range-next-month",
                p.tr("下个月", "Next month"),
                NEXT,
                Icon::Next,
                Step::Months(1),
            ));

        let actions = div()
            .flex()
            .justify_end()
            .gap(sky.metrics.gap(8.))
            .child(
                action("range-cancel", p.tr("取消", "Cancel"), CANCEL, false, sky)
                    .accessibility_id("range-cancel")
                    .track_focus(&calendar.stops.focus("range-cancel", CANCEL, cx))
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.close_popover(window, cx);
                    })),
            )
            .child(
                sky.primary(
                    "range-apply",
                    p.tr("应用", "Apply"),
                    &calendar.stops.focus("range-apply", APPLY, cx),
                )
                .on_click(cx.listener(|view, _, window, cx| view.apply_calendar(window, cx))),
            );

        // 放不下时整个浮层滚动，焦点所在的一行随之露出。
        let stop =
            |id: &'static str, order| self.reveal.targets(&calendar.stops.focus(id, order, cx));
        let row = if focuses.iter().any(|focus| self.reveal.targets(focus)) {
            Some(0)
        } else if stop("range-previous-month", PREVIOUS) || stop("range-next-month", NEXT) {
            Some(2)
        } else if stop("range-cancel", CANCEL) || stop("range-apply", APPLY) {
            Some(4)
        } else {
            None
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(8.))
            .child(fields)
            .child(message)
            .child(months)
            .child(self.render_days(calendar, sky, cx))
            .child(actions);
        div()
            .id("range-body")
            .w_full()
            .max_h(room.height)
            .overflow_y_scroll()
            .track_scroll(&calendar.scroll)
            .child(Reveal::child(content, row, &calendar.scroll))
            .into_any_element()
    }

    fn render_days(&self, calendar: &Calendar, sky: Sky, cx: &Context<Self>) -> AnyElement {
        let p = self.prefs;
        let target = sky.metrics.target();
        let days = calendar.days(cx);
        let range = calendar.range(cx);
        let month = calendar::month(calendar.cursor);
        // 两个条件都要读，翻过一次之后不再跟随。
        let follow = calendar.follow.take() | self.reveal.targets(&days);
        let row = month
            .iter()
            .position(|week| week.contains(&Some(calendar.cursor)))
            .filter(|_| follow);
        let weeks = div().children(month.map(|week| {
            div().flex().children(week.map(|day| {
                let Some(day) = day else {
                    return column().h(target).into_any_element();
                };
                let cell = self.render_day(calendar, range, day, sky, cx);
                // 焦点跟着光标走，整个月历只占一个 Tab 位置。
                if day == calendar.cursor {
                    cell.track_focus(&days).into_any_element()
                } else {
                    cell.into_any_element()
                }
            }))
        }));
        div()
            .id("range-days")
            .accessibility_id("range-days")
            .role(Role::Grid)
            .aria_label(month_name(calendar.cursor, p))
            .aria_description(p.tr(
                "方向键移动日期，PageUp 和 PageDown 换月，Home 和 End 到一周首尾，Enter 选择",
                "Arrow keys move by day, Page Up and Page Down by month, Home and End within the week. Enter selects.",
            ))
            .on_key_down(cx.listener(Self::move_day))
            .child(
                div().flex().children(WEEKDAY_NAMES.map(|(zh, en)| {
                    column()
                        .flex()
                        .justify_center()
                        .text_color(rgb(sky.secondary))
                        .child(p.tr(zh, en))
                })),
            )
            .child(Reveal::child(weeks, row, &calendar.scroll))
            .into_any_element()
    }

    fn render_day(
        &self,
        calendar: &Calendar,
        (since, until): Range,
        day: NaiveDate,
        sky: Sky,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let p = self.prefs;
        let edge = since == Some(day) || until == Some(day);
        let inside = since.is_some_and(|since| since < day) && until.is_some_and(|end| day < end);
        let today = day == calendar.today;
        let notes: Vec<_> = [
            (today, p.tr("今天", "today")),
            (since == Some(day), p.tr("开始", "start")),
            (until == Some(day), p.tr("结束", "end")),
            (inside, p.tr("在范围内", "in range")),
        ]
        .into_iter()
        .filter_map(|(applies, note)| applies.then_some(note))
        .collect();
        // 高对比度只有系统色对可用，两端填充、中间描边，不靠深浅区分。
        let (ink, fill) = match (edge, inside) {
            (true, _) if sky.high_contrast => (sky.input, Some(sky.input_wash)),
            (true, _) => (sky.input_wash, Some(sky.input)),
            (_, true) if !sky.high_contrast => (sky.input, Some(sky.input_wash)),
            _ => (sky.ink, None),
        };
        let id = format!("range-day-{day}");
        column()
            .id(gpui::SharedString::from(id.clone()))
            .accessibility_id(id)
            .role(Role::GridCell)
            .aria_label(day_name(day, &notes, p))
            .aria_selected(edge || inside)
            .relative()
            .h(sky.metrics.target())
            .flex()
            .items_center()
            .justify_center()
            // 范围中间的日期连成一条，只有两端和单独的日期带圆角。
            .when(!inside || sky.high_contrast, |el| el.rounded(px(4.)))
            .border_2()
            .border_color(gpui::transparent_black())
            .when(inside && sky.high_contrast, |el| {
                el.border_color(rgb(sky.ink))
            })
            .text_color(rgb(ink))
            .when_some(fill, |el, fill| el.bg(rgb(fill)))
            .when(edge, |el| el.font_weight(FontWeight::SEMIBOLD))
            .hover(move |s| {
                let s = s.rounded(px(12.));
                if edge || inside || sky.high_contrast {
                    s
                } else {
                    s.bg(rgb(sky.rail))
                }
            })
            .active(|s| s.rounded(px(2.)))
            .focus(move |s| {
                if edge {
                    sky.filled_focus_outline(s)
                } else {
                    sky.focus_outline(s)
                }
            })
            .child(day.format("%-d").to_string())
            .when(today, |el| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(4.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(div().w(px(12.)).h(px(3.)).rounded(px(2.)).bg(rgb(ink))),
                )
            })
            .on_click(cx.listener(move |view, _, window, cx| view.pick_day(day, window, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(english: bool, notes: &[&str]) -> (String, String) {
        let p = Preferences {
            english,
            ..Preferences::default()
        };
        let day = "2024-02-29".parse().unwrap();
        (month_name(day, p), day_name(day, notes, p))
    }

    #[test]
    fn an_unreadable_date_returns_to_its_own_field() {
        for end in End::ALL {
            let error = scope::date("2026-02-30", end.error()).unwrap_err();
            assert_eq!(End::invalid(error), Some(end));
        }
        // 两端都读得出但颠倒时，改的是结束日期。
        let error = Scope::default()
            .with_dates("2026-03-02", "2026-03-01")
            .unwrap_err();
        assert_eq!(End::invalid(error), Some(End::Until));
        assert_eq!(End::invalid(InvalidFilter::Source), None);
    }

    #[test]
    fn month_and_day_names_follow_the_interface_language() {
        assert_eq!(
            names(false, &["今天", "开始"]),
            (
                "2024 年 2 月".into(),
                "2024 年 2 月 29 日 星期四，今天，开始".into()
            )
        );
        assert_eq!(
            names(true, &["end"]),
            (
                "February 2024".into(),
                "Thursday, February 29, 2024, end".into()
            )
        );
    }

    #[test]
    fn preferred_width_gives_every_day_a_full_target() {
        for (text_size, ui_scale) in [(12, 80), (14, 100), (20, 100), (20, 150)] {
            let reading = crate::prefs::Reading {
                text_size,
                ui_scale,
                ..Default::default()
            };
            let day = preferred(reading.metrics()).width / WEEKDAYS as f32;
            assert!(day >= px(44.), "{text_size}px at {ui_scale}%: {day}");
        }
    }
}
