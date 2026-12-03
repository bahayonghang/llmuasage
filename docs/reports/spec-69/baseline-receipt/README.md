# 本地用量看板改版前基线

2026-12-03，旧版 `2e96ac2a6b06a1f677eb39e43cec4dc905fd6090` 在同一份 23,040 事件样本上显示 528,240 Token、1,440 个会话。冷启动总览时，Web 发出 11 个 HTTP 请求，Windows 原生窗口发出 17 个 IPC。两端都预取会话排行；桌面同时预取第一张记录页并调用一次额度接口。

| 五轮范围切换 | Web | Windows 原生窗口 |
| --- | ---: | ---: |
| 选择反馈 p95，20 次 | 7.7 ms | 4.0 ms |
| 核心请求往返 p95 | 51.33 ms（100 次预热后 HTTP） | 47.4 ms（20 次 IPC） |
| 核心 DOM 更新 p95，20 次 | 76.8 ms | 57.3 ms |
| 最大未压缩核心响应体 | 6,576 B | 6,253 B |

| 全部范围总览 | 已完成调用 | 响应体合计 | 首次正确总数 |
| --- | ---: | ---: | --- |
| Web，新服务、新文档，UTC | 11 | 69,844 B | 导航起点后 178.1 ms |
| 原生，新进程，系统美东，额度缓存未命中 | 17 | 110,748 B | 导航起点后 490.6 ms，启动后 1,091.16 ms |
| 同一原生进程，新 UTC 文档，额度缓存命中 | 17 | 109,573 B | 导航起点后 78.0 ms |
| 原生，新进程，先设置 UTC，额度缓存未命中 | 17 | 109,658 B | 首字节后 325.1 ms，启动后 932.78 ms（含设置时区的 61.84 ms） |

前三行在保留给本轮测量的 CPU 时间段内采集。最后一行用于确认 UTC 首次冷进程的工作量；该次采集时已释放专用时段。将严格 UTC 冷启动耗时与候选对照时，应在同一空闲时段重跑这两版。字节取实际未压缩响应体；原生 `runtime_info` 返回的路径长度会影响少量字节。

## 读取记录

[汇总及每次导航](summary.json) 中保留首次前往记录、从排行下钻、返回和热访问的调用数、字节与正确 DOM 就绪时间。Web 首次进入记录新增 1 个请求（17,691 B），原生已在总览预取该页。点击首条排行后，两端各取 1 次、14,063 B 的会话记录。旧版无完整会话分页与排行外入口，此类新能力只适用候选绝对测量。

- [Web 五轮 HTTP、点击及快速切换](raw/web-rounds.json)。每轮 1d、7d、30d、all 四种请求各预热一次，再各采五次。浏览器点击顺序为 7d、30d、all、1d。按原仓库基准观察选中态及趋势容器的首次变更，5 次快速连点最终均选中 all。
- [Web 冷启动与冷热导航](raw/web.json)；[Windows 冷启动、冷热导航及 20 次原生输入](raw/native.json)；[严格 UTC 原生冷启动](raw/native-cold-utc.json)。`start`、`end` 和 DOM 标记为文档内毫秒，文档顶层 `start` 为导航的 epoch 毫秒。原生用可信点击触发，响应交付应用时结束 IPC 计时，DOM 中出现与 SQL 相符的总数时结束内容计时。P95 采用升序第 ceil(0.95 × N) 个样本。
- [环境与外部输入 SHA-256](inputs.json)，[独立 SQL、完整维度期望和排行外样本](fixture.json)。固定 UTC 日期为 2026-12-03，参考时刻为 12:00:00Z。旧版 1d 包含昨天与今天，共 17,648 Token；新 Today 为 8,848，连续 24 小时 [T−24h, T) 为 8,896。原始样本含测量日全天事件。相同日期的报表可按 SQL 参数复验。
- [Web 1440×900 首屏节选](screens/web.webp)，[原生 1280×800 首屏节选](screens/native.webp)。均从原始截图按像素无损截取上部，保留全部筛选和总数。Web 节选 1440×690；原生 125% Windows 缩放、完整客户区 1600×1000 物理像素，节选 1600×745，排除页脚中的本机目录。JSON 同样省略临时端口、浏览器程序路径与窗口句柄，原生运行根用 `<isolated-runtime>` 替代；记录的响应字节保持采集时数值。

