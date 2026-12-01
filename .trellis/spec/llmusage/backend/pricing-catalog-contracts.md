# llmusage Pricing Catalog Contracts

## Scenario: Versioned Model Pricing And Context Windows

### 1. Scope / Trigger

- Trigger: changes to `pricing/static-v2.json`, `PricingCatalog`, catalog activation,
  cost calculation, model pricing fields, or context-pressure windows.
- Pricing is cross-layer: parser model strings flow into SQLite events, catalog
  lookup, persisted costs, 30-minute buckets, reports, dashboards, and context
  pressure.
- Parser-owned model names remain raw identifiers. Catalog recognition must not
  rename stored events or merge model buckets.

### 2. Catalog V2 Signatures

- Embedded base file: `pricing/static-v2.json`.
- Current embedded identity: `static-v3`. `schema_version` stays `2`.
- Top level: `schema_version = 2`, `kind = base|overlay`, human `version`,
  `models`, and overlay-only `remove_models`.
- Model: stable `id`, one or more `sources`, explicit `matches`, `rates.default`,
  optional `rates.tiers`, and optional positive `context_window`.
- Matcher modes: `exact` or `family`. Exact wins over family; within one mode,
  the longest normalized matcher wins.
- Runtime APIs: `PricingCatalog::embedded()`, `load_snapshot`, `find`,
  `context_window`, and Store catalog apply/status/reset services.

### 3. Model And Matcher Contracts

- A model definition is keyed by stable `id`; `sources` expands it into
  source-specific runtime rules without duplicating rates.
- `exact` matches only the complete normalized model id. `family` also accepts a
  dash-delimited normalized suffix. Normalization lowercases, strips provider
  prefixes, and maps dot/underscore/colon separators to dash.
- Empty/duplicate model ids, sources, matchers, and ambiguous compiled matchers
  are rejected before activation.
- Aliases belong in catalog data. Do not add production Rust alias branches for
  ordinary model additions.
- Unknown models remain `unpriced` and have no context denominator. Do not infer
  a rate or context window from a broad provider default.

### 4. Rate And Tier Contracts

- Every rate channel must be finite and non-negative. Cache creation defaults to
  uncached input only when the source document omits it.
- Tier names are unique and `prompt_tokens_above` thresholds are positive and
  strictly increasing.
- Tier selection is per `usage_event`:

  ```text
  prompt_tokens = input + cache_read + cache_creation
  selected = highest tier where prompt_tokens > prompt_tokens_above
  ```

- Buckets and reports sum persisted event costs. They must never reapply a tier
  threshold to aggregate tokens.
- `pricing_rate` records the stable model id, selected tier, prompt-token count,
  threshold, actual channel rates, and reasoning policy.
- Source-reported cost is a fourth `pricing_status` beside `static`,
  `snapshot`, and `unpriced`. `PricingStatus::SourceReported.as_str()` is
  `source_reported`. Persist `pricing_source` as `source-reported`.
- Writer selection: if `UsageEvent.source_cost` exists and `total > 0`, use
  that USD and stamp `source_reported`. Otherwise call `compute_cost_with`.
  `total == 0`, a missing `cost`, and a non-object `cost` take the catalog
  path. They are not free. Do not add `pi`/`omp` rows to
  `pricing/static-v2.json`.
- `cost_without_cache_usd` for source-reported cost uses
  `input_rate = cost.input / input_tokens` when `input_tokens > 0` and
  `cost.input > 0`. Otherwise it equals `cost.total` and `pricing_rate`
  records `without_cache: fallback_equals_total`.
- Recompute must skip `UPDATE` for `source_reported` rows and still fold the
  persisted costs into the in-memory bucket rollup. Path-reset decoding must
  recognize `source_reported`. Older binaries decode that status as
  `unpriced`; numeric cost columns remain readable.

### 5. Overlay And Activation Contracts

- Overlay merge order is: validate base, strictly remove ids, completely replace
  or append definitions by id, then validate the full effective catalog.
- Replacement is whole-model. Never deep-merge rate or matcher fields.
- A second apply uses the recorded base, not the previous effective catalog.
- Persist canonical files as `base-<sha256>.json`,
  `overlays/overlay-<sha256>.json`, and `effective-<sha256>.json`. The declared
  `version` is an audit label and never participates in path construction.
- Write and validate files first, recompute events page-by-page, reconcile bucket
  pricing, then switch active/base/overlay meta in the final transaction.
- `Store::recompute_costs()` recalculates with the selected catalog without
  clearing its base/overlay metadata. Repricing must not change layer ownership.
- `Store::recompute_costs_with(custom)` persists non-embedded catalog content
  under a digest filename before switching metadata, including when the caller
  labels the catalog `PricingStatus::Static`.
- Once meta selects a user file, missing content, digest mismatch, parse failure,
  or metadata/document mismatch fails closed. Do not fall back to embedded data.
- `catalog reset` restores a pinned snapshot base. An embedded base returns to
  the current embedded catalog. Reset without an overlay is idempotent.
