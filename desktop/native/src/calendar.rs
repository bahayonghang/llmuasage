//! 日历浮层的日期规则：月历网格、键盘移动，以及连续两次选择如何组成范围。
//! 这里只计算日历日，不读时钟、不换算时区，也不发起查询。
use chrono::{Datelike, Months, NaiveDate, TimeDelta};

pub(crate) const WEEKS: usize = 6;
pub(crate) const WEEKDAYS: usize = 7;

/// 四位年份以外的日期无法按 `YYYY-MM-DD` 写回输入框。
const FIRST: NaiveDate = NaiveDate::from_ymd_opt(1, 1, 1).unwrap();
const LAST: NaiveDate = NaiveDate::from_ymd_opt(9999, 12, 31).unwrap();

/// 起止两端，缺少的一端表示不限。
pub(crate) type Range = (Option<NaiveDate>, Option<NaiveDate>);

/// 把日期限制在输入框能写出的范围内。
pub(crate) fn bounded(day: NaiveDate) -> NaiveDate {
    day.clamp(FIRST, LAST)
}

/// `day` 所在月份的网格。周从周一开始，月份以外的格子留空。
pub(crate) fn month(day: NaiveDate) -> [[Option<NaiveDate>; WEEKDAYS]; WEEKS] {
    let blanks = day
        .with_day(1)
        .map_or(0, |first| first.weekday().num_days_from_monday());
    std::array::from_fn(|week| {
        std::array::from_fn(|weekday| {
            let cell = (week * WEEKDAYS + weekday) as u32 + 1;
            day.with_day(cell.checked_sub(blanks)?)
        })
    })
}

/// 键盘在月历里的一次移动。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Days(i8),
    Months(i8),
    WeekStart,
    WeekEnd,
}

impl Step {
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "left" => Self::Days(-1),
            "right" => Self::Days(1),
            "up" => Self::Days(-7),
            "down" => Self::Days(7),
            "pageup" => Self::Months(-1),
            "pagedown" => Self::Months(1),
            "home" => Self::WeekStart,
            "end" => Self::WeekEnd,
            _ => return None,
        })
    }

    /// 换月时保留日号，目标月份没有这一天就落在月末。
    pub(crate) fn from(self, day: NaiveDate) -> NaiveDate {
        let weekday = day.weekday().num_days_from_monday() as i8;
        let moved = match self {
            Self::Days(days) => day.checked_add_signed(TimeDelta::days(days.into())),
            Self::Months(months) => {
                let distance = Months::new(months.unsigned_abs().into());
                if months < 0 {
                    day.checked_sub_months(distance)
                } else {
                    day.checked_add_months(distance)
                }
            }
            Self::WeekStart => return Self::Days(-weekday).from(day),
            Self::WeekEnd => return Self::Days(WEEKDAYS as i8 - 1 - weekday).from(day),
        };
        bounded(moved.unwrap_or(day))
    }
}

/// 在月历上选中一天之后的范围。只有一端时补上另一端并按先后排好，
/// 两端都空或都有时从这一天重新开始。
pub(crate) fn pick(range: Range, day: NaiveDate) -> Range {
    match range {
        (Some(other), None) | (None, Some(other)) => (Some(other.min(day)), Some(other.max(day))),
        _ => (Some(day), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    /// 按行写出月历，空格子写作 `--`。
    fn grid(text: &str) -> Vec<String> {
        month(day(text))
            .iter()
            .map(|week| {
                week.map(|day| day.map_or("--".into(), |day| day.format("%d").to_string()))
                    .join(" ")
            })
            .collect()
    }

    #[test]
    fn month_grid_starts_on_monday_and_includes_the_leap_day() {
        assert_eq!(
            grid("2024-02-29"),
            [
                "-- -- -- 01 02 03 04",
                "05 06 07 08 09 10 11",
                "12 13 14 15 16 17 18",
                "19 20 21 22 23 24 25",
                "26 27 28 29 -- -- --",
                "-- -- -- -- -- -- --",
            ]
        );
        assert_eq!(grid("2026-02-10")[0], "-- -- -- -- -- -- 01");
        assert_eq!(grid("2026-02-10")[4], "23 24 25 26 27 28 --");
    }

    #[test]
    fn a_month_that_spans_six_weeks_fits_the_grid() {
        assert_eq!(grid("2026-03-08")[0], "-- -- -- -- -- -- 01");
        assert_eq!(grid("2026-03-08")[5], "30 31 -- -- -- -- --");
    }

    #[test]
    fn keys_move_by_day_week_and_month() {
        for (key, from, to) in [
            ("left", "2026-01-01", "2025-12-31"),
            ("right", "2026-12-31", "2027-01-01"),
            ("up", "2026-03-03", "2026-02-24"),
            ("down", "2026-12-28", "2027-01-04"),
            // 夏令时切换的当天与前后一天仍各差一个日历日。
            ("right", "2026-03-08", "2026-03-09"),
            ("left", "2026-11-02", "2026-11-01"),
            // 目标月份较短时落在月末，闰年二月有 29 日。
            ("pageup", "2024-03-31", "2024-02-29"),
            ("pageup", "2026-03-31", "2026-02-28"),
            ("pagedown", "2026-12-31", "2027-01-31"),
            ("pagedown", "2026-08-31", "2026-09-30"),
            // 一周从周一到周日，可以跨月。
            ("home", "2026-03-01", "2026-02-23"),
            ("end", "2026-12-28", "2027-01-03"),
            ("home", "2026-03-02", "2026-03-02"),
            ("end", "2026-03-08", "2026-03-08"),
        ] {
            let step = Step::from_key(key).unwrap();
            assert_eq!(step.from(day(from)), day(to), "{key} from {from}");
        }
        for key in ["enter", "space", "escape", "tab", "a"] {
            assert_eq!(Step::from_key(key), None, "{key}");
        }
    }

    #[test]
    fn moves_stop_at_dates_that_have_a_four_digit_year() {
        for (key, at) in [("left", "0001-01-01"), ("pageup", "0001-01-15")] {
            let moved = Step::from_key(key).unwrap().from(day(at));
            assert_eq!(moved, day("0001-01-01"), "{key}");
        }
        for (key, at) in [("end", "9999-12-31"), ("pagedown", "9999-12-31")] {
            let moved = Step::from_key(key).unwrap().from(day(at));
            assert_eq!(moved, day("9999-12-31"), "{key}");
        }
    }

    #[test]
    fn two_picks_make_a_range_in_either_order_and_the_third_starts_again() {
        let (first, second) = (day("2026-03-08"), day("2026-02-27"));
        let started = pick((None, None), first);
        assert_eq!(started, (Some(first), None));
        let complete = pick(started, second);
        assert_eq!(complete, (Some(second), Some(first)));
        let again = pick(complete, day("2026-01-02"));
        assert_eq!(again, (Some(day("2026-01-02")), None));
    }

    #[test]
    fn picking_the_same_day_twice_selects_that_single_day() {
        let only = day("2024-02-29");
        assert_eq!(
            pick(pick((None, None), only), only),
            (Some(only), Some(only))
        );
    }

    #[test]
    fn a_pick_completes_a_range_whose_end_was_typed() {
        let (end, before, after) = (day("2026-03-08"), day("2026-03-01"), day("2026-03-20"));
        assert_eq!(pick((None, Some(end)), before), (Some(before), Some(end)));
        assert_eq!(pick((None, Some(end)), after), (Some(end), Some(after)));
    }
}
