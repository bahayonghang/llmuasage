use super::*;
use crate::{model::Reader, scope::Scope};
use llmusage::{Fixture, SeedEvent};

#[test]
fn opencode_with_turn_only_evidence_never_reports_zero_tools_or_a_perfect_score()
-> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    let reader = Reader::default();
    let scope = Scope {
        source: "opencode".into(),
        ..Scope::default()
    };
    let read = || {
        let mut state = State::default();
        for section in READS {
            let (id, cancel) = state.start(section);
            let result = reader.behavior(
                fixture.paths(),
                &scope,
                "2026-05-09T00:00:00Z".parse().unwrap(),
                section,
                &cancel,
            );
            state.finish(section, id, result);
        }
        state
    };
    let empty = read();
    for section in PANELS {
        assert_eq!(empty.status(section), Status::Empty);
    }
    fixture.seed_event(SeedEvent {
        source: "opencode",
        model: "local-unknown",
        ..SeedEvent::default()
    })?;
    let db = fixture.store().open_connection()?;
    db.execute_batch(
        "INSERT INTO usage_turn(turn_key, source, session_id, source_path_hash, project_hash,
         primary_model, started_at, category, has_edits, retries, one_shot, call_count, input_tokens,
         cache_read_tokens, cache_creation_tokens, output_tokens, reasoning_output_tokens,
         total_tokens, created_at) VALUES ('turn:test:event', 'opencode', 'example', 'path-test',
         'project-test', 'local-unknown', '2026-05-08T00:00:00Z', 'general', 0, 0, 0, 1, 1, 0, 0,
         0, 0, 1, '')",
    )?;
    let current = read();
    for section in [Section::Activity, Section::Tools, Section::Suggestions] {
        assert_eq!(current.status(section), Status::Limited);
    }
    assert_eq!(current.status(Section::Compare), Status::TooFew);
    assert_eq!(current.estimate(0.0, Preferences::default()), "未计价");
    Ok(())
}

fn broken_tool(fixture: &Fixture) -> anyhow::Result<()> {
    let db = fixture.store().open_connection()?;
    db.execute_batch(
        "INSERT INTO usage_tool_call(tool_call_key, turn_key, event_key, source, session_id,
         source_path_hash, project_hash, model, occurred_at, tool_name, tool_kind, created_at)
         VALUES ('tool', 'turn:test:event', 'test:event', 'codex', 'session', 'source', 'project-test',
         'gpt-5', '2026-05-08T00:00:00Z', CAST(X'80' AS TEXT), 'read', '')",
    )?;
    Ok(())
}

fn read_sections(fixture: &Fixture) -> impl Fn(Section, &Cancel) -> Result<Snapshot, LoadError> {
    let reader = Reader::default();
    move |section, cancel| {
        reader.behavior(
            fixture.paths(),
            &Scope::default(),
            "2026-05-09T00:00:00Z".parse().unwrap(),
            section,
            cancel,
        )
    }
}

#[test]
fn fifty_tool_groups_cannot_prove_every_turn_has_linked_tools() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    for key in ["linked", "missing"] {
        fixture.seed_event(SeedEvent {
            event_key: key,
            session_id: Some("sample"),
            ..SeedEvent::default()
        })?;
    }
    fixture.store().open_connection()?.execute_batch(
        "INSERT INTO usage_turn(turn_key, source, session_id, source_path_hash, project_hash,
         primary_model, started_at, category, has_edits, retries, one_shot, call_count, input_tokens,
         cache_read_tokens, cache_creation_tokens, output_tokens, reasoning_output_tokens,
         total_tokens, created_at)
         SELECT 'turn:' || event_key, source, session_id, 'path-test', project_hash, model,
         event_at, 'coding', 0, 0, 0, 1, 1, 0, 0, 0, 0, 1, '' FROM usage_event;
         WITH RECURSIVE names(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM names WHERE n < 50)
         INSERT INTO usage_tool_call(tool_call_key, turn_key, event_key, source, session_id,
         source_path_hash, project_hash, model, occurred_at, tool_name, tool_kind, created_at)
         SELECT 'tool:' || n, 'turn:linked', 'linked', source, session_id, 'path-test',
         project_hash, model, event_at, 'tool-' || n, 'other', '' FROM usage_event, names
         WHERE event_key = 'linked'",
    )?;
    let read = read_sections(&fixture);
    let mut state = State::default();
    for section in READS {
        let (id, token) = state.start(section);
        state.finish(section, id, read(section, &token));
    }
    let Some(Report::Tools(tools)) = state.report(Section::Tools) else {
        panic!("missing tool groups");
    };
    assert_eq!(tools.breakdown.len(), 50);
    assert!(tools.breakdown.iter().all(|row| row.calls == 1));
    let Some(Report::Suggestions(suggestions)) = state.report(Section::Suggestions) else {
        panic!("missing suggestions");
    };
    assert!(suggestions.findings.is_empty());
    assert_eq!(suggestions.score, 100);
    for section in [Section::Tools, Section::Activity, Section::Suggestions] {
        assert_eq!(
            state.status(section).label(Preferences::default()),
            "工具覆盖未知"
        );
    }
    Ok(())
}

