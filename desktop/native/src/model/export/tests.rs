use super::*;
use llmusage::{Fixture, SeedEvent};

fn utc() -> Scope {
    Scope {
        timezone: "UTC".into(),
        ..Scope::default()
    }
}

fn cutoff() -> DateTime<Utc> {
    "2026-05-08T01:00:00Z".parse().unwrap()
}

#[test]
fn chinese_csv_protects_spreadsheet_prefixes_and_preserves_tabs_quotes_and_line_breaks()
-> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    for (key, project, model, label) in [
        ("a", "\tA\tB", "=甲,\"乙\"", "+1\r\n2"),
        ("b", "@North", "-X", "\n会话"),
        ("c", "\rSouth", " =plain", "A\tB"),
    ] {
        fixture.seed_event(SeedEvent {
            event_key: key,
            project_hash: key,
            project_label: project,
            model,
            session_id: Some(key),
            session_label: Some(label),
            pricing_status: "static",
            ..SeedEvent::default()
        })?;
    }
    let csv = String::from_utf8(
        Reader::default()
            .export_csv(
                fixture.paths(),
                &utc(),
                cutoff(),
                TopSessionsSort::Tokens,
                false,
                &Cancel::default(),
            )
            .unwrap()
            .bytes,
    )?;
    assert!(csv.starts_with("\u{feff}汇总\r\n指标,值\r\n会话数,3\r\n请求数,3\r\nToken 用量,3"));
    assert!(csv.contains("\r\n\r\n每日 Token 用量\r\n日期,Token 用量,估算成本\r\n"));
    assert!(csv.contains("\r\n\r\n项目\r\n项目,Token 用量,估算成本\r\n"));
    assert!(csv.contains("\r\n\r\n模型\r\n模型,Token 用量,估算成本\r\n"));
    assert!(csv.contains("\r\n\r\n来源\r\n来源,Token 用量\r\ncodex,3\r\n"));
    assert!(csv.contains("\r\n\r\n高用量会话\r\n会话,Token 用量,活跃分钟,估算成本\r\n"));
    for cell in [
        "'\tA\tB",
        "\"'=甲,\"\"乙\"\"\"",
        "\"'+1\r\n2\"",
        "'@North",
        "'-X",
        "\"'\n会话\"",
        "\"'\rSouth\"",
        " =plain",
        "A\tB",
    ] {
        assert!(csv.contains(&format!("\r\n{cell},1,0")), "{cell:?}");
    }
    Ok(())
}

#[test]
fn reports_reject_stale_totals_and_sort_the_filtered_machine_sessions() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let scope = Scope {
        preset: "rolling24h".into(),
        model: "selected".into(),
        ..utc()
    };
    let seed = |key, model, instant, session, tokens, cost| {
        fixture.seed_event(SeedEvent {
            event_key: key,
            model,
            event_at: instant,
            session_id: Some(session),
            total_tokens: tokens,
            cost_with_cache_usd: cost,
            pricing_status: "unpriced",
            ..SeedEvent::default()
        })
    };
    seed("a", "selected", "2026-05-08T00:00:00Z", "high", 7, 0.)?;
    seed("b", "selected", "2026-05-08T01:00:00Z", "later", 13, 8.)?;
    seed("c", "other", "2026-05-08T00:20:00Z", "other", 15, 9.)?;
    let warm = |scope: &Scope, instant| {
        reader
            .summary(fixture.paths(), scope, instant, &cancel)
            .unwrap()
            .tokens
    };
    assert_eq!(warm(&scope, cutoff()), 7);
    seed("d", "selected", "2026-05-08T00:00:00Z", "cost", 1, 0.5)?;
    seed("e", "selected", "2026-05-08T00:10:00Z", "cost", 1, 0.)?;
    assert_eq!(warm(&scope, cutoff() + chrono::Duration::seconds(1)), 22);
    assert_eq!(
        warm(
            &Scope {
                model: String::new(),
                ..scope.clone()
            },
            cutoff()
        ),
        24
    );
    let export = |sort| {
        String::from_utf8(
            reader
                .export_csv(fixture.paths(), &scope, cutoff(), sort, true, &cancel)
                .unwrap()
                .bytes,
        )
    };
    let by_cost = export(TopSessionsSort::Cost)?;
    assert!(by_cost.contains("Sessions,2\r\nRequests,3\r\nToken usage,9\r\nEstimated cost,0\r\n"));
    assert!(by_cost.contains("\r\n2026-05-08,9,0.5\r\n"));
    assert!(by_cost.contains("\r\nselected,9,0.5\r\n"));
    assert!(by_cost.ends_with("\r\ncodex:cost,2,10,0.5\r\ncodex:high,7,0,0"));
    assert_eq!(warm(&scope, cutoff()), 9);
    assert_eq!(export(TopSessionsSort::Cost)?, by_cost);
    assert!(
        export(TopSessionsSort::Tokens)?.ends_with("\r\ncodex:high,7,0,0\r\ncodex:cost,2,10,0.5")
    );
    Ok(())
}

