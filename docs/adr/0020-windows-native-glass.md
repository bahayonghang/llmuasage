# ADR 0020 — Windows GPUI native glass surface stack and preferences contract

Accepted for Spec #117 (`#118`–`#124`). This decision governs the Windows
native desktop client under `desktop/native/`. The browser dashboard
(`src/web/assets/`) stays on its independent Airy Glass contract.

## Context

Prior releases painted `0.82` opacity neutral backing patches behind caption
labels, window buttons, page headings, rail group titles, and unselected
navigation items, leaving warm Mica strips around a cooler solid rounded
sheet with `12 px` outer margins. In Settings, `max-width: 980px` sat on the
outer container instead of the inner card stream, leaving an exposed empty
band on wide screens. Reading preferences were split away from Appearance,
and the desktop client only exposed `auto` (Mica) and `solid`.

Upstream `gpui = "=0.3.0"` (`gpui_renderer_d3d11/src/directx_renderer.rs:1085`)
creates its composition target with `CreateTargetForHwnd(hwnd, false)`
(`topmost = false`). Because Windows allows only one `topmost = false`
DirectComposition target per `HWND`, mounting a second external **HyperGlass**
target behind stock GPUI `0.3.0` on the same window conflicts (Design Atlas
ADR-0005). In addition, `gpui_platform_windows 0.3.0` implements
`WindowBackgroundAppearance::Blurred` via undocumented legacy
`SetWindowCompositionAttribute(ACCENT_ENABLE_ACRYLICBLURBEHIND)` rather than
documented Windows 11 `DWMSBT_TRANSIENTWINDOW`.

## Decision

1. **Zero-fork native system backdrop only**: Keep stock `gpui = "=0.3.0"`
   and independent `desktop/native/Cargo.lock`. Do not fork GPUI, do not
   mount same-`HWND` external HyperGlass, and do not expose undocumented
   Windows 10 blur-behind Acrylic.
2. **Windows 11 / Windows 10 capability truth table**:

| OS tier | Build detection | Exposed `backdrop` options | DWM application path |
| --- | --- | --- | --- |
| Windows 11 (`>= 22621`, workstation) | `RtlGetVersion` | `mica`, `mica_alt`, `acrylic`, `solid` | `Mica`: `MicaBackdrop` (`DWMSBT_MAINWINDOW = 2`); `MicaAlt`: `MicaAltBackdrop` (`DWMSBT_TABBEDWINDOW = 4`); `Acrylic`: `MicaBackdrop` clear root + `DwmSetWindowAttribute(..., DWMSBT_TRANSIENTWINDOW = 3)`; `Solid` (`solid_cleartype = false`): instant-toggle `MicaBackdrop` under opaque client fill; `Solid` (`solid_cleartype = true`): `Opaque` + `DWMSBT_NONE = 1`. |
| Windows 10 (`< 22621`), server, or unknown | `RtlGetVersion` | `solid` only (others hidden with inline notice) | `Opaque` + `DWMSBT_NONE = 1`. |

3. **Fail-closed R1 override precedence** (first match wins, always keeping
   saved user preferences intact for automatic restoration):
   1. System High Contrast active (`SPI_GETHIGHCONTRAST`) → `Solid`, `Opaque`, system palette (wins over OLED `#000000`, hover/press use shape/border only).
   2. High Contrast query unknown (`None`) → `Solid`, `Opaque`, `HighContrastUnknown`.
   3. Preferences document damaged (`prefs.damaged`) → `Solid`, `Opaque`, `PreferencesDamaged` (displayed separately from `UserSelectedSolid`).
   4. System transparency off (`UISettings.AdvancedEffectsEnabled == false`) → `Solid`, `Opaque`, `SystemTransparencyOff`.
   5. System transparency query unknown (`None`) → `Solid`, `Opaque`, `SystemTransparencyUnknown`.
   6. In-app `reduce_transparency` enabled → `Solid`, `Opaque`, `ReduceTransparency`.
   7. OLED Pure Black (`oled_black == true`, non-light, non-follow-system) → `Solid`, `Opaque`, `#000000` ground (`OledPureBlack`).
   8. OS unsupported or unknown (`< 22621`, non-workstation, or `None`) → `Solid`, `Opaque`, `UnsupportedOs`.
   9. Windows 11 (`>= 22621`) user choice (`mica`, `mica_alt`, `acrylic`, `solid`).
   10. DWM write or readback failure → force `Opaque` + `DWMSBT_NONE`, `DwmFailed`.
