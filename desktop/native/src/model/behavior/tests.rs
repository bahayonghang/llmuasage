use super::*;
use llmusage::{Fixture, SeedEvent};
use rusqlite::params;

fn clock() -> DateTime<Utc> {
    "2026-05-08T01:00:00Z".parse().unwrap()
}

fn selected() -> Scope {
    Scope {
        preset: "rolling24h".into(),
        source: "codex".into(),
        host_id: "local".into(),
        project_hash: "project-test".into(),
        timezone: "America/New_York".into(),
        ..Scope::default()
    }
}

fn seed(fixture: &Fixture, key: &str, model: &str, instant: &str) -> anyhow::Result<()> {
    fixture.seed_event(SeedEvent {
        event_key: key,
        model,
        event_at: instant,
        session_id: Some("example"),
        input_tokens: 60,
        output_tokens: 20,
        total_tokens: 80,
        cost_with_cache_usd: 0.5,
        pricing_status: "static",
        ..SeedEvent::default()
    })?;
    fixture.store().open_connection()?.execute(
        "INSERT INTO usage_turn(turn_key, source, session_id, source_path_hash, project_hash,
         primary_model, started_at, category, has_edits, retries, one_shot, call_count, input_tokens,
         cache_read_tokens, cache_creation_tokens, output_tokens, reasoning_output_tokens,
         total_tokens, created_at) VALUES ('turn:' || ?1, 'codex', 'example', 'path-test',
         'project-test', ?2, ?3, 'coding', 1, 0, 1, 1, 60, 0, 0, 20, 0, 80, ?3)",
        params![key, model, instant],
    )?;
    Ok(())
}

#[test]
fn activity_uses_only_normalized_turns_in_the_selected_half_open_window() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    seed(&fixture, "first", "alpha", "2026-05-07T01:00:00Z")?;
    seed(&fixture, "last", "alpha", "2026-05-08T01:00:00Z")?;
    seed(&fixture, "other", "beta", "2026-05-08T00:00:00Z")?;
    fixture.seed_event(SeedEvent {
        model: "alpha",
        event_key: "no-turn",
        ..SeedEvent::default()
    })?;
    let mut scope = selected();
    scope.model = "alpha".into();
    let result = Reader::default()
        .behavior(
            fixture.paths(),
            &scope,
            clock(),
            Section::Activity,
            &Cancel::default(),
        )
        .unwrap();
    let Report::Activity(data) = result.report.unwrap() else {
        panic!("expected activity");
    };
    let [row] = data.breakdown.as_slice() else {
        panic!("expected one activity category");
    };
    assert_eq!(row.category, "coding");
    assert_eq!((row.turns, row.total_tokens, row.edit_turns), (1, 80, 1));
    assert_eq!((row.one_shot_rate, row.estimated_cost_usd), (1.0, 0.5));
    Ok(())
}

fn tool(fixture: &Fixture, key: &str, index: usize, kind: &str) -> anyhow::Result<()> {
    fixture.store().open_connection()?.execute(
        "INSERT INTO usage_tool_call(tool_call_key, turn_key, event_key, source, session_id,
         source_path_hash, project_hash, model, occurred_at, tool_name, tool_kind,
         input_fingerprint, safe_preview, created_at)
         SELECT ?1, 'turn:' || event_key, event_key, source, session_id, 'path-test', project_hash,
         model, event_at, ?2, ?2, 'same-file', 'node_modules/pkg/index.js', event_at
         FROM usage_event WHERE event_key = ?3",
        params![format!("tool:{key}:{index}"), kind, key],
    )?;
    Ok(())
}

#[test]
fn split_calls_keep_cost_but_missing_tool_evidence_is_not_a_call() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    seed(&fixture, "edit", "alpha", "2026-05-08T00:00:00Z")?;
    seed(&fixture, "plain", "alpha", "2026-05-08T00:00:00Z")?;
    tool(&fixture, "edit", 0, "edit")?;
    tool(&fixture, "edit", 1, "read")?;
    let reader = Reader::default();
    let read = |section| {
        reader
            .behavior(
                fixture.paths(),
                &selected(),
                clock(),
                section,
                &Cancel::default(),
            )
            .unwrap()
            .report
            .unwrap()
    };
    let Report::Tools(data) = read(Section::Tools) else {
        panic!("expected tools");
    };
    let rows: Vec<_> = data
        .breakdown
        .iter()
        .map(|r| {
            (
                r.tool_kind.as_str(),
                r.calls,
                r.call_share,
                r.estimated_cost_usd,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("edit", 1, 0.5, 0.25),
            ("read", 1, 0.5, 0.25),
            ("(non-tool)", 0, 0.0, 0.5),
        ]
    );
    let Report::Coverage(summary) = read(Section::Coverage) else {
        panic!("expected pricing coverage");
    };
    assert_eq!((summary.priced_records, summary.event_count), (2, 2));
    Ok(())
}

