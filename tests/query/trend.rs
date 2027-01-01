use anyhow::Result;
use chrono::{Datelike, Duration, NaiveDate, Weekday};
use llmusage::{
    AppPaths, Dashboard, QueryFilter, ReportTimezone,
    query::{
        StatisticsMetric, StatisticsTrend, StatisticsWindow, TrendGranularity as Granularity,
        TrendLimit as Limit, TrendUnit as Unit,
    },
    store::Store,
};

struct Usage {
    _home: tempfile::TempDir,
    store: Store,
}

impl Usage {
    /// Each event carries a distinct power of two so a sum identifies its members.
    fn at(instants: &[&str]) -> Result<Self> {
        let home = tempfile::tempdir()?;
        let store = Store::new(&AppPaths::with_root(home.path().to_owned())?)?;
        store.bootstrap()?;
        let db = store.open_connection()?;
        for (index, instant) in instants.iter().enumerate() {
            db.execute(
                "INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
                    cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,
                    total_tokens,created_at) VALUES (?1,'codex','A',?2,'',?3,0,0,0,0,?3,'')",
                rusqlite::params![format!("e{index}"), instant, 1_i64 << index],
            )?;
        }
        Ok(Self { _home: home, store })
    }

    fn trend(&self, filter: &QueryFilter, granularity: Granularity) -> Result<StatisticsTrend> {
        Ok(Dashboard::open(&self.store)?.statistics_trend(
            filter,
            StatisticsMetric::Tokens,
            granularity,
        )?)
    }
}

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn between(since: Option<&str>, until: Option<&str>) -> QueryFilter {
    QueryFilter {
        since: since.map(day),
        until: until.map(day),
        timezone: ReportTimezone::Utc,
        ..Default::default()
    }
}

/// Hour, day, week and month, in the order the control presents them.
fn limits(trend: &StatisticsTrend) -> [Option<Limit>; 4] {
    trend.options.map(|option| option.limit)
}

const SHORT: Option<Limit> = Some(Limit::TooShort { min_days: 8 });
const fn long(max_days: u16) -> Option<Limit> {
    Some(Limit::TooLong { max_days })
}

#[test]
fn each_span_has_its_automatic_granularity_and_manual_choices() -> Result<()> {
    let usage = Usage::at(&["2026-01-01T12:00:00Z"])?;
    for (days, unit, expected) in [
        (1, Unit::Hour, [None, None, SHORT, SHORT]),
        (2, Unit::Hour, [None, None, SHORT, SHORT]),
        (3, Unit::Day, [None, None, SHORT, SHORT]),
        (7, Unit::Day, [None, None, SHORT, SHORT]),
        (8, Unit::Day, [long(7), None, None, None]),
        (180, Unit::Day, [long(7), None, None, None]),
        (181, Unit::Week, [long(7), long(180), None, None]),
        (1096, Unit::Week, [long(7), long(180), None, None]),
        (1097, Unit::Month, [long(7), long(180), long(1096), None]),
    ] {
        let since = day("2026-01-01");
        let filter = QueryFilter {
            since: Some(since),
            until: Some(since + Duration::days(days - 1)),
            timezone: ReportTimezone::Utc,
            ..Default::default()
        };
        let trend = usage.trend(&filter, Granularity::Auto)?;
        assert_eq!(trend.unit, Some(unit), "{days} days");
        assert_eq!(limits(&trend), expected, "{days} days");
        assert_eq!(trend.distribution.periods.len(), 1, "{days} days");
    }
    Ok(())
}

#[test]
fn ranges_past_ten_calendar_years_use_years_and_explain_why_months_are_unavailable() -> Result<()> {
    let usage = Usage::at(&["2026-01-01T12:00:00Z"])?;
    let years = Some(Limit::TooManyYears { max_years: 10 });
    for (since, unit, month) in [
        ("2017-12-31", Unit::Month, None),
        ("2016-12-31", Unit::Year, years),
        ("1907-12-31", Unit::Year, years),
        ("1906-12-31", Unit::Years, years),
    ] {
        let filter = between(Some(since), Some("2026-01-01"));
        let trend = usage.trend(&filter, Granularity::Auto)?;
        assert_eq!(trend.unit, Some(unit), "{since}");
        assert_eq!(
            limits(&trend),
            [long(7), long(180), long(1096), month],
            "{since}"
        );
        // A request that cannot be met still returns the automatic reading.
        let month = usage.trend(&filter, Granularity::Month)?;
        assert_eq!(month.unit, Some(unit), "{since}");
        assert_eq!(
            serde_json::to_value(&month)?,
            serde_json::to_value(&trend)?,
            "{since}"
        );
    }
    Ok(())
}

