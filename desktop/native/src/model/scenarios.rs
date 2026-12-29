use std::{sync::mpsc, thread};

use super::*;
use llmusage::{Fixture, SeedEvent};
use rusqlite::{Connection, ffi};

fn cutoff() -> DateTime<Utc> {
    "2026-05-08T01:00:00Z".parse().unwrap()
}

#[test]
fn analysis_and_status_keep_the_revision_of_the_results_being_read() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    let reader = Reader::default();
    let scope = Scope::default();
    let cancel = Cancel::default();
    let paths = fixture.paths();
    let usage = reader
        .usage(paths, scope.clone(), cutoff(), Default::default(), &cancel)
        .unwrap();
    let status = reader
        .status(paths, &scope, cutoff(), status::Section::Sync, 0, &cancel)
        .unwrap();
    let behavior = reader
        .behavior(
            paths,
            &scope,
            cutoff(),
            behavior::Section::Coverage,
            &cancel,
        )
        .unwrap();
    let initial = reader.current_revision(paths).unwrap();
    assert_eq!(usage.revision, initial);
    assert_eq!(status.revision.as_ref(), Some(&initial));
    assert_eq!(behavior.revision, initial);
    let behavior::Report::Coverage(coverage) = behavior.report.unwrap() else {
        panic!("expected behavior coverage");
    };
    assert_eq!((coverage.event_count, coverage.total_tokens), (1, 1));
    fixture.seed_event(SeedEvent {
        event_key: "second",
        ..Default::default()
    })?;
    assert_ne!(reader.current_revision(paths).unwrap(), initial);
    Ok(())
}

#[test]
fn cancelled_request_does_not_initialize_a_profile() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let paths = AppPaths::with_root(temp.path().join("new-profile"))?;
    let cancel = Cancel::default();
    cancel.cancel();
    let reader = Reader::default();
    let result = reader.summary(&paths, &Scope::default(), cutoff(), &cancel);
    assert_eq!(result.unwrap_err(), LoadError::Cancelled);
    assert!(!paths.db_path.try_exists()?);
    Ok(())
}

#[test]
fn cancelled_sections_keep_both_slots_but_cannot_block_core_reads() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    let reader = Reader::default();
    let hold_section = |projection: bool| -> anyhow::Result<_> {
        let cancel = Cancel::default();
        let (ready, started) = mpsc::sync_channel(1);
        let (release, resume) = mpsc::sync_channel(1);
        let (finished, settled) = mpsc::sync_channel(1);
        let previous = thread::spawn({
            let reader = reader.clone();
            let paths = fixture.paths().clone();
            let cancel = cancel.clone();
            move || {
                let query = move |request: &Read<'_>| {
                    let dashboard = request.dashboard(Default::default())?;
                    let totals = dashboard.statistics_summary(&QueryFilter::default())?;
                    drop(dashboard);
                    ready.send(totals.total_tokens).unwrap();
                    resume.recv().unwrap();
                    finished.send(()).unwrap();
                    Ok(totals.total_tokens)
                };
                if projection {
                    reader.read_projection(&paths, &cancel, query)
                } else {
                    reader.read(&paths, &cancel, query)
                }
            }
        });
        assert_eq!(started.recv_timeout(LOAD_TIMEOUT)?, 1);
        cancel.cancel();
        assert_eq!(previous.join().unwrap(), Err(LoadError::Cancelled));
        Ok((release, settled))
    };

    let pinned = hold_section(false)?;
    let projection = hold_section(true)?;
    let next_section = |timeout| {
        let budget = Budget::section(timeout);
        reader.project(fixture.paths(), &Cancel::default(), budget, |read| {
            let dashboard = read.dashboard(Default::default())?;
            let totals = dashboard.statistics_summary(&QueryFilter::default())?;
            Ok(totals.total_tokens)
        })
    };
    let queued = next_section(Duration::from_millis(50));
    assert_eq!(queued, Err(LoadError::Timeout));
    fixture
        .store()
        .open_connection()?
        .execute_batch("UPDATE usage_event SET total_tokens=27")?;
    let current = || {
        reader
            .summary(
                fixture.paths(),
                &Scope::default(),
                cutoff(),
                &Cancel::default(),
            )
            .unwrap()
            .tokens
    };
    assert_eq!(current(), 27);
    let importing = reader
        .import_summary(
            fixture.paths(),
            Scope::default(),
            cutoff(),
            &Cancel::default(),
        )
        .unwrap();
    assert_eq!(importing.tokens, 27);
    for (release, settled) in [pinned, projection] {
        release.send(())?;
        settled.recv_timeout(LOAD_TIMEOUT)?;
    }
    assert_eq!(next_section(LOAD_TIMEOUT), Ok(27));
    assert_eq!(current(), 27);
    Ok(())
}

