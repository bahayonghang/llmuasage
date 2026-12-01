# TUI Presentation Contracts

## Scenario: Theme, copy, and terminal color compatibility

### 1. Scope / Trigger

- Apply this contract when changing `src/tui/theme.rs`, interactive TUI copy,
  semantic styles, shared presentation formatting, or terminal color detection.
- CLI report-table ANSI output is a separate surface; sharing pure formatters
  must not change its text or `ColorMode` behavior.

### 2. Signatures

```text
Theme::ALL = [dark, mocha, graphite, lagoon]
TerminalColorMode::from_env() -> TrueColor | Ansi16 | NoColor
theme::configure_from_env()
theme::{fg_style, bold_style, bold_fg_style, selection_style}(...) -> Style
tui::format::{grouped, tokens, footer_compact, axis_compact, stat_compact,
              token_compact, cost, cost_compact, cache_multiplier,
              cost_per_million, percent_ratio, metric_value}(...)
theme::{vendor_style, vendor_fg, metric_cache_hit, metric_cost_per_million,
        selection_fill_style}(...)
```

### 3. Contracts

- `dark` is the historical default palette. With no relevant environment
  variables, every semantic slot and style remains identical to the pre-fallback
  TUI.
- `LLMUSAGE_THEME` selects a name from `Theme::ALL`; an absent or unknown name
  uses `dark`. `t` cycles in `Theme::ALL` order and preserves the active terminal
  color mode.
- `NO_COLOR` presence or a truthy `LLMUSAGE_NO_COLOR` selects `NoColor`.
  Truthy values match CLI behavior: non-empty except `0`, `false`, `no`, or
  `off`, case-insensitively.
- `NoColor` removes foreground, background, and modifiers from all nine panels,
  nav/footer, source picker, and help dialog. Borders and text remain present.
- `COLORTERM`/`TERM` values containing `truecolor`, `24bit`, or `direct` select
  `TrueColor`. A known terminal without those markers selects `Ansi16`; no
  capability variables preserves the historical `TrueColor` default.
- `Ansi16` maps every RGB theme slot to the nearest ANSI16 color before render.
- Panel and dialog code uses semantic theme accessors and centralized style
  constructors. `Color::*` is allowed in `theme.rs` and the independent CLI
  `report_table.rs`, not in panels or the source picker.
- Interactive TUI copy follows the shared CLI profile language: Simplified Chinese by
  default, or English after `llmusage setting language en` or `llmusage lang en`.
  `dash` and the `tui` alias use the resolved Store root and one startup snapshot
  before raw mode. Reopen the TUI after a setting change; do not add a language
  menu, preference polling or locale-specific number formats. Browser/desktop
  language remains independent.
- Apply the language on the synchronous UI/render thread using the shared
  unwind-safe scope. Enum/query/sort/theme IDs, hotkeys, source/model/provider
  and user values stay stable. Workers carry neutral data; render owned labels,
  explanations and known failures from paired catalogs on the UI thread.
- Navigation drawing and mouse hit testing use the same localized tab labels
  and Unicode display width, including clipped tabs and separators. Existing
  narrow thresholds, panel order and shortcut numbers remain unchanged.
- Shared format helpers preserve their named output contracts; do not merge
  helpers with different thresholds, precision, or suffix casing.
- `stat_compact` is the interactive analytics formatter. Absolute values below
  1,000 stay exact; larger values use decimal `K/M/B/T`, at most one fractional
  digit, no trailing `.0`, and promote when rounding would produce `1000` of a
  lower unit. It handles signed `i64` values including `i64::MIN`.
- `cost_compact` formats Models Cost: non-finite or negative values become
  `$0.00`; values `>= 1000` use one decimal `K`; otherwise `$x.xx`.
- `cache_multiplier(read, input, write)` formats Cache× as `{:.1}x`. A zero
  paid denominator (`input + write`) with `read > 0` is `∞`; both zero is `—`.
- `cost_per_million(cost, total)` formats Cost/1M as `$` plus two decimals.
  A zero total or a non-finite cost is `—`.
- `metric_cache_hit` and `metric_cost_per_million` are theme slots for Cache×
  and Cost/1M. `vendor_fg(vendor, rank)` and `vendor_style(vendor, rank)` map a
  cross-theme RGB ramp through `adapt_color`. Models and Overview selection use
  `selection_fill_style` so cell foreground colors stay visible.
- Overview is a stacked daily chart, a top-model legend, and a two-line
  Models-by-Cost list. It does not render KPI cards, Token Mix, Freshness, or
  24h Pulse. Chart axis labels and list token counts use `stat_compact`. List
  totals use `cost_compact`.
- Stats is a 52-week contribution graph, a two-column key/value card, and an
  optional Day Breakdown. Favorite model, Events, streaks, Active days `N/M`,
  Total tokens, and Total cost are lifetime; Context peak/avg stays windowed.
  Graph cells are two columns wide (`██` / muted `· `). Heat uses token-quantile
  buckets and `theme::heat`. A selected cell uses `selection_fill_style`.
  Stats cost uses `cost_compact`. The `<80` narrow break uses the card or
  graph *outer* width, not the inner width after borders. Stats does not
  render Source Mix, Health Signals, profile bars, or a year-stripped
  `MM-DD .. MM-DD` caption.
