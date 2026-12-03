# Windows 原生三视图首轮验收

本页保存评审前候选的样本。最终产品提交 `8f520723` 的系统另存为、交互及冷启动和热切数据见[最终 Windows 实屏与性能复验](76-native-review/README.md)。

Windows 11 10.0.26300，Intel Core Ultra 9 275HX，WebView2 158.0.4370.45。所有界面操作都进入 Windows Tauri 宿主。可见客户区为 1600 × 1000 物理像素，系统缩放 125%，对应 1280 × 800 CSS 像素。独立运行目录、用户目录、来源目录和额度缓存均在临时副本中。浏览器调试协议只控制该宿主的 WebView2。Tauri 通过真实 Rust IPC 查询 SQLite。

## 从总览到一条记录

96 条合成事件合计 3,028 Token、63 个会话。英文深色总览在首屏显示非缓存输入 2,945、输出 34、缓存读 42、缓存写 6、输入缓存读占比 1.4%。3 条记录有定价，已知费用为 0.375 USD。报告时区为 UTC，覆盖 2 个活跃自然日。同一批事件在纽约跨 3 个自然日。趋势图与排行左右并列，输入和输出各有文字、线型和颜色。[首屏](76-native-overview.jpg) · [选区与原生调用](76-native-interaction.json)

- 键盘从总览选择 `gpt-5`，看到 139 Token。进入记录页后，表中 6 个事件键逐个匹配独立 SQLite 排序。返回总览仍显示 139，清除模型后恢复 3,028。[模型明细](76-native-model-records.jpg)
- 从记录图表选择名称包含引号和逗号的合成模型，选区恰好剩 1 条事件 `omp:with-path`，9 Token、0.25 USD。撤销后恢复 96 条和该模型按钮的键盘焦点。选择 11 月 2 日得到 4 个精确事件键，按撤销返回原日期格。[模型排行下钻](76-native-chart-drill.jpg) · [两次返回的焦点与成员](76-native-interaction.json)
- 全部记录按 20、20、20、20、16 分页，96 个事件键的次序与独立 SQL 一致。长模型名完整保留并折行，表格数字右对齐、使用等宽数字。记录表高 560 CSS 像素，内容高 799，表内滚动约 239 像素时外层滚动位置保持不变。[分页、滚动与样式](76-native-interaction.json)
- 中文浅色会话页的“最近活动”第二页包含 `codex:tied-18`，该会话位于 Token 前十名之外。按 Enter 只看到 `codex:tied:18:00`，37 Token。按“返回最近活动”后第二页全部 20 个会话的顺序相同，焦点回到“North 会话 21”。[第二页](76-native-recent-page2.jpg) · [该会话的记录](76-native-recent-records.jpg) · [返回后焦点](76-native-recent-return.jpg)