## 离线复核

在本目录运行以下命令。首条仅需 Python 3.11+ 标准库，核对包文件 SHA-256、逐样本、P95、四组冷启动及冷热导航。第二条还会只读查询外部母库，并核对旧版 CLI、桌面宿主和 Vite 资源哈希。路径可以是相对位置，也可以通过参数指定。样本数据库必须是 SQLite 完整备份。

```powershell
python verify.py
python verify.py --fixture ../range/llmusage.db --cli ../llmusage.exe --host ../llmusage-desktop.exe --dist ../native-dist
```

六个日期/时间窗的带参数 SQL 与实际参数都在 `fixture.json` 的 `oracle` 内。复核器另按来源、模型、定价、主机和项目对账，按写明的平局顺序取第 102 名会话。旧版本可用自身示例 `docs_dashboard_serve --rows 96` 生成干净种子，随后从旧源码检出目录执行 `python tests/fixtures/spec-63-ranges.py <seed.db> <new-directory> 2026-12-03`。同样的数据行可以重建，辅助元数据随首次建库变化。严格候选对比使用哈希与记录相符的母库。

## 重跑采集

Windows 11 10.0.26300，Core Ultra 9 275HX，Edge 与 WebView2 158.0.4370.45。旧版 CLI、Tauri 宿主为 Cargo locked debug，原生加载同一提交的 Vite production dist。构建命令依次为 `cargo build --locked --bin llmusage`、`npm --prefix desktop run build`、`cargo build --locked --manifest-path desktop/src-tauri/Cargo.toml`。Web 客户区 1440×900、DPR 1。原生客户区 1280×800、DPR 1.25。旧预设参考运行当天日期，跨日重跑时需在独立测试环境固定两端时钟到所记录日期，或使用明确界限单独核对数据。

驱动沿用采集时的应用入口。Web 的五轮驱动从旧提交读取 `scripts/benchmark-dashboard-range.mjs`，为直接 HTTP 请求与浏览器设置 UTC，并固定 Web 视口。原生脚本在 43173 端口提供冻结的前端，以实际 Rust IPC 读取测试数据库。仅本地 Rust 进程使用空 home、隔离来源及缓存，提供方报告无账户。桌面录制会创建可见的 WebView2 窗口。复验前安装 Python 的 Playwright、psutil、websocket-client，确保 Node、Edge 和 WebView2 可用。

以下命令在证据包的目录下执行。请将 `LLMUSAGE_BENCH_REPO` 指向旧版检出，`LLMUSAGE_BENCH_OUTPUT` 设为可写的证据包外目录。每轮使用新 tag。

```powershell
$env:LLMUSAGE_BENCH_OUTPUT = '../baseline-reruns'
$env:LLMUSAGE_BENCH_REPO = '../old-checkout'
$env:LLMUSAGE_BENCH_FIXTURE = '../range/llmusage.db'
$env:LLMUSAGE_BENCH_CLI = '../llmusage.exe'
$env:LLMUSAGE_BENCH_HOST = '../llmusage-desktop.exe'
$env:LLMUSAGE_BENCH_DIST = '../native-dist'
$env:LLMUSAGE_BENCH_EDGE = Join-Path ${env:ProgramFiles(x86)} 'Microsoft/Edge/Application/msedge.exe'

python drivers/measure.py web --tag repeat
python drivers/measure.py rounds --tag repeat
python drivers/measure.py native --tag repeat
python drivers/native_utc_cold.py --tag repeat-utc
```

