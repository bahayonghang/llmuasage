# B · 来源证据与报表日期

仅 loopback 的 `/api/dashboard?scope=interactive` 增加两个字段。

- `source_summary` 是不随筛选变化的数组，每行包含 `source`、`last_event_at`、`local_evidence`。有任意原始事件即有历史，包含零 Token 和远端导入。无历史的来源若本机有证据也可入列。可验证的已知启动器为 `installed`，已登记目录痕迹为 `detected`，没有本机证据为 null。当前筛选是否命中可用既有的 `sources[].event_count` 判断。机器目录路径和启动器路径不进入响应。
- `resolved_range` 包含报表时区下解析完成的 `since` 和 `until`，开放一端为 null。1d 保留「昨天至今天」。
- `overview.last_sync_at` 取 sync、sync --rebuild 或历史 hook-run 的最后成功完成时间。后续失败不覆盖成功时间。最近事件可比较 `source_summary[].last_event_at` 的实际时刻；将带毫秒的时间按字符串排序会误判。

来源历史、目录与启动器检查共享单次计算的 30 秒缓存。同步任务进入终态立即失效，刷新时若与终态发生竞争则重算。当前实现识别 Codex、Claude、OpenCode 的明确 PATH 启动器；其余来源可显示已登记的本机数据根和实际历史。

日期比较使用 UTC 整秒前缀，上界取结束日次日的前缀。SQLite 对原列执行范围查询。普通半小时对齐时区沿用聚合桶，Kathmandu 等跨桶的自然日按 `event_at` 索引范围读取事件，并按真实时间归日或小时。混合 Z、+00:00 和小数秒的最后事件保留其实际存储拼写。

## 验收记录

| 场景 | 实际结果 |
| --- | --- |
| A 的 8 项固定日期，真实 serve | 8/8 与原始时刻转换真值一致，覆盖春季 23 小时、秋季 25 小时、开放上下界、当地午夜后 329 ms 和零 Token |
| 代表库 7d（纽约 11/13–19） | compact、核心和各 source 事件数之和均为 2,945；旧 compact 为 2,944 |
| 父夹具 Asia/Kathmandu | 11/19 的 compact 与 interactive.sources 均为 1 次、1 Token；旧版两者均取到次日的 2 Token |
| 数量与索引回归单测 | 同时核对 compact、overview、source、heatmap、hour_of_week、trends_daily，实际 SQLite EXPLAIN 在纽约使用 hour_start 范围索引，在 Kathmandu 使用 event_at 范围索引 |
| 空库/零 Token/历史/本机/远端 | 无成功同步展示依据为 null；零 Token 当前 1 条；旧 Claude 有历史；OpenCode 空目录为 detected，添加已知启动器后为 installed；远端 Pi 有历史、本机证据为 null |
| 可见性 | 真实 public interactive 和 loopback full/core 均省略 source_summary；旧导出快照的 UI 降级在 C 和父验收继续验证 |
| 缓存 | 连续切换范围复用历史，加入新事件不会在 TTL 内重查。同步终态和旧代写入隔离单测通过 |

合成样本的 HTTP 对照见 [fixture-results.json](fixture-results.json)。前测记录含冻结库、构建与夹具重跑路径。所有临时服务已停止。

## 检查

- `cargo test --locked --all-features --test query -- --test-threads=1` 通过 9 项，api 目标通过 3 项。
- 全库 lib 单测初跑 1,038 项通过，19 项忽略，唯一失败是旧测试断言要求 SQL 参数带 Z。按新契约修订后该测试单独通过。
- 最终 `web::tests::` 通过 113 项，1 个已有性能测量用例忽略。包括公开投影、空范围与最近成功同步、本地日期、缓存复用与终态失效。
- `cargo build --locked --all-features`、`cargo fmt --all -- --check`、`git diff --check` 通过。Linux/macOS 原生启动器与真实 UI 行为由后续报告分别说明。