#[test]
fn changing_scope_or_clock_never_relabels_a_previous_summary() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    fixture.seed_event(SeedEvent {
        event_key: "next",
        model: "other",
        event_at: "2026-05-08T01:00:00Z",
        input_tokens: 11,
        total_tokens: 11,
        ..Default::default()
    })?;
    let reader = Reader::default();
    let read = |scope: &Scope, clock| {
        reader
            .summary(fixture.paths(), scope, clock, &Cancel::default())
            .unwrap()
            .tokens
    };
    let mut scope = Scope {
        preset: "rolling24h".into(),
        timezone: "UTC".into(),
        ..Default::default()
    };
    assert_eq!(read(&scope, cutoff()), 1);
    let later = cutoff() + chrono::Duration::seconds(1);
    assert_eq!(read(&scope, later), 12);
    scope.model = "other".into();
    assert_eq!(read(&scope, later), 11);
    assert_eq!(read(&scope, cutoff()), 0);
    scope.model.clear();
    assert_eq!(read(&scope, cutoff()), 1);
    Ok(())
}

#[test]
fn summary_reuse_expires_without_sliding_and_rejects_late_publication() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    let reader = Reader::default();
    let scope = Scope::default();
    let summary = reader
        .summary(fixture.paths(), &scope, cutoff(), &Cancel::default())
        .unwrap();
    let revision = summary.revision.as_deref().unwrap();
    let mut cache = reader.state.summaries.lock().unwrap();
    let saved = cache.entries[0].saved;
    let generation = cache.generation;
    let mut cached_at = |now| {
        cache
            .lookup(revision, &scope, cutoff(), &summary.timezone, now)
            .0
            .map(|s| s.tokens)
    };
    assert_eq!(cached_at(saved + Duration::from_millis(9_999)), Some(1));
    assert_eq!(cached_at(saved + Duration::from_secs(10)), None);

    let at = |n| cutoff() + chrono::Duration::seconds(n);
    for n in 0..=32 {
        cache.publish(
            generation,
            &Summary {
                cutoff: at(n),
                ..summary.clone()
            },
        );
    }
    let now = Instant::now();
    let mut retained = |n| {
        cache
            .lookup(revision, &scope, at(n), &summary.timezone, now)
            .0
            .is_some()
    };
    assert!(!retained(0));
    assert!(retained(1));
    assert!(retained(32));
    drop(cache);

    reader.invalidate_summaries();
    let mut cache = reader.state.summaries.lock().unwrap();
    cache.publish(generation, &summary);
    for instant in [cutoff(), at(32)] {
        assert!(matches!(
            cache.lookup(revision, &scope, instant, &summary.timezone, Instant::now()),
            (None, None)
        ));
    }
    Ok(())
}