- `doctor --refresh-pricing` activates a complete internal-v1, v2, or native
  LiteLLM base snapshot and clears any overlay; it is not an overlay path.
- Old `pricing/<version>.json` snapshots remain readable when only legacy
  `pricing_catalog_version` meta exists.

### 6. Embedded Upgrade Contract

- Bootstrap upgrades an unpinned old `static-*` catalog to the current embedded
  catalog and recomputes costs.
- Complete snapshots remain pinned.
- Overlays based on an old embedded catalog remain pinned; status reports
  `rebase_available` until the user applies again or resets.
- Event repricing remains paged and each committed page may emit observational
  progress. Bucket updates, orphan deletion, and activation metadata remain one
  final transaction; failure before that commit must not emit completion or
  advance the active catalog.
- Final bucket reconciliation must reuse the recomputed in-memory bucket-key
  map. It reads persisted bucket primary keys once, updates matching keys, and
  deletes only persisted keys absent from the map. Reconciliation must not read
  `usage_event`, add a permanent index, or introduce a schema migration.
- Bootstrap pricing progress is ordered as started, throttled committed-page
  progress, bucket-reconcile started, and finished. Emit progress at most once
  per second or every 25,000 events, plus the final page. Current and pinned
  catalogs emit no pricing lifecycle.
- Structured pricing logs use stable operation/phase/version/count/elapsed
  fields without paths, event keys, prompts, or catalog contents. Phase
  boundaries are `info`, page progress is `debug`, continued work past 30
  seconds emits exactly one `warn`, and failures are `error`.

### 7. GPT-5.6 Contract

- `gpt-5.6-luna`, `gpt-5.6-terra`, and `gpt-5.6-sol` are exact entries for
  `codex` and `opencode`, each with context window `1_050_000`.
- Exact alias `gpt-5.6` resolves to Sol. It must not claim
  `not-gpt-5.6-*` or preview suffixes.
- Default input/cache-write/cache-read/output MTok rates:
  - Luna: `1.0 / 1.25 / 0.1 / 6.0`
  - Terra: `2.5 / 3.125 / 0.25 / 15.0`
  - Sol: `5.0 / 6.25 / 0.5 / 30.0`
- Above 272,000 prompt tokens, all input channels use 2x default and output uses
  1.5x default. Exactly 272,000 remains on the default tier.

### 8. Tests Required

- Embedded load, positive source/model/alias matches, and negative non-overlap.
- Invalid schema, identifiers, matcher duplication, rates, thresholds, and
  strict unknown removal.
- Internal-v1 and native LiteLLM compatibility.
- Short/272K/long exact costs, cache creation, audit JSON, and mixed-tier bucket.
- Source-reported conversion (derivation and fallback), writer priority
  including overlay `total==0`, recompute skip-and-fold, path-reset decode,
  and old shard JSON without `source_cost`.
- Overlay add/replace/remove, repeated apply, process restart, reset, digest
  corruption, old-path compatibility, embedded upgrade, and snapshot pinning.
- Active-catalog recompute preserves overlay metadata; direct custom-catalog
  recompute survives restart; a failure after the first 5,000-event page can be
  retried to consistent event and bucket costs without an early metadata switch.
- Many-bucket reconciliation includes at least one orphan and structurally
  proves the final reconciliation has no `usage_event` dependency.
- Embedded-upgrade progress tests cover ordering, monotonic counts, successful
  activation, no-op silence, failed-run completion suppression, and retry.
- Context pressure for embedded and configured models; unknown windows remain
  counted separately.
- Final gates: fmt, strict Clippy, serial full tests, docs build, and diff check.

### 9. GPT-6 Astra And Claude Fable/Mythos 5.1 Contract

- `gpt-6-astra` is an exact-plus-family entry for `codex` and `opencode`, with
  context window `1_050_000`. Family covers dated snapshots such as
  `gpt-6-astra-2026-09-03`. Do not add a `gpt-6` alias or `gpt-6-astra-aeon`.
- Default input/cache-read/cache-write/output MTok rates: `10.0 / 1.0 / 12.5 / 50.0`.
  Above 272,000 prompt tokens, all input channels use 2x default and output uses
  1.5x default. Exactly 272,000 remains on the default tier.
- `claude-fable-5-1` and `claude-mythos-5-1` are family entries for `claude` and
  `opencode`. Matchers: `claude-fable-5-1` / `fable-5-1` /
  `anthropic-claude-fable-5-1`, and `claude-mythos-5-1` / `mythos-5-1` /
  `anthropic-claude-mythos-5-1`. Do not add a bare `mythos` matcher.
- Fable/Mythos 5.1 default rates: `10.0 / 0.25 / 12.5 / 50.0`, context window
  `1_000_000`, no long-context tier. `cache_creation_per_mtok = 12.5` is the 5m
  write approximation. Claude Fable 5 and Claude Mythos 5 keep cache read `1.0`.
- Wrong: omit a 5.1 / Astra row and assume family `claude-fable-5`, `claude-mythos-5`,
  or OpenCode `gpt` will "just miss" the new ids. Those matchers already claim
  `claude-fable-5-1`, `claude-mythos-5-1`, and `gpt-6-astra`, so the events are
  mispriced rather than unpriced.
