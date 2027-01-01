use std::fmt;

use chrono::{DateTime, NaiveDate, Utc};
use llmusage::{QueryFilter, ReportTimezone, SourceKind, query::StatisticsWindow};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub preset: String,
    pub since: String,
    pub until: String,
    pub source: String,
    pub model: String,
    pub host_id: String,
    pub project_hash: String,
    pub timezone: String,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            preset: "all".into(),
            since: String::new(),
            until: String::new(),
            source: String::new(),
            model: String::new(),
            host_id: String::new(),
            project_hash: String::new(),
            timezone: "local".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Resolved {
    pub filter: QueryFilter,
    pub window: StatisticsWindow,
    pub timezone: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidFilter {
    Preset,
    Since,
    Until,
    DateOrder,
    Source,
    Timezone,
    Cutoff,
}

impl fmt::Display for InvalidFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Preset => "unknown date range",
            Self::Since => "invalid start date",
            Self::Until => "invalid end date",
            Self::DateOrder => "end date precedes start date",
            Self::Source => "unknown source",
            Self::Timezone => "unknown report timezone",
            Self::Cutoff => "unsupported statistics cutoff",
        })
    }
}

impl std::error::Error for InvalidFilter {}

fn report_timezone(name: &str) -> Result<ReportTimezone, InvalidFilter> {
    if name.is_empty() || name.eq_ignore_ascii_case("local") {
        return Ok(ReportTimezone::Local);
    }
    if name.eq_ignore_ascii_case("utc") || name == "Z" {
        return Ok(ReportTimezone::Utc);
    }
    name.parse()
        .map(ReportTimezone::Iana)
        .map_err(|_| InvalidFilter::Timezone)
}

fn local_timezone() -> (ReportTimezone, String) {
    if let Ok(name) = iana_time_zone::get_timezone()
        && let Ok(zone) = name.parse()
    {
        return (ReportTimezone::Iana(zone), name);
    }
    let offset = *chrono::Local::now().offset();
    (ReportTimezone::Fixed(offset), format!("UTC{offset}"))
}

