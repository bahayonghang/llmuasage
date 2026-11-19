# E · SQL 热点实测

Windows、dev profile、`cargo build --locked --all-features`。前测用已复核的 D 终版 `74e1be7`（exe SHA-256 `62f593f00b520d8711f70d2a765b28ff8e813cc5870d2e59f178510004050989`），后测 exe SHA-256 `4540836229e2a95cb2d7a4d2351ead4e02ad43000af8053c2a68087bcb9dbb65`。A 冻结原件 SHA-256 `0975b20ba374d4f0d69d1dc44d611e84f8f71ce349ff7a6b71786bfa6fe877cc`，每一端用新的可丢弃副本，47,272 个事件、42,553 个 turn 和 41,890 个工具调用。11 月 19 日纽约本地日期，`timezone=America/New_York`。

## 直接请求

每端点、每范围预热一次，随后串行发五次完整的 HTTP GET，关闭压缩。表中为中位数 / nearest-rank p95（ms）。服务端 query_ms 来自相应请求的完成日志，墙钟含连接和完整 body。90 个计入统计的请求全部为 HTTP 200，许可等待每次均为 0 ms。1d 没有匹配行为，activity/tools 返回 no_data；7d/all 有行为数据。全部是 loopback 实际服务。每次的延迟、等待、字节和 support 见[前测](before-http.json)及[后测](after-http.json)。

| 范围 | 端点 | 服务端前 | 服务端后 | GET 前 | GET 后 | 字节 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1d | home_overview | 3 / 3 | 3 / 3 | 29.06 / 30.02 | 26.71 / 30.5 | 751 |
| 1d | activity | 3 / 4 | 3 / 3 | 15.8 / 30.31 | 14.75 / 24.49 | 173 |
| 1d | tools | 3 / 3 | 3 / 3 | 14.66 / 26.67 | 14.96 / 15.49 | 173 |
| 7d | home_overview | 11 / 12 | 10 / 10 | 30.32 / 33.02 | 30.5 / 34.08 | 825 |
| 7d | activity | 20 / 21 | 19 / 19 | 45.36 / 47.66 | 44.34 / 45.42 | 1039 |
| 7d | tools | 61 / 69 | 43 / 46 | 73.95 / 83.29 | 59.43 / 64.42 | 9033 |
| all | home_overview | 210 / 283 | 121 / 126 | 221.52 / 294.27 | 132.95 / 146.52 | 895 |
| all | activity | 523 / 574 | 203 / 212 | 533.1 / 598.56 | 214.79 / 224.03 | 1259 |
| all | tools | 1362 / 1450 | 607 / 637 | 1364.57 / 1469.65 | 621.22 / 656.19 | 13702 |

9 对原始 JSON 响应逐字节一致。逐字段核对也覆盖键、顺序、整数、字符串、null 和所有浮点值，最大浮点绝对差 0。[分组计数](equivalence.json)

## 读路径与候选

在项目 rusqlite 的 SQLite 3.53.2 上捕获门面实际执行的 SQL 和绑定值，再在相同副本运行 EXPLAIN QUERY PLAN。1d 的 activity 和 tools 通过支持探测提前退出，计划只记录实际执行的语句。[改前计划](before-plans.json) · [改后计划](after-plans.json)

- **Tools**。筛选时将匹配事件和匹配工具的父事件 rowid 取并集，保留父事件在另一日期、模型的情况。全范围顺序扫描事件一次，按已过滤工具的事件键左联接，按每个父事件窗口的行数均摊成本。无工具父事件生成一个零调用行，孤立工具没有父行。保留原来的去重、排序、top 50 和份额分母。7d 实际计划按日期和工具发生时间走索引，再按 rowid 找父行。all 免去旧方案的独立 sibling 分组以及第二次非工具事件连接。
- **Activity**。全范围从已有 v19 覆盖索引顺读事件键/成本，在临时表中查找；turn 仍按原分类索引读取。带筛选时 SQLite 将成本投影并入 join，只查命中 turn 需要的父事件。保留 LEFT JOIN、空成本、缺父事件、类别顺序和原聚合表达式。
- **Compact home**。全范围分来源查询使用已有 v20 覆盖索引，省去经来源索引为每个事件回表读 tokens/身份。筛选时照常由查询规划器选择范围等索引。全局、各源会话口径、日期去重与总成本查询保持原样。

另在相同只读副本、相同 SQLite 版本和 `temp_store=MEMORY` 下，对下表候选单独计时。每条语句预热一次、五次取中位；这些毫秒只反映该语句。各次样本、SQL 和真实执行计划见 [35 组候选](candidates.json)。

