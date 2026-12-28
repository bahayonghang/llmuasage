use chrono::{DateTime, Utc};
use llmusage::{
    AppPaths,
    query::{ExplorerAnalysis, ExplorerCount, ExplorerCounts, ExplorerQuery, ExplorerReport},
};

use super::{Budget, Cancel, LOAD_TIMEOUT, LoadError, Reader};
use crate::scope::Scope;

#[derive(Debug)]
pub(crate) struct Usage {
    pub revision: String,
    pub report: ExplorerReport,
    pub timezone: String,
    pub counts: Option<ExplorerCounts>,
    pub series_peak: Peak,
    pub rank_peak: Peak,
}

#[derive(Debug)]
pub(crate) struct Peak {
    pub value: f64,
    pub count: Option<ExplorerCount>,
}

impl Peak {
    fn new(values: impl Iterator<Item = f64>, counts: Option<&[ExplorerCount]>) -> Self {
        let value = values.fold(0., f64::max);
        let count = counts.and_then(|items| items.iter().max().cloned());
        Self { value, count }
    }
}

impl Reader {
    pub(crate) fn usage(
        &self,
        paths: &AppPaths,
        scope: Scope,
        cutoff: DateTime<Utc>,
        mut query: ExplorerQuery,
        cancel: &Cancel,
    ) -> Result<Usage, LoadError> {
        let budget = Budget::foreground(LOAD_TIMEOUT);
        self.project(paths, cancel, budget, move |read| {
            let applied = scope.resolve(cutoff).map_err(|_| LoadError::Failed)?;
            query.filter = applied.filter;
            let dashboard = read.dashboard(applied.window)?;
            let ExplorerAnalysis { report, counts } = dashboard.explorer_analysis(&query)?;
            Ok(Usage {
                revision: read.revision.to_owned(),
                series_peak: Peak::new(
                    report.payload.series.iter().map(|point| point.value),
                    counts.as_ref().map(|values| values.series.as_slice()),
                ),
                rank_peak: Peak::new(
                    report.payload.rows.iter().map(|row| row.value),
                    counts.as_ref().map(|values| values.rows.as_slice()),
                ),
                counts,
                report,
                timezone: applied.timezone,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use llmusage::{
        Dashboard, QueryFilter, ReportTimezone, SourceKind,
        query::{ExplorerDimension, ExplorerFilters, ExplorerMetric, ExplorerQuery},
        testing::{Fixture, SeedEvent},
    };

    use super::super::{Cancel, Reader};
    use crate::scope::Scope;

    #[test]
    fn scale_preserves_the_larger_count_when_lengths_tie() {
        let exact = 9_007_199_254_740_993_i64;
        let counts = [
            super::ExplorerCount::from(exact - 1),
            super::ExplorerCount::from(exact),
        ];
        let peak = super::Peak::new([exact as f64, exact as f64].into_iter(), Some(&counts));
        assert_eq!(peak.count.as_ref(), Some(&counts[1]));
    }

    fn scoped() -> Scope {
        Scope {
            preset: "custom".into(),
            since: "2026-11-01".into(),
            until: "2026-11-01".into(),
            source: "codex".into(),
            model: "demo".into(),
            host_id: "local".into(),
            project_hash: "project-test".into(),
            timezone: "America/New_York".into(),
        }
    }

    fn cutoff() -> chrono::DateTime<chrono::Utc> {
        "2026-11-05T12:00:00Z".parse().unwrap()
    }

    #[test]
    fn cost_coverage_distinguishes_unknown_free_and_partial_even_in_other() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        for (key, session, at, status, amount) in [
            ("a", "paid", "2026-11-01T04:00:00Z", "static", 0.375),
            ("b", "paid", "2026-11-02T04:59:59Z", "unpriced", 88.),
            ("c", "free", "2026-11-01T08:00:00Z", "snapshot", 0.),
            ("d", "unknown", "2026-11-01T09:00:00Z", "unpriced", 0.),
            ("e", "outside", "2026-11-02T05:00:00Z", "static", 9.),
        ] {
            fixture.seed_event(SeedEvent {
                event_key: key,
                session_id: Some(session),
                event_at: at,
                pricing_status: status,
                cost_with_cache_usd: amount,
                model: "demo",
                ..Default::default()
            })?;
        }
        let reader = Reader::default();
        let mut query = ExplorerQuery {
            group_by: ExplorerDimension::Session,
            limit: 1,
            ..Default::default()
        };
        let load = |q: &ExplorerQuery| {
            reader
                .usage(
                    fixture.paths(),
                    scoped(),
                    cutoff(),
                    q.clone(),
                    &Cancel::default(),
                )
                .unwrap()
                .report
        };
        let report = load(&query);
        let prices = report.pricing.unwrap();
        assert_eq!((report.samples, prices.total.priced), (4, 2));
        assert_eq!(report.payload.totals.value, 0.375);
        assert_eq!(report.payload.rows[0].key, "codex:paid");
        assert_eq!((prices.rows[0].samples, prices.rows[0].priced), (2, 1));
        assert!(report.payload.rows[1].is_other);
        assert_eq!((prices.rows[1].samples, prices.rows[1].priced), (2, 1));
        assert_eq!(report.payload.series[0].bucket, "2026-11-01");
        assert!(report.payload.series[0].is_other);
        assert_eq!((prices.series[0].samples, prices.series[0].priced), (2, 1));
        query.filters.session_id = Some("unknown".into());
        let unknown = load(&query);
        assert_eq!(unknown.pricing.unwrap().total.priced, 0);
        assert_eq!(unknown.samples, 1);
        query.filters.session_id = Some("free".into());
        let free = load(&query);
        assert_eq!(free.pricing.unwrap().total.priced, 1);
        assert_eq!(free.payload.totals.value, 0.);
        Ok(())
    }

    #[test]
    fn sibling_shares_survive_filtering_and_non_tool_events_keep_their_cost() -> anyhow::Result<()>
    {
        use llmusage::query::{ExplorerGranularity, ExplorerTokenType};

        let fixture = Fixture::new()?;
        for (key, session, amount) in [("multi", "s", 0.75), ("solo", "s", 0.25), ("out", "x", 8.)]
        {
            fixture.seed_event(SeedEvent {
                event_key: key,
                session_id: Some(session),
                model: "demo",
                event_at: "2026-11-01T06:15:00Z",
                input_tokens: 6,
                cache_read_tokens: 7,
                total_tokens: 13,
                pricing_status: "static",
                cost_with_cache_usd: amount,
                ..Default::default()
            })?;
        }
        fixture.store().open_connection()?.execute_batch(
            "INSERT INTO usage_tool_call(
                tool_call_key,turn_key,event_key,source,session_id,source_path_hash,project_hash,
                model,occurred_at,tool_name,tool_kind,input_fingerprint,safe_preview,created_at)
             VALUES ('r','turn:multi','multi','codex','s','s','project-test',
                     'demo','2026-11-01T06:15:00Z','Read','read','r','Read',''),
                    ('e','turn:multi','multi','codex','s','s','project-test',
                     'demo','2026-11-01T06:15:00Z','Edit','edit','e','Edit','');",
        )?;
        let reader = Reader::default();
        let load = |q: &ExplorerQuery| {
            reader
                .usage(
                    fixture.paths(),
                    scoped(),
                    cutoff(),
                    q.clone(),
                    &Cancel::default(),
                )
                .unwrap()
        };
        let mut query = ExplorerQuery {
            group_by: ExplorerDimension::Tool,
            filters: ExplorerFilters {
                session_id: Some("s".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let native = load(&query);
        assert_eq!(native.timezone, "America/New_York");
        assert_eq!(native.report.samples, 3);
        assert_eq!(native.report.pricing.unwrap().total.priced, 3);
        query.filter = scoped().resolve(cutoff())?.filter;
        let web = Dashboard::open(fixture.store())?.explorer(&query)?;
        for payload in [&native.report.payload, &web] {
            assert_eq!(payload.totals.value, 1.);
            let rows: Vec<_> = payload
                .rows
                .iter()
                .map(|r| (r.key.as_str(), r.value))
                .collect();
            assert_eq!(
                rows,
                [("Edit", 0.375), ("Read", 0.375), ("(non-tool)", 0.25)]
            );
            assert_eq!(payload.series[0].key, "(non-tool)");
            assert_eq!(payload.series[0].value, 0.25);
        }
        query.filters.is_tool = Some(true);
        assert_eq!(load(&query).report.payload.totals.value, 0.75);
        query.filters.tool_kind = Some("read".into());
        query.filters.tool_name = Some("Read".into());
        query.granularity = ExplorerGranularity::Total;
        let read = load(&query).report;
        assert_eq!(read.samples, 1);
        assert_eq!(read.payload.totals.value, 0.375);
        assert!(read.payload.series.is_empty());
        query.filters.token_type = Some(ExplorerTokenType::CacheRead);
        assert_eq!(load(&query).report.payload.support.level, "unsupported");
        query.metric = ExplorerMetric::TotalTokens;
        assert_eq!(load(&query).report.payload.totals.value, 3.5);
        query.granularity = ExplorerGranularity::Day;
        let read = load(&query);
        assert_eq!(read.series_peak.count.unwrap().to_string(), "3.5");
        assert_eq!(read.rank_peak.count.unwrap().to_string(), "3.5");
        query.filters.session_id = Some("missing".into());
        assert_eq!(load(&query).report.payload.support.level, "no_data");
        Ok(())
    }

    #[test]
    fn turn_coverage_keeps_partial_results_and_recovers_after_an_external_write()
    -> anyhow::Result<()> {
        use llmusage::query::ExplorerGranularity;

        let fixture = Fixture::new()?;
        let reader = Reader::default();
        let mut query = ExplorerQuery {
            group_by: ExplorerDimension::Model,
            metric: ExplorerMetric::Turns,
            granularity: ExplorerGranularity::Month,
            ..Default::default()
        };
        let load = |q: &ExplorerQuery| {
            reader
                .usage(
                    fixture.paths(),
                    Scope {
                        source: String::new(),
                        ..scoped()
                    },
                    cutoff(),
                    q.clone(),
                    &Cancel::default(),
                )
                .unwrap()
                .report
        };
        for source in ["codex", "claude"] {
            fixture.seed_event(SeedEvent {
                event_key: source,
                source,
                model: "demo",
                event_at: "2026-11-01T06:15:00Z",
                ..Default::default()
            })?;
        }
        let unsupported = load(&query);
        assert!(!unsupported.payload.support.supported);
        assert_eq!(unsupported.payload.support.level, "degraded");
        let db = fixture.store().open_connection()?;
        db.execute_batch(
            "INSERT INTO usage_turn(
                turn_key,source,session_id,source_path_hash,project_hash,primary_model,started_at,
                category,has_edits,retries,one_shot,call_count,input_tokens,cache_read_tokens,
                cache_creation_tokens,output_tokens,reasoning_output_tokens,total_tokens,created_at)
             VALUES ('turn:codex','codex','s','s','project-test','demo','2026-11-01T06:15:00Z',
                     'coding',0,0,1,1,1,0,0,0,0,1,'');",
        )?;
        let partial = load(&query);
        assert!(partial.payload.support.supported);
        assert_eq!(partial.payload.support.level, "degraded");
        assert!(
            partial
                .payload
                .warning
                .as_deref()
                .unwrap()
                .contains("claude")
        );
        assert_eq!(partial.samples, 1);
        assert_eq!(partial.payload.series[0].bucket, "2026-11");
        assert_eq!(partial.payload.series[0].value, 1.);

        query.metric = ExplorerMetric::Calls;
        query.granularity = ExplorerGranularity::Week;
        let all = load(&query);
        assert_eq!(all.payload.support.level, "normalized");
        assert_eq!(all.payload.totals.value, 2.);
        assert_eq!(all.payload.series[0].bucket, "2026-43");
        assert_eq!(all.payload.series[0].value, 2.);
        Ok(())
    }

    #[test]
    fn scoped_token_mix_keeps_cache_components_and_session_boundaries() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        for (key, session, source) in [
            ("a", "chosen", "codex"),
            ("b", "outside", "codex"),
            ("c", "chosen", "claude"),
        ] {
            fixture.seed_event(SeedEvent {
                event_key: key,
                source,
                session_id: Some(session),
                model: "demo",
                event_at: "2026-11-01T06:10:00Z",
                input_tokens: 11,
                cache_read_tokens: 7,
                cache_creation_tokens: 5,
                output_tokens: 4,
                reasoning_output_tokens: 1,
                total_tokens: 27,
                ..Default::default()
            })?;
        }
        let query = ExplorerQuery {
            filter: QueryFilter {
                source: Some(SourceKind::Codex),
                timezone: ReportTimezone::Utc,
                ..Default::default()
            },
            filters: ExplorerFilters {
                session_id: Some("chosen".into()),
                ..Default::default()
            },
            metric: ExplorerMetric::TotalTokens,
            group_by: ExplorerDimension::TokenType,
            ..Default::default()
        };
        let web = Dashboard::open(fixture.store())?.explorer(&query)?;
        assert_eq!(web.rows[1].key, "cache_read");
        assert_eq!(web.rows[1].value, 7.);
        assert_eq!(web.series[0].bucket, "2026-11-01");
        assert_eq!(web.series[0].key, "cache_creation");
        assert_eq!(web.series[0].value, 5.);
        let reader = Reader::default();
        let report = reader
            .usage(
                fixture.paths(),
                scoped(),
                cutoff(),
                query,
                &Cancel::default(),
            )
            .unwrap()
            .report;
        assert_eq!(report.samples, 1);
        assert_eq!(report.payload.rows[1].value, 7.);
        assert_eq!(report.payload.series[0].value, 5.);
        // The component mix includes reasoning as its own series. Without
        // that grouping the authoritative total is not a component sum.
        let query = ExplorerQuery {
            metric: ExplorerMetric::TotalTokens,
            filters: ExplorerFilters {
                session_id: Some("chosen".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let result = reader
            .usage(
                fixture.paths(),
                scoped(),
                cutoff(),
                query.clone(),
                &Cancel::default(),
            )
            .unwrap();
        assert_eq!(result.report.payload.totals.value, 27.);
        let cancel = Cancel::default();
        cancel.cancel();
        assert_eq!(
            reader
                .usage(fixture.paths(), scoped(), cutoff(), query, &cancel)
                .unwrap_err(),
            super::LoadError::Cancelled
        );
        Ok(())
    }
}
