//! Choosing the trend's period length. The shared query decides what a range allows.
use gpui::{AnyElement, Context, Div, Role, div, prelude::*, px, rgb};
use llmusage::query::{TrendGranularity, TrendLimit, TrendOption, TrendUnit};

use super::{Insights, Preferences, Sky, View, Workbench};
use crate::workbench::{
    controls::{Reveal, Unavailable},
    live_status,
};

// After the range controls and before the chart.
pub(super) const ORDER: isize = 39;

fn identity(choice: TrendGranularity, p: Preferences) -> (&'static str, &'static str) {
    match choice {
        TrendGranularity::Auto => ("granularity-auto", p.tr("自动", "Auto")),
        TrendGranularity::Hour => ("granularity-hour", p.tr("小时", "Hour")),
        TrendGranularity::Day => ("granularity-day", p.tr("日", "Day")),
        TrendGranularity::Week => ("granularity-week", p.tr("周", "Week")),
        TrendGranularity::Month => ("granularity-month", p.tr("月", "Month")),
    }
}

fn reason(limit: TrendLimit, p: Preferences) -> String {
    match limit {
        TrendLimit::NoRecords => p.tr("没有符合条件的记录", "no matching records").into(),
        TrendLimit::TooShort { min_days } if p.english => format!("needs {min_days} days or more"),
        TrendLimit::TooShort { min_days } => format!("至少需要 {min_days} 天"),
        TrendLimit::TooLong { max_days } if p.english => format!("up to {max_days} days"),
        TrendLimit::TooLong { max_days } => format!("最多 {max_days} 天"),
        TrendLimit::TooManyYears { max_years } if p.english => {
            format!("up to {max_years} calendar years")
        }
        TrendLimit::TooManyYears { max_years } => format!("最多 {max_years} 个日历年"),
        _ => p.tr("此范围不可用", "unavailable for this range").into(),
    }
}

fn unit_label(unit: TrendUnit, p: Preferences) -> &'static str {
    match unit {
        TrendUnit::Hour => p.tr("按小时显示", "Shown by hour"),
        TrendUnit::Day => p.tr("按日显示", "Shown by day"),
        TrendUnit::Week => p.tr("按周显示", "Shown by week"),
        TrendUnit::Month => p.tr("按月显示", "Shown by month"),
        TrendUnit::Year => p.tr("按年显示", "Shown by year"),
        _ => p.tr("按多年显示", "Shown by groups of years"),
    }
}

impl View {
    /// Returns whether the selection changed.
    fn select(&mut self, choice: TrendGranularity) -> bool {
        self.rejected = None;
        std::mem::replace(&mut self.granularity, choice) != choice
    }

    /// An empty open range says nothing about the choice, so it is kept.
    pub(super) fn settle(&mut self, data: &Insights) {
        if data.unit.is_some()
            && let Some(option) = data
                .options
                .iter()
                .find(|option| option.granularity == self.granularity && option.limit.is_some())
        {
            self.rejected = Some(*option);
            self.granularity = TrendGranularity::Auto;
        }
    }

    fn note(&self, unit: Option<TrendUnit>, options: &[TrendOption; 4], p: Preferences) -> String {
        let mut parts = Vec::new();
        if let Some(TrendOption {
            granularity,
            limit: Some(limit),
        }) = self.rejected
        {
            let (name, why) = (identity(granularity, p).1, reason(limit, p));
            parts.push(if p.english {
                format!("{name} unavailable ({why}), back to Auto")
            } else {
                format!("“{name}”不可用（{why}），已切回自动")
            });
        }
        parts.extend(unit.map(|unit| unit_label(unit, p).to_owned()));
        // Neighbouring choices often share one reason.
        for group in options.chunk_by(|a, b| a.limit == b.limit) {
            if let Some(limit) = group[0].limit {
                let names: Vec<_> = group
                    .iter()
                    .map(|option| identity(option.granularity, p).1)
                    .collect();
                parts.push(format!(
                    "{}{}{}",
                    names.join(p.tr("、", ", ")),
                    p.tr("：", ": "),
                    reason(limit, p)
                ));
            }
        }
        parts.join(" · ")
    }
}

impl Workbench {
    fn select_granularity(&mut self, choice: TrendGranularity, cx: &mut Context<Self>) {
        cx.notify();
        if !self.insights.view.select(choice) {
            return;
        }
        // A summary in flight decides the revision, then reads this selection.
        if self.pending.is_some() {
            return;
        }
        if self.insights.complete() {
            self.insights.stop();
            self.schedule(cx);
        } else {
            self.load_insights(false, cx);
        }
    }