#[test]
fn an_open_end_is_measured_to_the_matching_records_in_the_report_timezone() -> Result<()> {
    // In New York these are December 31, January 2 and January 8.
    let usage = Usage::at(&[
        "2026-01-01T04:59:00Z",
        "2026-01-02T12:00:00Z",
        "2026-01-09T04:59:00Z",
    ])?;
    let open = |since, until| QueryFilter {
        timezone: ReportTimezone::Iana(chrono_tz::America::New_York),
        ..between(since, until)
    };
    for (since, until, unit, hour) in [
        (None, None, Unit::Day, long(7)),
        (Some("2026-01-01"), None, Unit::Day, long(7)),
        (Some("2026-01-02"), None, Unit::Day, None),
        (Some("2026-01-08"), None, Unit::Hour, None),
        (None, Some("2026-01-01"), Unit::Hour, None),
        (None, Some("2026-01-02"), Unit::Day, None),
        (None, Some("2026-01-07"), Unit::Day, long(7)),
        (None, Some("2026-06-28"), Unit::Day, long(7)),
        (None, Some("2026-06-29"), Unit::Week, long(7)),
    ] {
        let trend = usage.trend(&open(since, until), Granularity::Auto)?;
        assert_eq!(trend.unit, Some(unit), "{since:?} to {until:?}");
        assert_eq!(limits(&trend)[0], hour, "{since:?} to {until:?}");
    }
    // Records outside the other filters do not extend the range.
    let other = QueryFilter {
        model: Some("B".into()),
        ..open(None, None)
    };
    assert_eq!(usage.trend(&other, Granularity::Auto)?.unit, None);
    Ok(())
}

#[test]
fn without_matching_records_only_a_closed_range_has_a_granularity() -> Result<()> {
    let usage = Usage::at(&["2026-01-01T12:00:00Z"])?;
    let none = Some(Limit::NoRecords);
    for (since, until) in [
        (None, None),
        (Some("2026-02-01"), None),
        (None, Some("2025-12-31")),
    ] {
        let filter = QueryFilter {
            model: Some("missing".into()),
            ..between(since, until)
        };
        for granularity in [Granularity::Auto, Granularity::Week] {
            let trend = usage.trend(&filter, granularity)?;
            assert_eq!(trend.unit, None, "{since:?} to {until:?}");
            assert_eq!(limits(&trend), [none; 4], "{since:?} to {until:?}");
            assert!(trend.distribution.periods.is_empty());
            assert!(trend.distribution.models.is_empty());
        }
    }
    let closed = between(Some("2026-02-01"), Some("2026-02-08"));
    let trend = usage.trend(&closed, Granularity::Week)?;
    assert_eq!(trend.unit, Some(Unit::Week));
    assert_eq!(limits(&trend), [long(7), None, None, None]);
    assert!(trend.distribution.periods.is_empty());
    Ok(())
}

#[test]
fn a_rolling_day_is_hourly_even_when_it_touches_three_dates() -> Result<()> {
    // March 8 has 23 hours, so the selection runs from March 7 to March 9.
    let usage = Usage::at(&["2026-03-08T04:29:00Z", "2026-03-08T04:30:00Z"])?;
    let window = StatisticsWindow::parse(Some("rolling24h"), Some("2026-03-09T04:30:00Z")).unwrap();
    let mut filter = QueryFilter {
        timezone: ReportTimezone::Iana(chrono_tz::America::New_York),
        ..Default::default()
    };
    filter.apply_statistics_range("rolling24h", window.as_of().unwrap(), false);
    let trend = Dashboard::open(&usage.store)?
        .with_statistics_window(window)
        .statistics_trend(&filter, StatisticsMetric::Tokens, Granularity::Auto)?;
    assert_eq!(trend.unit, Some(Unit::Hour));
    assert_eq!(limits(&trend), [None, None, SHORT, SHORT]);
    let [period] = trend.distribution.periods.as_slice() else {
        panic!("expected one clipped hour")
    };
    assert_eq!(period.metrics.total_tokens, 2);
    assert_eq!(period.start_at.to_rfc3339(), "2026-03-08T04:30:00+00:00");
    assert_eq!(period.end_at.to_rfc3339(), "2026-03-08T05:00:00+00:00");
    Ok(())
}