`raw/web-rounds.json` 按轮次合并当时的五个 JSON。其余三条轨迹分别对应各采集目录的 `result.json`。从 `actions[].before/after` 的请求索引取片段并累加 `bytes` 即得每次导航工作量；按点击时刻至下次点击分组，即得每次范围输入的 IPC 列表。就绪和反馈从对应 DOM 标记时间减触发时间得到。完整算法可审阅 [verify.py](verify.py)。

## 96 条事件的兼容性对照

用 `tests/fixtures/spec-69-accounting.py` 生成独立边界库，在上述旧版 CLI 的隔离用户目录运行 `serve --no-open`，查询全部日期与 UTC 时区。旧总览的事件数为 96，Token 为 3,028，费用为 0.375 USD，但会话数为 66，逐条标注的规范身份实际为 63。旧会话排名即使请求 100 条也只返回 50 条。事件日志的五页依次有 20、20、20、20、16 条，全部事件键和独立 SQL 按事件时间、事件键逆序排列的结果逐项一致。[HTTP 小计和有序事件键摘要](edge-http.json)
### 旧版本机两端 CSV

在同一份 96 事件边界库的两个独立副本上，实际网页下载和 Windows 系统“另存为”都写出 **955 字节**。两个文件逐字节一致，SHA-256 为 `17393b5b79e83f3517119d4bfd3355f06259be8cadc04fa45a80ad8eda1475e3`。筛选为全部日期、UTC、全部来源与模型，界面语言为英语。网页通过导出按钮生成浏览器下载，建议文件名为 `llmusage-analytics-20261203.csv`。桌面等摘要、逐日趋势及会话排行就绪后点击 Export CSV；系统保存对话框的所有者为本次宿主，指定临时路径后实际观察到 `plugin:dialog|save` 和 `plugin:fs|write_text_file`。

文件以一个 UTF-8 BOM 开始，使用 47 个 CRLF，末行没有换行符。下面的列顺序与原文件一致。

| 分区 | 列 | 数据行 |
| --- | --- | ---: |
| Summary | Metric, Value | 6 |
| Daily token usage | Date, Token usage, Estimated cost | 2 |
| Projects | Project, Token usage, Estimated cost | 2 |
| Models | Model, Token usage, Estimated cost | 7 |
| Sources | Source, Token usage | 4 |
| Highest-usage sessions | Session, Token usage, Active minutes, Estimated cost | 10 |

输入模型名 `=synthetic,"routed"` 以等号开头且同时含逗号、双引号。CSV 解析后的字段为 `'=synthetic,"routed"`，开头的单引号得到保留，内部双引号正确还原。导出的旧摘要含 66 个会话、96 条记录、3,028 Token、0.375 USD。项目 North/South 分别为 3,019/0 Token，该样本另含 9 个无项目 Token。完整 CSV 原字节保存为 Base64，避免文本检出时的换行转换。[两端操作记录、规范顺序与原文件字节](edge-csv.json)

在本目录使用 Python 3.11+ 标准库运行 `python verify_edge_csv.py`，可独立验证编码、分区与公式样本。如要实屏复跑，沿用“重跑采集”中的冻结 CLI、宿主、浏览器、dist 和包外输出目录，将 `LLMUSAGE_BENCH_FIXTURE` 改为边界库。以下命令会分别创建新运行目录。原生步骤需要空闲的 43173 端口；驱动仅向本次进程拥有的系统保存对话框设置文件名并点击 Save。

```powershell
$env:LLMUSAGE_BENCH_FIXTURE = '../edge/llmusage.db'
python drivers/edge_csv.py web --tag edge-repeat
python drivers/edge_csv.py native --tag edge-repeat
python verify_edge_csv.py --web "$env:LLMUSAGE_BENCH_OUTPUT/edge-repeat-web/download.csv" --native "$env:LLMUSAGE_BENCH_OUTPUT/edge-repeat-native/download.csv"
```

