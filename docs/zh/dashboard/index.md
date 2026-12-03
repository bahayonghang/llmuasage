# Dashboard

`llmusage serve` 会启动本地浏览器看板和 JSON API。

```powershell
llmusage serve
```

默认从 `37421` 开始探测本地端口，绑定 `127.0.0.1`，打印 URL，并尝试打开默认浏览器。

在运行服务的终端按 Ctrl+C 可停止服务并释放端口。Windows 浏览器启动器会使用独立的隐藏控制台，避免改变该终端的输入模式。使用 `llmusage serve --no-open` 可跳过自动打开浏览器，自行访问终端打印的 URL。Ctrl+D 不会停止服务，因为 `serve` 不读取 stdin。

绑定端口前，`serve` 会检查 parser-backed 来源是否仍使用旧版 token 统计口径，并按
registry 顺序逐源安全重建。存在源文件缺失风险的来源会保持原状并输出告警，因此旧历史
仍可读取，看板也会继续启动；意外的 parser、SQLite 或提交错误则会终止启动。
自动路径永远不会启用 `--allow-lossy-rebuild`，也不会自动修复旧计数语义。

需要固定 URL 时指定端口：

```powershell
llmusage serve --port 37421
```

## 桌面应用

Windows 桌面应用读取与 `llmusage serve` 相同的本地用量数据库。桌面应用不绑定看板 HTTP 监听。

```powershell
just tdev
just tinstall
```

`just tdev` 从 `desktop/` 启动 Tauri 开发壳（同 `just desktop-dev`）。
开发服务器优先使用端口 `43173`，遇到占用或访问被拒绝时自动尝试后续端口，并将实际地址传给 Tauri。
`just tinstall` 写出未签名 NSIS 安装包并运行它。
`just desktop-build` 只在 `desktop/src-tauri/target/release/bundle/nsis/` 写出安装包，不运行。
安装包未做代码签名，Windows SmartScreen 可能告警。
文档记录的安装包目标是 Windows NSIS。

## 远程或 SSH 访问

远程服务器需要显式开启监听，并关闭浏览器启动：

```powershell
llmusage serve --public --no-open --port 37421
```

`--public` 会绑定 `0.0.0.0`；请从可访问服务器的机器打开 `http://<server-host-or-ip>:37421`。编译期路由白名单只包含页面骨架、静态资源、`/api/dashboard` 和 `/api/health`。公开看板只返回聚合总览、趋势、模型、来源和成本；项目名称、原始日志、诊断信息、游标明细、任务状态、行为明细、用量分析和写路由都不可用。公开看板请求也会忽略 `project` 和 `project_hash` 筛选，避免通过聚合结果间接探测特定项目。

这个精简 public surface 仍不提供认证或 TLS，并仍会显示用量总量和模型/来源名称，因此仍需防火墙或带认证的反向代理。远程使用全部本地 Dashboard 功能时，不要使用 `--public`，应保留默认 loopback 监听并使用下面的 SSH 隧道。

