---
version: alpha
name: llmusage Airy Glass
description: "Sky glass surfaces and readable measurements for the local usage dashboard and Windows desktop app."
colors:
  surface: "#FFFFFF"
  surface-dark: "#18212B"
  field-start: "#E8F3FF"
  field-end: "#E5F3E7"
  blob-start: "#D2E7FE"
  blob-end: "#CAE5CE"
  blob-mid: "#D6EDEE"
  sheet: "rgba(255,255,255,0.62)"
  sheet-solid: "rgba(255,255,255,0.96)"
  sheet-edge: "rgba(255,255,255,0.70)"
  overlay: "rgba(255,255,255,0.82)"
  well: "rgba(36,48,58,0.04)"
  control-fill: "rgba(36,48,58,0.08)"
  control-edge: "rgba(36,48,58,0.54)"
  on-input: "#FFFFFF"
  ink: "#24303A"
  muted: "#5C6B76"
  input: "#1F6CB0"
  input-wash: "#EBF5FF"
  output: "#317A45"
  output-wash: "#EBF8EC"
  field-start-dark: "#121A22"
  field-end-dark: "#0B1F10"
  blob-start-dark: "#1B2B3C"
  blob-end-dark: "#053616"
  blob-mid-dark: "#06292B"
  sheet-dark: "rgba(28,37,48,0.60)"
  sheet-solid-dark: "rgba(28,37,48,0.96)"
  sheet-edge-dark: "rgba(255,255,255,0.08)"
  overlay-dark: "rgba(30,40,52,0.84)"
  well-dark: "rgba(231,237,243,0.04)"
  control-fill-dark: "rgba(231,237,243,0.08)"
  control-edge-dark: "rgba(255,255,255,0.36)"
  on-input-dark: "#1C2530"
  ink-dark: "#E7EDF3"
  muted-dark: "#A3AFBD"
  input-dark: "#82C0FF"
  input-wash-dark: "#233242"
  output-dark: "#7CD18F"
  output-wash-dark: "#233527"
typography:
  display-num:
    fontFamily: 'system-ui, "Segoe UI", "Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC", sans-serif'
    fontSize: 32px
    fontWeight: 700
    letterSpacing: -0.02em
    fontVariantNumeric: tabular-nums
  title:
    fontFamily: 'system-ui, "Segoe UI", "Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC", sans-serif'
    fontSize: 16px
    fontWeight: 600
    letterSpacing: 0
  body:
    fontFamily: 'system-ui, "Segoe UI", "Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC", sans-serif'
    fontSize: 14px
    fontWeight: 400
    lineHeight: 1.7
    letterSpacing: 0
  meta:
    fontFamily: 'system-ui, "Segoe UI", "Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC", sans-serif'
    fontSize: 12px
    fontWeight: 400
    letterSpacing: 0
rounded:
  check: 4px
  control: 12px
  image: 12px
  well: 16px
  sheet: 20px
  pill: 999px
spacing:
  min: 8px
  sm: 12px
  md: 16px
  lg: 24px
  xl: 32px
  xxl: 48px
material:
  field-angle: 160deg
  blob-opacity: 0.70
  blob-fade: 70%
  blob-max: 3
  overlay-blur: 20px
  overlay-blur-min: 16px
  overlay-blur-max: 24px
  overlay-saturate: 1.15
  backdrop-max: 6
elevation:
  sheet-highlight: "inset 0 1px 0 rgba(255,255,255,0.55)"
  sheet-shadow: "0 12px 40px -16px rgba(30,60,90,0.14)"
  overlay-highlight: "inset 0 1px 0 rgba(255,255,255,0.65)"
  overlay-shadow: "0 24px 64px -24px rgba(30,60,90,0.22)"
  sheet-highlight-dark: "inset 0 1px 0 rgba(255,255,255,0.06)"
  sheet-shadow-dark: "0 12px 40px -16px rgba(0,0,0,0.45)"
  overlay-highlight-dark: "inset 0 1px 0 rgba(255,255,255,0.08)"
  overlay-shadow-dark: "0 24px 64px -24px rgba(0,0,0,0.60)"
motion:
  press-scale: 0.98
  press-duration: 120ms
---
<!-- design-atlas: entry=style:airy-glass; source=first-party; license=MIT -->
<!-- customized: llmusage surfaces, local bilingual typography, chart and operational semantics, responsive behavior and acceptance -->
<!-- palette: sky; reason: accent --accent #2563EB (hue 263) is within 13° of sky (anchor 250) -->

# llmusage · Airy Glass

## Reading the overview

This is the target design for the browser dashboard and the Windows desktop app. In the first viewport a reader should be able to identify the data source or mode, the active time range, and the Token total. Keep the unit, period and cost qualification beside the relevant value. Put the work of changing scope next to the result. Give the native quota view the same reading order for provider, remaining allowance and reset time.

## Statistics destinations

The browser and Windows app open **Overview / 总览** on a fresh launch. Keep the applied range, report timezone, source, model, host and project while following a destination. Browser fragments map to pages. The Windows workbench uses native navigation, not URLs.