#[test]
fn suggestions_preserve_the_detector_evidence_and_do_not_clean_up() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    for key in ["a", "b", "c"] {
        seed(&fixture, key, "alpha", "2026-05-08T00:00:00Z")?;
        tool(&fixture, key, 0, "edit")?;
    }
    let reader = Reader::default();
    let run = |section| {
        reader
            .behavior(
                fixture.paths(),
                &selected(),
                clock(),
                section,
                &Cancel::default(),
            )
            .unwrap()
    };
    let before = run(Section::Tools);
    let suggestions = run(Section::Suggestions);
    let after = run(Section::Tools);
    assert_eq!(before.revision, after.revision);
    assert_eq!(before.revision, suggestions.revision);
    let Report::Suggestions(data) = suggestions.report.unwrap() else {
        panic!("expected suggestions");
    };
    assert_eq!((data.grade.as_str(), data.score), ("D", 60));
    assert_eq!(data.estimated_savings_tokens, 108);
    let [first, second] = data.findings.as_slice() else {
        panic!("expected two read-only findings");
    };
    assert_eq!(
        (first.id.as_str(), first.estimated_savings_tokens),
        ("low_read_edit_ratio", 48)
    );
    assert_eq!(
        (second.id.as_str(), second.estimated_savings_tokens),
        ("session_outlier", 60)
    );
    for report in [before.report, after.report] {
        let Report::Tools(tools) = report.unwrap() else {
            panic!("expected tools");
        };
        let [row] = tools.breakdown.as_slice() else {
            panic!("expected one tool group");
        };
        assert_eq!(
            (row.tool_name.as_str(), row.calls, row.estimated_cost_usd),
            ("edit", 3, 1.5)
        );
    }
    Ok(())
}

#[test]
fn compare_separates_single_model_sparse_pair_and_sufficient_samples() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    let reader = Reader::default();
    let compare = |scope: &Scope| {
        let result = reader
            .behavior(
                fixture.paths(),
                scope,
                clock(),
                Section::Compare,
                &Cancel::default(),
            )
            .unwrap();
        let Report::Compare(pair, _) = result.report.unwrap() else {
            panic!("expected model comparison");
        };
        pair
    };
    seed(&fixture, "alpha", "alpha", "2026-05-08T00:00:00Z")?;
    let single = compare(&selected());
    assert_eq!(single.support.level, "insufficient_models");
    assert!(single.metrics.is_empty());
    seed(&fixture, "beta", "beta", "2026-05-08T00:00:00Z")?;
    let sparse = compare(&selected());
    assert_eq!(sparse.support.level, "low_sample");
    let a = sparse.model_a.unwrap();
    assert_eq!((a.model.as_str(), a.calls, a.edit_turns), ("alpha", 1, 1));
    assert_eq!((a.one_shot_rate, a.cost_per_edit_turn), (1.0, 0.5));
    for i in 1..20 {
        for model in ["alpha", "beta"] {
            seed(
                &fixture,
                &format!("{model}{i}"),
                model,
                "2026-05-08T00:00:00Z",
            )?;
        }
    }
    let sufficient = compare(&Scope::default());
    assert_eq!(sufficient.support.level, "normalized");
    let b = sufficient.model_b.unwrap();
    assert_eq!(
        (b.model.as_str(), b.turns, b.total_tokens),
        ("beta", 20, 1600)
    );
    let mut filtered = selected();
    filtered.model = "beta".into();
    let limited = compare(&filtered);
    assert_eq!(limited.support.level, "insufficient_models");
    assert_eq!(limited.candidates[0].model, "beta");
    Ok(())
}

