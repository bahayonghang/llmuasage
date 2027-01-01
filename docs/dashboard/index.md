# Dashboard

`llmusage serve` starts the local browser dashboard and JSON API.

```powershell
llmusage serve
```

By default it probes local ports starting at `37421`, binds to `127.0.0.1`, prints the URL, and tries to open the default browser.

Press Ctrl+C in the serving terminal to stop the server and release its port. On Windows, the browser launcher runs in a separate hidden console so it cannot change that terminal's input mode. Use `llmusage serve --no-open` to skip automatic browser launching and open the printed URL yourself. Ctrl+D does not stop the server: `serve` does not read stdin.

Before binding a port, `serve` checks parser-backed sources for legacy token
accounting. Safe sources are rebuilt one at a time in registry order. Sources
with missing-file rebuild risk are left unchanged and reported as warnings, so
their historical reports remain available and the dashboard can still start.
Unexpected parser, SQLite, or commit failures stop startup. This automatic path
never enables `--allow-lossy-rebuild` or automatically repairs legacy accounting.

Use a fixed port when you need a stable URL:

```powershell
llmusage serve --port 37421
```

## Desktop app

The Windows app opens **Overview** in a native GPUI window. It reads the CLI's `llmusage.db` directly through the shared Rust library. It needs no running CLI, background service, WebView2 or dashboard HTTP listener.

Launching the same profile again restores its existing window and keeps keyboard focus on the last control you used. If you switch to another window while llmusage is starting or restoring, it opens in the background. Windows decides whether to grant foreground focus.

Drag the top strip to move the window. Double-click it to maximize or restore. Right-click it or press `Alt+Space` for the system menu. Windows 11 can show Mica behind the title, page header and navigation when transparency is enabled. The app uses a solid background when effects are unavailable and system colours in high contrast. Reports and popups always have a solid background.

Use the navigation button to switch between labels and icons. At 760 logical pixels or narrower the rail defaults to icons. Hover or use `Tab` and `Shift+Tab` to see an icon’s name beside the app title. Press `Enter` or `Space` to open a page. The bottom indicator opens **Status** without starting another sync. The separate **Sync** button below it starts or cancels the job.

On first use or during a database upgrade, the window shows the current step and the last committed version. Wait for setup to finish. If setup fails, resolve the reported problem and select **Retry database setup** or press `Ctrl+R`. Setup resumes from the last committed version. Filters, reports and sync become available when setup succeeds. Keep the database and its backups intact.

In **Overview**, read **Total tokens** directly. Do not add cache or reasoning amounts to that figure. Check **Priced records** before comparing known costs. **Known cost** is rounded to cents, and a positive cost below one cent reads `<$0.01`. Hover over the amount to see it in full. Press `Tab` to focus **Token trend**, then use the arrow keys, `Home` or `End` to read an interval. Each bar stacks cache and other, non-cached input and output, from the bottom up. The text under the chart gives the exact amounts. Choose **Input and output only** above the chart to leave out the cache and rescale the bars. A dash marks a gap. To change the period length, use **Auto**, **Hour**, **Day**, **Week** or **Month** above the chart. The text beside them names the length in use and explains any choice the range does not allow. If a new range rules out your choice, the chart returns to **Auto**. Your choice lasts until you close the app. Totals and rankings stay the same. Press `Tab` to focus a ranked source or model. Use the left and right arrows to scroll a long name, or `Home` and `End` to jump to its ends. Press `Enter` or `Space` to apply or clear the filter. Historical IDs that cannot be filtered are read-only.

**Last 24 h** shows the same UTC cutoff beside the summary and trend. Changing pages, returning from Settings and automatic statistics updates keep it fixed. **Refresh** advances it. While refreshing or after a failed update, **Showing stale results** identifies the previous readings. The summary and trend keep their original cutoff until a new summary arrives. The same applies to a fixed custom date range. Use **Retry trend and rankings** for a local failure or **Reload overview** if the data changed.