#[test]
fn numeric_cells_follow_javascript_number_and_to_fixed_rounding() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    for (model, cost) in [
        ("small", 1e-7),
        ("millionth", 1e-6),
        ("negative", -0.125),
        ("plain", 1e20),
        ("large", 1e21),
        ("tie", 1e15 + 0.25),
    ] {
        fixture.seed_event(SeedEvent {
            event_key: model,
            model,
            pricing_status: "static",
            cost_with_cache_usd: cost,
            input_tokens: 399,
            cache_read_tokens: 1,
            total_tokens: 9_007_199_254_740_993,
            ..SeedEvent::default()
        })?;
    }
    let csv = String::from_utf8(
        Reader::default()
            .export_csv(
                fixture.paths(),
                &utc(),
                cutoff(),
                TopSessionsSort::Cost,
                true,
                &Cancel::default(),
            )
            .unwrap()
            .bytes,
    )?;
    assert!(csv.contains("\r\nCache-read share,0.3%\r\n"));
    for (model, cost) in [
        ("small", "1e-7"),
        ("millionth", "0.000001"),
        ("negative", "'-0.125"),
        ("plain", "100000000000000000000"),
        ("large", "1e+21"),
        ("tie", "1000000000000000.2"),
    ] {
        assert!(csv.contains(&format!("\r\n{model},9007199254740992,{cost}\r\n")));
    }
    Ok(())
}

#[test]
fn unknown_summary_price_and_share_are_zero_but_sessions_keep_machine_cost_and_id()
-> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent {
        model: "unpriced",
        event_at: "2026-05-08T00:00:00Z",
        input_tokens: 0,
        total_tokens: 0,
        pricing_status: "unpriced",
        cost_with_cache_usd: 0.25,
        session_id: Some("\tsynthetic\t"),
        project_label: "North",
        ..SeedEvent::default()
    })?;
    let bytes = Reader::default()
        .export_csv(
            fixture.paths(),
            &utc(),
            cutoff(),
            TopSessionsSort::Tokens,
            true,
            &Cancel::default(),
        )
        .unwrap();
    assert_eq!(
        String::from_utf8(bytes.bytes)?,
        concat!(
            "\u{feff}Summary\r\nMetric,Value\r\nSessions,1\r\nRequests,1\r\nToken usage,0",
            "\r\nEstimated cost,0\r\nActive days,1\r\nCache-read share,0.0%",
            "\r\n\r\nDaily token usage\r\nDate,Token usage,Estimated cost\r\n2026-05-08,0,0.25",
            "\r\n\r\nProjects\r\nProject,Token usage,Estimated cost\r\nNorth,0,0.25",
            "\r\n\r\nModels\r\nModel,Token usage,Estimated cost\r\nunpriced,0,0.25",
            "\r\n\r\nSources\r\nSource,Token usage\r\ncodex,0",
            "\r\n\r\nHighest-usage sessions\r\nSession,Token usage,Active minutes,Estimated cost",
            "\r\ncodex:\tsynthetic\t,0,0,0.25"
        )
    );
    Ok(())
}

#[test]
fn csv_preview_uses_the_resolved_default_time_zone() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    let scope = Scope {
        preset: "today".into(),
        ..Scope::default()
    };
    assert_eq!(scope.timezone, "local");
    let at: DateTime<Utc> = "2026-05-08T01:26:32Z".parse()?;
    let day = at.with_timezone(&chrono::Local).date_naive();
    fixture.seed_event(SeedEvent {
        event_key: "local",
        event_at: "2026-05-08T01:26:31Z",
        total_tokens: 17,
        ..SeedEvent::default()
    })?;
    let report = Reader::default()
        .export_csv(
            fixture.paths(),
            &scope,
            at,
            TopSessionsSort::Tokens,
            true,
            &Cancel::default(),
        )
        .unwrap();
    assert_eq!(report.timezone, scope.resolve(at)?.timezone);
    assert_ne!(report.timezone, "local");
    assert_eq!(report.since, Some(day));
    assert_eq!(report.until, Some(day));
    assert_eq!(report.tokens, 17);
    assert!(std::str::from_utf8(&report.bytes)?.contains(&format!("\r\n{day},17,")));
    Ok(())
}