#[test]
fn seven_hourly_days_neither_overlap_nor_leave_a_gap_across_a_clock_change() -> Result<()> {
    use chrono_tz::{America::New_York, Australia::Lord_Howe};
    // Lord Howe moves by 30 minutes, which splits one clock hour in two.
    for (zone, since, until, start, hours, periods) in [
        (
            New_York,
            "2026-10-26",
            "2026-11-01",
            "2026-10-26T04:00:00Z",
            169,
            169,
        ),
        (
            New_York,
            "2026-03-02",
            "2026-03-08",
            "2026-03-02T05:00:00Z",
            167,
            167,
        ),
        (
            Lord_Howe,
            "2026-03-30",
            "2026-04-05",
            "2026-03-29T13:00:00Z",
            169,
            169,
        ),
    ] {
        let usage = Usage::at(&[])?;
        usage.store.open_connection()?.execute(
            "WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<400)
             INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
                cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,
                total_tokens,created_at)
             SELECT 'n'||i,'codex','A',strftime('%Y-%m-%dT%H:%M:%SZ',?1,'-2 hours',(i*30)||' minutes'),
                '',1,0,0,0,0,1,'' FROM n",
            [start],
        )?;
        let filter = QueryFilter {
            timezone: ReportTimezone::Iana(zone),
            ..between(Some(since), Some(until))
        };
        let trend = usage.trend(&filter, Granularity::Hour)?;
        assert_eq!(trend.unit, Some(Unit::Hour));
        let rows = &trend.distribution.periods;
        assert_eq!(rows.len(), periods, "{zone}");
        assert_eq!(
            rows[0].start_at,
            start.parse::<chrono::DateTime<chrono::Utc>>()?
        );
        assert!(
            rows.windows(2)
                .all(|pair| pair[0].end_at == pair[1].start_at),
            "{zone}"
        );
        let span = rows.last().unwrap().end_at - rows[0].start_at;
        let total = Dashboard::open(&usage.store)?
            .statistics_summary(&filter)?
            .total_tokens;
        assert_eq!(
            rows.iter().map(|r| r.metrics.total_tokens).sum::<i64>(),
            total,
            "{zone}"
        );
        // A 30-minute change still adds or removes only half of an hour.
        let expected = if zone == Lord_Howe {
            hours * 60 - 30
        } else {
            hours * 60
        };
        assert_eq!(span.num_minutes(), expected, "{zone}");
    }
    Ok(())
}

#[test]
fn weeks_start_on_monday_cross_new_year_and_stop_at_the_range() -> Result<()> {
    // December 28, 2026 is a Monday. The range starts on a Wednesday and ends on a Tuesday.
    let usage = Usage::at(&[
        "2026-12-23T00:00:00Z",
        "2026-12-27T23:59:59.999999999Z",
        "2026-12-28T00:00:00Z",
        "2026-12-31T23:59:59Z",
        "2027-01-01T00:00:00Z",
        "2027-01-03T23:59:59Z",
        "2027-01-04T00:00:00Z",
    ])?;
    let trend = usage.trend(
        &between(Some("2026-12-23"), Some("2027-01-05")),
        Granularity::Week,
    )?;
    assert_eq!(trend.unit, Some(Unit::Week));
    let weeks: Vec<_> = trend
        .distribution
        .periods
        .iter()
        .map(|p| {
            let (since, until) = (p.since.as_str(), p.until.as_str());
            (p.unit, since, until, p.metrics.total_tokens)
        })
        .collect();
    assert_eq!(
        weeks,
        [
            ("week", "2026-12-23", "2026-12-27", 0b11),
            ("week", "2026-12-28", "2027-01-03", 0b11_1100),
            ("week", "2027-01-04", "2027-01-05", 0b100_0000),
        ]
    );
    // Auckland reaches Monday while UTC is still on Sunday.
    let auckland = QueryFilter {
        timezone: ReportTimezone::Iana(chrono_tz::Pacific::Auckland),
        ..between(None, None)
    };
    let trend = usage.trend(&auckland, Granularity::Week)?;
    let periods = trend.distribution.periods;
    assert_eq!(
        periods
            .iter()
            .map(|p| p.metrics.total_tokens)
            .collect::<Vec<_>>(),
        [0b1, 0b1_1110, 0b110_0000]
    );
    assert!(
        periods
            .iter()
            .all(|p| p.since.parse::<NaiveDate>().unwrap().weekday() == Weekday::Mon)
    );
    Ok(())
}