4. **DWM lifecycle & corner restoration**:
   - Write `DWMWA_USE_IMMERSIVE_DARK_MODE` unconditionally before the first
     frame, in the system-appearance callback, on window activation, and on
     every settings change.
   - Track the last applied DWM backdrop; explicitly restore
     `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_DEFAULT` whenever transitioning
     away from `Acrylic` so rounded corners recover immediately.
   - Key the material cache on all material inputs (`light`, `oled`,
     `preferred`, `reduce_transparency`, `solid_cleartype`, `damaged`) and
     invalidate on system/activation/composition events so consecutive
     same-window switches always apply immediately.
5. **Surface stack & unrounded contrast gates**:
   - Remove all `0.82` per-control backing patches. Drive title bar, full-height
     rail, page header, and flush `0 px` right/bottom content surface with one
     asymmetric light/dark **Surface Wash** curve parameterized by
     `surface_wash` (`0..=100`, default `50`), enforcing an Acrylic chrome
     readability floor.
   - Keep chart plots, filter editors, menus, tooltips, popups, dialogs, and
     all Solid/override modes at `alpha == 1.0` with `1 px` borders (constant
     `2 px` on text inputs to avoid focus jitter) and zero outer halo shadow.
   - Enforce unrounded composited contrast across black/white extremes and
     slider endpoints: `>= 4.5:1` for text, `>= 3.0:1` for focus outlines and
     control edges.
6. **Preferences compatibility matrix (`desktop.json`)**:
   - **Old → New (100% lossless one-way upgrade)**: legal legacy files load
     unchanged; `"backdrop": "auto"` maps losslessly to `mica`; unknown keys
     and large integers persist verbatim; atomic replacement and damaged
     read-only protection stay enforced.
   - **Theme anchor**: `theme` (`"light"`/`"dark"`) and `follow_system_theme`
     retain their existing baseline semantics. OLED Pure Black stores
     `"oled_black": true` with `"theme": "dark"` and no `follow_system_theme`;
     if an older client writes `"theme": "light"`, light takes precedence on
     reopen.
   - **New → Old (unsupported downgrade for new value domains)**: older
     clients validate the entire document strictly (`backdrop` only accepts
     `auto`/`solid`; `text_size` only accepts `12..=18`). Files containing
     `mica_alt`, `acrylic`, or `text_size` `19..=20` are not supported for
     downgrade reads by older binaries, and no duplicate mirror keys are kept.
   - **Invalid bounds**: `text_size` accepts `12..=20` (`11` and `21` trigger
     read-only protection); `surface_wash` accepts `0..=100`; `number_font`
     accepts omitted or non-empty printable string. Invalid values never
     silently clamp or overwrite the original file.

## Consequences

- Windows 11 users get genuine Mica, Mica Alt, Acrylic, and dual-path Solid
  modes under one neutral surface stack with zero engine patches.
- Windows 10 and unknown builds stay safe and honest on Solid with no dead or
  fake-disabled options.
- Running an older desktop binary against a profile saved with `mica_alt`,
  `acrylic`, or `19–20 px` text triggers the older client's read-only guard.
- External `DirectComposition` HyperGlass remains deferred until upstream GPUI
  exposes a free composition slot or a verified fork-free host strategy.

## Verification

- Rust contract tests in `desktop/native/src/prefs.rs`, `platform.rs`, and
  `theme.rs` cover one-way upgrade, invalid bounds (`11`/`21`), full 10-step
  R1 arbitration, stateful consecutive same-window switching, Acrylic corner
  restoration, and unrounded dual-chain contrast across Light, Dark, OLED, and
  both High Contrast polarities.
- Cross-surface `just ci` validates desktop checks and VitePress docs build.
- Track A (isolated private desktop) and Track B (unobstructed foreground
  Win11 captures) plus independent Design Atlas review close `#124`.
