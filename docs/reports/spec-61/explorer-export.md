# 用量分析与看板 CSV 验收（#65）

网页与桌面在同一四月样本中均返回 2,201 Token。模型排行依次为 766、733、702。看板 CSV 使用当前看板范围，在 Explorer 中将查询缩小到 23 次调用后，本地下载文件的内容与字节数保持一致。Windows 原生保存的文件与网页本地下载逐字节相等。

## Explorer 查询与状态

使用[四月基线](./baseline.md)的独立 SQLite 在线备份，时区 UTC，2026-04-01 至 04-04，全部来源。在用来验收排版的副本中，把 `usage_event` 和 `usage_bucket_30m` 内所有 Codex 行的模型名都改为 `gpt-5-` 后接七次 `LongModelName`，保留金额、时间与所有计数。该标签共 97 个字符。

| 操作 | 网页 Edge | Windows 桌面 |
| --- | --- | --- |
| 选择模型、总 Token | 选择按日，汇总 2.2K。展开明细，按日期、名称、数值逐个核对 API 返回的 12 点。三个排名行的精确值合计 2,201 | 选择按周，现有表头显示 Model 和 Total tokens，三行数值与网页相同 |
| 选择调用数 | 按周合计 96，模型各 32，各有一个序列点。改为总计后，明确提示该粒度没有序列 | 在不支持的组合中用键盘将分组改回 Model，支持状态恢复，三行各 32 |
| 按 Token 类型分组并选择调用数 | 显示仅支持总 Token 的原因，可改选 | 显示具体原因，焦点留在分组控件。后续修改即时重查 |
| 选择轮次、输入不存在的会话 | 轮次缺少明细时，英文和中文均指明事实种类及 `claude, codex, opencode`。改选总 Token 并输入不存在的会话后，显示无匹配事件 | 轮次返回 Partial data 和缺少轮次事实的三个来源。无匹配会话返回 No data，清空会话后恢复 766、733、702 |
| 延迟或失败 | 暂缓项目查询后显示 Refreshing 并清空旧汇总与旧行。随后的模型查询先到达，较晚返回的项目结果未覆盖它。对另一次 Explorer 请求注入 HTTP 503，原位显示错误，按 Enter 重试成功 | 延迟 IPC 的 Shell 测试验证旧行消失、控件保持焦点、新排名到达后替换。原生窗口实际验证各个已返回状态和最终排名 |

Edge 158.0.4370.45 通过键盘 Tab、Home、方向键和 Enter 切换控件、运行查询和打开时间序列明细。网页宽 390px 时，文档实宽 390px，长名称与机器标识均可在列内完整折行。运行按钮的键盘焦点为 2px 实线。Windows 使用 1280×800 和 720×800 的真实 Tauri 调试窗口，WebView2 DPR 1.25，IPC 从隔离运行根查询 schema 24。720px 时排行表右边缘距左侧 674px，长名称列宽 567px。键盘修改会话后，焦点保留在该输入框。

[网页 1280×800](./screens/explorer-web.webp) · [网页 390×844 的完整长标签与数值列](./screens/explorer-web-narrow.webp) · [Windows 桌面模型与周粒度](./screens/explorer-native.webp)

窄屏点击区域复核发现，网页复选标签高 34px，运行和重置按钮高 32px。Windows 复选标签仅高 21.25px。修复提交 `387ac47` 后，在 Edge 的 720px、390px 宽度上，八个输入或选择控件、两个复选标签及两个按钮均达到 44×44px。Windows 的 720px 窗口中，八个输入或选择控件和两个复选标签也达到该下限。实际点击标签右端空白处，复选状态随之切换。

## 离线快照

从四月样本执行 `llmusage export html --out <目录>`，停止 llmusage API，再通过另一个 loopback HTTP 端口打开静态目录。当前导出与删除可选元数据的旧格式副本均显示捕获的默认来源／归因成本／日粒度查询。两者均显示 3 个来源和 1 个 Other 行（原始汇总的浮点余数约为 1.73×10⁻¹⁸ USD），共 15 个序列点。禁用的查询控件旁说明使用的是导出时保存的查询且无法重跑。

再删除旧格式副本的可选 `explorer` 字段，概览仍显示 2,201 Token，分析面板显示未保存，不显示金额、排行或序列。此用例在修复前显示了 $0.00。三种页面各有 41 个成功的同源资源请求，均未请求 live API 或外部资源。另在 URL 中传入会话分组、轮次指标和月粒度，禁用控件仍显示快照的来源、归因成本和日粒度。回归测试另行验证捕获的空查询能显示真正的零值。

