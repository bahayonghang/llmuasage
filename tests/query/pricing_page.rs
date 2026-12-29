use anyhow::Result;
use llmusage::{
    Dashboard, Fixture, QueryFilter, ReportTimezone, SeedEvent, SourceKind,
    query::{PricingGroup, StatisticsWindow},
};

#[test]
fn pricing_pages_match_the_exact_filtered_full_report_across_sources() -> Result<()> {
    let f = Fixture::new()?;
    for (id, source, project, model, at, status, cost) in [
        (
            "early",
            "codex",
            "a",
            "shared",
            "2026-05-06T12:14:59Z",
            "static",
            1.0,
        ),
        (
            "other",
            "codex",
            "b",
            "shared",
            "2026-05-06T12:15:00Z",
            "static",
            1.0,
        ),
        (
            "zero",
            "codex",
            "a",
            "shared",
            "2026-05-06T12:15:01Z",
            "snapshot",
            0.0,
        ),
        (
            "reported",
            "omp",
            "a",
            "shared",
            "2026-05-07T01:00:00Z",
            "source_reported",
            0.125,
        ),
        (
            "unknown",
            "omp",
            "a",
            "unlisted",
            "2026-05-07T12:14:00Z",
            "unpriced",
            0.0,
        ),
        (
            "late",
            "codex",
            "a",
            "shared",
            "2026-05-07T12:16:00Z",
            "static",
            1.0,
        ),
    ] {
        f.seed_event(SeedEvent {
            event_key: id,
            source,
            project_hash: project,
            model,
            event_at: at,
            pricing_status: status,
            cost_with_cache_usd: cost,
            ..Default::default()
        })?;
    }
    let window = StatisticsWindow::parse(Some("rolling24h"), Some("2026-05-07T12:15:00Z"))
        .map_err(anyhow::Error::msg)?;
    let db = Dashboard::open(f.store())?.with_statistics_window(window);
    let filter = QueryFilter {
        host_id: Some("local".into()),
        project_hash: Some("a".into()),
        timezone: ReportTimezone::Utc,
        ..Default::default()
    };
    let old = db.cost_breakdown(&filter)?;
    assert_eq!(old.len(), 3);
    for (page, line) in old.iter().enumerate() {
        let new = db.pricing_page(&filter, PricingGroup::SourceModel, page, 1)?;
        assert_eq!((new.page, new.total, new.rows.len()), (page, 3, 1));
        let row = &new.rows[0];
        assert_eq!(row.source.as_deref(), Some(line.source.as_str()));
        assert_eq!(row.model, line.model);
        assert_eq!(row.events, line.event_count);
        assert_eq!(row.total_tokens, line.total_tokens);
        let exact = db.statistics_summary(&QueryFilter {
            source: SourceKind::parse_id(&line.source),
            model: Some(line.model.clone()),
            ..filter.clone()
        })?;
        assert_eq!(row.priced, exact.priced_records);
        assert_eq!(row.cost_usd, exact.cost_usd);
    }
    let models = db.pricing_page(&filter, PricingGroup::Model, 0, 6)?;
    assert_eq!(models.total, 2);
    assert_eq!(models.rows[0].source, None);
    assert_eq!(models.rows[0].pricing, "mixed");
    assert_eq!(models.rows[0].priced, 2);
    assert_eq!(models.rows[0].cost_usd, Some(0.125));
    assert_eq!(models.rows[1].cost_usd, None);
    let empty = db.pricing_page(
        &QueryFilter {
            model: Some("none".into()),
            ..filter
        },
        PricingGroup::Model,
        5,
        6,
    )?;
    assert_eq!((empty.page, empty.total, empty.rows.len()), (0, 0, 0));
    Ok(())
}
