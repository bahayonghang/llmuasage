//! The Grok Build 1.0.45 writer stores numbered turn deltas in usage.json.
use super::*;

pub(super) fn events(
    file: &Value,
    session: &SessionInfo,
    project: Option<&ProjectInfo>,
    fallback_model: &str,
    file_hash: &str,
    issues: &mut ParseIssues,
) -> Result<Vec<UsageEvent>, &'static str> {
    if file.get("sessionId").and_then(Value::as_str) != Some(&session.session_id) {
        return Err("grok_ledger_session_id");
    }
    let turns = file
        .get("turns")
        .and_then(Value::as_array)
        .ok_or("grok_ledger_turns")?;
    let summary = file
        .get("session")
        .and_then(Value::as_object)
        .ok_or("grok_ledger_summary")?;
    if summary.get("turnCount").and_then(Value::as_u64) != Some(turns.len() as u64) {
        return Err("grok_ledger_turn_count");
    }
    let mut total = 0i64;
    let mut events = Vec::new();
    let mut seen = HashSet::new();
    for turn in turns {
        let number = turn
            .get("turnNumber")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or("grok_ledger_turn_number")?;
        if !seen.insert(number) {
            return Err("grok_ledger_duplicate_turn");
        }
        let timestamp = turn
            .get("endedAt")
            .and_then(Value::as_str)
            .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
            .ok_or("grok_ledger_ended_at")?;
        for key in [
            "inputTokens",
            "outputTokens",
            "cachedReadTokens",
            "cacheCreationTokens",
            "reasoningTokens",
            "totalTokens",
        ] {
            if let Some(value) = turn.get(key) {
                if value.as_i64().is_none_or(|n| n < 0) {
                    return Err("grok_ledger_channels");
                }
            } else if matches!(key, "inputTokens" | "outputTokens") {
                return Err("grok_ledger_channels");
            }
        }
        if let Some(parsed) = parse_turn_usage_object(turn) {
            total = total
                .checked_add(parsed.tokens.total_tokens)
                .ok_or("grok_ledger_total")?;
            if parsed.input_below_cache || parsed.incomplete {
                issues.record(
                    SourceKind::Grok,
                    file_hash,
                    0,
                    ParseIssueKind::AccountingAnomaly,
                    if parsed.incomplete {
                        "usage_incomplete"
                    } else {
                        "input_below_cache"
                    },
                );
            }
            let model = string_at(turn, &["primaryModelId"])
                .or(parsed.model)
                .unwrap_or_else(|| fallback_model.to_owned());
            if let Some(event) = build_event(
                format!("grok:{}:turn:{number}", session.session_id),
                model,
                timestamp.timestamp_millis(),
                parsed.tokens,
                session,
                project,
            ) {
                events.push(event);
            }
        }
    }
    if summary.get("totalTokens").and_then(Value::as_i64) != Some(total) {
        return Err("grok_ledger_total");
    }
    Ok(events)
}

// The writer persists the ledger before emitting turn_completed. A completion has a
// prompt ID, while the ledger uses a turn number. Join only within the observed
// completion interval with matching channels and exactly one candidate.
pub(super) fn verify_completions(
    rows: &[UsageEvent],
    completions: &[UsageEvent],
    windows: &HashMap<String, (i64, i64)>,
) -> Result<(), &'static str> {
    let mut matched = HashSet::new();
    let mut by_time = BTreeMap::<i64, Vec<&UsageEvent>>::new();
    for row in rows {
        let time =
            DateTime::parse_from_rfc3339(&row.event_at).map_err(|_| "grok_ledger_ended_at")?;
        by_time
            .entry(time.timestamp_millis())
            .or_default()
            .push(row);
    }
    for event in completions {
        let &(start, end) = windows
            .get(&event.event_key)
            .ok_or("grok_ledger_unmatched_completion")?;
        let mut candidates = by_time
            .range(start..=end)
            .flat_map(|(_, rows)| rows)
            .filter(|row| {
                row.tokens == event.tokens
                    && (row.model == event.model
                        || row.model == UNKNOWN_MODEL
                        || event.model == UNKNOWN_MODEL)
            });
        let row = candidates
            .next()
            .ok_or("grok_ledger_unmatched_completion")?;
        if candidates.next().is_some() || !matched.insert(&row.event_key) {
            return Err("grok_ledger_ambiguous_completion");
        }
    }
    Ok(())
}

pub(super) fn context_history(
    dir: &Path,
    previous: &[crate::store::StoredGrokTurn],
) -> HashMap<usize, ContextObservation> {
    let Some(id) = dir.file_name().and_then(|name| name.to_str()) else {
        return HashMap::new();
    };
    let prefix = format!("grok:{id}:");
    previous
        .iter()
        .filter_map(|row| {
            let index = row.key.strip_prefix(&prefix)?.parse::<usize>().ok()?;
            let total = row.tokens.total_tokens;
            if row.tokens
                != (UsageTokens {
                    total_tokens: total,
                    ..Default::default()
                })
            {
                return None;
            }
            let time = DateTime::parse_from_rfc3339(&row.event_at).ok()?;
            Some((
                index,
                ContextObservation {
                    timestamp_ms: time.timestamp_millis(),
                    total,
                    model: row.model.clone(),
                },
            ))
        })
        .collect()
}