In **Usage records**, check the date range and time zone above the totals. For a long model name or project ID, press `Tab` after **Custom** to focus the applied scope. Use the left and right arrow keys to scroll, or press `Home` or `End` to jump to either end. **Priced** counts events with a known price. A partial cost excludes unpriced events. A known zero reads `$0.00` and a positive cost below the displayed precision reads `<$0.00000001`. In **Events**, move through 20 records per page. At narrow widths the page controls show arrows and the table keeps time, model, Tokens and USD cost. Click a row or press `Enter` or `Space` to reveal the UTC offset, original timestamp, source, identifiers and exact known cost. Scroll the detail with the arrow keys, then press `Esc` to return to the row. If the data changes between pages, use **Reload first page** to start from the current results.

In **Trend and ranks**, choose Tokens, Records or Estimated cost and group by model or source. The numbers beside each bar refer to the ranking. A gap marks a period without events. During a clock change, check the UTC offset beside each hour. Use `Tab` to inspect a period, rank or active date in **Calendar**, then press `Enter` or `Space` to see its events. Choose **Undo drill-down**, `Esc` or `Alt+Left` to return one level. A new data revision invalidates previous cursors. Reload the first page to continue.

In **Usage analysis**, the dates, time zone and sources at the top apply across reports. Choose a metric, group and time interval, then set **Rank limit** from 1 to 50. **Daily**, **Weekly** and **Monthly** show the same groups over time. **Total** shows the ranking alone. Press `Tab` to focus a point or rank, then `Enter` or `Space` to select it. Use `Page Up` and `Page Down` to read longer results.

- **Include Other** combines groups outside the ranking. Hiding Other keeps the full total. For example, two models with two sessions each can share a session. The total is then three. The app counts distinct sessions within the full range, each group and each time interval. With **Group by → Session**, `codex:shared` and `claude:shared` are separate sessions. The same ID from the same source counts once across hosts. A turn can also use several tools.
- **Attributed cost** includes known prices only. A free record shows `$0.00`. **Partial** means some records lack prices. Select a row to check how many prices were available. Tool calls on the same record split its cost and Tokens before any tool filter applies. For example, two calls can each receive 5.5 of the record’s 11 Tokens. Whole amounts keep their exact integer labels. An ellipsis after 12 decimal places means the share has more digits. The app uses the exact shares for ranking and for the Other group.
- Expand **Page filters** to filter by session ID, tool name, tool kind or Token type, or exclude non-tool records. For a Token type, choose **Total tokens**. **Clear page filters** keeps the metric and ranking. **Reset analysis** restores the default view. Neither action changes the shared range or sync settings.

In **Behavior analysis**, press `Tab` to focus a section and `Enter` or `Space` to open it. Use the arrow keys, `Page Up`, `Page Down`, `Home` and `End` to read the details. **Report version** numbers each set of results in this window. If one section fails, choose **Retry** there. Other sections remain available. **Reading pricing coverage** means costs are still pending, even when the section already shows results. A new database revision invalidates earlier suggestions and comparisons. Choose **Reload all** if the data keeps changing.

- **Activity** groups normalized turns. Records without turns can still contribute to the priced record count.
- **Tools** shows up to 50 groups. Call shares use the linked calls displayed. Calls on the same event split its cost. **No linked tool** carries the remaining attributed cost where available. The number of calls for these records is unknown. At 50 groups, **Tool coverage unknown** means additional groups or records without links may fall outside the table.
- **Suggestions** shows read-only estimates. Individual savings can overlap. Missing tool details limit what can be concluded.
- **Compare** uses the first two models in the shared report. Either model with fewer than 20 calls or 10 edit turns triggers a low sample warning. Unavailable ratios have insufficient evidence or no denominator.