#[test]
fn every_granularity_reconciles_with_the_summary_and_keeps_the_ranking() -> Result<()> {
    let usage = Usage::at(&[])?;
    usage.store.open_connection()?.execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<1439)
         INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
            cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,
            total_tokens,created_at,pricing_status,cost_with_cache_usd)
         SELECT 'n'||i,CASE i%3 WHEN 0 THEN 'pi' WHEN 1 THEN 'omp' ELSE 'codex' END,'m'||(i%7),
            strftime('%Y-%m-%dT%H:%M:%SZ','2026-07-01T00:00:00Z',(i*3)||' hours'),'',
            i,7,0,i%5,0,i+7+i%5,'',CASE WHEN i%4=0 THEN 'unpriced' ELSE 'static' END,0.1 FROM n;",
    )?;
    let whole = between(Some("2026-07-01"), Some("2026-12-27"));
    let week = between(Some("2026-10-05"), Some("2026-10-11"));
    for (filter, granularities, most) in [
        (
            &whole,
            [Granularity::Day, Granularity::Week, Granularity::Month],
            180,
        ),
        (
            &week,
            [Granularity::Auto, Granularity::Hour, Granularity::Day],
            56,
        ),
    ] {
        let dashboard = Dashboard::open(&usage.store)?;
        let summary = dashboard.statistics_summary(filter)?;
        let old = dashboard.statistics_distribution(filter, StatisticsMetric::Tokens)?;
        for granularity in granularities {
            let data = usage.trend(filter, granularity)?.distribution;
            let sum = |value: fn(&llmusage::query::StatisticsPeriod) -> i64| {
                data.periods.iter().map(value).sum::<i64>()
            };
            assert!(data.periods.len() <= most, "{granularity:?}");
            assert_eq!(sum(|p| p.metrics.total_tokens), summary.total_tokens);
            assert_eq!(sum(|p| p.metrics.event_count), summary.event_count);
            assert_eq!(sum(|p| p.metrics.priced_records), summary.priced_records);
            assert_eq!(sum(|p| p.input_tokens), summary.input_tokens);
            assert_eq!(sum(|p| p.output_tokens), summary.output_tokens);
            let cost: f64 = data.periods.iter().filter_map(|p| p.metrics.cost_usd).sum();
            assert!((cost - summary.cost_usd.unwrap()).abs() < 1e-6);
            for (rows, before) in [(&data.models, &old.models), (&data.sources, &old.sources)] {
                assert_eq!(rows.len(), before.len());
                for (row, before) in rows.iter().zip(before) {
                    assert_eq!(row.name, before.name);
                    assert_eq!(row.metrics.total_tokens, before.metrics.total_tokens);
                    assert_eq!(row.metrics.event_count, before.metrics.event_count);
                    assert_eq!(row.metrics.priced_records, before.metrics.priced_records);
                    let difference =
                        row.metrics.cost_usd.unwrap() - before.metrics.cost_usd.unwrap();
                    assert!(difference.abs() < 1e-6, "{granularity:?}");
                }
            }
        }
    }
    Ok(())
}

#[test]
fn no_granularity_returns_more_than_180_periods() -> Result<()> {
    // One record every day for 11 years fills each period in every range.
    let usage = Usage::at(&[])?;
    usage.store.open_connection()?.execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<4017)
         INSERT INTO usage_event(event_key,source,model,event_at,hour_start,input_tokens,
            cache_read_tokens,cache_creation_tokens,output_tokens,reasoning_output_tokens,
            total_tokens,created_at)
         SELECT 'n'||i,'codex','A',date('2016-01-01',i||' days')||'T12:00:00Z','',
            1,0,0,0,0,1,'' FROM n;",
    )?;
    for (until, auto, most) in [
        ("2016-06-28", 180, 180),
        ("2016-06-29", 27, 27),
        ("2018-12-31", 158, 158),
        ("2019-01-01", 37, 37),
        ("2025-12-31", 120, 120),
        ("2026-12-31", 11, 11),
    ] {
        let filter = between(Some("2016-01-01"), Some(until));
        let count = |granularity| -> Result<usize> {
            Ok(usage
                .trend(&filter, granularity)?
                .distribution
                .periods
                .len())
        };
        assert_eq!(count(Granularity::Auto)?, auto, "{until}");
        for granularity in Granularity::MANUAL {
            assert!(count(granularity)? <= most, "{until} {granularity:?}");
        }
    }
    Ok(())
}