#[test]
fn a_retry_cannot_relabel_another_range_or_mix_revisions() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    let read = read_sections(&fixture);
    let mut state = State::default();
    let section = Section::Tools;
    let (old_id, old) = state.start(section);
    let delayed = read(section, &old).unwrap();
    assert!(matches!(delayed.report, Ok(Report::Tools(_))));
    state.clear();
    fixture.seed_event(SeedEvent::default())?;
    let (new_id, fresh) = state.start(section);
    state.finish(section, new_id, read(section, &fresh));
    state.finish(section, old_id, Ok(delayed));
    assert_eq!(state.status(section), Status::Limited);
    fixture.seed_event(SeedEvent {
        event_key: "new",
        ..SeedEvent::default()
    })?;
    let (retry_id, retry) = state.start(section);
    state.finish(section, retry_id, read(section, &retry));
    assert_eq!(state.status(section), Status::Failure(LoadError::Changed));
    Ok(())
}

#[test]
fn repaired_tool_data_keeps_the_new_result_and_invalidates_only_older_peers() -> anyhow::Result<()>
{
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent {
        pricing_status: "static",
        ..SeedEvent::default()
    })?;
    broken_tool(&fixture)?;
    let read = read_sections(&fixture);
    let mut state = State::default();
    let run = |state: &mut State, section| {
        let (id, cancel) = state.start(section);
        let result = read(section, &cancel);
        state.finish(section, id, result)
    };
    run(&mut state, Section::Coverage);
    run(&mut state, Section::Tools);
    assert_eq!(
        state.status(Section::Tools),
        Status::Failure(LoadError::Failed)
    );
    assert_eq!(state.estimate(0.0, Preferences::default()), "$0.00");
    fixture
        .store()
        .open_connection()?
        .execute_batch("UPDATE usage_tool_call SET tool_name='Read'")?;
    assert!(matches!(
        run(&mut state, Section::Tools),
        Finish::ReloadPeers
    ));
    assert_eq!(state.status(Section::Tools), Status::Observed);
    assert_eq!(state.status(Section::Coverage), Status::Loading);
    run(&mut state, Section::Coverage);
    assert_eq!(state.estimate(0.0, Preferences::default()), "$0.00");
    Ok(())
}

#[test]
fn failed_retry_after_commit_cannot_leave_old_suggestions_or_comparison() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    broken_tool(&fixture)?;
    let read = read_sections(&fixture);
    let mut state = State::default();
    for section in READS {
        let (id, token) = state.start(section);
        state.finish(section, id, read(section, &token));
    }
    assert_eq!(
        state.status(Section::Tools),
        Status::Failure(LoadError::Failed)
    );
    let first = state.revision();
    let (id, cancel) = state.start(Section::Tools);
    assert!(matches!(
        state.finish(Section::Tools, id, read(Section::Tools, &cancel)),
        Finish::Updated
    ));
    assert_eq!(state.revision(), first);
    assert_eq!(state.status(Section::Suggestions), Status::NoTurns);
    assert_eq!(state.status(Section::Compare), Status::TooFew);
    let (id, cancel) = state.start(Section::Tools);
    fixture.seed_event(SeedEvent {
        event_key: "second",
        model: "new-model",
        ..SeedEvent::default()
    })?;
    let effect = state.finish(Section::Tools, id, read(Section::Tools, &cancel));
    assert_eq!(state.status(Section::Compare), Status::Loading);
    assert_eq!(state.status(Section::Suggestions), Status::Loading);
    assert_eq!(
        state.status(Section::Tools),
        Status::Failure(LoadError::Failed)
    );
    assert!(matches!(effect, Finish::ReloadPeers));
    assert_ne!(state.revision(), first);
    for section in [Section::Suggestions, Section::Compare] {
        let (id, token) = state.start(section);
        state.finish(section, id, read(section, &token));
    }
    assert!(matches!(
        state.report(Section::Suggestions),
        Some(Report::Suggestions(_))
    ));
    assert_eq!(state.status(Section::Compare), Status::LowSample);
    Ok(())
}

#[test]
fn parallel_sections_with_different_revisions_request_one_coherent_reload() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    let read = read_sections(&fixture);
    let mut state = State::default();
    for (attempt, key) in ["first-change", "second-change"].into_iter().enumerate() {
        let (old_id, old_token) = state.start(Section::Suggestions);
        let old = read(Section::Suggestions, &old_token).unwrap();
        assert!(matches!(old.report, Ok(Report::Suggestions(_))));
        fixture.seed_event(SeedEvent {
            event_key: key,
            model: "other",
            ..Default::default()
        })?;
        let (id, token) = state.start(Section::Compare);
        state.finish(Section::Compare, id, read(Section::Compare, &token));
        assert_eq!(state.status(Section::Compare), Status::LowSample);
        let effect = state.finish(Section::Suggestions, old_id, Ok(old));
        if attempt == 0 {
            assert!(matches!(effect, Finish::ReloadAll));
            assert!(state.revision().is_none());
        } else {
            assert!(matches!(effect, Finish::Updated));
            assert_eq!(
                state.status(Section::Compare),
                Status::Failure(LoadError::Changed)
            );
        }
    }
    Ok(())
}
