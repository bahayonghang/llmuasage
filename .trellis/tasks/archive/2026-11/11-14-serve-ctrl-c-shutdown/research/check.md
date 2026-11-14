# Independent check — 2026-11-14

## Scope reviewed

- All tracked diffs, plus `src/commands/serve/windows_tests.rs`.
- PRD, design and implementation plan, curated check specs, diagnosis,
  implementation receipt and main-session native acceptance receipt.
- Only root Rust and bilingual documentation change; no dependencies, lockfiles,
  data/accounting logic, public API, route exposure, or shutdown-state-machine edits.

## Findings fixed

`src/commands/serve/windows_tests.rs`: the outer test previously accepted a successful
libtest child exit without proving the host test ran. A stale `TEST_NAME` could select
zero tests and still exit successfully. Added a separate host-completion marker written
only after all native console assertions finish, and required its content in the outer
test. The existing mutator marker continues to prove each inner child executed.

This is local regression-guard hardening; production behavior did not change during review.

The existing native fixture also gained a failed-launch case after parent review. It first
changes its own console mode and writes the execution marker, then returns an error containing
a unique expected diagnostic. The host requires a nonzero child status, that exact diagnostic,
the marker and unchanged parent mode. Success and failure now exercise the production command
builder's console isolation; the unisolated successful case remains the positive control.

## Findings not fixed / limits

- No blocking product-code or scope-compliance issue found.
- The precise external browser/launcher descendant that first altered the reported live
  console was not captured. Measured raw console state, the same-terminal `--no-open`
  contrast, deterministic shared-console red/green fixture and native fixed-launch PTY
  results support the fix without attributing the change to a named browser.
- `src/commands/codex_tracer/server.rs` has an analogous Windows browser helper; the approved
  plan explicitly leaves that separate command outside this change.
- The existing CLI launcher-status diagnostic and warning -> continue branch is unchanged and
  was source-reviewed. The new fixture fault-injects a failed child through the actual command
  builder and tests parent console preservation, but does not invoke the CLI warning branch.
  Do not count that warning/continuation branch as executed native acceptance.
- Generated research experiment cleanup was rejected by automatic approval review before
  this check. Its local ignore rules remain intact; no cleanup retry or force-staging was done.

## Review conclusions

- `CREATE_NO_WINDOW` is applied at the owning Windows command-construction boundary;
  redirection alone does not isolate `CONIN$`. Non-Windows paths and browser policy remain intact.
- The native regression exercises the actual production builder, includes an unisolated
  positive control, verifies child execution and checks the complete parent input mode.
  Its host runs in a private hidden console, away from the user's terminal.
- Readme/Dashboard language accurately distinguishes Ctrl+C shutdown, manual browser launch,
  and the absence of stdin/EOF shutdown. The executable spec records the same contract.

## Verification

- `git diff --check`: passed after marker change.
- `cargo fmt --check`: passed after marker change.
- `just ci`: **passed, exit 0**, before the final test-only failed-child case was added.
  CI-gate self-test/static check, root Rust
  fmt/clippy/all-feature tests/rustdoc, dashboard JS, desktop frontend tests, desktop
  tsc/Vite build, independent desktop Rust tests and VitePress docs build all passed.
- `cargo clippy --locked --all-targets --all-features -- -D warnings`: passed,
  exit 0 (`No issues found`), after both the host-completion marker and the final
  failed-child fixture changes.
- After the failed-child case was added, the focused native regression passed again:
  `cargo test --locked --all-features --lib commands::serve::windows_tests::windows_browser_launcher_preserves_parent_input_mode -- --exact --test-threads=1`
  reported 1 passed / 0 failed / 1053 filtered out (0.69s). Final format, diff and
  clippy checks passed. The full previously-green test domains were not repeated.
- Final `git diff --check`: passed. `git diff --exit-code` reported no changes in
  `Cargo.toml`, root/desktop Cargo lockfiles, or either npm lockfile.
- Main-session native PTY acceptance: fixed default browser launch kept input mode `0x1f7`,
  served HTTP 200, and completed run-log successfully with port reuse after one keyboard Ctrl+C.
  This check reviewed that receipt rather than re-running the already-passed native matrix.

### Actual test counts

| Suite | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| Root library | 1035 | 0 | 19 |
| api | 3 | 0 | 0 |
| architecture_dependencies | 12 | 0 | 0 |
| cli | 74 | 0 | 0 |
| query | 9 | 0 | 0 |
| remote | 8 | 0 | 0 |
| store | 2 | 0 | 0 |
| sync | 163 | 0 | 0 |
| tui | 41 | 0 | 0 |
| Dashboard Node tests | 66 | 0 | 0 |
| Desktop Vitest (18 files) | 65 | 0 | 0 |
| Desktop Node tests | 4 | 0 | 0 |
| Desktop Rust library | 18 | 0 | 0 |
| Desktop Rust ac | 9 | 0 | 0 |
| Desktop Rust quota | 6 | 0 | 0 |

Root Rust total: 1347 passed / 0 failed / 19 ignored. Desktop Rust total: 33 passed.
Root and desktop binary-unit/doc-test targets contain zero tests and passed. The
19 pre-existing ignored tests were not claimed as executed. No MSRV, security audit,
semver comparison, hosted CI, other OS or desktop GUI acceptance was run by this gate.

Full gate output is retained locally at
`C:/Users/lyh/AppData/Local/rtk/tee/1794655206_just_ci.log`. It also contains the
existing Windows linker banners and non-failing mbx cache-bypass/store warnings;
no warnings were suppressed and no verification command was weakened.
