# #73 用量记录验收

Windows 上使用锁定依赖的 debug CLI、Edge 和 Windows Tauri/WebView2。原生窗口加载 Vite 生产资源，调用真实 Rust IPC，并通过 `runtime_info` 核对了隔离运行目录。测试分别备份合成 SQLite 库，只向副本放入一条可识别的合成归档。这里记录 #73 的定向验收。完整集成门禁由 #69 汇总。

## 从小计到一条记录

9 组固定选区各经过真实 HTTP 和 IPC。每端每组都切换 3 个指标 × 2 个分组，共 54 个分布结果。独立裁判按事件对照每个时桶、模型或来源及“其他”的成员、Token 与已定价记录；分页逐键、逐序核对。可复验脚本另对全量选区逐桶、逐排名和逐堆叠片段校验金额。[读数与命令明细](73-measurements.json)

| 选区 | 事件数 | Token | 已定价 | 已知美元 |
| --- | ---: | ---: | ---: | ---: |
| 全部 | 96 | 3,028 | 3 | 0.375 |
| Codex | 91 | 3,016 | 1 | 0.125 |
| ties 模型 | 79 | 2,860 | 0 | — |
| 已知零费用 | 1 | 0 | 1 | 0.00 |
| 来源报告金额 | 1 | 9 | 1 | 0.25 |
| 空选区 | 0 | 0 | 0 | — |
| 滚动 24 小时 | 91 | 2,887 | 2 | 0.25 |
| 纽约回拨日 | 92 | 3,014 | 3 | 0.375 |
| Codex 的单条定价事件 | 1 | 130 | 1 | 0.125 |

两端用键盘选来源、模型、时间桶和非空日历格，验证对应列表和撤销后的 3,028 Token。来源 omp 为 9 Token，模型 ties 为 2,860 Token。图表在宽屏左侧、排行在右侧。390 × 844 时两者上下排列，页面没有横向溢出。[Web 1440 × 900](73-web.png) · [Web 390 × 844](73-web-narrow.png) · [原生 1280 × 800，125% 缩放](73-native.png)

纽约的两个 01:00 小时分别对应 `[05:00Z,06:00Z)` 的 1 条事件和 `[06:00Z,07:00Z)` 的 5 条。两个 UTC 区间均重新查询日志。Rust 回归还覆盖 Lord Howe 半小时回拨、以纳秒表示的区间端点、canonical 会话与相似显示名称的区分，以及时间窗、会话和既有维度的交集。选择新的工具栏条件及撤销操作分别经过桌面壳层回归验证。

## 游标、归档与刷新

- 全库按 20/20/20/20/16 读取，ties 模型为 20/20/20/19。历史 UTC 拼法 `Z`、`+00:00`、不同小数精度及同秒事件键构成另一组 25 条会话。基线成员齐全但次序错误，修复后的 HTTP 以 20+5 条逐键吻合。锁定的独立探针 CLI SHA-256 为 `94ef2b2a911526e230b8e28c7d7a54a70c3f8f3391a47093b2659fc8dfe31e37`。
- SQL trace 在连续两个 20 条折叠页各观察到一条查询，都没有访问 `usage_event_raw`。独立 HTTP 探针放入 140 KB 合成原文后，折叠首批 20 条为 16,531 B、零条原文；按事件键展开留存事件为 1 条、140,929 B，未留存为 1 条、865 B。两个界面都显示了留存原文和未留存说明。[Web 详情](73-web-detail.png) · [原生详情](73-native-detail.png)
- 两端等待真实 30 秒自动刷新周期，再逐行核对历史位置。Web 保持已追加的 40 行，桌面保持第二页的 20 行。Web 另注入同步任务完成通知，完成后仍是原来的 40 行。注入首读失败后重试得到 20 行，取消追加后重试得到 40 行，切换筛选再释放旧响应时，最终列表中没有旧行。桌面壳层和日志组件回归覆盖取消、迟到结果及重试。
- 公网分享地址进入记录页时，浏览器只请求公开 `/api/dashboard`。新导出及旧版静态快照的 API 请求数均为 0。实测记录页操作的 Web 和原生请求里，额度查询均为 0。
- 导出页回归另用完整导出包和真实旧版 `snapshot.json` 验证。修复前，六个已显示内容的入口（两份数据 × 总览、用量记录、会话）都残留加载提示。修复后六个入口均清除了提示。独立复核同场加入原版导出，三种组合共九个页面均正常就绪。首次读取快照时注入 HTTP 503，两份快照都显示失败和重试按钮；点击后均仅重读一次 `snapshot.json`、恢复到 3,028 Token，整个过程没有 API 请求。

## 查询预算与复验

23,040 条合成事件，纽约时区，全部历史，固定截止 2026-12-03T12:00:00Z。每种接口预热 2 次，取 10 次本机 HTTP 请求的最近秩 p95；字节数为未压缩 JSON。测量同时运行了小夹具的 Web 交互验证。

| 接口 | p95 | 响应 |
| --- | ---: | ---: |
| 20 条折叠日志 | 5.37 ms | 17,691 B |
| 按模型拆分的 Token 分布 | 208.27 ms | 2,271 B |

在隔离运行目录启动同一份夹具的本地服务后，以下命令使用 Python 标准库从只读 SQLite 连接取得所有事件，重建有序游标结果和六种分组分布。将路径和端口换成该测试副本的实际值。

```powershell
python docs/reports/spec-69/73-reconcile.py --db D:/fixtures/runtime/llmusage.db --url http://127.0.0.1:7888
cargo test --locked --all-features --test query -- --test-threads=1
cargo test --locked --all-features --lib record_page_reads_twenty_rows
node scripts/ci-js.mjs
npm --prefix desktop test
```

::: details 查看 73-reconcile.py 的逐事件对账逻辑

<<< ./73-reconcile.py

:::

等价的原生读数可在隔离 Tauri 的 WebView2 开发工具中取得。下例取第一个桶与已有全量筛选的交集。将 `canonical_session` 放在 `filter` 内可再按来源限定的会话键取交集。

```js
const invoke = window.__TAURI_INTERNALS__.invoke;
const filter = { range: "all", timezone: "America/New_York", as_of: "2026-11-02T17:00:00Z" };
const distribution = await invoke("statistics_distribution", {
  request: { request_id: 7001, filter, metric: "tokens", split: "model" }
});
const { start_at, end_at } = distribution.periods[0];
await invoke("logs", {
  request: { request_id: 7002, filter: { ...filter, start_at, end_at }, page_size: 20 }
});
```