#[test]
fn csv_days_use_the_applied_cutoff_after_local_midnight() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    for (key, at, tokens) in [
        ("yesterday", "2026-05-08T03:58:00Z", 7),
        ("today", "2026-05-08T04:00:00Z", 11),
    ] {
        fixture.seed_event(SeedEvent {
            event_key: key,
            event_at: at,
            total_tokens: tokens,
            ..SeedEvent::default()
        })?;
    }
    let reader = Reader::default();
    let scope = Scope {
        preset: "today".into(),
        timezone: "America/New_York".into(),
        ..Scope::default()
    };
    let export = |cutoff| {
        reader
            .export_csv(
                fixture.paths(),
                &scope,
                cutoff,
                TopSessionsSort::Tokens,
                true,
                &Cancel::default(),
            )
            .unwrap()
    };
    let previous = "2026-05-08T03:59:00Z".parse()?;
    let next = "2026-05-08T04:01:00Z".parse()?;
    let before = export(previous);
    for (at, day, tokens) in [(next, "2026-05-08", 11), (previous, "2026-05-07", 7)] {
        let report = export(at);
        assert_eq!(report.since, Some(day.parse()?));
        assert_eq!(report.until, report.since);
        assert_eq!(report.timezone, "America/New_York");
        assert_eq!(report.tokens, tokens);
        assert!(std::str::from_utf8(&report.bytes)?.contains(&format!("\r\n{day},{tokens},")));
        if at == previous {
            assert_eq!(before.bytes, report.bytes);
        }
    }
    Ok(())
}

#[test]
fn preview_and_bytes_share_a_revision_without_rounding_the_reading() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent {
        model: "alpha",
        session_id: Some("one"),
        event_at: "2026-05-08T00:00:00Z",
        total_tokens: 9_007_199_254_740_993,
        pricing_status: "unpriced",
        cost_with_cache_usd: 0.25,
        project_label: "North",
        ..Default::default()
    })?;
    let reader = Reader::default();
    let cancel = Cancel::default();
    let paths = fixture.paths();
    for (english, expected) in [
        (
            true,
            concat!(
                "\u{feff}Summary\r\nMetric,Value\r\nSessions,1\r\nRequests,1\r\nToken usage,9007199254740992",
                "\r\nEstimated cost,0\r\nActive days,1\r\nCache-read share,0.0%",
                "\r\n\r\nDaily token usage\r\nDate,Token usage,Estimated cost\r\n2026-05-08,9007199254740992,0.25",
                "\r\n\r\nProjects\r\nProject,Token usage,Estimated cost\r\nNorth,9007199254740992,0.25",
                "\r\n\r\nModels\r\nModel,Token usage,Estimated cost\r\nalpha,9007199254740992,0.25",
                "\r\n\r\nSources\r\nSource,Token usage\r\ncodex,9007199254740992",
                "\r\n\r\nHighest-usage sessions\r\nSession,Token usage,Active minutes,Estimated cost",
                "\r\ncodex:one,9007199254740992,0,0.25"
            ),
        ),
        (
            false,
            concat!(
                "\u{feff}汇总\r\n指标,值\r\n会话数,1\r\n请求数,1\r\nToken 用量,9007199254740992",
                "\r\n估算成本,0\r\n活跃天数,1\r\n缓存读取占比,0.0%",
                "\r\n\r\n每日 Token 用量\r\n日期,Token 用量,估算成本\r\n2026-05-08,9007199254740992,0.25",
                "\r\n\r\n项目\r\n项目,Token 用量,估算成本\r\nNorth,9007199254740992,0.25",
                "\r\n\r\n模型\r\n模型,Token 用量,估算成本\r\nalpha,9007199254740992,0.25",
                "\r\n\r\n来源\r\n来源,Token 用量\r\ncodex,9007199254740992",
                "\r\n\r\n高用量会话\r\n会话,Token 用量,活跃分钟,估算成本",
                "\r\ncodex:one,9007199254740992,0,0.25"
            ),
        ),
    ] {
        let report = reader
            .export_csv(
                paths,
                &utc(),
                cutoff(),
                TopSessionsSort::Tokens,
                english,
                &cancel,
            )
            .unwrap();
        assert_eq!(report.tokens, 9_007_199_254_740_993);
        assert_eq!((report.priced, report.events, report.cost), (0, 1, None));
        assert_eq!(report.revision, reader.current_revision(paths).unwrap());
        assert_eq!(report.bytes, expected.as_bytes());
        reader.summary(paths, &utc(), cutoff(), &cancel).unwrap();
    }
    Ok(())
}
