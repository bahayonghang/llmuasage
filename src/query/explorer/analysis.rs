//! Exact desktop rollups. The serialized explorer keeps its original sum-of-groups contract.
use super::*;
use crate::query::{statistics::PRICED, top_sessions::report_session_identity_sql};
use rusqlite::types::ValueRef;

/// Exact labels in report order. A fractional tool share has no integer
/// label. Its neighbours and the sum may still be whole token amounts.
#[derive(Debug, Default)]
pub struct ExplorerIntegers {
    pub total: Option<i64>,
    pub rows: Vec<Option<i64>>,
    pub series: Vec<Option<i64>>,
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
            if unsupported_reason(&query).is_some() {
                return Ok(ExplorerAnalysis {
                    report: load_report(self, &query, true)?,
                    integers: None,
                });
            }
            // A bucket cannot tell missing prices apart from known zeroes.
            let strategy = match choose_strategy(&query) {
                ExplorerStrategy::Bucket if query.metric == ExplorerMetric::AttributedCostUsd => {
                    ExplorerStrategy::Event
                }
                other => other,
            };
            let scope = capability_scope(&self.conn, &query, strategy)?;
            if !scope.support.supported {
                return Ok(ExplorerAnalysis {
                    report: ExplorerReport {
                        payload: empty_payload(&query, scope.support.clone(), scope.support.reason),
                        samples: 0,
                        pricing: None,
                        omitted_sources: scope.omitted_sources,
                    },
                    integers: None,
                });
            }
            let (facts, params) = match strategy {
                ExplorerStrategy::Attribution => attributed_facts(&query, &scope)?,
                ExplorerStrategy::Turn => turn_facts(&query, &scope),
                _ => event_facts(&query, strategy),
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

// The sessions report scopes IDs to a source, even when the user includes
// multiple hosts. Keep a friendly title separately from this stable key.
fn session_group(alias: &str, title: &str) -> GroupSpec {
    let key_expr = report_session_identity_sql(alias);
    GroupSpec {
        label_expr: format!("COALESCE(NULLIF({title}, ''), {key_expr})"),
        key_expr,
    }
}

fn turn_facts(query: &WindowExplorerQuery, scope: &CapabilityScope) -> (String, Vec<Value>) {
    let mut filter = query.filter.turn_filter(Some("t"));
    apply_session_filter(&mut filter, Some("t"), query.filters.session_id.as_deref());
    apply_source_scope(&mut filter, Some("t"), scope.allowed_sources.as_deref());
    let group = if query.group_by == ExplorerDimension::Session {
        session_group("t", "e.session_label")
    } else {
        turn_group_spec(query.group_by)
    };
    (
        format!(
            "SELECT {} AS group_key, {} AS label, {} AS bucket, t.turn_key AS amount
             FROM (SELECT *, substr(turn_key, 6) AS event_key FROM usage_turn) t
             LEFT JOIN usage_event e ON e.event_key=t.event_key {}",
            group.key_expr,
            group.label_expr,
            bucket_expr(query.granularity, "t.started_at", &query.filter),
            filter.where_sql()
        ),
        filter.into_params(),
    )
}

fn all_components(query: &ExplorerQuery) -> bool {
    query.group_by == ExplorerDimension::TokenType && query.filters.token_type.is_none()
}

fn tokens(query: &ExplorerQuery) -> &'static str {
    query
        .filters
        .token_type
        .map(|token| token.event_expr("e"))
        .unwrap_or("e.total_tokens")
}

fn attributed_facts(
    query: &WindowExplorerQuery,
    scope: &CapabilityScope,
) -> Result<(String, Vec<Value>)> {
    let group = match query.group_by {
        ExplorerDimension::Session => session_group("a", "a.session_label"),
        ExplorerDimension::TokenType => selected_component(query).unwrap_or_else(|| GroupSpec {
            key_expr: "c.key".into(),
            label_expr: "c.key".into(),
        }),
        _ => attribution_group_spec(query.group_by),
    };
    let mut source = String::from("attributed_rows a");
    let mut divisor = "";
    let measure = match query.metric {
        ExplorerMetric::Sessions => report_session_identity_sql("a"),
        ExplorerMetric::Turns => "a.turn_key".into(),
        ExplorerMetric::Calls => "a.call_count".into(),
        ExplorerMetric::AttributedCostUsd => {
            format!("CASE WHEN {PRICED} THEN a.attributed_cost_usd END")
        }
        ExplorerMetric::TotalTokens => {
            // The shared attribution CTE selects the calls and counts all
            // siblings before tool filters. Its floating-point shares cannot
            // recover the original integer, so take the numerator directly.
            source.push_str(
                " JOIN filtered_events e ON e.event_key=a.event_key
                LEFT JOIN event_tool_counts d ON d.event_key=a.event_key",
            );
            let amount = if all_components(query) {
                source.push_str(
                    " CROSS JOIN json_each(json_object(
                    'input',e.input_tokens, 'cache_read',e.cache_read_tokens,
                    'cache_creation',e.cache_creation_tokens, 'output',e.output_tokens,
                    'reasoning_output',e.reasoning_output_tokens)) c",
                );
                "c.value"
            } else {
                tokens(query)
            };
            divisor = ", COALESCE(d.tool_count,1) AS divisor";
            amount.into()
        }
    };
    attribution_outer_sql(
        query,
        scope,
        &format!(
            "SELECT {} AS group_key, {} AS label, {} AS bucket, {measure} AS amount{divisor}
             FROM {source}",
            group.key_expr,
            group.label_expr,
            bucket_expr(query.granularity, "a.occurred_at", &query.filter),
        ),
    )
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
    let sql = if all_components(query) {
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
        let group = if query.group_by == ExplorerDimension::Session {
            session_group("e", "e.session_label")
        } else {
            selected_component(query).unwrap_or_else(|| event_group_spec(query.group_by))
        };
        let measure = match query.metric {
            ExplorerMetric::Sessions => report_session_identity_sql("e"),
            ExplorerMetric::Calls => "1".into(),
            ExplorerMetric::AttributedCostUsd => {
                format!("CASE WHEN {PRICED} THEN e.cost_with_cache_usd END")
            }
            _ => tokens(query).into(),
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
    let attributed = choose_strategy(query) == ExplorerStrategy::Attribution;
    let split = attributed && query.metric == ExplorerMetric::TotalTokens;
    let divisor = if split { ", divisor" } else { "" };
    let aggregate = match query.metric {
        ExplorerMetric::Sessions | ExplorerMetric::Turns => "COUNT(DISTINCT amount)",
        // Sum integer quotients separately. An integral sum of remainders
        // (e.g. 5.5 + 5.5) stays an INTEGER even with a huge unsplit sibling.
        ExplorerMetric::TotalTokens if split =>
            "COALESCE(SUM(amount / divisor), 0) +
             CASE WHEN SUM((amount % divisor) * 1.0 / divisor) = CAST(SUM((amount % divisor) * 1.0 / divisor) AS INTEGER)
                  THEN CAST(SUM((amount % divisor) * 1.0 / divisor) AS INTEGER)
                  ELSE COALESCE(SUM((amount % divisor) * 1.0 / divisor), 0) END",
        _ => "COALESCE(SUM(amount), 0)",
    };
    // NULL here means no match in the top N. A real "__other__" key remains
    // distinct from the synthetic row even when they share a time bucket.
    let other = if query.include_other {
        format!(
            "UNION ALL SELECT 2, NULL, NULL, NULL, {aggregate}, COUNT(*), COUNT(amount)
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
            "UNION ALL SELECT 3, bucket, group_key, label, {aggregate}, COUNT(*), COUNT(amount)
                 FROM classified {visible} GROUP BY bucket, group_key"
        )
    };
    let sql = format!(
        "WITH facts AS ({facts}),
         leaders AS (
           SELECT group_key, MIN(label) AS label, {aggregate} AS value, COUNT(*) AS observations, COUNT(amount) AS priced
           FROM facts GROUP BY group_key
           ORDER BY value DESC, label, group_key LIMIT {}
         ), classified AS (
           SELECT bucket, leaders.group_key, leaders.label, amount{divisor}
           FROM facts LEFT JOIN leaders USING (group_key)
         )
         SELECT * FROM (
           SELECT 0 AS kind, NULL AS bucket, NULL AS group_key, NULL AS label, {aggregate} AS value, COUNT(*) AS observations, COUNT(amount) AS priced FROM facts
           UNION ALL SELECT 1, NULL, group_key, label, value, observations, priced FROM leaders
           {other}
           {series}
         ) ORDER BY kind, bucket, CASE WHEN kind=1 THEN value END DESC,
                    CASE WHEN kind=1 THEN label END, group_key",
        query.limit
    );
    let mut samples = scope.events;
    let mut payload = empty_payload(query, scope.support.clone(), scope.support.reason);
    let mut pricing =
        (query.metric == ExplorerMetric::AttributedCostUsd).then(ExplorerPricing::default);
    let mut integers = pricing.is_none().then(ExplorerIntegers::default);
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(params))?;
    while let Some(row) = rows.next()? {
        let kind: i64 = row.get(0)?;
        let value: f64 = row.get(4)?;
        if let Some(exact) = &mut integers {
            let amount = match row.get_ref(4)? {
                ValueRef::Integer(n) => Some(n),
                _ => None,
            };
            match kind {
                0 => exact.total = amount,
                3 => exact.series.push(amount),
                _ => exact.rows.push(amount),
            }
        }
        if let Some(price) = &mut pricing {
            let coverage = ExplorerCoverage {
                samples: row.get(5)?,
                priced: row.get(6)?,
            };
            match kind {
                0 => price.total = coverage,
                3 => price.series.push(coverage),
                _ => price.rows.push(coverage),
            }
        }
        if kind == 0 {
            if attributed || query.metric == ExplorerMetric::Turns {
                samples = row.get(5)?;
                if all_components(query) {
                    samples /= 5;
                }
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
                share: if payload.totals.value > 0. {
                    value / payload.totals.value
                } else {
                    0.
                },
                is_other,
            });
        }
    }
    Ok(ExplorerAnalysis {
        report: ExplorerReport {
            payload,
            samples,
            omitted_sources: scope.omitted_sources,
            pricing,
        },
        integers,
    })
}