#[test]
fn retries_observe_external_commits_and_reject_newer_schema_even_when_warm() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    let reader = Reader::default();
    let read = || {
        reader
            .summary(
                fixture.paths(),
                &Scope::default(),
                cutoff(),
                &Cancel::default(),
            )
            .map(|s| s.tokens)
    };
    let db = fixture.store().open_connection()?;
    assert_eq!(read(), Ok(1));
    db.execute_batch("BEGIN; UPDATE usage_event SET total_tokens=17;")?;
    assert_eq!(read(), Ok(1));
    db.execute_batch("COMMIT")?;
    assert_eq!(read(), Ok(17));
    db.execute_batch("UPDATE usage_event SET total_tokens=-1")?;
    assert_eq!(read(), Err(LoadError::Failed));
    db.execute_batch("UPDATE usage_event SET total_tokens=9")?;
    assert_eq!(read(), Ok(9));
    db.execute_batch("UPDATE meta SET value='999999' WHERE key='schema_version'")?;
    assert_eq!(read(), Err(LoadError::TooNew));
    assert_eq!(
        reader
            .options(fixture.paths(), &Cancel::default())
            .unwrap_err(),
        LoadError::TooNew
    );
    Ok(())
}

#[test]
fn antigravity_product_filters_show_only_the_selected_history() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    for (source, tokens) in [
        ("antigravity", 2),
        ("antigravity_ide", 4),
        ("antigravity_app", 8),
    ] {
        fixture.seed_event(SeedEvent {
            event_key: source,
            source,
            input_tokens: tokens,
            total_tokens: tokens,
            ..Default::default()
        })?;
    }
    let reader = Reader::default();
    let cancel = Cancel::default();
    let options = reader.options(fixture.paths(), &cancel).unwrap();
    for (label, tokens) in [
        ("Antigravity CLI", 2),
        ("Antigravity IDE", 4),
        ("Antigravity App", 8),
    ] {
        let (source, _) = options
            .sources
            .iter()
            .find(|(_, name)| name == label)
            .unwrap();
        let scope = Scope {
            source: source.clone(),
            ..Scope::default()
        };
        let summary = reader
            .summary(fixture.paths(), &scope, cutoff(), &cancel)
            .unwrap();
        assert_eq!((summary.events, summary.tokens), (1, tokens), "{label}");
    }
    Ok(())
}

#[test]
fn active_projection_rereads_a_raced_snapshot_but_never_chases_a_writer() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    let reader = Reader::default();
    let read = |writes: usize, supersede| {
        let writer = fixture.store().open_connection().unwrap();
        let cancel = Cancel::default();
        let token = cancel.clone();
        let mut attempts = 0;
        reader.read_projection(fixture.paths(), &cancel, move |request| {
            let dashboard = request.dashboard(Default::default())?;
            let totals = dashboard.statistics_summary(&QueryFilter::default())?;
            attempts += 1;
            if attempts <= writes {
                writer.execute_batch("UPDATE usage_event SET total_tokens=total_tokens+1")?;
                if supersede {
                    token.cancel();
                }
            }
            Ok(totals.total_tokens)
        })
    };

    assert_eq!(read(1, false), Ok(2));
    assert_eq!(read(1, true), Err(LoadError::Cancelled));
    assert_eq!(read(2, false), Err(LoadError::Changed));
    assert_eq!(read(0, false), Ok(5));
    Ok(())
}

#[test]
fn options_follow_buckets_without_changing_authoritative_event_totals() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    let reader = Reader::default();
    let options = || reader.options(fixture.paths(), &Cancel::default()).unwrap();
    let initial = options();
    assert_eq!(initial.sources, [("codex".into(), "Codex".into())]);
    assert_eq!(initial.models, [("gpt-5".into(), "gpt-5".into())]);
    assert_eq!(initial.hosts, [("local".into(), "local".into())]);
    assert_eq!(
        initial.projects,
        [("project-test".into(), "Project Test".into())]
    );

    let writer = fixture.store().open_connection()?;
    let changed = reader.read(fixture.paths(), &Cancel::default(), move |request| {
        let dashboard = request.dashboard(Default::default())?;
        let rows = dashboard.model_breakdown(&QueryFilter::default())?;
        writer.execute_batch(
            "UPDATE usage_bucket_30m SET model='new-model', project_label='', total_tokens=37",
        )?;
        Ok(rows)
    });
    assert_eq!(changed.unwrap_err(), LoadError::Changed);
    let updated = options();
    assert_eq!(updated.models, [("new-model".into(), "new-model".into())]);
    assert_eq!(
        updated.projects,
        [("project-test".into(), "project-test".into())]
    );
    let summary = reader
        .summary(
            fixture.paths(),
            &Scope::default(),
            cutoff(),
            &Cancel::default(),
        )
        .unwrap();
    assert_eq!(summary.tokens, 1);
    Ok(())
}