| Destination | Content and existing links |
| --- | --- |
| Overview · 总览 | Summary, daily Token mix and trends, models, sources, hosts, projects and costs. Their previous section fragments still open this page. |
| Usage records · 用量记录 | Filtered subtotals, grouped trend and ranking, bounded activity calendar and paginated event log. Each drill keeps the applied reporting window and offers Undo. `#records`, `#logs` and the calendar fragment enter here. Expand a row to request its retained detail. |
| Sessions · 会话 | Compact session, Token, known-cost and cache-read totals above activity. The browser shows daily activity and distributions before the Top 10 and weekly activity. On Windows, pair the Top 10 with a daily or weekly chart on wide screens. Each chart is a single target at least 44 × 44 logical px. Click to advance and use arrow keys to browse. Project and model distributions share a two-column row on wide screens. Stack them on narrow screens and allow keyboard scrolling through enlarged rows. `#sessions`, `#top-sessions` and `#hour-of-week` enter here. Choosing a ranked session opens its filtered records. Recent activity (Recent sessions on Windows) includes every session in the selection. Returning from its records restores the page and focused row. |
| Analysis and operations | Behavior analysis, multidimensional Usage analysis and the sync center with diagnostics have separate links. CSV export stays in the toolbar and reads its missing sections when selected. Windows Quota opens its cache and providers only on demand. |