在当前快照及完全缺少 Explorer 的副本中点击导出，两份静态 CSV 逐字节相等。这个样本使用原始三个模型和全时段的捕获值，均导出六段、96 次请求、2,201 Token、5 个活跃日。两份均为 1,010 字节，SHA-256 为 `ad7b1fb03d3ca86d2af2728792377bc5cacddedc224ef747dd818fa1837c44f5`。

## CSV 内容与边界

导出验证在[命名会话派生样本](./baseline.md)的另一份快照中进行。只将 `codex:fixture:0` 和对应半小时桶（local、codex、空 provider、gpt-5、2026-04-01T00:00:00Z、project-0-0）的模型分别改为 `="Sky,65"`，其余列逐项对照未变。网页使用实际下载按钮，Windows 使用原生 Save As 对话框。两端均选英文、四月同一范围。

| 入口 | CSV 各段及数据行数（不含表头） | 字节与 SHA-256 |
| --- | --- | --- |
| 本地网页、原生保存 | Summary 6、Daily token usage 4、Projects 4、Models 4、Sources 3、Highest-usage sessions 10 | 1,010 字节，`5b09c3c5d3936f0e4e174256373859d1bb30dc82caf152df7ea87eb34ecfe692` |
| `llmusage serve --public --no-open` 的聚合视图 | Summary 4、Models 4、Sources 3 | 316 字节，`a7b3ffea2d60eb9b9e82f0bbdc88af8c20731b51cf9e6ba1728cee2f72ec05f1` |

- 两份网页下载逐字段与当前 API 数据比较。文件仅有一个 UTF-8 BOM（`EF BB BF`），记录分隔符均为 CRLF，本地有 47 处分隔。原始机器来源 `opencode`、`claude`、`codex` 分别为 766、733、702。模型记录在文件中的原文是 `"'=""Sky,65""",15,0.0000625`。按 CSV 解析后，单元格保留前导单引号、原名中的逗号和双引号，以及金额精度。
- 本地汇总使用请求记录的金额 0，公开汇总使用桶金额 0.01038135。每日总量为 544、554、550、553。第 3 天的金额保留 0.00259465。公开视图只请求 `/api/dashboard`，导出不包含每日、项目和会话段。
- 在同一页面按周查询会话 `sky-session-a`、分组为模型，得到 23 次调用（22＋1）。导出的看板仍有 96 次请求、66 个会话和 2,201 Token。分别暂缓 `home_overview`、`trends_daily`、`sessions`，另两项收到 HTTP 200 后导出按钮仍提示 Preparing CSV。放行后恢复。全局来源改为 Codex 时，确认须等该来源的会话排行，下载结果为 702 Token、两个目标会话（501、201）。
- Windows 通过实际导出按钮打开当前应用 HWND 所拥有的 `#32770` 系统对话框。输入唯一 CSV 名后按 Cancel，目标目录仍为空。再次打开并按 Save，仅新增指定的 1,010 字节文件。保留现有桌面可用条件（已有核心看板快照）。实际保存测试等待三个组件就绪后核对完整数据。此项使用真实 Rust IPC 与文件系统，未测试打包安装器。

## 检查

基线 `d6b3e29`。实现提交 `b406dc5`、`ec27208`，合并统计与日志功能后在 `be95f70` 核对布局，复核修复 `2dffdfe`。网页从编译进 CLI 的资源启动，并与检出目录中的资源逐字节比较。桌面以 Vite 生产资源在原生调试窗口内运行。

- `node scripts/ci-js.mjs` 通过 82 项。定向红灯覆盖未本地化的 loading、丢失的来源及事实种类、旧快照伪零值，修复后通过。
- `desktop/node_modules/.bin/vitest run --root desktop src/features/explorer/ExplorerPanel.test.tsx src/features/export/csv.test.ts src/app/shell.test.tsx` 通过 33 项。先复现了控件全部禁用和重查时旧排名仍标 ready，再验证键盘恢复、支持但覆盖不全的排名、加载和导出。`tsc --project desktop/tsconfig.json --noEmit` 和 `npm run build --prefix desktop` 通过。
- Airy Glass / Sky 静态扫描覆盖网页资产与桌面源码（含导入的共享主题）。网页和桌面 Floor 均为 0，网页还有 3 个既有 House 提示，涉及同步、代理、通用分组标签。两端各有 6 个既有颜色 Reflex 提示。实测焦点、列宽、操作反馈和快照请求见上文。