| 候选 | 范围 | 原语句 ms | 试验 ms | 取舍 |
| --- | --- | ---: | ---: | --- |
| 分来源查询走现有 compact 覆盖索引 | all | 133.18 | 48.56 | 采用；只在无筛选时指定 |
| 先按会话和来源分组，再汇总 | all / 7d | 133.18 / 1.58 | 179.22 / 11.35 | 两个范围均较慢 |
| Activity 强制已有成本索引 | all / 7d | 494.55 / 22.13 | 360.81 / 23.75 | 7d 较慢，且需索引存在 |
| 顺读所有 turn 并物化成本 | all | 494.55 | 170.00 | 会改变类别内的浮点累加顺序；采用保留原 turn 顺序的 209.18 ms 版本 |
| 先用 turn 键限定成本物化 | all | 494.55 | 652.20 | 二次按键回表抵消收益 |
| Tools 只物化过滤工具，或仅用反连接 | all | 1222.09 | 1027.23 / 1142.65 | 仍重复查父事件和工具 |
| Tools 左联接并另算兄弟数 | all | 1222.09 | 571.03 | 同一联接上的窗口计数更快，501.54 ms |
| Tools 保留窗口计数、用事件键选父件 | 7d | 71.65 | 55.66 | 按 rowid 取并集为 50.23 ms，最终 rowid 路径通过完整 HTTP 字段比对 |

7d 对过滤工具单独物化再反连接的原型为 40.79 ms；全范围同类方案为 919.44 ms。采用共享的窗口查询以同时缩短两个范围的直接 GET。

## 回归与边界

`cargo test --locked --all-features --lib query::tests -- --test-threads=1` 通过 63 项；该轮有 4 项显式忽略的专项测量（含本次临时采集器）。`cargo test --locked --all-features --test query -- --test-threads=1` 通过 9 项。已验证完整结构、来源/模型/项目/日期筛选、跨日重复会话、合并后本地日期、缺父、无工具、工具与父事件过滤不一致，以及不同来源的会话身份。新增断言验证 -0.1 在三个兄弟之间分摊，缩小范围后只分给一个，另一个无工具事件保留 -0.3；分摊比较误差低于 1e-9。v19 前/后的空成本、无对应事件和同分排序均有测试。

固定 10,000 事件的完整 home 冷查询连续三次 dev 单测，各自重建夹具并新开连接，`HomeOverviewTiming.total` 为 **76.2268 / 76.0201 / 75.2104 ms**，均低于规范的 80 ms。该测试现有本地断言为 150 ms，因此另外核对了三次实际计时。独立复核的 release 三次为 **35.5219 / 34.2872 / 43.3768 ms**。复核还修正了 1d 计划的日期下界，复测 HTTP 的完整结果见[独立复核](review.md)。`cargo fmt --all -- --check`、`git diff --check` 通过。

本次只改查询，无新增索引、迁移或写入逻辑。未为这批读查询额外测写入吞吐或数据库体积；实测样本仅此业务库。大量事件而极少行为 turn 的库、磁盘冷缓存、多用户并发和与同步同时运行的延迟未单独量化。浏览器调度与直接查询的收益分别由 D 和父集成验收报告。

## 复测

临时测量根是 `%TEMP%/llmusage-overview-20261119-E`。父验收完成前保留 `pre-e.exe`、`post-e.exe` 和隔离原始响应，之后清理。仓库留存的结果不含业务 payload、会话内容、工具名称或私有数据库。相同库与日期可复现当轮结果，其他日期可在服务参数中改用同一组固定 since/until。

```powershell
$research = ".trellis/tasks/archive/2026-11/11-19-serve-overview-e-query-perf/research"
python "$research/measure.py" <exe> <isolated-db> <output.json> --as-of 2026-11-19 --private <temporary-response-directory>
```

在 D 和 E 两个独立工作副本中可重建同版本二进制。查计划时把本目录的 `probe.rs` 临时复制到 `src/query/tests/local_hotspot_probe.rs`，把一行 `include!("local_hotspot_probe.rs");` 临时追加到同目录 `mod.rs`。设置 `LLMUSAGE_MEASURE_HOME` 为隔离副本 home、`LLMUSAGE_PLAN_OUTPUT` 为输出 JSON 路径，然后运行：

```powershell
cargo test --locked --all-features --lib measure_hotspot_plans -- --ignored --test-threads=1
```

再次运行并设置 `LLMUSAGE_CANDIDATE_SQL=<research>/candidates.json` 可用相同的 SQLite 单独计时各候选。运行结束撤销这行临时 include 并删除临时 Rust 文件。产品和常规测试都不依赖任务目录。
