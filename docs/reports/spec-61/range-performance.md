# Range selection feedback

Measured 2026-12-01 on Windows 11 build 26300, Intel Core Ultra 9 275HX, Microsoft Edge 158.0.4370.45, local HTTP, and UTC fixture timestamps. Local dev baseline `8a7dc019a428d58af98319d62ac336860065c0a5`. The filter change was built from `e795f54cdb9dfec0b5ffc2ea94af1f155de8b36f`, on top of the accepted overview baseline `25391240ecd3f921b44b029e12883809111d874b`. The debug CLI executable had SHA-256 `0592f941686adfe6995eeae6996456772d9d4a7568b8b84bdcdef2b0060d2997`.

## Fixture and reproduction

Start with the pristine 96-event [overview fixture](baseline.md). Build a new profile with `python tests/fixtures/spec-63-ranges.py SOURCE/llmusage.db NEW_DIRECTORY 2026-12-01`. The output covers October 3 through December 1 inclusive with 16 synthetic events per hour across three sources, four projects, 1,440 buckets, 23,040 events and 528,240 tokens. Use the current UTC measurement date for a new run so each relative preset has observations. On this run the API returned:

| Preset | Events | Tokens |
| --- | ---: | ---: |
| 1d (yesterday and today) | 688 | 15,904 |
| 7d | 2,608 | 59,888 |
| 30d | 11,440 | 262,416 |
| all | 23,040 | 528,240 |

Set `LLMUSAGE_HOME` to the new profile and point the process's home / source directories at empty synthetic roots. Build with `cargo build --locked --bin llmusage` and run `llmusage serve --port 47463 --no-open`. With the same server running throughout, execute five full benchmark invocations, changing only the output filename:

```powershell
node scripts/benchmark-dashboard-range.mjs --url http://127.0.0.1:47463 --iterations 5 --chrome 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe' --output round-1.json
```

## Observed browser feedback

Each column is one click-to-`aria-pressed` measurement from `browser.clicks[].feedback_ms`, in order and in milliseconds.

| Round | 7d | 30d | all | 1d |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 4.8 | 3.7 | 4.9 | 5.1 |
| 2 | 7.8 | 5.0 | 6.1 | 6.9 |
| 3 | 6.3 | 5.0 | 6.4 | 6.8 |
| 4 | 4.6 | 4.9 | 6.1 | 5.7 |
| 5 | 6.5 | 5.0 | 5.5 | 6.3 |

All 20 samples were present. The 19th value in ascending order was **6.9 ms**, within the **100 ms** budget. All five commands exited successfully. Separately, the worst recorded HTTP p95 across rounds and presets was 55.49 ms (400 ms budget), the largest measured interactive response was 7,404 bytes (128 KiB budget), and rapid switching settled on `all` in each round. Timing applies to the measured fixture and host.
