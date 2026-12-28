//! Exact desktop rollups. The serialized explorer keeps its original sum-of-groups contract.
use super::*;
use crate::query::top_sessions::report_session_identity_sql;

/// Display values for the integer metrics. Positions match the report's rows and series.
#[derive(Debug, Default)]
pub struct ExplorerIntegers {
    pub total: i64,
    pub rows: Vec<i64>,
    pub series: Vec<i64>,
}

/// A single snapshot for the analysis workspace. Use integers for labels and
/// the report's floating point values for relative chart lengths.
#[derive(Debug)]
pub struct ExplorerAnalysis {
    pub report: ExplorerReport,
    pub integers: Option<ExplorerIntegers>,
}

impl Dashboard {
    /// Count overlapping sessions independently in the full range, each
    /// group, the union of hidden groups and each displayed time bucket.
    pub fn explorer_analysis(&self, query: &ExplorerQuery) -> Result<ExplorerAnalysis> {
        self.with_read_snapshot(|| {
            let sanitized = sanitize_query(query);
            let query = WindowExplorerQuery {
                filter: self.window.bind(&sanitized.filter),
                query: &sanitized,
            };
            let strategy = choose_strategy(&query);
            if unsupported_reason(&query).is_some()
                || query.metric == ExplorerMetric::AttributedCostUsd
                || (strategy == ExplorerStrategy::Attribution
                    && query.metric == ExplorerMetric::TotalTokens
                    && selected_component(&query).is_none())
                || strategy == ExplorerStrategy::Turn
            {
                return Ok(ExplorerAnalysis {
                    report: load_report(self, &query, true)?,
                    integers: None,
                });
            }
            let scope = capability_scope(&self.conn, &query, strategy)?;
            let (facts, params) = if strategy == ExplorerStrategy::Attribution {
                let group = selected_component(&query)
                    .unwrap_or_else(|| attribution_group_spec(query.group_by));
                let measure = match query.metric {
                    ExplorerMetric::Sessions => report_session_identity_sql("a"),
                    ExplorerMetric::Turns => "a.turn_key".into(),
                    ExplorerMetric::TotalTokens => query
                        .filters
                        .token_type
                        .expect("selected component")
                        .attributed_expr()
                        .into(),
                    _ => "a.call_count".into(),
                };
                attribution_outer_sql(
                    &query,
                    &scope,
                    &format!(
                        "SELECT {} AS group_key, {} AS label, {} AS bucket, {measure} AS amount
                     FROM attributed_rows a",
                        group.key_expr,
                        group.label_expr,
                        bucket_expr(query.granularity, "a.occurred_at", &query.filter),
                    ),
                )?
            } else {
                event_facts(&query, strategy)
            };
            rollup_report(&self.conn, &query, scope, facts, params)
        })
    }
}

// A filter on the grouping dimension restricts the legend as well as
// the measure. Do not rank all five components then discard the first four.
fn selected_component(query: &ExplorerQuery) -> Option<GroupSpec> {
    if query.group_by != ExplorerDimension::TokenType {
        return None;
    }
    let literal = match query.filters.token_type? {
        ExplorerTokenType::Input => "'input'",
        ExplorerTokenType::Output => "'output'",
        ExplorerTokenType::CacheRead => "'cache_read'",
        ExplorerTokenType::CacheCreation => "'cache_creation'",
        ExplorerTokenType::ReasoningOutput => "'reasoning_output'",
    };
    Some(GroupSpec {
        key_expr: literal.into(),
        label_expr: literal.into(),
    })
}

fn event_facts(query: &WindowExplorerQuery, strategy: ExplorerStrategy) -> (String, Vec<Value>) {
    if strategy == ExplorerStrategy::Bucket {
        let filter = query.filter.bucket_filter(Some("b"));
        let group = bucket_group_spec(query.group_by);
        let measure = if query.metric == ExplorerMetric::Calls {
            "b.event_count"
        } else {
            "b.total_tokens"
        };
        return (
            format!(
                "SELECT {} AS group_key, {} AS label, {} AS bucket, {measure} AS amount
             FROM {} b {}",
                group.key_expr,
                group.label_expr,
                bucket_expr(query.granularity, "b.hour_start", &query.filter),
                filter.bucket_rows(),
                filter.where_sql()
            ),
            filter.into_params(),
        );
    }

    let mut filter = query.filter.event_filter(Some("e"));
    apply_session_filter(&mut filter, Some("e"), query.filters.session_id.as_deref());
    let bucket = bucket_expr(query.granularity, "e.event_at", &query.filter);
    let sql = if query.group_by == ExplorerDimension::TokenType
        && query.filters.token_type.is_none()
    {
        // Expand the five components only after reducing each period. SQLite
        // keeps JSON integers intact and the input filter is bound just once.
        format!(
            "SELECT c.key AS group_key, c.key AS label, bucket, c.value AS amount
             FROM (SELECT {bucket} AS bucket,
                json_object('input', SUM(input_tokens), 'cache_read', SUM(cache_read_tokens),
                            'cache_creation', SUM(cache_creation_tokens), 'output', SUM(output_tokens),
                            'reasoning_output', SUM(reasoning_output_tokens)) AS components
                FROM usage_event e {} GROUP BY bucket) CROSS JOIN json_each(components) c",
            filter.where_sql()
        )
    } else {
        let group = selected_component(query).unwrap_or_else(|| event_group_spec(query.group_by));
        let measure = match query.metric {
            ExplorerMetric::Sessions => report_session_identity_sql("e"),
            ExplorerMetric::Calls => "1".into(),
            _ => query
                .filters
                .token_type
                .map(|token| token.event_expr("e"))
                .unwrap_or("e.total_tokens")
                .into(),
        };
        format!(
            "SELECT {} AS group_key, {} AS label, {bucket} AS bucket, {measure} AS amount
             FROM usage_event e {}",
            group.key_expr,
            group.label_expr,
            filter.where_sql()
        )
    };
    (sql, filter.into_params())
}

