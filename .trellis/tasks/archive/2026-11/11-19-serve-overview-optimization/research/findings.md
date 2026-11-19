# 复现与性能证据 · 2026-11-19

## 采样条件

Windows，报表时区 America/New_York，仓库 dev HEAD `9b87c39`；使用当时本机已有的 target/debug/llmusage.exe，SHA-256 `3ab289b868edb5241736ff2e243d4713aeba3ca34ef437530548b5215f224a1d`。以 SQLite 只读连接和 online backup 生成独立 home，副本上用 `serve --no-open --port <port> --home <副本>`，只访问 loopback GET。未运行同步。所有样本为本机观测；未重建此二进制来证明与 HEAD 的逐字节对应关系。总量为 47,272 个事件、42,553 个 turn、41,890 个 tool call、1,015 个半小时聚合行。以下只保留汇总。

## 三个方框分别在显示什么

1. 左上。Rust 把注册目录写入 HTML（`src/web/shell.rs:52`）。`src/web/assets/render/hero.js:39` 渲染整份目录，每项只有同一 badge 类和来源 ID。旁边数字单独取筛选后的 source_count（`src/web/assets/data/derive.js:363`）。缺少每个 badge 与用量、检测状态的关联。本样本全历史有 9 个来源；近 7 天有数据的是 Antigravity CLI、Claude、Codex、OpenCode。仅靠这些数据无法断定软件仍安装在当前主机。
2. 右上。截图框中「最新同步：成功」实际是最近一次导入任务结果。「正常」主要由锁与上次失败决定。9/12 表示同步状态表中有存量且无来源错误的记录数除以所选状态行数，查询可按来源过滤，忽略日期，分母也不是严格的本机 Agent 数。见 `src/query/diagnostics.rs:16`、`:486` 和 `src/web/assets/render/hero.js:100`。侧栏还有另一个「在线」标记。截图指向右上数据卡，应集中处理这个位置。现有双列内嵌卡占用 280–360px 侧栏，窄屏通过 details 折叠。
3. 下方。入口默认 1d/day（`src/web/assets/app.js:53`），所有相关查询复用日期参数（`src/web/assets/data/fetch.js`）。当前实现的 1d 从服务主机「昨天」到「今天」两个自然日，按请求时区转 UTC；不等于滚动 24 小时。见 `src/web/mod.rs:1980`、`:2142`。本次最后一条事件为 11 月 14 日 05:33:44，最后一次同步结束于 05:33:52，均为纽约当地时间。11 月 19 日筛选 1d 落在 11 月 18–19 日，零条成立。截图所示服务为本地概览，截图到复测之间无法追溯历史请求，但同源副本复现了相同的四条提示。

| 实际 GET（HTTP 200） | 1d | 7d | all |
| --- | ---: | ---: | ---: |
| dashboard · 筛选来源 | 0 | 4 | 9 |
| home_overview?compact=true · 请求 / 会话 | 0 / 0 | 2,944 / 36 | 47,272 / 549 |
| hour_of_week · 168 格中正 Token 格数 | 0 | 28 | 150 |
| sessions?sort=tokens&limit=10 · 行数 | 0 | 10 | 10（浏览器确认） |
| trends_daily · 日行数 | 0 | 2 | 25 |

真实页面 1280×800，点击 1d 后出现「暂无汇总数据／分时用量／会话／Token 用量」；点击 7d 得到 6 张摘要卡、168 个热力格、10 行会话，四条提示全部消失。单日日历本身会隐藏（`render/calendar-heatmap.js`）。分时图按最大 Token 判空，`src/web/assets/render/hour-of-week.js:14` 的空分支只区分 loading，其余失败也显示“空”；因此截图归因不应泛化到所有空页面。

## 单独发现的日期缺陷

将 7d 的 API 与同一数据库上的绝对时刻计数对照，得到 **2,944 对 2,945**。漏掉的一条在起始日当地午夜后的 329 毫秒。现有 `src/query/filter.rs:148` 以整秒 `…:00Z` 生成边界，与含小数的时间戳按 TEXT 比较；例如 `…:00.329Z` 会排序在 `…:00Z` 之前。起点可漏收，排他的上界同理有误收风险。此缺陷不能解释 1d 的整块空白。另有主机日期与所选时区日期不同的潜在偏差；本机本次二者一致。

## 浏览器时间线

后台浏览器的真实资源计时。一次从 7d 点击「全部」；相对点击开始的毫秒值，取整。页面请求数为 1 个核心 + 10 个二级，后者共用两个并发位。正常首屏没有额外的 Logs 请求。

