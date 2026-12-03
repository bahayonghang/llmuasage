# #74 会话分析验收

Web 和 Windows 桌面端使用同一份隔离 SQLite 夹具的独立备份。96 条事件合计 3,028 Token、63 个规范会话。报告时区为纽约时，共有 3 个活跃日，各有 1、63、2 个去重会话。跨日会话在整段选区只计一次。两端摘要均为缓存读 42 Token，估算费用 0.375 USD，96 条中 3 条已定价，其中 1 条由来源报告、2 条由目录估算。

## 总数、成员和排行

| 选区 | 事件 | 会话 | Token | 已定价记录 | 已知 USD |
| --- | ---: | ---: | ---: | ---: | ---: |
| 全部 | 96 | 63 | 3028 | 3 | 0.375 |
| Codex | 91 | 59 | 3016 | 1 | 0.125 |
| ties 模型、local 主机、north 项目 | 79 | 55 | 2860 | 0 | — |
| 已定价的零 | 1 | 1 | 0 | 1 | 0 |
| 来源报告 | 1 | 1 | 9 | 1 | 0.25 |
| 没有匹配记录 | 0 | 0 | 0 | 0 | — |
| 连续 24 小时 | 91 | 63 | 2887 | 2 | 0.25 |
| 纽约回拨日 | 92 | 63 | 3014 | 3 | 0.375 |
| 利马日期与连续窗口交集 | 1 | 1 | 130 | 1 | 0.125 |

每端的九组查询均逐日核对三个指标，逐组核对项目和模型的 Token 与事件数，逐格核对星期和小时的 Token 与事件数，并核对三种排序的前十名、活跃分钟、定价覆盖和估算费用。再按每个会话的规范键读完其所有记录页，逐键、逐序核对夹具标注的成员，并加总 Token。全部范围的未知项目保留 9 Token。连续窗口内逐日会话数之和为 65，全范围内为 63。[HTTP 读数](74-web.json) · [原生 IPC 读数](74-native.json)

在单个会话只有一条事件时，活跃分钟为零。跨日的 `codex:cross` 在全部选区有 4 条记录，正分钟间隔不超过 30 的部分合计 10 分钟。更长间隔未计入活跃分钟。定向 Rust 回归另以制表符和全角空格包围同一个原生会话 ID。修复前误分为两个 Codex 会话，修复后排行只有一个，跨度内相邻记录合计 15 个活跃分钟，精确明细返回两条。缺失原生 ID 的路径哈希、Codex/Claude 历史键和单事件回退均由独立成员标注覆盖。

补充 HTTP 夹具跨 140 个活跃日、含 14 个具名分组。摘要包含全部 9,870 Token，趋势返回最近 120 个活跃日，分布保留前十、其余具名组及未知项。两条已定价记录的已知金额为 1.25 USD。未知定价状态附带的历史金额 999 USD 未进入现代估算费用排行。已有覆盖的 0 USD 与没有覆盖的会话有不同显示。

## 实际界面

- 浏览器使用 1440 × 900 和 390 × 844。原生 Windows Tauri/WebView2 使用 1280 × 800 逻辑像素、125% 缩放，Win32 客户区实测 1600 × 1000 物理像素。宽屏并排显示项目和模型，窄屏上下排列，无整页水平溢出。每日活动可用键盘切换三种指标，再聚焦具体日期读取数值。[Web 宽屏](74-web.png) · [Web 窄屏](74-web-narrow.png) · [原生深色](74-native.png)
- 两端首次打开总览，记录分页、会话排行和会话分析的专属请求均为零。测试期间未打开额度页。导航、排序、下钻、返回过程中未观察到额度请求。Windows 启动前验证了测试进程的用户目录、漫游和本地应用目录，随后用真实 `runtime_info` 核对隔离数据库根目录。
- 全部范围按活跃分钟下钻 `codex:cross`，两端查得同样四个事件并返回原排行行。带纽约 11 月 1 日、Codex、gpt-5、local 和 north 的选区按费用排序，选择 `codex:shared` 仅返回 `codex:second-hour` 和 `codex:exact`。Windows 返回后恢复完整选区、费用排序和原按钮焦点。浏览器独立复核同时覆盖历史后退与界面返回。
- Web 会话分析首次返回 503 时排行仍能读取。重试后恢复 3,028 Token。切换至 gpt-5 后再放行原 ties 查询的错误，屏幕保留 gpt-5 的 139 Token。
- Windows 通过所属进程的原生保存对话框实际导出。原始夹具与既有 955 字节金样一致，沿用已验收的 63 个规范会话数。再在隔离副本的一条未知定价记录中放入历史金额 9.99，三页导出的 CSV 逐字节相同，并保留该项金额。两端三个入口的 SHA-256 均为 `739e975bd8e92b71095d825332ddd3edf9b3ab9c6fa3af41893b4bc7f65d44c4`。现代排行在相同数据上只计有依据的费用。

## 复验

使用仓库匹配的 debug CLI、debug Tauri 主机、生产 Vite 资源、Edge 与装有 Playwright、psutil、pywin32 的 Python。下例的 `$baseline` 指向 #69 测试基线包（含 `drivers` 和 `edge-csv.json`），`$fixture` 指向同夹具的根目录（含 `edge/llmusage.db`、`edge/expected.json`、`views-oracle.json`）。`$binaryDir` 指向编译输出，`$output` 为本次收据目录。程序只写隔离副本、输出目录和新生成的预期文件，Windows 使用本机 43173 为该测试窗口提供资源。

```powershell
cargo build --locked --all-features --bin llmusage
cargo build --locked --manifest-path desktop/src-tauri/Cargo.toml
npm --prefix desktop run build
python docs/reports/spec-69/74-oracle.py "$fixture/edge" "$fixture/views-oracle.json" "$fixture/session-oracle.json"
foreach ($client in 'web','native') {
    python docs/reports/spec-69/74-verify.py $client --baseline $baseline --fixture $fixture --bin $binaryDir --dist desktop/dist --output $output
}
```

代表库有 23,040 条事件、1,440 个会话、528,240 Token。独立 HTTP 冒烟每个接口预热一次、采样五次，会话分析最大 159.11 ms / 5,743 B，按 Token、活跃分钟、费用排序分别最大 145.44、177.29、149.71 ms，排行最大 3,212 B。整票运行的旧版与候选标准化成对性能测试归 #76。

定向门禁通过查询集成测试 18 项、Top Sessions 单测 12 项、Web Rust 单测 116 项、看板 JS 92 项、桌面组件 93 项及启动脚本 4 项。Top Sessions 与 Web Rust 各保留一个须单独运行的基准测试。桌面 TypeScript 检查、两端 debug 构建和 VitePress 构建通过。整合分支的全量门禁另行记录。