    /// Stays in place while a chart loads or fails, so focus survives the read.
    pub(super) fn granularity_bar(&self, sky: Sky, cx: &Context<Self>) -> Option<Div> {
        let p = self.prefs;
        let state = &self.insights;
        let options = state.options.as_ref()?;
        let mut focused = None;
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .p(px(4.))
            .rounded(px(8.))
            .bg(rgb(sky.rail));
        let automatic = TrendOption {
            granularity: TrendGranularity::Auto,
            limit: None,
        };
        for (index, option) in std::iter::once(&automatic).chain(options).enumerate() {
            let choice = option.granularity;
            let (id, name) = identity(choice, p);
            let focus = self.actions.focus(id, ORDER, cx);
            if self.reveal.targets(&focus) {
                focused = Some(index);
            }
            let control = sky
                .selection(
                    id,
                    name,
                    Role::RadioButton,
                    choice == state.view.granularity,
                    option.limit.is_some(),
                )
                .track_focus(&focus);
            let control: AnyElement = match option.limit {
                // Keep it focusable: the reason belongs to the control itself.
                Some(limit) => {
                    Unavailable::inline_control(control.aria_description(reason(limit, p)), sky)
                        .into_any_element()
                }
                None => control
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.select_granularity(choice, cx)),
                    )
                    .into_any_element(),
            };
            row = row.child(control);
        }
        let note = if state.pending() && state.data.is_some() {
            p.tr("正在更新趋势…", "Updating trend…").to_owned()
        } else {
            state
                .view
                .note(state.shown.and_then(|(_, unit)| unit), options, p)
        };
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(sky.metrics.gap(12.))
                .child(
                    div()
                        .id("trend-granularity")
                        .accessibility_id("trend-granularity")
                        .role(Role::RadioGroup)
                        .aria_label(p.tr("趋势粒度", "Trend granularity"))
                        .max_w_full()
                        .child(Reveal::child(row, focused, &state.scroll)),
                )
                .child(self.basis_control(sky, cx))
                .child(
                    live_status("granularity-note", note)
                        .accessibility_id("granularity-note")
                        .min_w_0()
                        .text_color(rgb(sky.secondary)),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{LoadError, insights::Basis},
        workbench::insights::State,
    };

    const LONG: TrendLimit = TrendLimit::TooLong { max_days: 7 };
    const SHORT: TrendLimit = TrendLimit::TooShort { min_days: 8 };

    /// Hour, day, week and month.
    fn data(unit: Option<TrendUnit>, limits: [Option<TrendLimit>; 4]) -> Insights {
        let mut limits = limits.into_iter();
        Insights {
            unit,
            options: TrendGranularity::MANUAL.map(|granularity| TrendOption {
                granularity,
                limit: limits.next().unwrap(),
            }),
            bands: Vec::new(),
            sources: Vec::new(),
            models: Vec::new(),
        }
    }

    fn quarter(unit: TrendUnit) -> Result<Insights, LoadError> {
        Ok(data(Some(unit), [Some(LONG), None, None, None]))
    }

    fn prefs(english: bool) -> Preferences {
        Preferences {
            english,
            ..Preferences::default()
        }
    }

    fn note(state: &State, english: bool) -> String {
        let unit = state.shown.and_then(|(_, unit)| unit);
        state
            .view
            .note(unit, state.options.as_ref().unwrap(), prefs(english))
    }

    #[test]
    fn a_late_result_cannot_replace_a_newer_granularity() {
        let mut state = State::default();
        let daily = state.begin();
        assert!(state.finish(&daily, quarter(TrendUnit::Day)));

        assert!(state.view.select(TrendGranularity::Week));
        // The daily chart stays readable, but no longer answers the selection.
        assert!(state.outdated());
        let weekly = state.begin();
        assert!(state.view.select(TrendGranularity::Month));
        let monthly = state.begin();
        assert!(!state.finish(&weekly, quarter(TrendUnit::Week)));
        assert!(state.pending() && state.outdated());
        assert!(state.finish(&monthly, quarter(TrendUnit::Month)));
        assert!(!state.finish(&weekly, Err(LoadError::Cancelled)));
        assert!(state.complete());
        assert_eq!(note(&state, false), "按月显示 · 小时：最多 7 天");
        // Another bar height reads from the same result, also after a range change.
        state.view.basis = Basis::InputOutput;
        assert!(state.complete() && !state.pending());
        state.clear();
        assert_eq!(state.view.basis, Basis::InputOutput);
    }

    #[test]
    fn an_unavailable_choice_returns_to_automatic_and_says_why() {
        let mut state = State::default();
        state.view.select(TrendGranularity::Hour);
        let read = state.begin();
        assert!(state.finish(&read, quarter(TrendUnit::Day)));
        assert_eq!(state.view.granularity, TrendGranularity::Auto);
        // The automatic result is already on screen and needs no second read.
        assert!(state.complete());
        assert_eq!(
            note(&state, false),
            "“小时”不可用（最多 7 天），已切回自动 · 按日显示 · 小时：最多 7 天"
        );
        assert_eq!(
            note(&state, true),
            "Hour unavailable (up to 7 days), back to Auto · Shown by day · Hour: up to 7 days"
        );
        // The next choice or range retires the explanation.
        state.view.select(TrendGranularity::Day);
        let read = state.begin();
        assert!(state.finish(&read, quarter(TrendUnit::Day)));
        assert_eq!(note(&state, false), "按日显示 · 小时：最多 7 天");
    }

    #[test]
    fn a_choice_outlives_ranges_and_empty_results() {
        let mut state = State::default();
        state.view.select(TrendGranularity::Week);
        let read = state.begin();
        assert!(state.finish(&read, quarter(TrendUnit::Week)));
        state.clear();
        assert_eq!(state.view.granularity, TrendGranularity::Week);
        assert!(state.options.is_none());

        let read = state.begin();
        assert!(state.finish(&read, Ok(data(None, [Some(TrendLimit::NoRecords); 4]))));
        assert_eq!(state.view.granularity, TrendGranularity::Week);
        assert_eq!(note(&state, false), "小时、日、周、月：没有符合条件的记录");

        // A week of data cannot be read by the week.
        let read = state.begin();
        let limits = [None, None, Some(SHORT), Some(SHORT)];
        assert!(state.finish(&read, Ok(data(Some(TrendUnit::Day), limits))));
        assert_eq!(state.view.granularity, TrendGranularity::Auto);
        assert_eq!(
            note(&state, true),
            "Week unavailable (needs 8 days or more), back to Auto · Shown by day · \
             Week, Month: needs 8 days or more"
        );
    }
}