| API | 发出 | 收完 |
| --- | ---: | ---: |
| dashboard (interactive) | 5 | 100 |
| activity / tools | 124 / 124 | 958 / 1978 |
| optimize / explorer / compare | 961 / 1186 / 1200 | 1184 / 1197 / 1415 |
| home_overview | 1417 | 1746 |
| heatmap / trends_daily | 1748 / 1768 | 1760 / 1852 |
| sessions / hour_of_week | 1854 / 1980 | 2114 / 1989 |

另一次直接打开 all，核心在导航后 477–572 ms，汇总 2121–2458 ms，会话 2577–2848 ms。加载了 30 个 JS 资源。首个样本的点击处理约 5.2 ms，观察期间未记录 ≥50 ms 的 long task；后台标签没有返回 Paint Timing。**排队等待已经复现**；没有据此认定绘制、模块数量或 JS 计算是主要瓶颈。页面懒请求前不存在的性能数据应留作后测。

`src/web/assets/data/fetch.js` 的二级加载器先列五项行为分析，再列五项首页组件；`src/web/assets/load-state.js` 按枚举次序分配并发位。`app.js:478` 每个结果到达时替换 rawData 引用；buildContext 按引用缓存，仍可能重复派生共享排序与摘要。`data/render-key.js` 的键表未包含 top_sessions 和 hour_of_week；后者每次有数据重绘会给 168 个格子逐个绑定事件。这些是可验证的次要开销。当前同时具备请求缓存、同键合并、代际检查与分面板渲染，宜复用。

## 服务端计时与查询计划

同一副本直连 HTTP，依次测量端点，每种范围每个端点 1 次预热 + 5 次串行样本，计时覆盖读取完整响应体。下表是热样本中位数，毫秒，四舍五入。与浏览器并发瀑布分开评价。

| 端点 | 1d | 7d | all |
| --- | ---: | ---: | ---: |
| interactive dashboard | 19 | 44 | 53 |
| home_overview compact | 4 | 28 | 338 |
| sessions tokens Top 10 | 5 | 46 | 275 |
| hour_of_week | 28 | 6 | 10 |
| trends_daily | 15 | 8 | 96 |
| activity | 5 | 31 | 658 |
| tools | 5 | 93 | 1,620 |
| optimize | 28 | 91 | 209 |

all 核心响应 JSON 34,212 字节，热样本最大 84 ms。tools 响应仅 13,702 字节，耗时却明显更长。行为接口现有预算是全量每次 <3 s；本轮没有超时。400 ms 和 128 KiB 的核心交互预算不应套用到每个行为接口。

- `src/query/tools.rs:148` 按 event_key 统计同级工具数、分摊成本、追加无工具事件、按工具分组去重后才可取前 50。抽取生产 SQL，用 Python SQLite 3.50.4 在同一原库上只读执行 EXPLAIN QUERY PLAN（all）：命中工具 event_key 和事件主键索引，也扫描事件；GROUP BY、两次 DISTINCT 及最终排序使用临时 B-tree。LIMIT 50 不能省掉前置汇总。该计划是分析线索，需在 Rust 链接的 SQLite 上重测再选 SQL。
- `src/query/activity.rs:54` 的生产 SQL 扫描类别索引和 turn 记录，以事件键逐行连接成本，排序使用临时 B-tree。针对当前源码测量，不把历史 spec 中旧实现的描述当作当前执行计划。
- `src/query/home_overview.rs:217` 的 compact 路径已省去 series 和全量诊断，仍对事件分别计算 summary 与 by_platform，两次涉及会话去重。`hour_of_week` 走半小时桶，同样的 all 查询中位约 10 ms。优先改善首页排队，再按数据选择 SQL 优化点。
- 服务端已有阻塞线程隔离、查询许可、SQLite 中断、诊断缓存与 API 超时；新增 Agent 检测如果在每次筛选中重扫文件系统，会抵消现有节流。没有测得加大并发、提高超时或新增索引的必要性。

## 证据边界

实施与复核时直接查阅两份较长的规范。对照 [Dashboard Performance Contracts](../../../../../spec/llmusage/backend/dashboard-performance-contracts.md) 中 Interactive time-range refresh、Behavior、compact home overview、Browser IANA timezone、Top Sessions 与 Composite snapshot 各节，以及 [Source Sync Contracts](../../../../../spec/llmusage/backend/source-sync-contracts.md) 中平台监测、来源状态和 stored_events 的约定。

这些数字用于同机同构建前后比对。尚无 release、冷机、跨平台或真实前台绘制 p95；未证明某个索引或 SQL 改写必然更快。采样服务与浏览器均已关闭，临时副本已清理。