Three layout properties come from [Magpie Usage at 93c365b](https://github.com/yetone/magpie/tree/93c365b828eb5e866c633c6f5703dd54d2093e64/internal/gui/assets/plugins/usage). Group the primary measurements in a compact row. Pair a chart with its ranking on a wide surface and stack them on a narrow one. The Windows Overview instead gives its trend the full width, as described under [Reading the Windows overview](#reading-the-windows-overview). Let a reader follow a peak or a session into the underlying records. Keep text, labels, query scope and color tokens specific to llmusage.

## Colourway

Sky retains the project's blue interaction accent and gives input and output distinct hues. The browser gradient runs from a pale blue to a pale green at 160 degrees. Dark mode uses the corresponding deep blue and deep green. Use both groups as a pair. The [Windows GPUI workbench](#windows-gpui-workbench) has its own surface and type rules below.

<!-- palette:begin colourway -->
Colourway: `sky` (天蓝 → 鼠尾草绿 / sky to sage).

- Field: `#E8F3FF` to `#E5F3E7`.
- Blobs: `#D2E7FE`, `#CAE5CE`, `#D6EDEE`, each at opacity 0.70.
- Input: `#1F6CB0` on `#EBF5FF`.
- Output: `#317A45` on `#EBF8EC`.
- Other colourways: `mint`, `sky`, `apricot`, `slate`, or `hue:<0-359>`.
<!-- palette:end colourway -->

<!-- palette:begin colourway-dark -->
Dark group of `sky`.

- Field: `#121A22` to `#0B1F10`.
- Blobs: `#1B2B3C`, `#053616`, `#06292B`, each at opacity 0.70.
- Input: `#82C0FF` on `#233242`.
- Output: `#7CD18F` on `#233527`.
<!-- palette:end colourway-dark -->

## Surfaces and legibility

| Surface | Use | Treatment |
| --- | --- | --- |
| Field | Window background and space between panels | At most three static radial washes. Titles may use ink directly on the field. Put secondary text inside a sheet. |
| Sheet | Navigation rail, filter bar, overview, chart and table groups | Sheet fill, 1px sheet edge, inset top highlight, one soft shadow, 20px radius. Leave a visible gutter. |
| Well | KPI cluster, chart plot, expanded row, status details | Flat inset fill and 16px radius. A table needs one sheet for the whole table. Keep rows flat. |
| Overlay | Open date chooser, menu or sticky toolbar above scrolling content | Use the overlay fill and a single shadow. Only these surfaces may blur scrolling content, 20px by default. Cap simultaneous backdrops at six. |

Use the solid sheet fallback when backdrop filtering is unavailable for an overlay. Reduced transparency and higher contrast use solid sheets and overlays throughout. Under forced colors allow system colors for text, outlines and selection. Disable press motion when reduced motion is requested. Keep chart plots, table rows and log lines stationary.

## Type and color

Use the local system sans stack in the tokens above for headings, labels and sentences. Keep Chinese labels at normal tracking and use sentence case in English. Body is 14px with 1.7 line height, section titles 16px/600, metadata 12px and primary readings up to 32px/700. Use tabular figures and right alignment for comparable numbers. Reserve local monospace (ui-monospace, Consolas, Menlo, monospace) for log lines, paths, IDs and endpoints. Long identifiers can wrap or scroll inside their region, with the full value reachable by keyboard.

| Role | Light | Dark | Use |
| --- | --- | --- | --- |
| Ink | #24303A | #E7EDF3 | Headings, KPI values, table body, active control text on neutral fills |
| Muted | #5C6B76 | #A3AFBD | Units, axes, timestamps and descriptions on sheets and neutral wells |
| Input | #1F6CB0 | #82C0FF | Input Token series, links, primary action and focus outline |
| Output | #317A45 | #7CD18F | Output Token series and its labeled legend |
| On input | #FFFFFF | #1C2530 | Text on a filled primary action |

Keep source identity colors with source names and existing local logo assets. A series gets a label plus a marker, line style or direct value. Preserve the ordering and legend of the activity scale. Use neutral ink for aggregate totals, cost and cache figures. Use labeled status treatments for healthy, warning and failure. For status text on a sheet start with #246447 / #91DBAC (healthy), #784C08 / #F1C477 (warning), #9A343A / #FFA9AE (failure), light / dark. Use the ink or solid surface fallback if the final composite fails contrast. An output series has a Token unit. A successful operation has a status word.

## Components

| Task | Composition and interaction |
| --- | --- |
| Read the overview | Group related measurements in one sheet. Put the value first, then its unit, period and explanation. A missing value keeps its reason. A measured zero retains its unit. Keep cost qualifications, source evidence badges and the distinction between historical and active sources. |
| Navigate and filter | Use a location indicator and selected-state text or shape. Group presets, custom dates, source/model and existing host/project controls by function. Keep apply/reset, auto-refresh and visible focus reachable at narrow widths. Updating a range preserves the filter identity and keyboard position. |
| Compare usage | Keep axes, legends and units in the same sheet as their plot. Put long model/project names beside aligned numeric columns. Retain the baseline, category order and precision. Heatmaps, session rankings and behavior panels explain unavailable or partial observations where they appear. |
| Explore and export | Keep the query controls beside the results and identify pending or stale results during a refresh. The CSV action shows availability for the current mode/data. Keep each client's existing export contents, safeguards and destination. |
| Operate sync and inspect logs | Group action, worker lock or job status, last outcome and diagnostics. Use text for running, terminal and unavailable states. Log metadata uses the secondary tone, the message uses ink, and a failure retains its explanation. |
| Check desktop quota | Show provider, measurement, unit, reset time and cache state together where supplied. Keep account email masked initially. After a switch changes, label only the remaining readings. Show “Refresh to check” for a new grant until checked. Keep this distinct from missing credentials, provider failure and missing data. |

Controls support default, hover, keyboard focus, pressed, selected and disabled states where applicable. Use a visible 2px focus outline, with separation from a matching button fill. Text meets 4.5:1 for normal sizes and 3:1 for large type. Essential control edges, chart marks and keyboard indicators meet 3:1 against adjacent colors. Measure actual composited states, including tooltips and the solid fallback.

## Layout and delivery

Use 8, 12, 16 and 24px for common gaps. Align related values within a row and let sparse sections size to content. Keep the 720px narrow navigation arrangement and 44px touch controls. At phone width, stack groups and allow wide tables to scroll locally. Verify the desktop app at its 1280 × 800 initial size and the dashboard at 1440px and a phone width. Check wide desktop when changing the content rail.

The Rust-served dashboard and snapshot bundle use embedded assets. Web uses a saved theme or system preference. The Windows app restores its theme and language from `desktop.json`, defaulting to dark and Simplified Chinese. Keep snapshot availability and public aggregate restrictions specific to the browser.

## Windows GPUI workbench

The Windows app in `desktop/native/` renders directly in GPUI. It shares
Sky roles with the browser, not its stylesheet. Use one Rust palette in
`desktop/native/src/theme.rs`. The window field, opaque content sheet and
flat inset wells separate depth; do not frame each row. Keep one emphasis per
page: on Overview it is the normal-weight Token total. Show the applied scope
and priced fraction beside the readings. Label every series, not just their
colours. Use the following opaque light / dark pairs:

| Role | Light ink on surface | Dark ink on surface |
| --- | --- | --- |
| Body | `#24303A` on `#FFFFFF` (rail `#F3F3F3`, card `#FAFAFA`) | `#E7EDF3` on `#242424` (rail `#202020`, card `#2C2C2C`) |
| Secondary | `#52616B` on `#FFFFFF` (darkened from `#5C6B76` for native glass-wash contrast) | `#A3AFBD` on `#242424` |
| Input / focus | `#1F6CB0` on `#EBF5FF` | `#82C0FF` on `#233242` |
| Output | `#317A45` on `#EBF8EC` | `#7CD18F` on `#233527` |
| Cache and other, chart fills only | `#768A9D` on `#FFFFFF` and `#F3F3F3` | `#71859A` on `#242424` and `#202020` |

OLED uses the dark chart fills on `#000000`. Keep every chart fill at 3:1 or
more, unrounded, on both the sheet and the rail colour behind a selected
period.

Use Segoe UI with Microsoft YaHei UI and symbol fallbacks, and tabular
readings. Body is 14 px on 24 px. Section and page headings are 16 and 24 px
semibold (600). The primary reading is 36 px regular (400). Keep numbers
with their units. Use a 4 px grid, 4–8 px within a group and 16–32 px
between groups. Business controls have separate targets at least 44 × 44
logical px. Allow at most one solid primary action per screen.

### Window and material

Draw the title bar in GPUI. Keep the same window identity, per-profile single
instance and native resize edges. In the top 48 px keep the brand and free
space draggable, including a continuous strip below the three 46 × 32 px
caption buttons. Preserve native drag, double-click, system menu, Alt+Space
and Snap Layouts. Give each caption action one native pointer handler, a
localized accessible name and keyboard activation. Distinguish inactive
chrome and restore/maximize. Keep business commands in the page header
below. Start at 1280 × 800, clamping initial and minimum sizes to the work area.

Use `desktop/native/packaging/icon.ico` as the only source of the application
icon. `desktop/native/build.rs` embeds all six sizes (16, 24, 32, 48, 64 and
256 px) as icon group 1, the resource GPUI loads for the window, in both
development and release builds. Packaging writes version information only and
must reject an executable whose icon group is missing, renumbered, duplicated
or drawn from another file. The installer uses the same file. Show the same
icon at 24 logical px before the product name in the title bar, choosing the
embedded size that covers the display scale. It keeps its own opaque plate and
colours in every theme, including high contrast, so do not tint it or add a
backing patch. The icon is decorative: the adjacent product name carries the
meaning, and the icon stays part of the drag area.

On Windows 11 desktop build 22621 or later, adopt the `style:native-glass`
layered surface stack using upstream `gpui = "=0.3.0"` without forking the
engine or attempting same-HWND external **HyperGlass** (`gpui_renderer_d3d11`
already occupies the single `CreateTargetForHwnd(hwnd, false)` slot per
ADR 0020 / Design Atlas ADR-0005). Support four user-selectable window
materials: `mica` (`DWMSBT_MAINWINDOW`), `mica_alt` (`DWMSBT_TABBEDWINDOW`),
`acrylic` (`DWMSBT_TRANSIENTWINDOW`), and `solid` (with `solid_cleartype`
distinguishing instant-toggle Mica backing from full opaque ClearType
backing). Do not paint `0.82` per-label/button backing patches behind chrome
text or unselected navigation items; instead, coordinate the transparent title
bar, full-height docked rail, and page header with one continuous asymmetric
neutral **Surface Wash** driven by `surface_wash` (`0..=100`, default `50`),
enforcing a higher readability floor on Acrylic chrome strips. Dock the main
reading surface (all 7 business pages, startup/sync review, and Settings
detail pane) flush `0 px` against the right and bottom window edges, separated
from chrome by `1 px` hairlines with an `8 px` top-left inner corner. Keep
chart plots, filters, menus, tooltips, dialogs, and popups opaque
(`alpha == 1.0`) with `1 px` borders (constant `2 px` on text inputs to avoid focus jitter) and zero outer halo shadow.

Evaluate the fail-closed R1 precedence order at startup and on every system
or setting change, preserving saved user preferences across overrides and
restoring them automatically once cleared: (1) High contrast on, (2) high
contrast query unknown, (3) damaged preferences read-only (reported
distinctly from user-selected Solid), (4) system transparency off, (5) system
transparency query unknown, (6) in-app reduce transparency on, (7) OLED Pure
Black (`#000000`, yielding to High Contrast palettes when High Contrast is
active), (8) Windows 10 (`< 22621`) or unknown OS build (Solid only, with
Mica/Mica Alt/Acrylic hidden and explained inline), (9) Windows 11 user
material choice, and (10) DWM write/readback failure. Synchronize
`DWMWA_USE_IMMERSIVE_DARK_MODE` unconditionally at four moments (before first
frame, system-appearance callback, window activation, and settings change).
Restore `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_DEFAULT` explicitly when
leaving Acrylic. Re-evaluate the material cache whenever any material input
changes or a forced resync arrives. High contrast always wins and uses system
colours and shape/border feedback without swapping foreground/background pairs.

Measure unrounded text (4.5:1), large type, controls, focus and essential
graphics (3:1) against their final composited backgrounds, including black
and white extremes. Check pixels in unobstructed foreground light, dark,
OLED, and reduced-transparency captures against solid controls on the same
wallpaper. Non-input desktop screenshots and DWM flags alone cannot
establish glass translucency.

### Navigation and commands

Pin the brand and collapse button. Use a 232 px rail with a 56 px icon
mode by choice or automatically at 760 px and below. Align the workspace
and header. Scroll only the middle groups (Workspace, Analysis, Operations)
for Overview, Usage records, Sessions, Behavior analysis, Usage analysis,
Status and Quota in order. Keep the same sync job visible in the footer
and Status. Add Settings there only once functional. Use original local
line icons on one grid with consistent stroke. Keep the 3 px active marker
slot reserved, text aligned, hover and press distinct, and a separate
focus outline at least 2 px thick. Show compact names on hover and keyboard
focus. Keep labels and commands accessible at 720 × 800 and 668 × 480.

Use one ordered set of navigation and command slots before body controls.
Tab and Shift+Tab move focus without selecting. Enter and Space activate
once. Return focus to the invoker after dismissal. Keep sync, refresh,
filters and export accessible wherever applicable as layouts change. Pin
Settings in the footer. Keep language and appearance in Settings and expose
Ctrl+L and Ctrl+T on the respective rows (`Ctrl+T` toggles Light and Dark;
when OLED Pure Black is active, it switches to Light). Settings replaces
business navigation with a searchable 232 px category rail covering 3
categories in order: General (Language, Statistics refresh, Quota providers
and cache), Appearance & Typography (Theme & colors, Glass & window material,
and Typography) and Data & Sync (Local sync sources, SSH hosts, Sync window
and concurrency, Scheduled sync). This replaces the 7-category decision of
Spec #117. The material, typography and card contracts of #117 still apply.
The detail surface fills the right pane
flush `0 px` to the right and bottom edges with zero exposed wide-screen gap.
Its card stream follows the column rules below. At 760 px and
below keep a 56 px rail with a search trigger. All 3 categories use standard
64 px min-height, 8 px radius, bordered setting cards. Language, Statistics
refresh and Appearance & Typography use inline direct controls
(segmented selectors, switches, sliders and steppers). The two font rows show
the current face on a button that opens the shared popover. Glass/Appearance
and Typography keep independent Reset actions.

The quota, source, SSH, sync and schedule forms are always shown inside their
card. They have no disclosure header. Opening Settings or changing category
reads local configuration only. It never contacts an SSH host, reads quota
credentials, requests quota or starts a sync. Saving, validation, conflict
recovery and network consent work as before. Each form is one Tab group, so
the number of hosts or folders cannot interleave two forms.

Each category lists its settings in a left and a right group:

| Category | Left | Right |
| --- | --- | --- |
| General | Language, Statistics refresh | Quota providers and cache |
| Appearance & Typography | Theme & colors, Glass & window material | Typography and its preview |
| Data & Sync | Local sync sources, SSH hosts | Sync window and concurrency, Scheduled sync |

Show the groups side by side when the available width is at least 1120 px. The
available width is the window width minus the rail and the left and right page
padding. With default reading settings the change happens between a 1360 px and
a 1440 px window. Two columns take at most 1440 px in total, including their
gap. Below the threshold show one column of at most 980 px. Convert the
threshold by app scale and by text size, and use the larger result. The two
maximum widths follow app scale only. Align both columns at the top and keep
each card at the height of its content. Search results always use one column.

Visual, Tab and accessibility order all go through the left group first and
then the right group. Each Reset button belongs to its own section, so
Reset typography follows the last control of the left group. Scroll the focused
control into view. When a resize changes the number of columns, keep the
category, drafts and focus. Keep the setting the reader was looking at in
place, and return to the same position when the width changes back. An open
font list stays with its button. The preferences warning lines up with the
cards below it.

Search covers every choice, source names, the bilingual `Reading` / `阅读`
aliases across all typography rows and the former category names in both
languages. An exact former category name lists its form first. A source name
lists the source form before the quota provider of the same name. Tab, Shift+Tab
and assistive technology follow the order shown, including results whose form
was already visited. Opening a result scrolls to the setting and highlights it
briefly. Aliases for hidden or OS-unsupported material controls route to the
visible material parent row and explain why they are unavailable.

Esc and Alt+Left close one layer at a time, in this order: input method
composition, popover, search results, an SSH removal confirmation or a running
SSH test or registration, the jump back to the search results, then Settings.
Edits to other settings in Data & Sync keep a running SSH test or registration
and a passed test. Leaving the category or Settings cancels the operation and
clears the result. When a reply or a conflict removes the focused control, focus moves
to the reload or retry button of that form. Focus that the user has already
moved stays where it is. Exit preserves report state and clears quota identity.
Statistics refresh pauses in Settings.

In SSH settings, **Test connection** checks the current draft. **Save host**
rechecks and registers it. Report each completed change in the existing
status line. If the list cannot refresh after a successful write, say it was
saved, hide stale actions and offer **Reload** without repeating the change.

When a confirmed path or SSH registration changes, stop the job and explain that committed
records were kept. Refresh the report and reopen the scope review. During
settings or editing, preserve the current task and show the warning on
**Retry sync**. Only a fresh confirmation can start another import.

### Shared popover

Use one popover component for choices that do not fit in a setting row. Draw
it with GPUI's deferred drawing and anchoring, on the opaque sheet colour with
a 1 px control-edge border, an 8 px radius and no outer shadow. Show at most
one at a time.

Open it 4 px below its trigger and keep it at least 8 px inside the window.
Flip it above when the space below is too small and the space above is larger,
and never cover the caption buttons. Decide the side from the preferred size,
not from the current content, so filtering cannot make it jump. When neither
side can hold two thirds of the content, let it cover the trigger. Follow the
trigger when the window is resized. Opening, filtering, choosing and closing
must not change the page height or its scroll position, even when the trigger
touches the edge of the page or is partly cut off by it. Scroll after closing
only when the layout changed meanwhile and left the trigger cut off. Moving the
focus to the trigger with Tab still brings all of it into view.

While it is open, a press anywhere outside only closes it, including a press
on the caption buttons or on the trigger. Nothing below reacts, and the page
does not scroll. Escape and Alt+Left close this layer first and return focus to
the trigger. An active input method composition keeps Escape until it ends.
Tab order continues from the trigger into the popover, and tabbing out of it
closes it. Switching to another window leaves it open.

Expose the setting name, the current value and the expanded state on the
trigger, and the setting name on the popover.

### Choosing a custom time range

**Custom** in the time range bar opens the shared popover on every page that has
the bar, which is every page except Quota. The report stays visible behind it.
The popover holds the start and end fields, a month calendar, **Cancel** and
**Apply**. Start from the applied custom dates, otherwise from empty fields and
the current month. Mark today by the report time zone, and begin the week on
Monday. Keep six calendar rows so that turning months cannot move the controls.

The first day chosen is the start and the second is the end, whichever comes
first. With both ends present, the next day starts again. A day also completes a
range that has one end typed. Both ends are included, and a blank end is open.
Fill the ends, tint the days between and mark today with a short bar. Under high
contrast outline the days between instead of tinting them.

Only **Apply** changes the scope, saves it and reads the report, once. Choosing
days, turning months and pressing Enter in a field never do. Enter in a field
checks that date alone and shows its month. Cancel, Escape and a press outside
drop the draft and keep the applied range. An invalid or reversed range stays
open with the message under the fields and focus on the field to correct. After
Apply, focus returns to **Custom**, which carries the applied range as its value.

The calendar is one Tab stop between the month buttons and Cancel. Arrow keys
move by day and week, Page Up and Page Down by month, Home and End to Monday and
Sunday. Enter or Space chooses the day. An active composition keeps Enter and
Escape. Days are at least 44 × 44 logical px. When the window is too small for
the calendar, scroll inside the popover and reveal whatever has focus.

The complete filter form keeps its own date fields and draft. Opening it closes
the calendar.

### Reading preferences

Keep the default 14/24 type rhythm, 100% app scale and standard density.
Offer local text and number families in the shared popover, each with a search
box, a count and a virtual list of fixed height (single Tab stop with arrow-key
roaming). Arrow keys only move the highlight. A click or Enter applies the
family at once and keeps the popover open, and closing it does not undo the
choice. Start at the current family. Say in place when fonts are still loading,
when nothing matches, when the saved family is missing and when the choice
could not be saved. Keep a Segoe UI fallback, including CJK and symbols on
custom faces. Add an optional
DirectWrite-verified monospace `number_font` (default Auto) wired dynamically
to numeric columns and live preview across all report pages. Keep numeric
columns on a tabular face even when the chosen text family has proportional
digits. Keep a missing family or number font in the profile and identify the
active substitute in Settings.

Let the user choose 12–20 px body text (`1 px` stepper) before applying
80–150% app scale. Derive heading sizes and leading from the body. Scale app
controls, chart labels and spacing in logical units. Leave DPI conversion to
GPUI and keep the native caption geometry independent. Compact, standard and
relaxed density change layout spacing and row height. Keep business targets at
least 44 × 44 logical px even when zooming out. Keep the proportional narrow
collapse breakpoint (`20 px + 150%` ≈ `1628.57 px` may auto-collapse at
`1600 px` while `<= 18 px + 150%` stays expanded at `1600 px` and all
`12–20 px` combinations stay expanded at `>= 1700 px`). Reflow a crowded
header, stack record fields and scroll enlarged content. Keep Back and Reset
typography reachable at 720 × 800 with 20 px text and 150% app scale.

### Reading behavior analysis

Use the same date controls, applied scope and view tabs as Usage records.
Keep the active tab underlined and keyboard focus separate. Put the current
report version and priced record count beside the evidence status. Announce
when pricing coverage is still loading even if the active section is ready.
A local retry keeps the version visible while other sections remain usable.
Replace all results if a different revision arrives. Never expose database
identifiers or file paths as version labels.

Use words for pending, failed, missing and limited evidence. Keep recorded
turns, attributed costs and recommendations legible when a related section
fails. Say when a denominator is missing or a model sample is small. Keep
the basis for each estimate beside the result. Wrap long names without
changing the accessible name. Align numeric columns, keep amounts with
units and let keyboard readers scroll the report independently.

The 50-group limit can hide records with no linked tools. Mark tool
coverage as unknown when the table fills without such a row. Keep any
findings. With incomplete evidence, an empty list of suggestions cannot
establish a perfect score or zero potential savings.

### Reading usage analysis

Keep the shared date range and time zone above the metric, grouping,
interval and rank limit. Show the state of Include Other and the count
of active page filters before the detailed filters. Clearing page filters
preserves the metric and ranking. Resetting the analysis restores the
default combination without changing the shared scope.

Give the total visual priority. Keep pricing coverage and any overlap
warning beside it. Label each time point and rank with its group and
value. Repeat the metric in both plots and on the selected row. Show
exact integer counts in the scale and labels. Omit shares for unknown
prices and overlapping session or turn counts.

Stack the plots at narrow widths. Paint at most eight rows per plot
and page them independently. Keep selection distinct from focus. Reveal
a focused row when it grows or a page changes, then allow free scrolling.

### Reading usage records

Keep the page heading and report commands together. Pin the sync action
next to its status in the rail. The sheet starts with a segmented date
choice and the applied scope, including time zone. Put the selection totals
on one line when they fit. Keep the view tabs and cursor controls together.
Reserve both pager targets even at the ends. Show inactive arrows as
disabled. Use a 2 px focus ring independently of the active tab underline
and the selected date wash.

Use a single set of column edges for the heading and every row. Right-align
Token counts and USD amounts. Keep a wider gap before the session. When
space is tight, wrap groups and move secondary fields into the row detail
before squeezing time, model, Token or cost. Retain the offset, exact amount
and original identifiers in the detail. Escape closes it and leaves focus
on the same row. Count only rows entirely between the header and the bottom
of the scroll viewport. Six must fit at 1280 × 800 with an expanded rail
and a full 20-event page at default settings in either language.

### Reading the Windows overview

Set the readings in three rows, on the sheet itself and without tinted blocks.
The first holds the Token total, the known cost with its priced fraction, the
cache read share, and the record and session counts. The second holds
non-cached input, output, cache reads and cache writes as equals. The third
holds the diagnostics, followed by the note about earlier accounting when it
applies. Line up the columns of the first two rows. Use two columns when the
page is narrow and one when the text is enlarged, and wrap a long diagnostic
instead of clipping it.

Show the known cost with separators and two decimal places. A priced zero
reads `$0.00`, a smaller positive amount reads `<$0.01`, and a selection
without prices reads Unpriced. Keep Partial beside the amount when some
records have no price. Give the whole amount in a tooltip and in the
accessible name. Other pages keep their exact amounts.

Give the trend the full width of the page. Its plot is 180 to 360 logical px
high, multiplied by the app scale. As the window grows, let the plot reach its
limit before the rankings come into view. Put the rankings below the chart,
side by side on a wide window and stacked on a narrow one.

At 1280 × 800 with default settings, show the three rows, the legend, the
plot, its time axis and the current reading without scrolling, in either
language. To make room on a wide window, put the applied scope and any refresh
notice beside the date ranges, and the selected period between the two ends of
the time axis. A narrow window or enlarged text may scroll, but must not
overlap or lose a reading. Keep every target at least 44 × 44 logical px.

### Choosing the trend's granularity

Offer Auto, Hour, Day, Week and Month above the Overview trend. The shared
query decides what Auto means for a range and which choices it allows: hours
for 2 days or less, days to 180, weeks to 1096, then months, years or groups
of years. Never work that out again in the interface. Name the period length
in use beside the control, and never draw more than 180 periods.

Show why a choice is unavailable as text in the same row. Keep the choice
focusable and give assistive technology the same reason. When a new range
rules out the current choice, return to Auto and say so. Wrap a long text
beside the controls, where two lines are no taller than they are. Move it
below them only when too little width is left. Keep a choice until the app
closes, across ranges, pages and empty results. Do not write it to
preferences.

Changing granularity reads the chart only. Keep the summary, range, filters,
scroll position and keyboard focus. Discard a result that arrives after a
newer choice. Keep the control in place while the chart loads or fails. With
no matching records show the page's empty state without the control.

### Reading the trend's composition

Draw each period as one stacked bar. From the baseline up it shows cache and
other, non-cached input, and output. Cache and other is the total less the
two other parts. The height is the period's total. Offer **Input and output
only** beside the granularity choices: it removes the first part and rescales
the axis, legend and reading together. Never use a second axis. Changing this
choice reads nothing and lasts until the app closes. Do not write it to
preferences.

When a period's input and output exceed its recorded total, set cache and
other to zero and draw their sum. Say so beside the chart, and keep the
recorded total and the excess in the reading. Judge this by the period's sums
only. The per-record diagnostics in the summary can differ and stay visible.

Use plain colours, without patterns or an ink bar for the total. Separate the
parts with a one-pixel gap and list them in the legend from the bottom up, so
input and output never depend on colour alone. High contrast draws the parts
solid, striped and checked in the system text colour, each with a solid top
edge. Bars stay apart at 180 periods, where the patterns may be too narrow to
tell, so the legend and the reading must still name every part.

Lay bars out in whole device pixels, whatever the size of the plot. A nonzero
bar is at least one pixel. So is each nonzero part, and the largest part gives
up the pixels so that the bar keeps its height. When they do not fit, remove
the gaps first, then keep the largest parts that fit. Mark a measured zero
with a short line on the baseline and a period without records with a dash
halfway up. Explain either mark in the legend when it appears.

Give the period, the total and all three amounts as text under the chart, and
the same text as the chart's accessible value. Include parts too small to
draw.

### Exploring usage and exporting CSV

Keep Events, Trend and ranks, and Calendar on the same flush reading surface
(soft-washed when glass is active, opaque `alpha == 1.0` under Solid and
overrides) while keeping chart plots, menus, tooltips, and dialogs opaque
(`alpha == 1.0`). Label
the metric and grouping separately. Match series numbers to rank numbers.
Show local offsets on hourly marks and test for gaps between actual instants.
Keep empty periods distinct from zero readings. Mark the current keyboard
point with text and an outline. Wrap the calendar before targets shrink.

Keep the global applied scope visible above temporary drill-downs. Undo
one step at a time, restoring the originating mark, scroll and page only
while its data revision is valid. Give Overview, Usage records and Sessions
the same secondary CSV action. Review the complete applied range, exact
Token total and price coverage before Save As. Keep cancel, retry and the
original action's focus available across asynchronous reads and writes.

## Contrast reference

These catalog measurements cover the Sky token pairs. The light muted-on-field sample is 4.28:1, so place small muted labels on a sheet or well. Sheet edges separate materials visually. Interactive elements use the control edge. Check status treatments, charts, live overlay content and focus at implementation time.

<!-- palette:begin contrast -->
Inputs, checkboxes, radios, and switches draw their boundary in `{colors.control-edge}`. On the worst paper that edge is 3.16:1; the non-text minimum is 3:1. The 2px focus ring is `{colors.input}` (`#1F6CB0`): 5.48:1 on white and 5.01:1 on the worst paper. The white paper edge on the field start is 1.12:1, so it cannot be a control boundary.

`{colors.ink}` may sit directly on the field: 10.50:1 on the worst blob. `{colors.muted}` on the field is 4.28:1 at worst, below 4.5:1, so secondary text stays on paper or a well in this colourway.

| 前景 | 背景 | 比值 | 门槛 | 用途 |
| --- | --- | --- | --- | --- |
| `#24303A` | `#FFFFFF` | 13.47 | 4.5 | 正文,不透明回退 |
| `#24303A` | 白 0.62 叠 `#E8F3FF` | 12.85 | 4.5 | 正文,纸在底场起点上 |
| `#24303A` | 白 0.62 叠 `#E5F3E7` | 12.76 | 4.5 | 正文,纸在底场终点上 |
| `#5C6B76` | 白 0.62 叠 `#E8F3FF` | 5.25 | 4.5 | 次要文字,纸在底场起点上 |
| `#5C6B76` | 白 0.62 叠 `#E5F3E7` | 5.21 | 4.5 | 次要文字,纸在底场终点上 |
| `#24303A` | 白 0.62 叠 (`#CAE5CE` 0.70 叠 `#E5F3E7`) | 12.31 | 4.5 | 正文,最差的纸 |
| `#5C6B76` | 白 0.62 叠 (`#CAE5CE` 0.70 叠 `#E5F3E7`) | 5.02 | 4.5 | 次要文字,最差的纸 |
| `#5C6B76` | `#24303A` 0.04 叠 白 0.62 叠 (`#CAE5CE` 0.70 叠 `#E5F3E7`) | 4.68 | 4.5 | 次要文字,最差的纸上的中性内容块 |
| `#24303A` | `#CAE5CE` 0.70 叠 `#E5F3E7` | 10.50 | 4.5 | 正文直接落在底场上,最差的色斑 |
| `#5C6B76` | `#CAE5CE` 0.70 叠 `#E5F3E7` | 4.28 | 只报告 | 次要文字落在底场上,只报告,本色板不可 |
| `#24303A` 0.54 叠纸 | 白 0.62 叠 (`#CAE5CE` 0.70 叠 `#E8F3FF`) | 3.16 | 3 | 输入框、复选框、单选、开关的边界,最差的纸 |
| `#1F6CB0` | `#EBF5FF` | 4.97 | 4.5 | 输入或完成,正文与大号数字 |
| `#1F6CB0` | 白 0.62 叠 (`#CAE5CE` 0.70 叠 `#E5F3E7`) | 5.01 | 4.5 | 链接,最差的纸 |
| `#1F6CB0` | `#FFFFFF` | 5.48 | 4.5 | 主要按钮上的白字,不透明回退上的链接 |
| `#317A45` | `#EBF8EC` | 4.79 | 4.5 | 输出,正文与大号数字 |
| `#317A45` | 白 0.62 叠 (`#CAE5CE` 0.70 叠 `#E5F3E7`) | 4.80 | 4.5 | 输出色的文字,最差的纸 |
| `#317A45` | `#FFFFFF` | 5.25 | 4.5 | 输出色,不透明回退 |
| `#FFFFFF` | `#E8F3FF` | 1.12 | 只报告 | 白描边,不能当控件边界 |
| 白 0.62 叠 `#E8F3FF` | `#E8F3FF` | 1.07 | 只报告 | 纸与底场的明度比,只报告,层次不靠它 |
<!-- palette:end contrast -->

<!-- palette:begin contrast-dark -->
In the dark group, inputs, checkboxes, radios, and switches draw their boundary in `{colors.control-edge-dark}`. That edge is 3.23:1 on the worst paper and 3.20:1 on the worst overlay; the non-text minimum is 3:1. The 2px focus ring is `{colors.input-dark}` (`#82C0FF`): 7.94:1 on the worst paper and 7.77:1 on the worst overlay. The paper edge on the field start is 1.37:1, so it cannot be a control boundary.

`{colors.ink-dark}` may sit directly on the field: 12.49:1 on the worst blob. `{colors.muted-dark}` on the field is 6.61:1 at worst, so 12px secondary text may sit on the field in this colourway.

| 前景 | 背景 | 比值 | 门槛 | 用途 |
| --- | --- | --- | --- | --- |
| `#E7EDF3` | `#1C2530` | 13.12 | 4.5 | 正文,不透明回退 |
| `#E7EDF3` | `#1C2530` 0.60 叠 `#121A22` | 13.80 | 4.5 | 正文,纸在底场起点上 |
| `#E7EDF3` | `#1C2530` 0.60 叠 `#0B1F10` | 13.73 | 4.5 | 正文,纸在底场终点上 |
| `#A3AFBD` | `#1C2530` 0.60 叠 `#121A22` | 7.31 | 4.5 | 次要文字,纸在底场起点上 |
| `#A3AFBD` | `#1C2530` 0.60 叠 `#0B1F10` | 7.27 | 4.5 | 次要文字,纸在底场终点上 |
| `#E7EDF3` | `#1C2530` 0.60 叠 (`#053616` 0.70 叠 `#121A22`) | 12.94 | 4.5 | 正文,最差的纸 |
| `#A3AFBD` | `#1C2530` 0.60 叠 (`#053616` 0.70 叠 `#121A22`) | 6.85 | 4.5 | 次要文字,最差的纸 |
| `#A3AFBD` | `#E7EDF3` 0.04 叠 `#1C2530` 0.60 叠 (`#053616` 0.70 叠 `#121A22`) | 6.16 | 4.5 | 次要文字,最差的纸上的中性内容块 |
| `#E7EDF3` | `#053616` 0.70 叠 `#0B1F10` | 12.49 | 4.5 | 正文直接落在底场上,最差的色斑 |
| `#A3AFBD` | `#053616` 0.70 叠 `#0B1F10` | 6.61 | 只报告 | 次要文字落在底场上,只报告,本色板可以 |
| 白 0.36 叠纸 | `#1C2530` 0.60 叠 (`#053616` 0.70 叠 `#0B1F10`) | 3.23 | 3 | 输入框、复选框、单选、开关的边界,最差的纸 |
| `#82C0FF` | `#233242` | 6.81 | 4.5 | 输入或完成,正文与大号数字 |
| `#82C0FF` | `#1C2530` 0.60 叠 (`#053616` 0.70 叠 `#121A22`) | 7.94 | 4.5 | 链接,最差的纸 |
| `#82C0FF` | `#1C2530` | 8.06 | 4.5 | 主要按钮上的深色字,不透明回退上的链接 |
| `#7CD18F` | `#233527` | 7.06 | 4.5 | 输出,正文与大号数字 |
| `#7CD18F` | `#1C2530` 0.60 叠 (`#053616` 0.70 叠 `#121A22`) | 8.26 | 4.5 | 输出色的文字,最差的纸 |
| `#7CD18F` | `#1C2530` | 8.38 | 4.5 | 输出色,不透明回退 |
| 白 0.08 叠纸 | `#121A22` | 1.37 | 只报告 | 纸的描边,不能当控件边界 |
| `#1C2530` 0.60 叠 (`#1B2B3C` 0.70 叠 `#0B1F10`) | `#1B2B3C` 0.70 叠 `#0B1F10` | 1.00 | 只报告 | 纸与底场的明度比,只报告,层次不靠它 |
| `#E7EDF3` | `#1E2834` 0.84 叠 (`#053616` 0.70 叠 `#121A22`) | 12.66 | 4.5 | 正文,最差的浮层 |
| `#A3AFBD` | `#1E2834` 0.84 叠 (`#053616` 0.70 叠 `#121A22`) | 6.70 | 4.5 | 次要文字,最差的浮层 |
| 白 0.36 叠浮层 | `#1E2834` 0.84 叠 (`#1B2B3C` 0.70 叠 `#121A22`) | 3.20 | 3 | 输入框、复选框、单选、开关的边界,最差的浮层 |
| `#82C0FF` | `#1E2834` 0.84 叠 (`#053616` 0.70 叠 `#121A22`) | 7.77 | 4.5 | 链接,最差的浮层 |
| `#7CD18F` | `#1E2834` 0.84 叠 (`#053616` 0.70 叠 `#121A22`) | 8.09 | 4.5 | 输出色的文字,最差的浮层 |
<!-- palette:end contrast-dark -->