fn rollup_report(
    conn: &Connection,
    query: &WindowExplorerQuery,
    scope: CapabilityScope,
    facts: String,
    params: Vec<Value>,
) -> Result<ExplorerAnalysis> {
    let aggregate = if matches!(
        query.metric,
        ExplorerMetric::Sessions | ExplorerMetric::Turns
    ) {
        "COUNT(DISTINCT amount)"
    } else {
        "COALESCE(SUM(amount), 0)"
    };
    // NULL here means no match in the top N. A real "__other__" key remains
    // distinct from the synthetic row even when they share a time bucket.
    let other = if query.include_other {
        format!(
            "UNION ALL SELECT 2, NULL, NULL, NULL, {aggregate}, NULL
                 FROM classified WHERE group_key IS NULL HAVING COUNT(*) > 0"
        )
    } else {
        String::new()
    };
    let series = if query.granularity == ExplorerGranularity::Total {
        String::new()
    } else {
        let visible = if query.include_other {
            ""
        } else {
            "WHERE group_key IS NOT NULL"
        };
        format!(
            "UNION ALL SELECT 3, bucket, group_key, label, {aggregate}, NULL
                 FROM classified {visible} GROUP BY bucket, group_key"
        )
    };
    let sql = format!(
        "WITH facts AS ({facts}),
         leaders AS (
           SELECT group_key, MIN(label) AS label, {aggregate} AS value
           FROM facts GROUP BY group_key
           ORDER BY value DESC, label, group_key LIMIT {}
         ), classified AS (
           SELECT bucket, leaders.group_key, leaders.label, amount
           FROM facts LEFT JOIN leaders USING (group_key)
         )
         SELECT * FROM (
           SELECT 0 AS kind, NULL AS bucket, NULL AS group_key, NULL AS label, {aggregate} AS value, COUNT(*) AS observations FROM facts
           UNION ALL SELECT 1, NULL, group_key, label, value, NULL FROM leaders
           {other}
           {series}
         ) ORDER BY kind, bucket, CASE WHEN kind=1 THEN value END DESC,
                    CASE WHEN kind=1 THEN label END, group_key",
        query.limit
    );
    let mut samples = scope.events;
    let mut payload = empty_payload(query, scope.support.clone(), scope.support.reason);
    let attributed = choose_strategy(query) == ExplorerStrategy::Attribution;
    let mut integers = (!(attributed && query.metric == ExplorerMetric::TotalTokens))
        .then(ExplorerIntegers::default);
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(params))?;
    while let Some(row) = rows.next()? {
        let kind: i64 = row.get(0)?;
        let value: f64 = row.get(4)?;
        if let Some(exact) = &mut integers {
            let amount: i64 = row.get(4)?;
            match kind {
                0 => exact.total = amount,
                3 => exact.series.push(amount),
                _ => exact.rows.push(amount),
            }
        }
        if kind == 0 {
            if attributed {
                samples = row.get(5)?;
            }
            payload.totals.value = value;
            continue;
        }
        let key: Option<String> = row.get(2)?;
        let is_other = key.is_none();
        let key = key.unwrap_or_else(|| OTHER_KEY.into());
        let label = row
            .get::<_, Option<String>>(3)?
            .unwrap_or_else(|| OTHER_LABEL.into());
        if kind == 3 {
            payload.series.push(ExplorerSeriesPoint {
                bucket: row.get(1)?,
                key,
                label,
                value,
                is_other,
            });
        } else {
            payload.rows.push(ExplorerRow {
                key,
                label,
                value,
                share: share(value, payload.totals.value),
                is_other,
            });
        }
    }
    Ok(ExplorerAnalysis {
        report: ExplorerReport {
            payload,
            samples,
            omitted_sources: scope.omitted_sources,
            pricing: None,
        },
        integers,
    })
}