#[test]
fn invalid_tool_metadata_is_retryable_without_losing_turn_or_core_results() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    seed(&fixture, "bad", "alpha", "2026-05-08T00:00:00Z")?;
    tool(&fixture, "bad", 1, "read")?;
    let db = fixture.store().open_connection()?;
    db.execute_batch("UPDATE usage_tool_call SET tool_name = CAST(X'80' AS TEXT)")?;
    let reader = Reader::default();
    let run = |section, cancel: &Cancel| {
        reader.behavior(fixture.paths(), &selected(), clock(), section, cancel)
    };
    let fresh = Cancel::default();
    let turns = run(Section::Activity, &fresh).unwrap();
    let Report::Activity(activity) = turns.report.unwrap() else {
        panic!("expected activity despite malformed tool metadata");
    };
    let [row] = activity.breakdown.as_slice() else {
        panic!("expected one activity category");
    };
    assert_eq!((row.turns, row.total_tokens), (1, 80));
    assert_eq!(
        run(Section::Tools, &fresh).unwrap().report.unwrap_err(),
        LoadError::Failed
    );
    let summary = reader
        .summary(fixture.paths(), &selected(), clock(), &fresh)
        .unwrap();
    assert_eq!((summary.events, summary.tokens), (1, 80));
    db.execute_batch("UPDATE usage_tool_call SET tool_name = 'Read'")?;
    let abandoned = Cancel::default();
    abandoned.cancel();
    assert_eq!(
        run(Section::Tools, &abandoned).unwrap_err(),
        LoadError::Cancelled
    );
    let updated = run(Section::Tools, &fresh).unwrap();
    assert_ne!(updated.revision, turns.revision);
    let Report::Tools(tools) = updated.report.unwrap() else {
        panic!("expected tools");
    };
    assert_eq!(tools.breakdown[0].tool_name, "Read");
    Ok(())
}

#[test]
fn two_slow_behavior_reads_keep_the_section_budget_and_can_be_cancelled() -> anyhow::Result<()> {
    use std::{sync::mpsc, thread, time::Duration};
    let fixture = Fixture::new()?;
    seed(&fixture, "busy", "alpha", "2026-05-08T00:00:00Z")?;
    tool(&fixture, "busy", 0, "edit")?;
    let reader = Reader::default();
    let paths = fixture.paths();
    let (started, active) = mpsc::channel();
    let mut held = Vec::new();
    for section in [Section::Activity, Section::Tools] {
        let reader = reader.clone();
        let paths = paths.clone();
        let token = Cancel::default();
        let cancel = token.clone();
        let started = started.clone();
        let (release, wait) = mpsc::channel();
        let handle = thread::spawn(move || {
            reader.read_projection(&paths, &token, move |read| {
                let dashboard = read.dashboard(Default::default())?;
                let filter = &llmusage::QueryFilter::default();
                let count = match section {
                    Section::Activity => dashboard.activity_breakdown(filter)?.breakdown[0].turns,
                    Section::Tools => dashboard.tool_breakdown(filter)?.breakdown[0].calls,
                    _ => unreachable!(),
                };
                started.send(count).unwrap();
                wait.recv_timeout(Duration::from_secs(4)).unwrap();
                Ok(count)
            })
        });
        held.push((cancel, release, handle));
    }
    for _ in 0..2 {
        assert_eq!(active.recv_timeout(Duration::from_secs(4))?, 1);
    }
    let queued = reader.project(
        paths,
        &Cancel::default(),
        super::super::Budget::section(Duration::from_millis(80)),
        |read| {
            Ok(read
                .dashboard(Default::default())?
                .optimize(&llmusage::QueryFilter::default())?
                .score)
        },
    );
    assert_eq!(queued, Err(LoadError::Timeout));
    eprintln!("controlled behavior peak=2, third section timed out in queue");
    for (cancel, release, handle) in held {
        cancel.cancel();
        assert_eq!(handle.join().unwrap(), Err(LoadError::Cancelled));
        release.send(())?;
    }
    let snapshot = reader
        .behavior(
            paths,
            &selected(),
            clock(),
            Section::Suggestions,
            &Cancel::default(),
        )
        .unwrap();
    assert!(matches!(snapshot.report, Ok(Report::Suggestions(_))));
    Ok(())
}
