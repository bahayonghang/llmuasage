# TUI Subscription Quota Contracts

## 1. Scope / Trigger

Apply this contract when changing `src/subscription/`, the dash or native desktop
quota surface, or the Usage sync overlay.

## 2. Signatures

```text
FetchContext { endpoints, user_home, cache_path, timeout }
fetch_all(&ctx, bypass_cache) -> UsageFetchOutcome
fetch_all_with_provider_deadline(&ctx, bypass_cache, deadline: Instant) -> QuotaFetchOutcome
UsageFetchOutcome { report, cache_hit }
UsageFetchReport { outputs, diagnostics }
```

## 3. Contracts

- Desktop **Settings → Quota** and TUI **Usage** share the profile's
  [version 1 runtime policy](../../../../docs/adr/0019-runtime-policy.md#quota-grants-and-cache).
  Claude, Kimi, Grok Build and Codex default to enabled. A damaged policy
  blocks all four. Check the provider's switch and grant revision before
  credential discovery under `user_home` or its documented overrides.
  Only a provider with credentials can make requests. Settings and policy
  watchers never make requests or discover credentials.
- Credential files are read-only. Fetchers must not refresh tokens or rewrite
  Claude, Codex, Grok, or Kimi credential documents.
- Entering either quota page may use
  `{LLMUSAGE_HOME}/cache/subscription-usage.json`. Desktop **Refresh** and
  TUI `r` bypass age checks for enabled providers only. TUI `R` does not
  poll quota APIs. The watcher may remove data while the page is open.
  Re-enabling requires a new check on entry or refresh.
- Use the provider's positive JSON `fetched_at` in Unix seconds. Age zero
  through `quota.ttl_seconds` inclusive is fresh. Default 300, range 60–86400.
  Ignore file mtime. Reject future records and impossible request times.
  Legacy documents without `providers` use the report timestamp and revision
  zero. Preserve the top-level report and its earliest timestamp for old
  readers. Those readers ignore switches, so keep them away from restricted
  profiles.
- Revocation invalidates the grant even after re-enabling. A TTL change
  keeps the grant. Recheck permissions before resuming a request, merging
  and publishing. Under the profile writer lock, reload the policy and
  cache and keep each newer observation. Never hold the lock across HTTP.
  A forced check may lose to a newer concurrent cache entry.
- `UsageFetchOutcome.cache_hit` means the retained result came entirely
  from cache. It is false when no provider was eligible. Recompute after
  `QuotaFetchOutcome::restrict_to`. A fresh legacy report can satisfy the
  cache check even when it has no row for a given provider. In that case
  and for a new grant, `observation(provider)` returns `None`. Prompt for a
  refresh instead of inferring login status. For a checked provider the
  method returns its Unix timestamp and cache origin.
- `fetch_all` in v1.2.0 returned `UsageFetchReport`. The `UsageFetchOutcome`
  return type is a public breaking change versus baseline tag `v1.2.0`
  (`9b7a6f3dec12764222891c2d8f5aeb42db7bd490`). The user approved the 2.0.0
  development version boundary on 2026-09-28. Downstream callers use `.report`
  and `cache_hit` as documented in `docs/reference/migration-v2.md`. Do not add
  a compatibility wrapper. Version preparation does not authorize publishing.
- Public `UsageFetchReport`, output/metric/diagnostic structs and
  `UsageFetchOutcome` retain their existing fields, values and signatures.
  The TUI's crate-private `fetch_all_with_presentation` and the desktop's public
  `fetch_all_with_provider_deadline` share the same core. The independent GPUI
  crate needs public `QuotaFetchOutcome` accessors `metric` and `diagnostic` for
  localization; the hints collection and its cache representation stay private.
- Desktop sets one absolute monotonic deadline before worker admission:
  twice the request timeout, capped at 18 seconds (normally 16). Bound each
  provider independently across all credentials and requests. Preserve other
  providers' results on timeout. This precedes the 20-second worker deadline
  and does not change the TUI's per-request limits.
- Private cache documents may add optional `presentation` metadata beside
  `fetched_at` and the unchanged `report`. This is an explicit private-format
  compatibility extension: old readers ignore it and old caches still load.
  Bind hints to the exact report fingerprint; malformed or mismatched hints
  are discarded independently of an otherwise valid fresh cache report.
  In a mixed report, keep each legacy output's hint slot empty and retain
  exact units and diagnostic classifications for other providers. Missing
  hints must not cause more requests or change cache provenance.
- Hints are emitted at original provider/HTTP decisions and contain stable
  diagnostic/window/unit identities and original remaining/limit quantities.
  Never recover facts by parsing English text or infer absolute quantities
  from percentages. Do not store locale, translated templates, credentials,
  tokens or response bodies in hints/cache metadata.
- TUI holds hints in its private session, accepts them with the same quota
  report/request tag and uses a fingerprint-checked frame scope. No required
  public AppState field or global last-hint buffer is added. The private quota
  request tag drops cancelled and superseded responses. Apply the latest
  queued policy update before rendering a result from that request.
- Tests inject `UsageEndpoints` to a local listener. CI must not contact public
  quota hosts.
- Emails default to the localized hidden-email label. TUI `m` and the
  desktop disclosure button reveal temporarily. Leaving or revoking clears
  disclosure and affected data. Keep identities out of UIA, diagnostics,
  settings and public evidence even while revealed.
- Source Sync remains in the `y` overlay. Web `sync_command_center` JSON is
  unchanged.

## 4. Validation

- Fetcher tests cover success, HTTP 4xx diagnostics, missing credentials,
  unchanged credential bytes, and retaining a successful provider alongside
  a stalled multi-credential provider on both live and cached desktop reads.
- Cache provenance tests cover expired `fetched_at` (live, `cache_hit=false`),
  corrupt JSON (not `cache_hit=true`), fresh `fetched_at` with old mtime
  (`cache_hit=true`, no endpoint call), and forced checks without competition
  (live, false). See `quota_ttl_uses_record_time_with_an_inclusive_boundary`
  and `quota_policy_disables_cached_and_forced_requests_before_discovery`.
- Replay the desktop reader and TUI controller in both orders with
  `desktop_and_terminal_discard_delayed_responses_in_both_directions`.
  Verify stale frame rejection with
  `quota_first_frame_after_queued_revocation_omits_old_readings` and the
  [isolated Windows replay](../../../../docs/reports/spec-97/114.md).
- `quota_partial_legacy_cache_preserves_new_limit_errors_and_units` checks
  a live HTTP 429, a new reading with absolute units and a legacy row
  together, then reloads the same result from cache. Cancel before the
  TUI worker starts and between desktop timer ticks. Neither response
  may overwrite the previous cache.
- TestBackend covers quota titles/columns, hidden email, overlay Source Sync,
  and NoColor.
- Pair live/fresh-cache rendering and preserve report numbers, exact absolute
  remaining/limit, TTL/cache_hit and request counts. Cover old/new readers,
  missing/malformed/mismatched hints, unchanged credential bytes, superseded
  requests and r/R/m. Headless tests do not establish native terminal PASS.