Run `just desktop-dev` (or `just tdev`) from the repository root. `just desktop-build` creates an unsigned NSIS package without running it. `just tinstall` also launches the installer. Check the [Windows requirements, SmartScreen warning and rollback instructions](../guide/install-and-init#windows-desktop) first.

- In reports, `Ctrl+F` opens **Filters**. Clearing filters keeps your statistics refresh interval.
- Open **Settings** at the foot of the sidebar or press `Ctrl+,`. Use `Ctrl+F` to search English or Chinese names and options. Press `Enter` to go to the first match, which is highlighted briefly. Use `Esc` or `Alt+Left` to return one level at a time. Settings has three categories: **General**, **Appearance & Typography** and **Data & Sync**. Every form is shown in place. The former category names **Data sources**, **SSH**, **Sync**, **Schedule** and **Quota** still find the matching form. If data changed, choose **Reload** when you return.
- **General** controls the language (`Ctrl+L`, initially Simplified Chinese) and **Statistics refresh** (off by default, or every 30 or 60 seconds). Refresh reads local reports only. It pauses in Settings, where `Ctrl+R` does nothing.
- **Appearance & Typography** offers **System**, **Light**, **Dark** (default) and **OLED Pure Black**. Only System follows Windows changes. `Ctrl+T` selects the opposite of the displayed theme and stops following until you select System again. Choose **Mica**, **Mica Alt**, **Acrylic** or **Solid** under **Window material** to see the active background and any fallback reason.
- Under **Typography** on the same page, choose a font installed on this PC. Search by family name or browse the list. Try **Text size** (12–20 px) for the type, **App scale** (80–150%) for the whole workspace or **Density** for spacing. Changes preview and save immediately. **Reset typography** restores Segoe UI, 14 px, 100% and standard spacing. Other settings and report filters stay unchanged.
- Open **Status → Sync center** to check the current job. Sync skips missing inputs. If a file exists but the read fails, check the file and its permissions. Ordinary sync skips protected legacy sources and keeps their history. A clean run without new records shows **Sync complete** and **Added 0**.
- **Partial success** means some work completed with a read failure, protected history or parsing warnings. Check **Diagnostics** for missing files and resolve the problem before choosing **Retry sync**. Source issues describe the last sync of that source. Check the files again to confirm current access.
- In **Models** or **Cost details**, focus the details area and press `Page Up` or `Page Down` to change pages. Choose **Expand** to read long names. If the data changes when you turn a page or refresh, choose **Reload first page** to see the new order. Known costs include source-reported amounts. A known zero displays as `$0.00`. **Unpriced** means no record has a known cost. **Partial** means only some records have a known cost.
- **Sync** at the bottom of the sidebar can refresh public prices and pull from registered SSH hosts. Browsing statistics and automatic refresh do neither.
- Only entering **Quota** or using **Refresh** (`Ctrl+R`) there starts a quota lookup. In **Settings → General → Quota providers and cache**, choose providers and the [shared cache lifetime](../reference/sync-policy#quota) (default 5 minutes). Entry checks the cache for enabled providers only. Refresh skips the time check and still respects disabled providers. Each reading shows its origin and update time. Live requests use existing credentials for Claude, Codex, Grok Build or Kimi. Missing accounts and provider failures are distinct from zero remaining allowance. Emails start hidden. Reset times with a known offset appear in UTC. Auto-refresh pauses on this page.

## Remote or SSH access

For a remote server, opt in explicitly and suppress browser launching:

```powershell
llmusage serve --public --no-open --port 37421
```

`--public` binds `0.0.0.0`; open `http://<server-host-or-ip>:37421` from a machine that can reach the server. Its compile-time route allowlist contains only the browser shell/assets, `/api/dashboard`, and `/api/health`. The dashboard projection includes aggregate overview, trend, model, source, and cost values; project labels, raw logs, diagnostics, cursor details, job state, behavior detail, Usage analysis, and write routes remain unavailable. Public dashboard requests also ignore `project` and `project_hash` filters so project-specific totals cannot be probed indirectly.

The public aggregate surface still has no authentication or TLS and still reveals usage totals and model/source names. Use a firewall or authenticated reverse proxy even for this reduced view. To use every local dashboard feature remotely, keep the default loopback listener and use the SSH tunnel below instead of `--public`.

SSH is also a data channel for usage import. See [CLI reference](../reference/cli.md#llmusage-remote) for `llmusage remote add` / `llmusage sync`. That pull is separate from dashboard tunneling.

For a private SSH session, leave out `--public`, then forward the local listener from your client:

```powershell
ssh -L 37421:127.0.0.1:37421 <user>@<server>
```

SSH sessions automatically skip browser launching.

![llmusage web dashboard overview](/screenshots/web-dashboard-overview.png)

<small>The local dashboard shows 2,201 tokens across 96 synthetic requests from April 1–4, 2026 (UTC).</small>

## First-screen workflow

Use the three links under **Statistics** with the keyboard or pointer. The applied filters follow you across pages. In the browser, Back and Forward restore the destination. Existing bookmarks still work. For example, `#logs` opens Usage records and `#top-sessions` opens Sessions.

- **Overview** opens with the filtered Token total and composition, priced USD, records, canonical sessions and active days. The trend and source/model rankings follow.
- **Usage records** shows the selected Token total, event count and known USD cost. Compare time buckets by model or source, then select a bucket, ranked name or active calendar date to inspect its events.
- **Sessions** shows distinct sessions, Token usage, priced USD and cache reads. Compare daily activity, projects and models or select a ranked session to inspect its records.

**Behavior analysis**, **Usage analysis** and **Status** have separate entries. Open **Status** to inspect sync, diagnostics and the full model, source, host, project and cost breakdowns. CSV export remains in the toolbar.

In the browser’s **Status** view, **Known sources** highlights agents with events matching the current filters, including events that used zero tokens. On the local dashboard, badges also identify agents with older records, a recognized launcher, or a detected data directory. Imported events contribute to an agent’s history.

**Sync and usage** shows the last successful import and the latest usage event. On screens up to `720px` wide, expand the disclosure to see both times. An active or failed sync links to its details. An empty overview shows the applied range and zero records. Select **View all time** to clear the dates and keep the other filters, or start a local sync in the toolbar.

## Filters

Dashboard filters map to the shared `QueryFilter` used by the Rust query layer.

| Filter | Meaning |
| --- | --- |
| `source` | Source ID from the dashboard’s source selector |
| `model` | Exact model string from normalized events |
| `since` / `until` | Date range for dashboard queries |
| `window` | Quick window such as day/week/month/all |
| `timezone` | `UTC`, `local`, an IANA name, or a fixed offset such as `+08:00`; `local` resolves the system IANA timezone and applies historical DST rules, with the current fixed local offset as a fallback if resolution fails |

**Today**, **7 days** and **30 days** use the report timezone and include today. **Custom** includes both dates. **Last 24 hours** uses a fixed UTC cutoff and includes events from exactly 24 hours earlier up to (excluding) that cutoff. Switching pages, paging records, selecting a calendar day or automatic updates reuse the cutoff. Choose **Refresh** to advance it. Old `day`, `1d` and `24h` links and saved `1d` desktop preferences cover yesterday and today.

Live statistics requests carry `as_of` in RFC 3339 format. Use `range=rolling24h` with that cutoff for a continuous window. Hourly buckets carry their UTC offset, so the two occurrences of an hour at the end of daylight saving time remain distinct. The 7- and 30-day presets group by local day. Long ranges use months, years or groups of years to keep the series within 120 periods. Offline exports show the periods captured at export.

In the browser, the overview shows the period and source for its Token count, plus the model when one is selected. A range preset takes effect immediately. For custom dates, enter the dates directly or focus a date field and press Enter or Down Arrow. Move between days with the arrow keys, select with Enter, or close with Escape. Focus returns to the date field. Choose **Apply filters** to update the results. **Reset** restores the default range and clears the other filters. Automatic refresh uses the applied filters and preserves any edits in progress.

The browser URL keeps applied filters. On Windows, choose **Custom** in the time range bar to open a calendar over the current page. Pick a start and an end day, or type dates as `YYYY-MM-DD`, then choose **Apply**. Leave one date blank for an open range. The report changes only after **Apply**. Press `Esc` or choose **Cancel** to keep the current range. To change dates together with the other filters, open **Filters**. There, set the time zone to `local`, `UTC` or an IANA name. **Clear filters** resets the draft and **Cancel** discards edits. On restart the app restores applied filters, not a drill-down or a selected session.

Antigravity CLI, IDE and App passively read native `conversations/*.db` through separate `antigravity`, `antigravity_ide` and `antigravity_app` sources and one shared decoder. Hook-era rows are retained with a historical-accounting warning. Ordinary sync does not mix old accounting; successful explicit rebuild replaces parser history. `.pb` files are unsupported.

Usage analysis adds its own query controls on top of the shared filters:

| Control | Accepted values |
| --- | --- |
| `granularity` | `total`, `day`, `week`, or `month` |
| `metric` | `attributed_cost_usd`, `calls`, `turns`, `sessions`, or `total_tokens` |
| `group_by` | `source`, `model`, `project`, `session`, `tool`, `tool_kind`, `is_tool`, or `token_type` |
| `limit` / `include_other` | Maximum result count, optionally merging the rest into `Other` |
| `session_id`, `tool_name`, `tool_kind`, `is_tool`, `token_type` | Explorer-specific filters |

## Sections

### Summary, daily activity, and trends

The local Overview keeps the range and timezone next to the summary. **Records** counts imported usage events, including zero-Token events. **Sessions** uses the same identity as the session ranking, including historical fallback keys. **Estimated cost** sums the cache-aware USD amounts of priced records. The coverage count distinguishes complete, partial and missing pricing. A priced zero appears as 0.00 USD.

The Token trend uses persisted totals. Move the period slider with the pointer or arrow keys to read the exact total, non-cached input and output for a period. Cache reads and writes appear separately in the summary. Cache-read share divides reads by all non-cached input, cache reads and cache writes in the range. Expand **Token details** for reasoning and per-event gaps. A positive gap is unclassified. A negative gap appears as excess components. Reasoning stays a diagnostic. Native Antigravity v3 snapshots record it separately from visible output, so the details identify that part of the known total. The chart spaces recorded periods by elapsed time and marks gaps.

The five largest sources and models appear beside the trend. **Other** combines the remainder. Activate a named row to filter the three pages, then select its clear button to remove that filter. The trend and rankings stack on a narrow screen. The activity calendar lives on **Usage records**.

The local browser reads the summary through `/api/dashboard?scope=statistics`, followed by `/api/statistics/distribution`. The Windows app runs the corresponding Rust queries in background workers. A slow or failed distribution leaves the summary available and can be retried. CSV gathers its full breakdowns when requested. Public views and offline snapshots use the aggregates available in their own data.

On **Usage records**, choose Tokens, Records or Estimated cost. The chart splits each period into the five leading models or sources and an Other group. The priced-record count accompanies known USD, including measured zero. Unpriced records have no displayed dollar amount. Select a named rank, a time bar or a nonempty calendar cell with the pointer or Enter. For very short or widely separated periods, use the labeled period buttons beneath the chart. Each drill intersects the applied filters and the original time window. **Undo drill-down** restores the previous selection. Repeated local hours carry their UTC offset. Short ranges use a calendar strip. Longer ranges show the covered dates above the calendar, up to 366 days on Web and 365 on Windows. The event list continues to cover the full applied range.

Records load in groups of 20. Web appends the next page and Windows shows it in place. Historical pages retain their cursor across automatic refreshes. Expand one row to inspect its Token channels, pricing and retained local JSON. A missing archive is identified beside the event.

On **Sessions**, the summary covers the entire applied range. On Windows, use **Activity and ranking** to switch between **Daily activity** and **Weekly activity**. Click the chart to advance by one date or hour. Use the arrow keys to move in either direction. Press `Tab` to reach the project and model lists. Use `Page Up` and `Page Down` to read a chart, a list or a recent session that extends beyond the window. Daily activity shows up to the most recent 120 active dates in the report timezone. Choose tokens, records or distinct sessions and focus a day for its exact value. A cross-midnight session counts on each active day and once across the full range. Project and model distributions show the ten largest named groups by tokens, the remaining named groups combined, and a separate unknown group for unattributed records.

The shared query ranks the top ten sessions by tokens, estimated cost or active minutes. For each gap between adjacent events, active minutes count only the whole minutes. A gap of 30 minutes 59 seconds adds 30 minutes. A gap of 31 minutes or more adds nothing. A single-event session has zero active minutes. Windows labels a session with no priced records **Unpriced**. The browser shows a dash. For partial pricing the amount includes priced records and shows their share of the session’s records. Select a row to see its exact member records under the same filters. On Windows, press `Enter` to open the focused row. Member records include the event timestamp and the full USD amount when priced. Choose **Back to session ranking** or press `Esc` to restore its order, position and keyboard focus. Use the arrow keys in the member list to read long names. Press `End` to reach the right edge or `Home` to return to the top left.

**Recent activity** in the browser and **Recent sessions** on Windows list all matching sessions, 20 per page, most recent first. Select a session to read its records, then use **Back to recent activity** or **Back to recent sessions** to return to the same row and page. On Windows, the app checks the current snapshot before restoring a row. If a filter change, sync or database update invalidates the list, choose **Reload first page** to start again. For a stale ranking, choose **Reload sessions**. In the browser, changing filters opens a new list. Choose **Reload first page** when data changes. Offline exports retain their captured ranking. Run `llmusage init` to upgrade an older database before opening the read-only browser dashboard.

Weekly activity counts tokens and records in a 7 × 24 grid. Each 30-minute bucket is assigned to its local weekday and hour in the report timezone. An offline export retains its own time grouping and saved ranking. Detailed session analysis and record drill-down are available in the local clients.

### Rankings

The model, source, project, and cost tables answer different questions:

- Models: which model names dominate usage and cost.
- Sources: which local CLI produced the data.
- Projects: which local repositories or folders are active.
- Costs: where estimated cost is concentrated.

### Behavior analytics

Behavior panels read normalized `usage_turn` and `usage_tool_call` rows produced during sync. They do not parse raw transcripts in the browser.

| Panel | Purpose |
| --- | --- |
| Activity categories | Categories such as coding, debugging, exploration, testing, and planning |
| Tool usage | Tool/action mix such as read, edit, search, shell, MCP, and sub-agent actions |
| Optimization hints | Read-only findings such as repeated reads or low Read/Edit ratio |
| Model comparison | Directional comparison between two models with sample-size warnings |

Optimization hints are advisory only. They never delete, move, archive, rewrite, or clean files.

### Usage analysis

The Usage analysis workbench is an additive panel, not a replacement for the fixed dashboard sections. It asks questions such as:

- "How much did tool calls cost by session today?"
- "Which tool kinds dominate attributed cost?"
- "How do input/cache/output token components split by source?"

The browser calls `/api/explorer` with the selected controls. The response already contains aggregated `totals`, ranked `rows`, and time `series`; the frontend only renders that payload and does not fetch or pivot raw transcript rows. Tool-scoped views use query-time attribution: cost-bearing turns with multiple tools are split across sibling tool calls, and cost-bearing assistant turns with no tools appear as `(non-tool)` when included.

## Degraded states

The dashboard must show capability gaps explicitly instead of pretending missing data is zero.

Common states:

- `no_data`: the filter has no matching local facts.
- `degraded`: a behavior query timed out or failed, while core dashboard data still loaded.
- `insufficient_models`: model comparison needs at least two model candidates.
- `low_sample`: comparison exists but the sample is too small for a strong claim.
- `unsupported`: the selected Usage analysis metric/dimension/filter combination is not meaningful.
- source-limited facts: historical Antigravity rows and OpenCode rows can degrade to conservative turn facts when source logs do not expose tool-level evidence.

Core `/api/dashboard` data should remain responsive even when Activity categories, Tool usage, Optimization hints, Usage analysis, or Model comparison is degraded.

## CSV export and static export

Choose **Export CSV** from Overview, Usage records or Sessions. The report uses the applied toolbar and Overview filters and their cutoff time. Opening a chart period, ranking entry, calendar date or session in Records keeps that report scope. For example, an Overview model filter carries into the CSV, and a subsequent calendar drill keeps the model's full selected range. The browser downloads the file. On Windows, review the full applied range, Token total and priced fraction. The preview shows the dates and time zone used for the report. If you selected **Today** before midnight, refresh to include the new day. Use `Tab` to focus the applied scope. Scroll with the arrow keys or `Home` and `End` to read long identifiers and the cutoff for the last 24 hours. Select **Save As…** to choose a destination. Cancel the preview with `Esc` or dismiss the Windows dialog to leave files untouched. Switching pages or changing the applied range discards a pending preview. Once saving starts, changing the range leaves that save in progress. Export reads any missing sections on demand, including the CSV session ranking. A failed export can be retried.

The screen distinguishes unpriced usage, partial pricing and known zero costs. The CSV retains the browser's numeric precision. Counts above 9,007,199,254,740,991 may round in the file. The summary encodes an unpriced cost as `0`. Session amounts retain their stored values.

The live dashboard exports the full summary, daily trends, projects,
models, sources, and sessions as a UTF-8 BOM CSV. The visual removal of technical
session IDs does not change the existing machine-readable session field in CSV.
Untrusted labels are
formula-neutralized before RFC-style quoting. For an offline HTML bundle, use:

```powershell
llmusage export html --out .\llmusage-report
```

The static bundle includes `snapshot.json` with the summary cards, Daily activity, Weekly activity, session consumption ranking, the daily token series, default Usage analysis payload, and their renderer assets. Older snapshots omit the new session time keys safely and use an agent/event-count fallback. Snapshot mode disables live Usage analysis controls and shows Event Logs as live-only.

## Sync jobs

The local web dashboard, Windows app, terminal dashboard and CLI share a writer lock and [sync settings](../reference/sync-policy). Check paths and select parsers in **Settings → Data & Sync → Local sync sources** on Windows. **Sync** ignores report source and date filters and never rebuilds history. Cancelling a wait leaves the other writer alone. Cancelling your own import keeps committed records.

Set recent days and concurrency in **Settings → Data & Sync → Sync window and concurrency**, then choose **Save**. Before **Start sync**, check the local UTC window, sources, concurrency, SSH hosts and possible online pricing. The four report windows **Today**, **Last 24 h**, **Custom** and **All** leave these settings unchanged. **Refresh** and automatic statistics refresh only read saved usage. During a sync, the first page of **Usage records** and its totals reflect one committed state. Switch pages to follow progress. **Stopping** means the worker is still finishing active reads. **Partial sync** indicates skipped work or errors. Check **Status** before retrying.

**Settings → Data & Sync → Scheduled sync** imports new usage while the window is open. It is off by default. Choose 15, 30 or 60 minutes. Unlike statistics refresh, each run writes to the database. Runs stay offline unless you allow SSH or online price updates separately. A busy writer skips the interval. Closing the window stops the timer. Missed runs are not queued. [Schedule and permissions](../reference/sync-policy#schedule-imports-on-windows).

## Live refresh and HTTP transfer

- Automatic refresh (`30s` or `60s`) and a completed sync reuse the interactive dashboard path, including custom `since`/`until` filters. Unchanged panel data is not written to the DOM again.
- Filesystem diagnostics are cached for 30 seconds at the web-request boundary and shared by `/api/diagnostics` and dashboard scopes. A completed/failed/cancelled sync or an explicit diagnostics forget invalidates the entry immediately; direct library calls to `Dashboard::diagnostics()` remain cold reads.
- Embedded CSS, JavaScript, and SVG assets return `Cache-Control: no-cache` plus a content ETag, so browsers can revalidate to `304` without stale versioned URLs. Text assets and JSON responses negotiate gzip or Brotli compression. API JSON remains uncached.

The [historical three-view comparison](../reports/spec-69/76-acceptance.md) covers the browser and previous desktop client. For GPUI, see the [Windows 11 core checks and their limits](../reports/spec-77/candidate.md).

## Screenshot fixture for docs maintainers

Use the dev-only example when refreshing docs screenshots without real user data:

```powershell
cargo run --features testing --example docs_dashboard_serve -- --port 37421 --rows 96
```

Use the named-session copy described in the [fixture notes](../reports/spec-61/baseline.md) to reproduce the session counts. Open `/?since=2026-04-01&until=2026-04-04&timezone=UTC` on the local service, select English and the light theme, and scroll to the top. At 100% zoom and 1440×1100, capture the overview in `docs/public/screenshots/web-dashboard-overview.png`.