/// Only these event key shapes identify a particular input file. A sibling's
/// absence cannot authorize the loss of a turn from a still-present file.
pub(super) fn origin_sidecar(suffix: &str) -> Option<&'static str> {
    if suffix == "signals" {
        Some("signals.json")
    } else if suffix.parse::<usize>().is_ok()
        || suffix.starts_with("event:")
        || suffix.starts_with("usage:")
    {
        Some("updates.jsonl")
    } else if suffix.starts_with("turn:") {
        Some("usage.json")
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Replay {
    Incremental,
    Window,
    Rebuild,
}

/// A successful rewrite may extend a numbered turn. Losing a previously read
/// turn, or replacing a precise event with the context-only fallback, cannot be
/// distinguished from an incomplete snapshot.
pub(super) fn covers_history(
    output: &GrokSessionOutput,
    previous: &[crate::store::StoredGrokTurn],
    replay: Replay,
) -> bool {
    let bounded = replay == Replay::Window;
    let current: HashMap<_, _> = output
        .events
        .iter()
        .map(|row| (&row.event_key, row))
        .collect();
    let prefix = format!("grok:{}:", output.session_id);
    for old in previous {
        let key = &old.key;
        let before = &old.tokens;
        if !bounded
            && output.legacy_completions.get(key).is_some_and(|event| {
                event.tokens == old.tokens
                    && event.event_at == old.event_at
                    && event.model == old.model
            })
        {
            continue;
        }
        let context_index = key
            .strip_prefix(&prefix)
            .and_then(|suffix| suffix.parse::<usize>().ok());
        if !bounded && context_index.is_some_and(|i| output.verified_context.contains(&i)) {
            continue;
        }
        let kind = key
            .strip_prefix(&prefix)
            .and_then(|suffix| suffix.split_once(':'))
            .map(|(kind, _)| kind);
        let context = key
            .strip_prefix(&prefix)
            .is_some_and(|s| s == "signals" || s.parse::<usize>().is_ok());
        if let Some(row) = current.get(key) {
            let after = &row.tokens;
            if context
                && replay == Replay::Rebuild
                && (row.event_at != old.event_at
                    || after.total_tokens != before.total_tokens
                    || row.model != old.model)
            {
                return false;
            }
            match kind {
                Some("turn")
                    if after.input_tokens < before.input_tokens
                        || after.cache_read_tokens < before.cache_read_tokens
                        || after.cache_creation_tokens < before.cache_creation_tokens
                        || after.output_tokens < before.output_tokens
                        || after.reasoning_output_tokens < before.reasoning_output_tokens
                        || after.total_tokens < before.total_tokens =>
                {
                    return false;
                }
                Some("event" | "usage") if after != before => return false,
                _ => {}
            }
        } else if output.covered_updates.get(key) == Some(before) && !bounded {
            continue;
        } else if !context || bounded || replay == Replay::Rebuild || output.precise {
            return false;
        }
    }
    true
}

/// The 1.0.45 copy writer restamps the child identity and records forked_at.
/// An inherited row keeps its original end time. A subagent's spend can fold
/// into its parent without a persistent mapping to individual child turns.
pub(super) fn retain_owned_turns(
    summary: &Value,
    precise: bool,
    output: &mut GrokSessionOutput,
) -> Result<(), &'static str> {
    let kind = summary.get("session_kind").and_then(Value::as_str);
    if matches!(kind, Some("subagent" | "subagent_fork" | "subagent_resume")) {
        return Err("grok_subagent_parent_accounting");
    }
    let has_parent = summary
        .get("parent_session_id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty());
    if !has_parent
        && summary.get("forked_at").is_none_or(Value::is_null)
        && !matches!(kind, Some("fork" | "resume"))
    {
        return Ok(());
    }
    let boundary = summary
        .get("forked_at")
        .and_then(Value::as_str)
        .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        .ok_or("grok_fork_boundary")?
        .timestamp_millis();
    if !has_parent || (!precise && !output.events.is_empty()) {
        return Err("grok_fork_boundary");
    }
    let mut inherited = false;
    for event in &output.events {
        let ended = DateTime::parse_from_rfc3339(&event.event_at)
            .map_err(|_| "grok_fork_boundary")?
            .timestamp_millis();
        if ended == boundary || ended <= 0 {
            return Err("grok_fork_boundary");
        }
        if ended < boundary {
            output
                .covered_updates
                .insert(event.event_key.clone(), event.tokens.clone());
            inherited = true;
        }
    }
    output.events.retain(|row| {
        DateTime::parse_from_rfc3339(&row.event_at)
            .is_ok_and(|end| end.timestamp_millis() > boundary)
    });
    output.attributed_to_parent = inherited && output.events.is_empty();
    Ok(())
}
