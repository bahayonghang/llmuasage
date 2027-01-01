//! Choosing what a bar's height stands for, and the words that go with it.
//! Both answers come from the result on screen, so a choice never reads again.
use gpui::{Context, Role, div, prelude::*, px, rgb};

use super::{Insights, Preferences, Sky, Workbench, granularity::ORDER, grouped};
use crate::{
    model::insights::{Basis, Reading},
    workbench::controls::Reveal,
};

fn identity(choice: Basis, p: Preferences) -> (&'static str, &'static str) {
    match choice {
        Basis::Composition => ("basis-composition", p.tr("总量构成", "Full total")),
        Basis::InputOutput => (
            "basis-input-output",
            p.tr("仅输入输出", "Input and output only"),
        ),
    }
}

/// The names of the parts, from the baseline up.
pub(super) fn part_names(p: Preferences) -> [&'static str; 3] {
    [
        p.tr("缓存及其他", "Cache and other"),
        p.tr("非缓存输入", "Non-cached input"),
        p.tr("输出", "Output"),
    ]
}

/// Every recorded amount of one period, starting with what the bar shows.
pub(super) fn describe(reading: Option<Reading>, basis: Basis, p: Preferences) -> String {
    let Some(reading) = reading else {
        return p.tr("缺口 · 无记录", "Gap · No records").to_owned();
    };
    let [other, input, output] = part_names(p);
    let total = (p.tr("Token", "Tokens"), reading.total);
    let other = (other, reading.other());
    let flow = [(input, reading.input), (output, reading.output)];
    let mut parts = match basis {
        Basis::Composition => vec![total, other, flow[0], flow[1]],
        Basis::InputOutput => vec![
            (
                p.tr("输入＋输出", "Input + output"),
                reading.input + reading.output,
            ),
            flow[0],
            flow[1],
            total,
            other,
        ],
    };
    if reading.excess() > 0 {
        parts.push((
            p.tr("分量超出总量", "Excess components above total"),
            reading.excess(),
        ));
    }
    parts
        .into_iter()
        .map(|(name, value)| format!("{name} · {}", grouped(value)))
        .collect::<Vec<_>>()
        .join("   ")
}

/// Why some bars stand taller than their recorded total.
pub(super) fn excess_note(data: &Insights, basis: Basis, p: Preferences) -> Option<String> {
    let count = data
        .bands
        .iter()
        .filter_map(|band| band.reading)
        .filter(|reading| reading.excess() > 0)
        .count();
    (basis == Basis::Composition && count > 0).then(|| {
        if p.english {
            format!(
                "Periods where input and output exceed the recorded total: {count}. \
                 Their bars show input plus output."
            )
        } else {
            format!("{count} 个时段的输入与输出之和超出记录总量，柱高按两项之和绘制。")
        }
    })
}

impl Workbench {
    pub(super) fn basis_control(&self, sky: Sky, cx: &Context<Self>) -> impl IntoElement {
        let p = self.prefs;
        let state = &self.insights;
        let mut focused = None;
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .p(px(4.))
            .rounded(px(8.))
            .bg(rgb(sky.rail));
        for (index, choice) in [Basis::Composition, Basis::InputOutput]
            .into_iter()
            .enumerate()
        {
            let (id, name) = identity(choice, p);
            let focus = self.actions.focus(id, ORDER, cx);
            if self.reveal.targets(&focus) {
                focused = Some(index);
            }
            row = row.child(
                sky.selection(
                    id,
                    name,
                    Role::RadioButton,
                    choice == state.view.basis,
                    false,
                )
                .track_focus(&focus)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.insights.view.basis = choice;
                    cx.notify();
                })),
            );
        }
        div()
            .id("trend-basis")
            .accessibility_id("trend-basis")
            .role(Role::RadioGroup)
            .aria_label(p.tr("柱高口径", "Bar height"))
            .max_w_full()
            .child(Reveal::child(row, focused, &state.scroll))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::insights::Band;
    use llmusage::query::{TrendGranularity, TrendOption, TrendUnit};

    fn prefs(english: bool) -> Preferences {
        Preferences {
            english,
            ..Preferences::default()
        }
    }

    fn reading(total: u64, input: u64, output: u64) -> Option<Reading> {
        Some(Reading {
            total,
            input,
            output,
        })
    }

    fn data(readings: &[Option<Reading>]) -> Insights {
        let at = "2026-11-01T00:00:00Z".parse().unwrap();
        Insights {
            unit: Some(TrendUnit::Day),
            options: TrendGranularity::MANUAL.map(|granularity| TrendOption {
                granularity,
                limit: None,
            }),
            bands: readings
                .iter()
                .map(|&reading| Band {
                    start: at,
                    end: at,
                    width: 1. / readings.len() as f32,
                    reading,
                })
                .collect(),
            sources: Vec::new(),
            models: Vec::new(),
        }
    }

    #[test]
    fn a_reading_lists_the_total_and_every_part_in_either_basis() {
        let value = reading(12_345, 2_000, 345);
        assert_eq!(
            describe(value, Basis::Composition, prefs(false)),
            "Token · 12,345   缓存及其他 · 10,000   非缓存输入 · 2,000   输出 · 345"
        );
        assert_eq!(
            describe(value, Basis::InputOutput, prefs(false)),
            "输入＋输出 · 2,345   非缓存输入 · 2,000   输出 · 345   Token · 12,345   缓存及其他 · 10,000"
        );
        assert_eq!(
            describe(value, Basis::Composition, prefs(true)),
            "Tokens · 12,345   Cache and other · 10,000   Non-cached input · 2,000   Output · 345"
        );
    }

    #[test]
    fn no_records_and_a_measured_zero_read_differently() {
        assert_eq!(
            describe(None, Basis::Composition, prefs(false)),
            "缺口 · 无记录"
        );
        assert_eq!(
            describe(reading(0, 0, 0), Basis::Composition, prefs(false)),
            "Token · 0   缓存及其他 · 0   非缓存输入 · 0   输出 · 0"
        );
    }

    #[test]
    fn parts_above_the_total_are_explained_beside_the_recorded_total() {
        assert_eq!(
            describe(reading(20, 15, 12), Basis::Composition, prefs(false)),
            "Token · 20   缓存及其他 · 0   非缓存输入 · 15   输出 · 12   分量超出总量 · 7"
        );
        let report = data(&[reading(20, 15, 12), None, reading(14, 0, 14)]);
        assert_eq!(
            excess_note(&report, Basis::Composition, prefs(false)).unwrap(),
            "1 个时段的输入与输出之和超出记录总量，柱高按两项之和绘制。"
        );
        // Without the cache the bar is exactly what it says.
        assert_eq!(excess_note(&report, Basis::InputOutput, prefs(false)), None);
        let exact = data(&[reading(14, 0, 14), None]);
        assert_eq!(excess_note(&exact, Basis::Composition, prefs(true)), None);
    }
}