- Overview, footer, Models, Daily, Hourly, Monthly, Stats, Behavior, and Blocks use
  `stat_compact` for token and analytical count values. Daily / Hourly / Monthly
  wide tables use Cache× (`cache_multiplier`) and Cost/1M (`cost_per_million`). Usage main area shows
  subscription quota. Source Sync counters stay exact and grouped and only
  appear in the Usage overlay. Quota remaining labels keep provider units or
  `{n}% left`. Cost, percentage, timestamp, JSON, web, statusline, and CLI
  report-table formats remain independent. `format::cost` stays `$x.xx`.

- The Usage / Sync panel consumes the shared command-center payload. A source's
  `lossy_rebuild_risk` and the corresponding `safety.risk_details[]` are
  neutral facts: they must not turn the headline, source row, or source tone
  into a warning. Worker-lock contention, failed imports, source errors, and
  parse faults remain warnings. A persisted `cancelled` last run is neutral
  and is excluded from doctor/health failure counts.

### 4. Validation & Error Matrix

| Condition                                  | Required result                               |
| ------------------------------------------ | --------------------------------------------- |
| `NO_COLOR` exists                          | `NoColor`, regardless of `TERM`/`COLORTERM`   |
| truthy `LLMUSAGE_NO_COLOR`                 | `NoColor`                                     |
| `LLMUSAGE_NO_COLOR=0                       | false                                         | no  | off` | Continue capability detection |
| `COLORTERM=truecolor`                      | Preserve RGB theme slots                      |
| `TERM=xterm-256color`, no truecolor marker | Map RGB slots to ANSI16                       |
| no capability variables                    | Preserve default truecolor behavior           |
| unknown `LLMUSAGE_THEME`                   | Use `dark` without failing startup            |
| panel-local `Color::*` added               | Source guard test fails                       |
| English/Chinese interactive copy selected  | Paired catalogs render in the startup language; stable data and controls remain unchanged |
| `999`, `1_000`, `12_500`                   | `999`, `1K`, `12.5K`                          |
| `999_950`, `999_950_000`                   | Promote to `1M`, `1B`; never render `1000K/M` |
| Usage sync count `8_000`                   | Keep exact grouped output `8,000`             |

### 5. Good/Base/Bad Cases

- Good: `NO_COLOR=1 llmusage dash` renders readable borders/text with every
  buffer cell at reset foreground/background and no modifiers.
- Good: `TERM=xterm-256color LLMUSAGE_THEME=lagoon llmusage dash` renders the
  Lagoon semantic palette using ANSI16 colors only.
- Base: `llmusage dash` with no color variables renders historical dark colors.
- Good: Overview list renders `640_400_000` as `640.4M` in both wide and narrow
  layouts while sorting and calculations still use the original integer.
- Bad: returning `Color::Reset` while retaining `Modifier::BOLD`; that is still
  styling and violates `NoColor`.
- Bad: a panel uses `Color::Yellow` directly, so theme switching recolors only
  part of the interface.
- Bad: compacting Usage sync counters, which hides exact reconciliation deltas.

### 6. Tests Required

- Assert default dark semantic slots and centralized styles equal the historical
  colors/modifiers.
- Render all nine panel shells plus source/help dialogs through `TestBackend` for
  every theme and assert the selected accent reaches each surface.
- Render the same surfaces in `NoColor` and assert every cell has reset fg/bg and
  an empty modifier set.
- Unit-test environment detection and assert ANSI16-adapted themes contain no
  `Color::Rgb` slots.
- Scan panel/source-picker source for `Color::*`. Replace the superseded
  English-only Han-character guard with paired catalog/TestBackend coverage;
  never hide legitimate Chinese text behind Unicode escapes to evade a guard.
- Cover T01–T10 data/loading/empty/error/dialog and sync/quota states in both
  languages, Chinese navigation hit ranges, period/back selection, hotkeys and
  sorting. Preserve the theme/NoColor, idle tick and visible-row regressions.
- Unit-test compact thresholds, rounding promotion, negatives, and signed
  extremes. Render screenshot-scale Overview chart/list data through wide and
  narrow `TestBackend` layouts, including NoColor cells, and keep representative
  panel plus Usage exact-count regression coverage.
- Unit-test `cost_compact`, `cache_multiplier`, and `cost_per_million`.
  Assert Models wide/narrow headers, no `+N more` fold, default Cost
  descending, and NoColor cells without foreground, background, or modifiers.
- Run strict clippy and `cargo test -- --test-threads=1`.

### 7. Wrong vs Correct

#### Wrong

```rust
Span::styled(value, Style::default().fg(Color::Yellow).bold())
```

This bypasses the active theme and leaves a modifier behind in no-color mode.

#### Correct

```rust
Span::styled(value, theme::bold_fg_style(theme::warning_fg()))
```

The semantic slot follows theme adaptation, and the centralized constructor
returns `Style::default()` in `NoColor` mode.

For numeric presentation, keep analytical readability separate from operational
reconciliation:

```rust
// Wrong: lifetime analytics stay visually noisy, while sync evidence loses precision.
let total = grouped(overview.total.total_tokens);
let inserted = stat_compact(sync.events_inserted);

// Correct: compact analytics, preserve exact sync counters.
let total = stat_compact(overview.total.total_tokens);
let inserted = grouped(sync.events_inserted);
```
