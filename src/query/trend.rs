use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use serde::Serialize;

use super::{
    Dashboard, QueryFilter, StatisticsDistribution, StatisticsMetric,
    overview::{calendar_key_expr, hour_key_expr},
    statistics::{CalendarBounds, calendar_bounds},
};
use crate::error::Result;

/// The period length a reader asks for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrendGranularity {
    #[default]
    Auto,
    Hour,
    Day,
    Week,
    Month,
}

impl TrendGranularity {
    /// Every explicit choice, from the shortest to the longest period.
    pub const MANUAL: [Self; 4] = [Self::Hour, Self::Day, Self::Week, Self::Month];
}

/// The period length a result actually uses. Years are never an explicit choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TrendUnit {
    Hour,
    Day,
    Week,
    Month,
    Year,
    Years,
}

impl TrendUnit {
    /// The unit of a range that is too long for days, or that nobody chose a granularity
    /// for: months through 10 calendar years, years through 120, then groups of years.
    pub(super) fn calendar(years: i32) -> Self {
        if years <= i32::from(MONTH_YEARS) {
            Self::Month
        } else if years <= 120 {
            Self::Year
        } else {
            Self::Years
        }
    }
}

/// Why a granularity cannot be used for the selected range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
#[non_exhaustive]
pub enum TrendLimit {
    /// An open end has no matching record to measure the range by.
    NoRecords,
    TooShort {
        min_days: u16,
    },
    TooLong {
        max_days: u16,
    },
    TooManyYears {
        max_years: u16,
    },
}

/// `limit` is `None` when the granularity is available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TrendOption {
    pub granularity: TrendGranularity,
    pub limit: Option<TrendLimit>,
}

/// A distribution at a requested granularity, with the choices its range allows.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct StatisticsTrend {
    /// `None` when an open range has no matching records. An unavailable request
    /// falls back to the automatic unit.
    pub unit: Option<TrendUnit>,
    /// Hour, day, week and month.
    pub options: [TrendOption; 4],
    #[serde(flatten)]
    pub distribution: StatisticsDistribution,
}

/// The selected range in reporting-calendar days and years, both inclusive.
#[derive(Clone, Copy)]
struct Span {
    days: i64,
    years: i32,
}

const HOUR_DAYS: u16 = 7;
const DAY_DAYS: u16 = 180;
const WEEK_DAYS: u16 = 1096;
const MONTH_YEARS: u16 = 10;
const COARSE_MIN_DAYS: u16 = 8;

impl Span {
    fn between(start: NaiveDate, end: NaiveDate) -> Self {
        Self {
            days: (end - start).num_days() + 1,
            years: end.year() - start.year() + 1,
        }
    }

    fn limit(self, granularity: TrendGranularity) -> Option<TrendLimit> {
        let longer = |max_days: u16| {
            (self.days > i64::from(max_days)).then_some(TrendLimit::TooLong { max_days })
        };
        let shorter = (self.days < i64::from(COARSE_MIN_DAYS)).then_some(TrendLimit::TooShort {
            min_days: COARSE_MIN_DAYS,
        });
        match granularity {
            TrendGranularity::Auto => None,
            TrendGranularity::Hour => longer(HOUR_DAYS),
            TrendGranularity::Day => longer(DAY_DAYS),
            TrendGranularity::Week => shorter.or(longer(WEEK_DAYS)),
            TrendGranularity::Month => shorter.or((self.years > i32::from(MONTH_YEARS)).then_some(
                TrendLimit::TooManyYears {
                    max_years: MONTH_YEARS,
                },
            )),
        }
    }

    fn automatic(self) -> TrendUnit {
        const LADDER: [(i64, TrendUnit); 3] = [
            (2, TrendUnit::Hour),
            (DAY_DAYS as i64, TrendUnit::Day),
            (WEEK_DAYS as i64, TrendUnit::Week),
        ];
        if let Some((_, unit)) = LADDER.iter().find(|(most, _)| self.days <= *most) {
            *unit
        } else {
            TrendUnit::calendar(self.years)
        }
    }

    fn unit(self, requested: TrendGranularity) -> TrendUnit {
        if self.limit(requested).is_some() {
            return self.automatic();
        }
        match requested {
            TrendGranularity::Auto => self.automatic(),
            TrendGranularity::Hour => TrendUnit::Hour,
            TrendGranularity::Day => TrendUnit::Day,
            TrendGranularity::Week => TrendUnit::Week,
            TrendGranularity::Month => TrendUnit::Month,
        }
    }
}

fn week_bounds(label: &str) -> Option<CalendarBounds> {
    let monday: NaiveDate = label.parse().ok()?;
    Some((
        "week",
        monday,
        monday.checked_add_signed(Duration::days(6))?,
    ))
}

impl Dashboard {
    /// Reads the distribution at the requested granularity, in at most 180 periods.
    ///
    /// Each open end of the range is measured to the first or last matching record.
    /// [`Dashboard::statistics_distribution`] keeps its own fixed calendar rule.
    pub fn statistics_trend(
        &self,
        filter: &QueryFilter,
        metric: StatisticsMetric,
        granularity: TrendGranularity,
    ) -> Result<StatisticsTrend> {
        self.with_read_snapshot(|| {
            let span = self.trend_span(filter)?;
            let options = TrendGranularity::MANUAL.map(|granularity| TrendOption {
                granularity,
                limit: span.map_or(Some(TrendLimit::NoRecords), |s| s.limit(granularity)),
            });
            let Some(span) = span else {
                return Ok(StatisticsTrend {
                    unit: None,
                    options,
                    distribution: StatisticsDistribution {
                        series: Vec::new(),
                        periods: Vec::new(),
                        models: Vec::new(),
                        sources: Vec::new(),
                    },
                });
            };
            let unit = span.unit(granularity);
            let column = "event_at";
            let (key, bounds): (_, fn(&str) -> Option<CalendarBounds>) = match unit {
                TrendUnit::Hour => (hour_key_expr(filter, column), calendar_bounds),
                TrendUnit::Day => (filter.local_date_expr(column), calendar_bounds),
                TrendUnit::Week => (
                    // The Monday on or before the local date.
                    format!(
                        "date({}, '-6 days', 'weekday 1')",
                        filter.local_date_expr(column)
                    ),
                    week_bounds,
                ),
                TrendUnit::Month => (filter.local_month_expr(column), calendar_bounds),
                TrendUnit::Year | TrendUnit::Years => (
                    calendar_key_expr(filter, column, span.years),
                    calendar_bounds,
                ),
            };
            Ok(StatisticsTrend {
                unit: Some(unit),
                options,
                distribution: self.read_distribution(
                    filter,
                    metric,
                    None,
                    &Default::default(),
                    &key,
                    bounds,
                )?,
            })
        })
    }

    fn trend_span(&self, filter: &QueryFilter) -> Result<Option<Span>> {
        let date = |instant: DateTime<Utc>| filter.timezone.date_at(instant);
        if let Some((start, end)) = self.window.rolling_bounds() {
            let mut span = Span::between(date(start), date(end - Duration::nanoseconds(1)));
            // 24 hours can touch three dates around a 23-hour day.
            span.days = span.days.min(2);
            return Ok(Some(span));
        }
        if let (Some(since), Some(until)) = (filter.since, filter.until) {
            return Ok(Some(Span::between(since, until)));
        }
        Ok(self.event_extent(filter)?.map(|[first, last]| {
            Span::between(
                filter.since.unwrap_or_else(|| date(first)),
                filter.until.unwrap_or_else(|| date(last)),
            )
        }))
    }
}
