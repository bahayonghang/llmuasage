# Range selection feedback

Measured 2026-12-01 on Windows 11 build 26300, Intel Core Ultra 9 275HX, Microsoft Edge 158.0.4370.45, local HTTP, and UTC fixture timestamps. Local dev baseline `8a7dc019a428d58af98319d62ac336860065c0a5`. The filter change was built from `ba20085d5b11b24f8d454946f02660f465d99c1e`, on top of the accepted overview baseline `25391240ecd3f921b44b029e12883809111d874b`. The debug CLI executable had SHA-256 `3856c72cba4f192c5d5cb0a8529197ccdf204fbdf8ec2b6b08dff15b5b4b84f0`.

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
| 1 | 6.2 | 5.6 | 6.8 | 7.1 |
| 2 | 6.8 | 5.3 | 7.1 | 6.8 |
| 3 | 6.3 | 5.9 | 8.0 | 8.1 |
| 4 | 6.2 | 5.6 | 6.9 | 6.4 |
| 5 | 5.8 | 4.7 | 6.4 | 6.9 |

All 20 samples were present. The 19th value in ascending order was **8.0 ms**, within the **100 ms** budget. All five commands exited successfully. Separately, the worst recorded HTTP p95 across rounds and presets was 122.74 ms (400 ms budget), the largest measured interactive response was 6,934 bytes (128 KiB budget), and rapid switching settled on `all` in each round. Timing applies to the measured fixture and host.
