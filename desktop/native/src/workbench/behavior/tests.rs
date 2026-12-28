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

#[test]
fn a_retry_cannot_relabel_another_range_or_mix_revisions() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    let reader = Reader::default();
    let mut state = State::default();
    let section = Section::Tools;
    let read = |cancel: &Cancel| {
        reader.behavior(
            fixture.paths(),
            &Scope::default(),
            "2026-05-09T00:00:00Z".parse().unwrap(),
            section,
            cancel,
        )
    };
    let (old_id, old) = state.start(section);
    let delayed = read(&old);
    state.clear();
    fixture.seed_event(SeedEvent::default())?;
    let (new_id, fresh) = state.start(section);
    state.finish(section, new_id, read(&fresh));
    state.finish(section, old_id, delayed);
    assert_eq!(state.status(section), Status::Limited);
    fixture.seed_event(SeedEvent {
        event_key: "new",
        ..SeedEvent::default()
    })?;
    let (retry_id, retry) = state.start(section);
    state.finish(section, retry_id, read(&retry));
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
    let db = fixture.store().open_connection()?;
    db.execute_batch(
        "INSERT INTO usage_tool_call(tool_call_key, turn_key, event_key, source, session_id,
         source_path_hash, project_hash, model, occurred_at, tool_name, tool_kind, created_at)
         VALUES ('tool', 'turn:test:event', 'test:event', 'codex', 'session', 'source', 'project-test',
         'gpt-5', '2026-05-08T00:00:00Z', CAST(X'80' AS TEXT), 'read', '')",
    )?;
    let reader = Reader::default();
    let mut state = State::default();
    let run = |state: &mut State, section| {
        let (id, cancel) = state.start(section);
        let result = reader.behavior(
            fixture.paths(),
            &Scope::default(),
            "2026-05-09T00:00:00Z".parse().unwrap(),
            section,
            &cancel,
        );
        state.finish(section, id, result)
    };
    run(&mut state, Section::Coverage);
    run(&mut state, Section::Tools);
    assert_eq!(
        state.status(Section::Tools),
        Status::Failure(LoadError::Failed)
    );
    assert_eq!(state.estimate(0.0, Preferences::default()), "$0.00");
    db.execute_batch("UPDATE usage_tool_call SET tool_name='Read'")?;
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
    let db = fixture.store().open_connection()?;
    db.execute_batch(
        "INSERT INTO usage_tool_call(tool_call_key, turn_key, event_key, source, session_id,
         source_path_hash, project_hash, model, occurred_at, tool_name, tool_kind, created_at)
         VALUES ('tool', 'turn:test:event', 'test:event', 'codex', 'session', 'source', 'project-test',
         'gpt-5', '2026-05-08T00:00:00Z', CAST(X'80' AS TEXT), 'read', '')",
    )?;
    let reader = Reader::default();
    let read = |section, cancel: &Cancel| {
        reader.behavior(
            fixture.paths(),
            &Scope::default(),
            "2026-05-09T00:00:00Z".parse().unwrap(),
            section,
            cancel,
        )
    };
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
    assert_eq!(state.status(Section::Compare), Status::LowSample);
    Ok(())
}

#[test]
fn parallel_sections_with_different_revisions_request_one_coherent_reload() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    let reader = Reader::default();
    let mut state = State::default();
    let read = |section, cancel: &Cancel| {
        reader.behavior(
            fixture.paths(),
            &Scope::default(),
            "2026-05-09T00:00:00Z".parse().unwrap(),
            section,
            cancel,
        )
    };
    for (attempt, key) in ["first-change", "second-change"].into_iter().enumerate() {
        let (old_id, old_token) = state.start(Section::Suggestions);
        let old = read(Section::Suggestions, &old_token);
        fixture.seed_event(SeedEvent {
            event_key: key,
            model: "other",
            ..Default::default()
        })?;
        let (id, token) = state.start(Section::Compare);
        state.finish(Section::Compare, id, read(Section::Compare, &token));
        let effect = state.finish(Section::Suggestions, old_id, old);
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