- Correct: add a longer family or exact matcher, then assert both the new id
  (Fable/Mythos 5.1 cache read `0.25`; Astra `10 / 1 / 12.5 / 50` plus 272K
  tier) and the old row (Fable/Mythos 5 cache read `1.0`; OpenCode GPT-5
  family still owns `gpt-5`).

### 10. Sync Public Price Refresh

- `llmusage sync` refreshes LiteLLM `model_prices_and_context_window.json` and
  models.dev `api.json` once, before parsers run. No other price URL is fetched.
  Usage is not uploaded.
- Each source has its own cache under the runtime root. A successful cache no
  older than 3600 seconds is not requested. A missing cache, an older cache, or
  a future timestamp is fetched with a bounded budget: gzip transfer, 10 s
  connect timeout, 60 s total per attempt, and one retry after 1 s for
  transport errors and 5xx (4xx is not retried). Both sources are fetched
  concurrently. Error detail carries the full `source()` chain because reqwest
  reports every body failure as "error decoding response body".
- With a previous cache, a failed refresh warns `sync.pricing_refresh.02`
  ("using cached copy") with `cache_age_hours`; without one it warns
  `sync.pricing_refresh.01` ("using fallback catalog").
- Failure, timeout, or an unusable document leaves that source's previous cache
  untouched. If both sources have no usable cache, keep the active catalog,
  which is the embedded catalog on a cold start. Do not fail the sync.
- A changed assembled base is stored as content-addressed `public-<digest>` and
  recomputes catalog-priced events. An unchanged base, including a fresh-cache
  skip, does not recompute. Positive `source_reported` totals stay unchanged.
- Re-apply an existing overlay by model id after the refreshed base is chosen.
- Fetched rows use exact matchers. Merging into an existing model id updates
  that row's default rate and keeps its other matchers, including families and
  aliases. Do not drop a family such as `gpt-6-astra` when the fetched row is
  exact. An empty fetched tier list keeps the tiers already stored for that id.
- Library and `cargo test` runs do not contact the price network. Production
  CLI and desktop binaries enable live refresh unless
  `LLMUSAGE_PRICING_REFRESH` is `off` or `0`. Tests inject a fixture fetcher.

## Scenario: Private validation facts and canonical errors

### 1. Scope / Trigger

Apply when changing pricing validation, load/activation failures, bootstrap
recovery of a pricing recompute marker, or CLI catalog/doctor error presentation.

### 2. Signatures

`domain::pricing_catalog::diagnostic::Failure` carries the original
`LlmusageError` and optional boxed neutral `DiagnosticFacts`.
`diagnostic::Result<T>` is crate-private. Public domain/Store APIs retain their
existing signatures and unwrap that exact original error. Private Store
`*_with_facts` entries share the same core for active/apply/activate/reset/status
and bootstrap; `commands::cli_errors::pricing_result` owns the CLI adapter.

### 3. Contracts

- Emit facts at the existing validation decision. Preserve canonical strings,
  error variants/causes, conditions, IO count/order, locks and transaction rules.
- Domain/store never select a language, depend on commands, infer a code from
  error text, or repeat a read/parse just to recover display arguments.
- Known schema/model/matcher/rate/path/digest/marker failures use the same paired
  catalog for final errors and live/replayed logs. Unknown OS/serde details stay
  visible as original detail with localized context.
- A failed bootstrap may precede the command body. The private facts route must
  preserve known pricing reasons across that boundary. Do not wrap an existing
  canonical chain twice in run storage; use the marked presentation context and
  canonical-detail projection described in the CLI language contract.
- Metadata decoding validates complete nested shape before suppressing original
  fields. Unknown/malformed/mismatched metadata remains inspectable.

### 4. Validation & Error Matrix

| Condition | Required result |
| --- | --- |
| Invalid document in either language | Same public error and unchanged data; paired reason |
| Corrupt recompute marker during bootstrap | Paired CLI reason, original marker bytes retained |
| Valid apply/reset in either language | Identical fixed status JSON, tokens and cost behavior |
| Added presentation context | Original full run detail and typed cause retained |

### 5. Good/Base/Bad Cases

- Good: carry the original duplicate-model id alongside its typed reason.
- Base: public `load_snapshot` still returns its original `LlmusageError`.
- Bad: identify a validator using `detail.contains(...)` or translate a stored
  ConfigInvalid string before logging it.

### 6. Tests Required

Keep pricing domain/Store/bootstrap/recompute regressions. Paired
`tests/cli/language_catalog.rs` covers invalid-document families, URL/missing
paths, doctor refresh, corrupt markers, successful apply/reset and exact
canonical run/file data. Adapter tests retain public Display/variant/cause;
nested metadata tests retain unknown-field fallback.

### 7. Wrong vs Correct

Wrong: parse English error text in the CLI or discard its typed source.
Correct: emit neutral facts at the original decision, unwrap original errors at
public boundaries, and add marked presentation context only at the CLI boundary.
