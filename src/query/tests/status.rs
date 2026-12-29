use super::*;

#[test]
fn status_prices_preserve_mixed_coverage_in_one_read_per_page() -> Result<()> {
    use crate::query::PricingGroup;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static READS: AtomicUsize = AtomicUsize::new(0);
    fn capture(event: rusqlite::trace::TraceEvent<'_>) {
        if let rusqlite::trace::TraceEvent::Stmt(_, _) = event {
            READS.fetch_add(1, Ordering::Relaxed);
        }
    }

    let fixture = Fixture::new()?;
    for model in 0..7 {
        for (pricing_status, cost) in [
            ("unpriced", 0.0),
            ("snapshot", 0.0),
            ("source_reported", 0.125),
        ] {
            fixture.seed_event(SeedEvent {
                event_key: &format!("record-{model}-{pricing_status}"),
                model: &format!("synthetic-{model}"),
                pricing_status,
                cost_with_cache_usd: cost,
                ..Default::default()
            })?;
        }
    }
    let mut db = Dashboard::open(fixture.store())?;
    let filter = QueryFilter::default();
    let reference = db.cost_breakdown(&filter)?;
    assert_eq!(reference.len(), 7);
    for group in [PricingGroup::SourceModel, PricingGroup::Model] {
        for page in [0, 1, usize::MAX] {
            READS.store(0, Ordering::Relaxed);
            crate::testing::trace_statements(&mut db.conn, Some(capture));
            let actual = db.pricing_page(&filter, group, page, 6)?;
            crate::testing::trace_statements(&mut db.conn, None);
            assert_eq!(READS.load(Ordering::Relaxed), 1);
            assert_eq!(actual.total, 7);
            assert_eq!(actual.page, page.min(1));
            let expected = &reference[actual.page * 6..(actual.page * 6 + 6).min(7)];
            assert_eq!(actual.rows.len(), expected.len());
            for (row, old) in actual.rows.iter().zip(expected) {
                assert_eq!(row.model, old.model);
                assert_eq!(row.total_tokens, old.total_tokens);
                assert_eq!(row.events, 3);
                assert_eq!(row.priced, 2);
                assert_eq!(row.cost_usd, Some(0.125));
                assert_eq!(row.pricing, "mixed");
            }
        }
    }
    Ok(())
}

#[test]
fn status_health_checks_the_selected_parsers_on_the_bounded_connection() -> Result<()> {
    let fixture = Fixture::new()?;
    for source in ["codex", "claude", "opencode"] {
        fixture.seed_event(SeedEvent {
            event_key: source,
            source,
            ..Default::default()
        })?;
    }
    fixture
        .store()
        .mark_current_token_accounting(SourceKind::Codex)?;
    let db =
        Dashboard::open_with_busy_timeout(fixture.store(), std::time::Duration::from_millis(20))?;
    Store::reset_open_connection_counter();
    let mut all = db.legacy_sources(None)?;
    all.sort_unstable();
    assert_eq!(all, ["claude", "opencode"]);
    assert_eq!(db.legacy_sources(Some(SourceKind::Claude))?, ["claude"]);
    assert!(db.legacy_sources(Some(SourceKind::Codex))?.is_empty());
    assert_eq!(Store::open_connection_count(), 0);
    Ok(())
}

#[test]
fn status_models_keep_homogeneous_bucket_prices_but_costs_use_event_coverage() -> Result<()> {
    use crate::query::PricingGroup;
    let fixture = Fixture::new()?;
    for (model, pricing_status, cost) in [
        ("synthetic-unknown", "unpriced", 0.0),
        ("synthetic-static", "unpriced", 0.0),
        ("synthetic-free", "snapshot", 0.0),
        ("synthetic-reported", "source_reported", 0.125),
    ] {
        fixture.seed_event(SeedEvent {
            model,
            event_key: model,
            pricing_status,
            cost_with_cache_usd: cost,
            ..Default::default()
        })?;
    }
    // Like #98 main and stress, only the bucket has a computed static price.
    fixture.store().open_connection()?.execute(
        "UPDATE usage_bucket_30m SET pricing_status='static', cost_with_cache_usd=0.5
         WHERE model='synthetic-static'",
        [],
    )?;
    let db = Dashboard::open(fixture.store())?;
    let filter = QueryFilter::default();
    let old = db.model_breakdown(&filter)?;
    let models = db.pricing_page(&filter, PricingGroup::Model, 0, 6)?;
    let costs = db.pricing_page(&filter, PricingGroup::SourceModel, 0, 6)?;
    assert_eq!((models.total, costs.total), (4, 4));
    for ((model, cost), expected) in models.rows.iter().zip(&costs.rows).zip(&old) {
        assert_eq!(model.model, expected.model);
        assert_eq!(model.pricing, expected.pricing_status);
        let known = expected.pricing_status != "unpriced";
        assert_eq!(model.priced, i64::from(known));
        assert_eq!(
            model.cost_usd,
            known.then_some(expected.cost_with_cache_usd)
        );
        assert_eq!(cost.model, model.model);
        if expected.model == "synthetic-static" {
            assert_eq!((cost.priced, cost.cost_usd), (0, None));
            assert_eq!(model.cost_usd, Some(0.5));
        } else {
            assert_eq!((cost.priced, cost.cost_usd), (model.priced, model.cost_usd));
        }
    }
    Ok(())
}