深色正文、深色次要指标标签、浅色会话名、浅色键盘轮廓与紧邻其位置的实屏背景对比度依次为 13.33、6.96、11.28、4.59。正文按 4.5、焦点按 3 核验。截图保留完整客户区，只隐藏侧栏中的测试目录值。Design Atlas 检查六个桌面统计组件及两份共享统计样式的八个文件，结果无发现。桌面应用全局仍有六条已有的浅色身份色 Reflex。[扫描结果与定位](76-web-views.md#design-atlas-源码检查)[前景 RGB、邻近背景采样与比值](76-native-interaction.json)

## 九组选区逐项对账

终版在同一份 96 行数据库上，以真实 IPC 检查摘要字段、定价覆盖、时段/模型/来源分布，及记录数、Token、费用各自按模型/来源的六种拆分。九组选区共 54 种拆分；每个时间桶、排名和堆叠点均用所含事件独立求和。会话排行分别按 Token、费用、活跃分钟核对，逐会话展开全部成员，再按最近活动顺序翻完所有页。[选区、原始事件键、近期会话键及实屏读数](76-native-oracle.json)

| 选区 | 事件 | 会话 | Token |
| --- | ---: | ---: | ---: |
| 全部 | 96 | 63 | 3,028 |
| Codex | 91 | 59 | 3,016 |
| 未定价 | 79 | 55 | 2,860 |
| 已定价零用量 | 1 | 1 | 0 |
| 来源提供费用 | 1 | 1 | 9 |
| 空选区 | 0 | 0 | 0 |
| 连续 24 小时 | 91 | 63 | 2,887 |
| 纽约夏令时回拨日 | 92 | 63 | 3,014 |
| Codex 单条边界 | 1 | 1 | 130 |

前八组同时通过真实总览控件核验。第九组把连续截止时间与下钻自然日叠加，完整库上的 IPC 精确选中 `codex:exact`。原生全局范围选择器一次只能选一个范围，故按 #72 的方法，在运行目录的单事件副本用自定义日期另核实屏：130 Token、缓存读占比 40%、已知 0.125 USD、1/1 定价。第一次打开统计页和后续导航的实屏均使用完整库。

## 刷新、数据库版本与额度

初版同一选区再次打开记录页发 6 次 IPC，回总览发 4 次，会话发 7 次。Shell 回归复现二次浏览从 8 次累计到 16 次统计读取。[初版三页真实 IPC](76-native-red.json) 和终版使用同一 23,040 行来源。修复提交 `842633e`；原生模型和日期的键盘返回修复为 `f6a149b`。

Windows 在热切页时通过 `runtime_info` 核对库身份和修订。持久只读 SQLite 连接的 `data_version` 还能发现单独提交的半小时桶更新。已完成的统计结果最多保存 32 份、10 秒，最近一页会话另行保存。显式刷新、自动刷新、同步完成都会使其失效。主动翻页仍向 Rust 校验游标。原生首入和热切分别计数。[外部提交、回滚、恢复与热页](76-native-cache.json)

外部连接提交单独的桶变更后，记录页重读分布和活动图；单条事件增加 4 Token 后，总览显示 3,032。前一页游标及第二页游标在新的事件修订下均显示过期状态，重新加载恢复第一页。SQLite 在线恢复原库后，下一次总览重新计算为 3,028。Rust 回归同时验证另一个连接提交与回滚的区别。桌面 19 个 Vitest 文件的 94 个用例、4 个启动器用例及单独的 Rust 修订测试均通过。

在同一原生窗口测试空的“今天”、恢复全部时间、一次分布返回失败后的键盘重试、已延迟的全部范围响应落在“今天”之后，以及仅对隔离空 Codex 来源运行的真实同步。同步前后 Codex 均为 3,016 Token。冷总览的记录和最近会话分页调用均为零，统计切页、改范围、下钻、返回、刷新、导出和同步的额度调用均为零。此前缺失的额度文件也未生成。随后写入空账户的合成有效缓存，明确打开“额度”，观察到一次命中缓存的 `fetch_quota`。缺失、过期缓存和强制刷新提供方的注入式验证见此前原生收据。[原生操作调用](76-native-interaction.json) · [额度注入与独立入口](70-native/README.md)

## Windows CSV 另存为

三个统计页均打开归属于当前宿主 PID 的 Windows 通用另存为对话框。在隔离 Documents 目录分别选择三个新文件名。每份均为 955 字节，SHA-256 为 `58a0195ee4057b2dd9df462fe94a5b91a2641440df8532dcd90c89bbc80504a5`。每份只出现一个 UTF-8 BOM 和 47 个 CRLF，公式前缀获得单引号，含逗号和引号的模型名经标准 CSV 解码后逐字符相同。旧文件的唯一差异为摘要中的规范会话数从 66 改为 63。

点击导出才发起 `dashboard_usage`、`trends_daily` 和 CSV 所用的 `top_sessions` 各一次。总览已有摘要，记录页和会话页另读一次摘要。随后各有一次原生保存对话框和文件写入调用。[三份文件与调用序列](76-native-interaction.json) · [旧版字节金样](baseline-receipt/edge-csv.json)

## 性能对照

同一 23,040 行库的全范围为 528,240 Token。旧版使用原始 v24，新版使用真实 `init` 升级后的 v25。迁移前后事件和半小时桶的有序内容哈希相同。[库内容校验](76-migration.json)

冷启动每版 5 次，进程和 WebView2 用户目录逐次新建，交替旧新顺序。HTML 在 CDP 确认 UTC 后才返回。冷启动同时记录首屏总量的正确 DOM 赋值，以及动画帧中同一控件的正确内容和可见布局。后一项须宽高非零、可见且与客户视口相交。每次记录该帧的实际坐标。两者均从进程启动与响应首字节分别计时。调用和字节覆盖首屏后仍在自动加载的查询。范围切换各预热一轮，后续五轮计入 p95，使用最近秩次。五轮中的每次点击都由 WebView2 送入产品按钮，反馈取它首次显示选中态的一帧。记录就绪还要核对首行事件键。旧版在记录锚点检查首行进入视口，新版在记录页检查首行正确且选区小计进入视口。每组操作后的 350 ms 静默间隔仅用于归集调用。[冷启动 10 次](76-native-cold.json) · [旧版逐次调用](76-native-baseline-perf.json) · [终版逐次调用](76-native-candidate-perf.json)

| 检查 | 旧版 | 候选 |
| --- | ---: | ---: |
| 冷启动至正确 DOM / 首个正确可见帧 p95 | 735.44 / 1,039.84 ms | 736.60 / 755.60 ms |
| 首字节至正确 DOM / 首个正确可见帧 p95 | 220.10 / 526.20 ms | 266.20 / 284.30 ms |
| 冷启动 IPC 次数、请求 / 响应字节（每次） | 17，1,189 / 109,778 B | 5，440 / 2,701 B |
| 冷启动全部 IPC 往返 p95 | 96.60 ms | 85.20 ms |
| 7 天、30 天、全部共 15 次：反馈 / 正确内容 p95 | 15 / 61 ms | 16 / 24 ms |
| 同组全部 IPC 往返 p95 | 54 ms | 6 ms |
| 同组累计 IPC、请求 / 响应字节 | 225，23,864 / 1,304,950 B | 30，3,220 / 9,385 B |
| 7 天、30 天、全部分别至正确内容 p95 | 36、60、61 ms | 22、24、23 ms |

候选每次热切范围仅保存当前选项并读取运行时数据库版本。核心摘要在这一组没有发出 IPC，因而没有核心往返 p95。首轮加载这三个范围时，摘要 IPC 依次为 12、32、56 ms，响应分别为 352、358、362 B。旧版 15 次核心往返 p95 为 39 ms，最大核心响应 5,735 B。旧版每次冷启动有一次 `logs`、`top_sessions` 和 `fetch_quota`，新版均为零。冷启动首个正确可见帧缩短 284.24 ms，正确 DOM 赋值增加 1.16 ms；共同比较范围的选中反馈增加 1 ms。第一批五对冷启动只测正确 DOM，进程到 DOM 为 855.51 / 806.19 ms，首字节到 DOM 为 262.10 / 276.30 ms。表中采用另一个独占时段，十次采样同时采 DOM 和首个正确可见帧。[第一批 DOM 冷启动](76-native-cold-dom.json)

| 首次进入 / 热切 | 样本数 | 旧版反馈 / 正确 | 候选反馈 / 正确 | 旧版 / 候选 IPC 次数、响应（每次） |
| --- | ---: | ---: | ---: | --- |
| 首次进入记录 | 1 | 13 / 13 ms | 15 / 158 ms | 0 / 5，0 / 40,709 B |
| 首次从记录返总览 | 1 | 15 / 15 ms | 13 / 30 ms | 0 / 1，0 / 342 B |
| 热切记录 | 5 | 15 / 15 ms | 23 / 25 ms | 0 / 1，0 / 342 B |
| 热切记录后返总览 | 5 | 16 / 16 ms | 18 / 27 ms | 0 / 1，0 / 342 B |
| 首次进入会话 | 1 | — | 15 / 191 ms | — / 5，23,801 B |
| 首次从会话返总览 | 1 | — | 10 / 26 ms | — / 1，342 B |
| 热切会话 | 5 | — | 27 / 32 ms | — / 1，342 B |
| 热切会话后返总览 | 5 | — | 15 / 26 ms | — / 1，342 B |

旧版已在首页读取并渲染记录，点击移至已加载的锚点。候选首次打开记录后才读取该页数据，比旧版多用 145 ms；同一选区的重复记录导航多用 10 ms。三个热目的页各自保留一次数据库版本读取，每次请求 2 B、响应 342 B。没有重复读取记录、会话分组或近期会话页。新旧的“会话”没有相同的落点，表中只列新能力的实测值。

每轮重复切换 7 天、30 天、全部，再执行各版本自己的范围。旧版“1d”包含昨天与今天，17,648 Token。候选“今天”是 8,848 Token，连续 24 小时是 8,896 Token。三个范围各有五轮。旧版 1d 反馈 / 正确内容 p95 为 11 / 27 ms，候选今天为 17 / 17 ms，连续 24 小时为 17 / 23 ms。网页的 100 ms、400 ms 和 128 KiB 预算在 Web 收据中单独核验。

## 复验

先从旧提交 `2e96ac2a6b06a1f677eb39e43cec4dc905fd6090` 和候选产品提交 `f6a149bd2c970f371312d30b26d73ecf6b26d412` 各自构建。两版均执行 `cargo build --locked --bin llmusage`、`npm --prefix desktop ci`、`npm --prefix desktop run build` 和 `cargo build --locked --manifest-path desktop/src-tauri/Cargo.toml`。使用 locked debug 原生宿主与对应 Vite 生产资源。候选宿主 SHA-256 为 `13024075c957783058f512a047830ea3a7876ee41fc9ecbd794b7bbcb549bbfd`，候选 JS 为 `e8e8cb38347f675e4fdf90d5099ca9814089013c95640ec9073ef57458eba1a3`。CSS 为 `c040b1d260ea527958315ba74dd00e485650fad2731b87f06edf862e03d6774d`。Vite 入口、图标和两版可执行文件的哈希见原始性能文件。产品投影包含 `842633e` 的原生版本检查、`f6a149b` 的焦点恢复，以及 `a3604ba` 的共享 CSS。

按[旧基线复验说明](baseline-receipt/README.md)准备 23,040 行原库与 96 行边界库。在新的运行目录对两个库的备份分别执行候选 `llmusage init` 升至 v25。保留原 v24 给旧版。使用 `tests/fixtures/spec-69-accounting.py` 生成原始边界样本及 `expected.json`。将其放在 `$oracles/edge` 后，以以下两条命令生成独立期望。Windows 的 Python 时区库需要包含 `America/New_York`，可安装 `tzdata`。

以下命令在仓库根运行。安装 Python 3.11+、Playwright、psutil、websocket-client、pywin32 和 Pillow，准备 WebView2、125% Windows 缩放和可用的本机 43173 端口。旧宿主、候选宿主的路径与两个 dist 均应指向各自独立的冻结构建。结果目录使用仓库外的新目录。

```powershell
$driver = 'docs/reports/spec-69/76-native-drivers'
$receipt = 'docs/reports/spec-69/baseline-receipt'
$out = 'D:/Temp/llmusage-native-replay'
$old = 'D:/fixtures/old-build'
$new = 'D:/fixtures/candidate-build'
$v24 = 'D:/fixtures/v24'
$v25 = 'D:/fixtures/v25'
$oracles = 'D:/fixtures/oracles'
python docs/reports/spec-69/72-web/accounting-oracle.py "$oracles/edge" "$oracles/views-oracle.json"
python docs/reports/spec-69/74-oracle.py "$oracles/edge" "$oracles/views-oracle.json" "$oracles/session-oracle.json"

python -B "$driver/cold.py" --package $receipt --output $out --old-db "$v24/range/llmusage.db" --old-host "$old/llmusage-desktop.exe" --old-dist "$old/dist" --new-db "$v25/range/llmusage.db" --new-host "$new/llmusage-desktop.exe" --new-dist "$new/dist"
python -B "$driver/measure.py" baseline --package $receipt --output $out --database "$v24/range/llmusage.db" --host "$old/llmusage-desktop.exe" --dist "$old/dist"
python -B "$driver/measure.py" candidate --package $receipt --output $out --database "$v25/range/llmusage.db" --host "$new/llmusage-desktop.exe" --dist "$new/dist"
$edgeArgs = @('interaction','--package',$receipt,'--output',$out,'--database',"$v25/edge/llmusage.db",'--host',"$new/llmusage-desktop.exe",'--dist',"$new/dist",'--oracle',$oracles)
python -B "$driver/interaction.py" @edgeArgs
python -B "$driver/cache_check.py" @edgeArgs
python -B "$driver/oracle_check.py" @edgeArgs
```