// rusqlite's optional backup wrapper isn't enabled. Exercise the SQLite online
// backup API directly rather than copying a live database without its WAL.
fn backup(source: &Connection, target: &mut Connection) {
    // SAFETY: distinct live, exclusively controlled connections; the backup is
    // finalized before either handle can be used again, including on step error.
    unsafe {
        let backup = ffi::sqlite3_backup_init(
            target.handle(),
            c"main".as_ptr(),
            source.handle(),
            c"main".as_ptr(),
        );
        assert!(!backup.is_null());
        let step = ffi::sqlite3_backup_step(backup, -1);
        let finish = ffi::sqlite3_backup_finish(backup);
        assert_eq!(step, ffi::SQLITE_DONE);
        assert_eq!(finish, ffi::SQLITE_OK);
    }
}

#[test]
fn online_restore_with_the_same_database_id_and_revision_invalidates_results() -> anyhow::Result<()>
{
    let fixture = Fixture::new()?;
    fixture.seed_event(SeedEvent::default())?;
    let mut db = fixture.store().open_connection()?;
    let mut image = Connection::open(fixture.paths().backups_dir.join("image.db"))?;
    backup(&db, &mut image);
    // Two histories branching at the same revision, with one update each.
    db.execute_batch(
        "UPDATE usage_event SET total_tokens=8; UPDATE usage_bucket_30m SET model='gpt-5'",
    )?;
    image.execute_batch(
        "UPDATE usage_event SET total_tokens=42; UPDATE usage_bucket_30m SET model='restored'",
    )?;
    let reader = Reader::default();
    let read = || {
        reader
            .summary(
                fixture.paths(),
                &Scope::default(),
                cutoff(),
                &Cancel::default(),
            )
            .unwrap()
            .tokens
    };
    let models = || {
        reader
            .options(fixture.paths(), &Cancel::default())
            .unwrap()
            .models
    };
    assert_eq!(read(), 8);
    assert_eq!(models(), [("gpt-5".into(), "gpt-5".into())]);
    backup(&image, &mut db);
    assert_eq!(read(), 42);
    assert_eq!(models(), [("restored".into(), "restored".into())]);
    Ok(())
}

#[cfg(windows)]
#[test]
fn replacing_the_profile_at_the_same_path_cannot_reuse_a_summary() -> anyhow::Result<()> {
    let first = Fixture::new()?;
    first.seed_event(SeedEvent::default())?;
    let replacement = Fixture::new()?;
    let mut second = replacement.store().open_connection()?;
    backup(&first.store().open_connection()?, &mut second);
    first.store().open_connection()?.execute_batch(
        "UPDATE usage_event SET total_tokens=17; UPDATE usage_bucket_30m SET model='gpt-5'",
    )?;
    second.execute_batch(
        "UPDATE usage_event SET total_tokens=26; UPDATE usage_bucket_30m SET model='other'",
    )?;
    // Windows denies unlinking an open SQLite file. Retarget its directory
    // junction instead, as in the shared UsageRevisionObserver contract.
    let temp = tempfile::tempdir()?;
    let paths = AppPaths::with_root(temp.path().join("profile"))?;
    let reader = Reader::default();
    for (fixture, expected, model) in [(&first, 17, "gpt-5"), (&replacement, 26, "other")] {
        let output = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&paths.root_dir)
            .arg(&fixture.paths().root_dir)
            .output()?;
        anyhow::ensure!(output.status.success(), "fixture junction: {output:?}");
        let result = reader.summary(&paths, &Scope::default(), cutoff(), &Cancel::default());
        let options = reader.options(&paths, &Cancel::default());
        std::fs::remove_dir(&paths.root_dir)?;
        assert_eq!(result.unwrap().tokens, expected);
        assert_eq!(options.unwrap().models, [(model.into(), model.into())]);
    }
    Ok(())
}