SSH 也可以作为用量导入的数据通道。见 [CLI 参考](../reference/cli.md#llmusage-remote) 中的 `llmusage remote add` / `llmusage sync`。这条拉取路径与 Dashboard 隧道是分开的。

私有 SSH 场景不要传入 `--public`，再从客户端转发本地监听端口：

```powershell
ssh -L 37421:127.0.0.1:37421 <user>@<server>
```

SSH 会话会自动跳过浏览器启动。

![llmusage 本地 Web Dashboard 概览](/screenshots/web-dashboard-overview.png)

<small>本地看板显示 2026 年 4 月 1 至 4 日（UTC）的 96 次合成请求，共 2,201 Token。</small>

## 首屏工作流

在「统计」下用键盘或鼠标选择页面。切页时沿用当前筛选，浏览器后退和前进可以恢复位置。

- **总览**是默认页，先显示筛选范围内的 Token 总量与构成、已定价费用、记录数、去重会话数和活跃日，再展示趋势及来源和模型排行。
- **用量记录**显示选区的 Token、记录数与已定价费用。按模型或来源比较各时段，再选中趋势桶、排行名称或有活动的日期查看明细。
- **会话**显示去重会话数、Token、已定价费用和缓存读。可以比较每日活动、项目和模型，也可以从会话排行查看对应记录。

行为分析、多维用量分析与运行状态各有入口。运行状态页包含同步中心、诊断，以及完整的模型、来源、主机、项目和费用分项，工具栏保留 CSV 导出。在 Windows 桌面主动打开「额度」后才读取缓存并按需查询提供方。浏览或刷新统计使用本地用量数据库。

网页的**运行状态**页中，**已知来源**会突出当前筛选下有事件的 Agent，Token 为零也算一次事件。本地看板还会标明哪些 Agent 有历史记录、找到了启动程序，或仅检测到数据目录。远端导入的事件也计入历史。

**同步与用量**分别显示最后一次成功导入和最近一条用量记录的时间。屏宽不超过 `720px` 时，展开即可查看。同步正在运行或失败时，可以打开详情。总览没有事件时会显示当前范围及零条记录，可选择**查看所有时间**清除日期并保留其他筛选，也可在工具栏启动本地同步。

## 筛选器

看板筛选器映射到 Rust 查询层共享的 `QueryFilter`。

| 筛选 | 含义 |
| --- | --- |
| `source` | 来源选择框列出的来源 ID |
| `model` | 标准化事件中的精确模型名 |
| `since` / `until` | 看板查询日期范围 |
| `window` | day/week/month/all 等快速窗口 |
| `timezone` | `UTC`、`local`、IANA 时区名称或 `+08:00` 这样的固定偏移；`local` 解析系统 IANA 时区并应用历史夏令时规则，解析失败时回退到当前固定本地偏移 |

**今天**、**近 7 天**和**近 30 天**均按报告时区计算，并包含今天。**自定义**包含首尾两天。**最近 24 小时**固定一个 UTC 截止时刻，包含恰好 24 小时前的事件，排除恰在截止时刻的事件。切页、记录翻页、点选日历和自动更新都会沿用这个时刻，点**刷新**才向前移动窗口。旧 `day`、`1d` 和 `24h` 链接及桌面保存的 `1d` 偏好均表示昨天和今天。

实时统计请求用 RFC 3339 格式的 `as_of` 表示截止时刻，连续窗口使用 `range=rolling24h`。小时分桶带 UTC 偏移，夏令时回拨时重复出现的两个小时可以分辨。近 7 天和近 30 天按报告时区的自然日分桶，长范围按月、年或多年分组，最多显示 120 个时段。离线导出显示导出时已捕获的范围。

概览在 Token 总量旁显示对应的期间和来源；选定模型时也会显示模型名。时间预设立即生效。自定义日期可以直接输入，也可以聚焦日期框后按 Enter 或向下键打开日历。用方向键移到目标日期，按 Enter 选中，或按 Esc 关闭，焦点会回到日期框。选择**应用筛选**更新结果。**重置**会恢复默认期间并清空其他筛选。自动刷新使用已应用的范围，同时保留尚未提交的编辑。

URL 会保留已应用的筛选，刷新页面或复制本地 URL 时仍保持同一视图。在 Windows 桌面端选择**自定义**后可直接编辑两个日期框，每次修改都会更新查询。重启后会恢复期间、来源和自动刷新间隔。

Antigravity CLI、IDE 与 App 分别通过 `antigravity`、`antigravity_ide`、`antigravity_app` 被动读取原生 `conversations/*.db`，共享同一解析内核。旧 hook 行保留并提示其历史计数语义。普通 sync 不混入旧版本计数；显式 rebuild 成功后替换 parser 历史。`.pb` 文件不在支持范围内。

用量分析会在共享筛选之上追加自己的查询控件：

| 控件 | 可选值 |
| --- | --- |
| `granularity` | `total`、`day`、`week` 或 `month` |
| `metric` | `attributed_cost_usd`、`calls`、`turns`、`sessions` 或 `total_tokens` |
| `group_by` | `source`、`model`、`project`、`session`、`tool`、`tool_kind`、`is_tool` 或 `token_type` |
| `limit` / `include_other` | 最多显示的结果数，可选择把其余结果合并成“其他” |
| `session_id`、`tool_name`、`tool_kind`、`is_tool`、`token_type` | 用量分析专用筛选 |

## 页面区块

### 摘要、每日活跃度与趋势

本地总览在摘要旁标出范围和报告时区。**记录**统计已导入的用量事件，含零 Token 事件。**会话**沿用会话排行的身份规则，兼容缺少原生 ID 的历史记录。**估算费用**汇总已有定价依据的缓存感知 USD，旁边显示全部、部分或无定价及覆盖条数。有定价依据的零费用显示为 0.00 USD。

趋势使用持久化的 Token 总量。用鼠标或方向键移动时段滑块，可读取该时段的总量、非缓存输入和输出。摘要分别显示缓存读和缓存写。缓存读取占比用整个范围内的缓存读除以非缓存输入、缓存读和缓存写之和。展开 **Token 明细**可查看诊断用推理量和逐事件差额。总量高于已知通道的部分计入未分类，构成超出总量的部分标为数据异常。推理量单独显示。Antigravity v3 原生快照把推理与可见输出分开记录，明细会标出总量中的已知推理构成。图表按实际时间间距绘制并标出无记录的时段。

趋势旁列出 Token 最多的五个来源和模型，其余项合并为**其余**。选择某个名称后，三页沿用该筛选，点击清除按钮即可撤销。窄屏依次排列趋势和排行，活动日历位于**用量记录**。

本地 Web 首先通过 `/api/dashboard?scope=statistics` 读取摘要，再取 `/api/statistics/distribution`。桌面对应使用 `statistics_summary` 和 `statistics_distribution`。分布查询较慢或失败时摘要仍然可见，失败时可重试。点击 CSV 导出时才补取完整分项。公开页面及离线快照显示各自数据中可用的汇总内容。

在**用量记录**选择 Token、记录数或估算费用。每个趋势桶按排名前五的模型或来源拆分，其余归入“其他”。费用旁标明已定价记录数，已知零费用显示金额，未定价记录单独标注。点击或按 Enter 选择排行名称、趋势桶或有活动的日期，每次下钻都与原有时间窗和维度取交集。选择**撤销下钻**可恢复上一层。夏令时回拨产生的两个同名小时分别标出 UTC 偏移。短范围使用日期条，长范围日历标出实际覆盖日期，Web 最多展示 366 天，Windows 桌面最多 365 天。事件明细覆盖整个已应用范围。

每次读取 20 条。Web 追加下一批，Windows 在原位置翻页。翻到历史记录后，自动刷新保留当前游标位置。展开单条记录可查看缓存、推理 Token、定价依据及该条留存原文；缺少归档时显示相应原因。

**会话**页摘要覆盖整个选区。每日活动按报告时区显示最近的最多 120 个活跃日期，可切换 Token、记录数和去重会话数，聚焦某天即可读取准确值。跨午夜的会话在每个有记录的日期各计一次，在整个选区只计一次。项目和模型按各自记录归属分别汇总，列出 Token 最高的十个具名分组，其余具名组合并，缺少归属的记录单列为“未知”。

会话排行由服务端在整个选区按 Token、估算费用或活跃分钟返回前十名。活跃分钟累计相邻事件间正数且不超过 30 的整分钟间隔，单事件会话为零。费用缺少定价依据时显示短横线，部分定价显示已知金额和该会话的定价覆盖条数。选择一行可查看该会话在当前时间和筛选下的精确成员记录。选择**返回会话排行**可恢复筛选、排序和键盘焦点。

每周活跃时段展示 Token 和记录数。每个 30 分钟桶按报告时区归入对应的星期和小时。离线导出保留导出时的时区分组和会话排行。每日会话分析及记录下钻在本地两端可用。

### 排行

四类排行回答不同问题：

- Models：哪些模型名贡献主要用量和成本。
- Sources：哪些本地 CLI 产生了数据。
- Projects：哪些本地仓库或目录最活跃。
- Costs：估算成本集中在哪里。

### 行为分析

行为面板读取 sync 阶段生成的 `usage_turn` 和 `usage_tool_call`，不会在浏览器里解析 raw transcript。

| 面板 | 作用 |
| --- | --- |
| 活动类型 | 编码、调试、探索、测试、规划等活动类别 |
| 工具使用 | 读取、编辑、搜索、命令行、MCP、子代理等工具或操作组合 |
| 优化建议 | 重复读取、读写比例过低等只读建议 |
| 模型对比 | 两个模型之间的方向性比较，并显示样本量提醒 |

优化建议只提供只读提示，绝不删除、移动、归档、重写或清理文件。

### 用量分析

用量分析是独立工作区，不替换固定看板区块。它用于回答这类问题：

- “今天某类工具调用按 session 分组花了多少？”
- “哪些工具类型贡献了最多归因成本？”
- “按来源切分时，input/cache/output token 组件如何分布？”

浏览器会用当前控件请求 `/api/explorer`。响应已经包含聚合后的 `totals`、排行 `rows` 和时间 `series`；前端只渲染该 payload，不抓取或透视 raw transcript 行。工具相关视图使用 query-time attribution：同一个带成本 turn 中的多个工具按 sibling tool call 分摊成本；无工具但有成本的 assistant turn 在包含非工具时会显示为 `(non-tool)`。

## 降级状态

Dashboard 必须显式展示能力缺口，不能把缺失数据伪装成 0。

常见状态：

- `no_data`：当前筛选没有匹配事实。
- `degraded`：行为查询超时或失败，但核心 Dashboard 数据仍已加载。
- `insufficient_models`：模型比较至少需要两个模型候选。
- `low_sample`：可以比较，但样本太少，不能给强结论。
- `unsupported`：所选用量分析指标、维度或筛选组合没有明确语义。
- 来源能力限制：Antigravity 历史行和 OpenCode 行在源日志不暴露工具级证据时，会退化为保守 turn facts。

活动类型、工具使用、优化建议、用量分析或模型对比降级时，核心 `/api/dashboard` 数据仍应保持可响应。

## CSV 导出与静态导出

当前页加载后即可选择导出 CSV。应用复用已读取的汇总、每日趋势和会话排行，并按当前筛选补齐缺少的数据。导出失败后可再次尝试。

实时看板会把当前已加载的摘要、每日趋势、项目、模型、来源与会话
导出为带 UTF-8 BOM 的 CSV；看板隐藏技术 session ID 不会改变 CSV 中既有的机器可读 session 字段。不可信标签会先做公式注入防护，再按标准 CSV 规则转义。
离线 HTML bundle 使用：

```powershell
llmusage export html --out .\llmusage-report
```

静态包的 `snapshot.json` 会包含摘要卡、每日活跃度、每周活跃时段、会话消耗排行、每日 Token 序列、默认用量分析数据和对应渲染资产。旧快照缺少新增会话时间字段时会使用 Agent、事件数和活跃时长回退，不会显示技术 ID。离线快照会禁用实时用量分析控件，并把事件日志标记为仅实时看板可用。

## 同步任务

实时模式可以启动、轮询和取消进程内同步任务。任务与 CLI `sync` 共用同一把本地同步执行锁，避免 CLI 与看板并发写入。

## Live 刷新与 HTTP 传输

- 自动刷新（`30s` 或 `60s`）和 sync 完成后的刷新统一复用 interactive 路径，自定义 `since`/`until` 筛选也不回退 full scope；面板数据未变时不会重复写 DOM。
- 文件系统 diagnostics 在 Web 请求边界缓存 30 秒，并由 `/api/diagnostics` 与各 dashboard scope 共用。sync 完成、失败或取消，以及显式 forget diagnostics，都会立即失效缓存；库 API 的 `Dashboard::diagnostics()` 仍保持 cold read。
- 内嵌 CSS、JavaScript、SVG 资源返回 `Cache-Control: no-cache` 和内容 ETag，浏览器可协商得到无 body 的 `304`，无需引入版本化 URL。文本资源和 JSON 响应支持 gzip/Brotli 协商压缩；API JSON 不增加缓存。

## 文档截图 fixture

维护文档截图时，用 dev-only 示例生成脱敏数据服务，避免使用真实用户数据：

```powershell
cargo run --features testing --example docs_dashboard_serve -- --port 37421 --rows 96
```

要复现截图中的会话数，按[样本说明](../../reports/spec-61/baseline.md)生成具名会话副本。在本地服务打开 `/?since=2026-04-01&until=2026-04-04&timezone=UTC`，选择英文和浅色主题，滚动到页面顶部。使用 100% 缩放、1440×1100 视口截图，保存为 `docs/public/screenshots/web-dashboard-overview.png`。
