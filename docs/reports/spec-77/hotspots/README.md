# 共享 Rust 入口对照（#78）

**#93 开工前冻结：`duration`，即 `Dashboard::ranked_sessions` 全历史活跃分钟排行前十。** 按[本次验收范围](../native-window.md)，在 `local-win11` 用 `rebuild-rust-20.jsonl` 所记旧版、输入、参考时刻及以下协议复测。重建后的三项 p95 分别为摘要 42.80 ms、排行 137.35 ms、最近第二页 53.58 ms。排行在两组独立旧版测量中均最慢，首次 20 轮连接后的读取 p95 达 196.47 ms，故优化实际读取，不以缓存命中、HTTP 或打开连接代替。不得事后改选。摘要和最近第二页是直接 Rust 保护路径；[基线](../baseline/README.md)约定的范围、记录、会话、Web 交互、非空同步与桌面操作仍独立比较。

旧版固定为 `1f0dfe753a006e40626b34a974e43c29b3b10538`。把同一份 `examples/spec77_hotspots.rs` 放在两个检出的 `examples/` 下，不改库源码或依赖。各在自己的根目录运行 `cargo build --release --locked --example spec77_hotspots`，给两份二进制保留独立路径。不要把另一版的 `target` 当作本版输出。

使用[封存的主负载](../baseline/README.md)，不从其他账户导入数据库。记录环境、参考时刻、输入和程序摘要。下面的 `$old`、`$new` 是各自的可执行文件路径，`$machine` 标识本机配置，`$lab` 为实验目录。每次输出使用新的文件名。

```powershell
$r = 'docs/reports/spec-77/hotspots/replay.py'
$db = "$lab/workload/main/llmusage.db"
python -B $r --database $db --old $old --system $machine --rounds 20 --out "$lab/rust-old.jsonl"
python -B $r --database $db --old $old --candidate $new --system $machine --rounds 20 --out "$lab/rust-pair.jsonl"
```

每轮顺序为旧版、候选。每个进程用一份新的 SQLite 在线备份，保留文件系统缓存。固定 UTC、全部日期、参考时刻 `2026-12-03T12:00:00Z`。先完整预热一次，再按相同顺序采样。每个入口各开一个 Dashboard，锁等待上限 1,500 ms。`total_ns` 从打开连接前开始，到公开操作物化返回为止，包含 `open_ns`，不含进程启动、Store 初始化、序列化和驱动对账。`total_ns - open_ns` 包括业务处理，不等于纯 SQL 耗时。不能用返回时间之后的延迟加载或复用缓存实现提速。

| 标识 | 公开操作与独立期望 |
| --- | --- |
| `summary.all` | `statistics_summary`。与合成输入的事件、规范会话、总量及五个通道逐项比较。 |
| `duration` | `ranked_sessions` 按活跃分钟取前十。每会话 16 个不同分钟、跨度 900 秒，同分按键排序。核对会话键、Token、15 分钟。 |
| `recent.2` | 每次先从 `recent_sessions` 第一页取真实游标，再单独对第二页 20 行计时。按各组最后时刻倒序独立选第 21–40 项，核对键、Token 和纳秒精度的 UTC 时间。 |

每轮写入开始标记、预热值、实测值和耗时。异常保留记录并终止，不能混合不同文件凑样本。p95 为第 `ceil(0.95 × n)` 个顺序统计量。最终比较本机交替配对数据，热点 p95 至少下降 15%，其他受保护操作各自的容许增量为旧 p95 的 5% 和 5 ms 中较大者。

Windows 11 单轮仅验证驱动。首次失败（`win11-oracle-mismatch.jsonl`）是独立期望按整秒输出，而公开分页用九位小数。改为精确核对九位后，三条路径均通过（`win11-smoke.jsonl`）。传入边界库会在采样前拒绝。不能以这次单轮选热点、推断收益或代替同机配对。

## Win11 旧版的 20 轮主负载

`win11-old-20.jsonl` 在 `local-win11` 用上面的旧版命令采集。输入和二进制的 SHA-256 见首行。每轮都核对了预热和实测的完整期望。下表各列单独取第 19 个值，读取时间先在每个样本内相减，不能直接相减表中两个 p95。

| 路径 | 总时间 p95（ms） | 打开连接 p95（ms） | 读取 p95（ms） |
| --- | ---: | ---: | ---: |
| 全历史摘要 | 63.73 | 10.42 | 56.30 |
| 活跃分钟排行 | 202.87 | 9.26 | 196.47 |
| 最近会话第二页 | 81.38 | 12.18 | 76.22 |

在这台机器上，排行耗时主要在取得连接之后。独立的 HTTP 样本还包含定价和响应处理，不能将两种计时相减估算框架开销。未取得 Windows 10 对照，不作跨系统推断。