fn nonempty(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

pub(crate) fn date(value: &str, error: InvalidFilter) -> Result<Option<NaiveDate>, InvalidFilter> {
    nonempty(value)
        .map(|text| NaiveDate::parse_from_str(text, "%Y-%m-%d").map_err(|_| error))
        .transpose()
}

pub(crate) struct Validated {
    source: Option<SourceKind>,
    timezone: ReportTimezone,
    since: Option<NaiveDate>,
    until: Option<NaiveDate>,
    pub trend_window: &'static str,
}

impl Scope {
    // Validate legacy documents even when their stored dates are not active.
    // Only custom selections carry those dates into a query.
    pub(crate) fn validate(&self) -> Result<Validated, InvalidFilter> {
        let since = date(&self.since, InvalidFilter::Since)?;
        let until = date(&self.until, InvalidFilter::Until)?;
        let span = since
            .zip(until)
            .map(|(start, end)| (end - start).num_days() + 1);
        if span.is_some_and(|days| days < 1) {
            return Err(InvalidFilter::DateOrder);
        }
        let trend_window = match self.preset.as_str() {
            "today" | "rolling24h" | "1d" => "day",
            "7d" => "week",
            "30d" => "month",
            "all" => "all",
            "custom" => match span {
                Some(1..=2) => "day",
                Some(3..=62) => "week",
                _ => "all",
            },
            _ => return Err(InvalidFilter::Preset),
        };
        let source = nonempty(&self.source)
            .map(|id| SourceKind::parse_id(id).ok_or(InvalidFilter::Source))
            .transpose()?;
        Ok(Validated {
            source,
            timezone: report_timezone(self.timezone.trim())?,
            since,
            until,
            trend_window,
        })
    }

    /// 报表时区里的今天，与“今天”预设取同一个日历日。
    pub(crate) fn today(&self, now: DateTime<Utc>) -> NaiveDate {
        let today = Self {
            preset: "today".into(),
            timezone: self.timezone.clone(),
            ..Self::default()
        };
        today
            .resolve(now)
            .ok()
            .and_then(|selected| selected.filter.since)
            .unwrap_or_else(|| now.date_naive())
    }

    /// 只把时间范围换成给定的起止日期，其余筛选不变。空白的一端不限。
    pub(crate) fn with_dates(&self, since: &str, until: &str) -> Result<Self, InvalidFilter> {
        let mut scope = Self {
            preset: "custom".into(),
            since: since.into(),
            until: until.into(),
            ..self.clone()
        };
        let checked = scope.validate()?;
        let written = |date: Option<NaiveDate>| date.map_or_else(String::new, |d| d.to_string());
        scope.since = written(checked.since);
        scope.until = written(checked.until);
        Ok(scope)
    }

    pub fn resolve(&self, cutoff: DateTime<Utc>) -> anyhow::Result<Resolved> {
        let window = StatisticsWindow::parse(Some(&self.preset), Some(&cutoff.to_rfc3339()))
            .map_err(|_| InvalidFilter::Cutoff)?;
        let checked = self.validate()?;
        let (zone, timezone) = match checked.timezone {
            ReportTimezone::Local => local_timezone(),
            ReportTimezone::Utc => (ReportTimezone::Utc, "UTC".into()),
            zone => (zone, self.timezone.trim().to_owned()),
        };
        let mut filter = QueryFilter {
            source: checked.source,
            model: nonempty(&self.model).map(str::to_owned),
            host_id: nonempty(&self.host_id).map(str::to_owned),
            project_hash: nonempty(&self.project_hash).map(str::to_owned),
            timezone: zone,
            ..QueryFilter::default()
        };
        if self.preset == "custom" {
            filter.since = checked.since;
            filter.until = checked.until;
        } else {
            filter.apply_statistics_range(&self.preset, cutoff, false);
        }
        Ok(Resolved {
            filter,
            window,
            timezone,
        })
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use llmusage::{AppPaths, Dashboard, store::Store};

    use super::{InvalidFilter, Scope};

    fn totals(scope: &Scope, cutoff: &str, events: &[&str]) -> Result<(i64, i64)> {
        let dir = tempfile::tempdir()?;
        let store = Store::new(&AppPaths::with_root(dir.path().to_owned())?)?;
        store.bootstrap()?;
        let db = store.open_connection()?;
        for (index, instant) in events.iter().enumerate() {
            // Distinct token counts identify which side of each boundary survived.
            db.execute(
                "INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
                    cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,
                    total_tokens,created_at) VALUES (?1,'codex','A',?1,'',?2,0,0,0,0,?2,'')",
                rusqlite::params![instant, 1_i64 << index],
            )?;
        }
        let selected = scope.resolve(cutoff.parse()?)?;
        let summary = Dashboard::open(&store)?
            .with_statistics_window(selected.window)
            .statistics_summary(&selected.filter)?;
        Ok((summary.event_count, summary.total_tokens))
    }

    #[test]
    fn local_calendar_presets_end_on_the_report_day_not_the_utc_day() -> Result<()> {
        let cutoff = "2026-03-09T03:30:00Z".parse()?;
        for (preset, start) in [
            ("today", "2026-03-08"),
            ("1d", "2026-03-07"),
            ("7d", "2026-03-02"),
            ("30d", "2026-02-07"),
        ] {
            let scope = Scope {
                preset: preset.into(),
                timezone: "America/New_York".into(),
                ..Scope::default()
            };
            let selected = scope.resolve(cutoff)?;
            assert_eq!(selected.timezone, "America/New_York");
            assert_eq!(selected.filter.since, Some(start.parse()?), "{preset}");
            assert_eq!(selected.filter.until, Some("2026-03-08".parse()?));
            assert_eq!(selected.window.as_of(), Some(cutoff));
            assert_eq!(selected.window.rolling_bounds(), None);
        }
        Ok(())
    }

    #[test]
    fn inclusive_custom_dates_observe_both_dst_transitions() -> Result<()> {
        for (date, events) in [
            (
                "2026-03-08",
                [
                    "2026-03-08T04:59:59.999999999Z",
                    "2026-03-08T05:00:00Z",
                    "2026-03-08T23:59:59.999999999-04:00",
                    "2026-03-09T04:00:00Z",
                ],
            ),
            (
                "2026-11-01",
                [
                    "2026-11-01T03:59:59.999999999Z",
                    "2026-11-01T04:00:00Z",
                    "2026-11-01T23:59:59.999999999-05:00",
                    "2026-11-02T05:00:00Z",
                ],
            ),
        ] {
            let scope = Scope {
                preset: "custom".into(),
                since: date.into(),
                until: date.into(),
                timezone: "America/New_York".into(),
                ..Scope::default()
            };
            assert_eq!(totals(&scope, "2026-12-20T10:00:00Z", &events)?, (2, 6));
        }
        Ok(())
    }

    #[test]
    fn invalid_drafts_identify_the_field_instead_of_broadening_the_query() -> Result<()> {
        let cutoff = "2026-04-12T05:00:00Z".parse()?;
        let mut scope = Scope {
            preset: "custom".into(),
            since: "2026-02-29".into(),
            until: "2026-11-31".into(),
            ..Scope::default()
        };
        let check = |scope: &Scope, reason| {
            let error = scope.resolve(cutoff).unwrap_err();
            assert_eq!(error.downcast_ref::<InvalidFilter>(), Some(&reason));
        };
        check(&scope, InvalidFilter::Since);
        scope.since = "2026-03-01".into();
        check(&scope, InvalidFilter::Until);
        scope.until = "2026-02-28".into();
        check(&scope, InvalidFilter::DateOrder);
        scope.until.clear();
        assert_eq!(scope.resolve(cutoff)?.filter.until, None);
        scope.source = "unrecognized".into();
        check(&scope, InvalidFilter::Source);
        scope.source.clear();
        scope.timezone = "not/a/zone".into();
        check(&scope, InvalidFilter::Timezone);
        scope.timezone.clear();
        scope.preset = "yesterday".into();
        check(&scope, InvalidFilter::Preset);
        Ok(())
    }

    #[test]
    fn today_follows_the_report_timezone_through_midnight_and_dst() -> Result<()> {
        for (now, zone, expected) in [
            ("2026-03-09T03:30:00Z", "America/New_York", "2026-03-08"),
            ("2026-03-09T03:30:00Z", "UTC", "2026-03-09"),
            // 纽约当天 23:30，时钟已从 UTC-4 拨回 UTC-5。
            ("2026-11-02T04:30:00Z", "America/New_York", "2026-11-01"),
            ("2026-12-31T16:00:00Z", "Asia/Shanghai", "2027-01-01"),
            ("2024-02-28T23:59:59Z", "UTC", "2024-02-28"),
            ("2024-02-28T15:00:00Z", "Asia/Tokyo", "2024-02-29"),
        ] {
            let scope = Scope {
                timezone: zone.into(),
                ..Scope::default()
            };
            let today = scope.today(now.parse()?);
            assert_eq!(today, expected.parse()?, "{zone} at {now}");
        }
        Ok(())
    }

    #[test]
    fn custom_dates_keep_the_other_filters_and_allow_one_end() -> Result<()> {
        let scope = Scope {
            preset: "7d".into(),
            source: "codex".into(),
            timezone: "UTC".into(),
            ..Scope::default()
        };
        let cutoff = "2026-04-12T05:00:00Z".parse()?;
        for (since, until) in [
            ("2026-03-01", "2026-03-31"),
            ("2026-03-01", ""),
            ("", "2026-03-31"),
        ] {
            let next = scope.with_dates(since, until)?;
            assert_eq!(
                next,
                Scope {
                    preset: "custom".into(),
                    since: since.into(),
                    until: until.into(),
                    ..scope.clone()
                }
            );
            let filter = next.resolve(cutoff)?.filter;
            let text =
                |date: Option<chrono::NaiveDate>| date.map_or(String::new(), |d| d.to_string());
            assert_eq!(
                (text(filter.since), text(filter.until)),
                (since.into(), until.into())
            );
        }
        let typed = scope.with_dates(" 2026-3-1 ", "2026-03-02")?;
        assert_eq!(typed.since, "2026-03-01");
        Ok(())
    }

    #[test]
    fn rejected_custom_dates_name_the_field_to_correct() {
        let scope = Scope::default();
        for (since, until, reason) in [
            ("2026-02-29", "2026-11-31", InvalidFilter::Since),
            ("2026-03-01", "2026-11-31", InvalidFilter::Until),
            ("2026-03-02", "2026-03-01", InvalidFilter::DateOrder),
            ("yesterday", "", InvalidFilter::Since),
        ] {
            assert_eq!(scope.with_dates(since, until).unwrap_err(), reason);
        }
    }

    #[test]
    fn rolling_day_is_exactly_half_open_across_the_repeated_hour() -> Result<()> {
        let scope = Scope {
            preset: "rolling24h".into(),
            timezone: "America/New_York".into(),
            ..Scope::default()
        };
        let cutoff = "2026-11-01T01:30:00.123456789-05:00";
        let events = [
            "2026-10-31T06:30:00.123456788Z",
            "2026-10-31T02:30:00.123456789-04:00",
            "2026-11-01T01:30:00.123456789-04:00",
            "2026-11-01T14:30:00.123456788+08:00",
            "2026-11-01T06:30:00.123456789Z",
        ];
        assert_eq!(totals(&scope, cutoff, &events)?, (3, 14));
        Ok(())
    }
}
