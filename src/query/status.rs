//! Bounded status projections. Keep the full breakdown and report APIs intact.
use rusqlite::params_from_iter;

use super::{Dashboard, QueryFilter, statistics::PRICED};
use crate::{
    error::Result, models::SourceKind, sources::registered_source_descriptors, store::Store,
};

/// Model totals combine sources. Cost lines keep each source separate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PricingGroup {
    Model,
    SourceModel,
}

/// Pricing coverage and token components of one ordered group.
#[derive(Debug)]
pub struct PricingRow {
    /// Absent only for the combined model view.
    pub source: Option<String>,
    pub model: String,
    pub total_tokens: i64,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub reasoning: i64,
    pub events: i64,
    pub pricing: String,
    pub priced: i64,
    /// None when no event has a known price. An explicit zero remains Some(0).
    pub cost_usd: Option<f64>,
}

/// One page and the number of groups from the same statement.
#[derive(Debug, Default)]
pub struct PricingPage {
    pub page: usize,
    pub total: usize,
    pub rows: Vec<PricingRow>,
}

impl Dashboard {
    /// Zero-based, clamped to the last page. Page sizes are bounded to 1..=100.
    /// As in the full reports, homogeneous model lines use bucket prices.
    /// Cost lines and mixed models need exact event coverage, including zero.
    pub fn pricing_page(
        &self,
        filter: &QueryFilter,
        group: PricingGroup,
        page: usize,
        page_size: usize,
    ) -> Result<PricingPage> {
        let scope = self.window.bind(filter);
        let buckets = scope.bucket_filter(None);
        let mut events = scope.event_filter(None);
        let (source, selection) = match group {
            PricingGroup::SourceModel => (
                "source",
                "(source, model) IN (SELECT origin, model FROM requested)",
            ),
            PricingGroup::Model => ("NULL", "model IN (SELECT model FROM requested)"),
        };
        events.push_raw(selection);
        let size = page_size.clamp(1, 100);
        let page = page.min(i64::MAX as usize);
        // Rank before fetching coverage, then batch only the visible groups.
        // The single-row outer loop avoids touching usage_event on a model
        // page that has no mixed rows, even without an index on model.
        let sql = format!(
            "WITH grouped(origin, model, tokens, input, output, hits, writes, reasoning,
                          events, pricing, usd) AS (
                SELECT {source}, model, SUM(total_tokens), SUM(input_tokens), SUM(output_tokens),
                       SUM(cache_read_tokens), SUM(cache_creation_tokens),
                       SUM(reasoning_output_tokens), SUM(event_count),
                       CASE WHEN MIN(pricing_status) = MAX(pricing_status)
                            THEN MAX(pricing_status) ELSE 'mixed' END,
                       SUM(cost_with_cache_usd)
                FROM {} {}
                GROUP BY {source}, model
            ), ranked AS (
                SELECT grouped.*, COUNT(*) OVER () AS n,
                       ROW_NUMBER() OVER (ORDER BY tokens DESC, origin, model) - 1 AS pos
                FROM grouped
            ), visible AS MATERIALIZED (
                SELECT * FROM ranked WHERE pos / {size} = MIN({page}, (n - 1) / {size})
            ), requested AS (
                SELECT origin, model FROM visible WHERE origin IS NOT NULL OR pricing = 'mixed'
            ), coverage AS (
                SELECT {source} AS origin, model, COUNT(*) FILTER (WHERE {PRICED}) AS priced,
                       SUM(cost_with_cache_usd) FILTER (WHERE {PRICED}) AS usd
                FROM (SELECT 1 FROM requested LIMIT 1) CROSS JOIN usage_event {}
                GROUP BY {source}, model
            )
            SELECT v.origin, v.model, v.tokens, v.input, v.output, v.hits, v.writes,
                   v.reasoning, v.events, v.pricing,
                   CASE WHEN v.origin IS NOT NULL OR v.pricing = 'mixed' THEN COALESCE(c.priced, 0)
                        WHEN v.pricing = 'unpriced' THEN 0 ELSE v.events END,
                   CASE WHEN v.origin IS NOT NULL OR v.pricing = 'mixed' THEN c.usd
                        WHEN v.pricing != 'unpriced' THEN v.usd END,
                   v.n
            FROM visible v LEFT JOIN coverage c ON c.origin IS v.origin AND c.model = v.model
            ORDER BY v.pos",
            buckets.bucket_rows(),
            buckets.where_sql(),
            events.where_sql(),
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let params = buckets.params().iter().chain(events.params());
        let mut rows = stmt.query(params_from_iter(params))?;
        let mut result = PricingPage::default();
        while let Some(row) = rows.next()? {
            let count: i64 = row.get(12)?;
            result.total = usize::try_from(count)
                .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(12, count))?;
            result.page = page.min((result.total - 1) / size);
            result.rows.push(PricingRow {
                source: row.get(0)?,
                model: row.get(1)?,
                total_tokens: row.get(2)?,
                input: row.get(3)?,
                output: row.get(4)?,
                cache_read: row.get(5)?,
                cache_write: row.get(6)?,
                reasoning: row.get(7)?,
                events: row.get(8)?,
                pricing: row.get(9)?,
                priced: row.get(10)?,
                cost_usd: row.get(11)?,
            });
        }
        Ok(result)
    }

    /// Check the selected parsers on this dashboard's interruptible connection.
    /// Reuse the store's full, partial, and local-only history rules verbatim.
    pub fn legacy_sources(&self, selected: Option<SourceKind>) -> Result<Vec<&'static str>> {
        self.with_read_snapshot(|| {
            let mut legacy = Vec::new();
            for source in registered_source_descriptors() {
                if source.capabilities.parser
                    && selected.is_none_or(|id| id == source.kind)
                    && Store::has_legacy_token_accounting_in(&self.conn, source.kind)?
                {
                    legacy.push(source.stable_id);
                }
            }
            Ok(legacy)
        })
    }
}
