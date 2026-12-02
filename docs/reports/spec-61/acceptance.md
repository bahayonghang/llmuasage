# Airy Glass / Sky 联合验收（#68）

2026-12-02，同一份合成会话库分别经本地网页、公开聚合、独立 HTTP 静态站和 Windows Tauri 原生窗口读取。四个入口均为 **2,201 Token**。具名会话 `codex:sky-session-a` 在两端排行均为 **501 Token、23 条记录**。[1440×1100 产品截图](#capture-1) · [Windows 原生窗口](#capture-2)

## 样本与入口

- 改前提交 `8a7dc019a428d58af98319d62ac336860065c0a5`。按[基线命令和 SQL](./baseline.md)用 `--rows 96` 建库，给 Codex 的两组事件命名。在每个隔离的 `LLMUSAGE_HOME` 中放一份经 SQLite 在线备份的 `llmusage.db`。日期为 2026-04-01 至 04-04（含首尾），查询时区 UTC。三来源各 32 个事件；按用量从高到低为 OpenCode 766、Claude 733、Codex 702。命名后共有 66 个会话、96 次请求。另取一份副本，只把一个事件和对应桶的模型名改为 `="Sky,65"`，验证 CSV 转义。[公式样本及行定义](./explorer-export.md)
- 浏览、下载与强制色验收的界面提交为 `ac22f9f262f73c553fa96181e23c4e601c059201`。编译嵌入网页的 CLI SHA-256 为 `3ab9aec8bf3e1fe0654fbc03a50deff25d17d054c4adf86c07eaf68f71863fc3`，50 个 HTTP 资产和内联启动监测脚本与检出内容一致。Edge 158.0.4370.45，页面缩放 100%、DPR 1。本地与公开分别在 1440×1100、390×844 和 1920×1080 打开，各测浅色英文、深色中文。12 种组合均能看到 2,201，文档宽度等于视口宽度。提交 `c7f4be5c6f5204bb30127a364e4291ae431c7e07` 将日志焦点轮廓再向行内移动 2px，复验结果见下文。
- 复核后的界面提交为 `08984f759e09bb6f3dd107e3ae630a746fe695a1`，CLI SHA-256 为 `06f97d7b03cd1284c1a5a0d673570b4db1571090a436a367450b10fb975e866d`。本地网页和独立 HTTP 离线三例重新核对了 50 个资源及排行，产品首页和离线 Explorer 均重新截图。产品图 SHA-256 为 `556b52475aada8769f28511e151b954f7247e80c0e186fed9ede45c759bbfef9`。
- Windows 11 上使用真实 Tauri 调试进程、Vite 生产资产和实际 Rust IPC。按窗口句柄确认客户端 1280×800 逻辑像素、1600×1000 物理像素、WebView2 158.0.4370.45、DPR 1.25，页面缩放 100%。`runtime_info` 返回测试目录和 schema 24。小窗口检查使用 720×800。原生安装器、其他操作系统和真实提供方账号不在本轮覆盖内。
- 原生常规主题截图、同步与系统 Save As 使用 `1dcbb9dc8f2d1c8b7adf7298d13152addd20e5e7` 的宿主和前端。之后的强制色改动只涉及 CSS；复验使用同一宿主（SHA-256 `c4ae8afaf9d68881fc703a9a36387742d38ffc801303cf27640f1208d46dafec`）加载 `ac22f9f` 的 Vite 资源，实际返回的 CSS SHA-256 为 `41e31952404b5323f2f5011d36ab783712edf30c1b1761df05ba662887468057`。 最后用 `08984f7` 的前端复核原生 Behavior 标记；宿主实际加载的 HTML、JavaScript 和 CSS 与干净源码重建的产物逐字节相同，CSS SHA-256 为 `192e0b17fb4a673a5c8993c21e73101afe3620012a6e38e6670b20bb4b6c32e3`。

## 浏览、筛选和会话联查

| 操作 | 本地浏览器 | Windows 原生窗口 |
| --- | --- | --- |
| 读概览与趋势 | 首屏显示期间和 2,201 Token。月趋势 2,201，逐日 544、554、550、553。按请求记录估算成本 $0.00。 | 月趋势表 2,201，日表列出输入、缓存读、缓存写、输出和其他。[核对逐日分量](./statistics.md)。首屏桶估算为 $0.01，下方按请求记录为 $0.00。 |
| 键盘改日期 | 390px 用日期弹层选择 4 月 2 日；确认后焦点回到日期框，应用后 1,657 Token；重置恢复 1d、清空日期。 | 直接编辑起始日为 04-02 后 1,657 Token，再把截止日改为 04-03 后 1,104。焦点留在编辑框。#63 另在原生进程重启后验证日期、来源及刷新偏好恢复。[筛选记录](./filters.md) |
| 查看 Explorer | 按来源、总 Token、日粒度，三行排行为 766、733、702；打开明细，12 个来源／日期点和返回值一致。 | 按模型查询同样得到 766、733、702。改为不可用组合可读原因；部分覆盖及空查询有各自状态，恢复查询后原排行返回。 |
| 由热图进入日志 | 两端均限制 Codex，选择 04-02，读到 176 Token、8 次请求，恢复 04-01 至 04-04 后打开第一条会话排行。网页请求带 `session=codex:sky-session-a` 和 `page_size=20`；展开事件 66 后显示 “Raw record was not retained.”。 | 同一键筛出 20 行，按 Enter 展开缺失原文的记录，再收起。下一页用 `codex:fixture:6`、`codex:fixture:3`、`codex:fixture:0` 三条替换第一页。 |
| 清除日志筛选 | 列表追加至 23 行，清除后保留日期及来源并回到 20 条。 | 清除后首行为 `codex:fixture:93`，原范围与来源仍在。[原生会话日志](#capture-3) |

#63 在 23,040 个事件的独立衍生样本上，依次点 7d、30d、all、1d，各做五轮。20 个样本按耗时排序的第 19 项为 **6.9 ms**，通过 ≤100 ms。该指标计至预设呈现选中，不包含后端查询耗时。[全部样本及命令](./range-performance.md)

#64 复核网页 390px 的模型长名表，容器宽 312px、内容宽 448px，可在表内横移，整页保持 390px。桌面 720px 可以在表内读取长模型名。#66 在带一条安全测试 JSON 的副本中实测两端按键展开、收起、游标翻页、外部锁、取消、完成以及写入失败后的诊断。在本次标准副本中，未保留原文的事件显示对应提示。[统计表及热图](./statistics.md) · [同步与日志](./operations.md)

本轮另在真实 Tauri 窗口从同步中心按 Enter。修正前，出现 Running 时焦点已落在文档正文，再按 Enter 无法取消。修正后焦点保留在 Cancel sync 上，第二次 Enter 得到 Cancelled。重新启动同步后主动按 Tab 到首条日志 `opencode:fixture:95`，作业完成时仍聚焦该行，状态显示 Completed 和 96 条已有记录。外部工作锁仍禁用启动操作。

## CSV、公开入口和离线包

| 英文 CSV | 本地下载与 Windows 保存 | 公开聚合下载 |
| --- | --- | --- |
| 命名会话库 | 981 字节，46 个 CRLF，SHA-256 `4d8c45c856048e10c2403f926304522c9175420958296b75c4d171e48ab5d6fd` | 287 字节，SHA-256 `6d98e2f8f768ca7695fd39dcc2942a88e4feec45c29b237c7cf9e431ac5a1748` |
| 特殊模型名副本 | 1,010 字节，47 个 CRLF，SHA-256 `5b09c3c5d3936f0e4e174256373859d1bb30dc82caf152df7ea87eb34ecfe692` | 316 字节，SHA-256 `a7b3ffea2d60eb9b9e82f0bbdc88af8c20731b51cf9e6ba1728cee2f72ec05f1` |

本地导出的六段为 Summary、Daily token usage、Projects、Models、Sources、Highest-usage sessions。公开入口仅有 Summary、Models、Sources；不含项目、日期明细和会话。两份 Windows 文件均由应用所属的系统 Save As 对话框写入，和同一样本的网页下载逐字节相同，每份恰有一个 UTF-8 BOM。两次 Cancel 后目标目录均为空。[公开只读手机视图](#capture-4)

静态导出先核对运行中 API 的健康响应，执行导出后停止进程并确认原端口拒绝连接，再使用另一 loopback 端口托管导出目录。Edge 1440×900、英语、UTC，分别打开三份全新的浏览器上下文。每份均加载 **41 个不同的同源资源，全部 HTTP 200**，含 HTML、`snapshot.json`、脚本、样式和图标；网络记录中的 API、外部请求和页面脚本异常均为 0。导出目录的 50 个资产逐项与提交源码比较，文本统一换行，两个别名映射同一份 SVG。

- 当前快照和旧格式副本均显示已捕获的默认分析、四行排名、15 个序列点。旧格式副本删除了 `hosts` 和 `top_sessions[]` 的 `first_event_at`、`last_event_at`。CLI 按导出主机的本地日期聚合，Windows 东部时区在此样本中跨 03-31 至 04-04 五个日期，交互 UTC 查询则跨四天。
- 三个来源的归因成本依次为 $0.0047646、$0.00280875、$0.002808；排名条实际宽度相对第一行为 100%、58.95%、58.93%。浮点余数 Other 约为 $1.73×10⁻¹⁸，显示为 `<$0.000001`，所绘宽度为零。修复前四条都只有约 2px 且标为 $0.00。小额、实际零和未保存分析有不同读法。[静态 Explorer](#capture-5)
- 再从旧副本删除可选 `explorer` 字段，概览仍显示 2,201，分析显示 “Not captured”，没有金额、排名或序列。三份静态页均禁用重新分析和同步，日志说明仅实时看板可用。

## 复验命令

以下命令在仓库根运行；两个 `serve` 分别占用一个终端，导出在第三个终端运行。将各自的 `LLMUSAGE_HOME` 指向上述合成副本，原生和各服务使用独立的空用户目录、应用配置和来源目录。查看本地或公开 URL 时附加 `/?since=2026-04-01&until=2026-04-04&timezone=UTC`，核对活动期间、数据模式和下载内容。

```powershell
$cli = (cargo build --locked --bin llmusage --message-format=json |
  ForEach-Object { $_ | ConvertFrom-Json } |
  Where-Object { $_.target.name -eq 'llmusage' -and $_.executable }).executable
& $cli serve --no-open --port 37421
& $cli serve --public --no-open --port 37422
& $cli export html --out ./snapshot-site/current
```

先停止以上两个服务，在 `snapshot-site` 下复制 `current` 为 `legacy`、`uncaptured`，按上文分别删减 JSON 字段。运行下列独立静态服务，打开其 URL 下的 `/current/`、`/legacy/`、`/uncaptured/`，以浏览器网络面板检查域名、路径和响应。

```powershell
python -m http.server 37423 --bind 127.0.0.1 --directory ./snapshot-site
```

桌面可在隔离环境运行 `just tdev`。用实际宿主加载同一提交的前端产物，构建命令为 `npm --prefix desktop run build` 和 `cargo build --locked --manifest-path desktop/src-tauri/Cargo.toml`。本轮用 Cargo JSON 消息中的 `compiler-artifact.executable` 定位宿主文件。两端先以键盘完成上表，再检查新用户目录中生成的 CSV；本地及原生样本分别用 `Get-FileHash -Algorithm SHA256` 核对保存结果。

本轮 `node scripts/ci-js.mjs` 的 83 项测试和 `npm --prefix docs run docs:build` 均通过。桌面 IPC 等待期间的键盘回归可在 `desktop` 中运行 `npx --no-install vitest run src/app/shell.test.tsx -t 'keeps the sync action reachable'`；该用例与 TypeScript 类型检查均通过。安装版 design-atlas 0.10.0 的两次扫描可用如下命令复验（`$atlas` 是技能目录）。

```powershell
node "$atlas/scripts/slop_check.mjs" src/web/assets --scope app --design DESIGN.md --json
node "$atlas/scripts/slop_check.mjs" desktop/src src/web/assets/base.css --scope app --design DESIGN.md --json
```

## 样式扫描与动态渲染

网页扫描 4 个静态文件，桌面扫描 35 个文件，含桌面实际导入的共享 `base.css`。两端均 **0 Floor、0 House、6 Reflex**，无自动豁免。扫描器因六条 Reflex 返回 1。网页原有两类分组标签为 10.5px、全大写、有字距；修正后同步分组、出错状态和日志来源均实测为 12px、正常字距，保留源文本大小写。

两次扫描各自报告同一组共享浅色变量。以下六条分别保留来源身份与配套名称/徽标。交互主色和输入、输出的蓝绿数据角色见仓库根目录的 `DESIGN.md`。[设计附录](https://github.com/bahayonghang/llmuasage/issues/61)

| `src/web/assets/base.css` | 提示色 | 具体用途 |
| --- | --- | --- |
| 第 42 行 `--accent-purple` | #7c3aed | OpenCode 来源别名在浅色主题引用此值 |
| 第 47 行 `--source-claude` | #2563eb | Claude 来源标识与名称配对 |
| 第 50 行 `--source-kimi-code` | #ec4899 | Kimi Code 来源身份 |
| 第 51 行 `--source-pi` | #4f46e5 | Pi 来源身份 |
| 第 54 行 `--source-antigravity` | #7c3aed | Antigravity CLI 来源身份，由来源名和徽标区分 |
| 第 55 行 `--source-antigravity_ide` | #4f46e5 | Antigravity IDE 来源身份，保留独立标签 |

#62 在真实网页和原生窗口中对照深浅主题的正文、次要文字、输入/输出及填充按钮文字；本轮复用这一对照方法，并在最终合成底色上读取真实像素。判定阈值为正文及小字 4.5:1、大字与必要边界或焦点 3:1。[双端主题角色及首屏采样](./overview.md)

按线性化 sRGB 相对亮度计算文字与所在背景、描边与相邻表面的对比度。测量文字下的背景时暂时隐藏字形，并在截图前恢复。下表采用常规主题。网页取日期边框、筛选／排行／日志焦点，原生取日期、来源、额度与热图按钮边缘及语言开关焦点。

| 合成区域 | 网页浅色 / 深色 | 原生浅色 / 深色 |
| --- | --- | --- |
| 大字最低 | 12.49 / 13.30 | 11.69 / 12.02 |
| 正文及小字最低 | 4.98 / 5.38；另外注入失败状态的标签为 4.81 / 6.57 | 4.75 / 6.36（14 组角色） |
| 必要控件边缘最低 | 3.13 / 3.28 | 3.08 / 3.28 |
| 键盘焦点 | 筛选 5.13 / 8.17，排行 5.09 / 8.29 | 5.17 / 8.46 |
| 日期热图四级正值与底色的最低比值 | 3.69 / 3.12 | 4.01 / 3.75；图例 3.81 / 3.76 |

日志首行的轮廓曾在某些滚动位置与吸顶表头的分隔线相接。最终 2px 轮廓向行内偏移 4px。在高度 899、900、901、1099、1100、1101px 的窗口检查前两行、双主题，共 24 次。沿两条水平轮廓各取七个位置，同时核对内外底色，测得最低值为浅色 5.055、深色 8.147。

原网页浅色缓存写入色与实际绘图区为 2.02:1，修订后为 4.18:1。原热图较浅一级与活动格底色仅 1.28:1（浅）及 1.15:1（深）。两端复验了有序的四级正值、所选日、悬停／键盘读数和星期／小时明细。含零 Token 的活动与空范围由请求数或无数据说明区分。[零值和空范围用例](./statistics.md)

强制颜色另在系统黑／白画布与已保存深／浅应用主题的四种组合上实测。修正前，HTML 热图色阶、每日图例和排行条与画布同色（1.00:1）。修正后，两端在白底的四级正值依次为 5.74、9.59、15.52、21.00，黑底为 7.37、10.82、15.17、21.00。网页的 SVG 轴文字和排行条达到 21:1，HTML 图例与 SVG 的输入／输出标记一一对应。原生另查长日期格、星期／小时格与所选日期的系统焦点轮廓。[网页深色应用／白色画布](#capture-6) · [原生浅色应用／黑色画布](#capture-7)

在本地网页用 `/?since=2026-04-01&until=2026-05-02&timezone=UTC` 查看 32 天稀疏样本。白／黑系统画布上的 04-05 原先与底色同色（1:1）。最终未聚焦时，实际描边像素与格内画布为 **10.37 / 11.42**，键盘聚焦的系统紫／青轮廓为 **15.13 / 14.37**。提示可读 0 次请求、0 Token。按 Enter 选择当天，概览为 0；再按 Enter 回到 32 格、2,201 Token，焦点回到 04-05。

浏览器时区设为 UTC，以 `/?source=codex&since=2026-03-31&until=2026-05-02&timezone=Asia%2FTokyo` 打开 390×900 中文网页。星期／小时旁显示 Asia/Tokyo，`/api/hour_of_week` 也收到这个时区。1440×900 英文网页移除 `timezone` 后，两处均为浏览器 UTC。两个视口都能完整看到时区、会话名次 1 和 501 Token；三项均为 12px 系统字体，名次和用量使用等宽数字。

原生 1280×800 英文 Behavior 面板中的 Activity、Tools、Optimize、Compare 状态标签从 11px 改为 12px，四项完整显示；复验时检查了 633 个已渲染非空文本节点。网页在概览、分析、日志和运行状态四处检查了趋势图例、来源／模型占比、用量及成本说明、同步计数和模型比较表。可比较的读数采用系统字体的等宽数字。小于 12px 的剩余两类为语言开关 A 字形和项目引用短标记（均 11.5px）；项目引用及 12px 日志行使用等宽字型。

减少透明度或提高对比度时，面板及弹层呈实色；减少动态效果时滚动恢复普通滚动，过渡和动画时长降至 0.00001 秒。临时停用实际样式表的 `@supports (backdrop-filter: blur(20px))` 分支，在手机导航栏和弹层上核对无模糊的实色回退。真实旧版浏览器引擎未另测。

**人工判读。** 首屏的真实读数和可操作范围位于同一视口。1440px 网页把热图和排行放在筛选之后，390px 保持日期／来源可选和本地表格滚动。原生在 1280×800 展示期间和单位。排行区列出两个名称相似的 Codex 会话，读数分别为 501 和 201。打开 501 的行后，23 条目标记录按该会话键读取（门槛 3、8、9、44b、73、DA2、DA5）。来源名称旁保留仓库徽标，图例旁可读数值和单位，日志和项目的长字段可聚焦或在区域内滚动。报告使用实际运行截图，图内数据及排名由合成记录生成（46a、47c、68、76、84、DA7）。没有照片、营销转化或邮件订阅流程（58、80、83、85）。

动态同步分组说明当前任务，失败标签和状态标题分别交代对象及原因。各地重复的日期、计数和金额给出了所选范围、单位或口径（54、63、69、DA1）。Sky 的静态蓝绿底、局部浅色面板和单处概览标题强调沿用产品设计，未见内容区持续动画（6b、29、38iii、65、DA6）。首屏的应用筛选与运行同步分别作用于当前查询与真实作业（70、F4）。对比度与图表轴、明细和最终统计值的对应关系见上表（40、41、DA2）。本轮覆盖指定尺寸和 1920px 宽屏；320–1920px 间每个宽度的按钮断行、全部标题层级和单词孤行未作穷举检查。

## 证据范围

整组复核后的网页提交为 `341663f122a23f5d1316e48d200e0aa815188a00`。冻结 CLI 的 SHA-256 为 `41bf9519349e0dba1ee7f3aef1ef60e0115ddaff9b2970ba8d2808e93a70e7a0`。在 Edge 158 的 1440×1100 浅色网页中，给启动请求返回 HTTP 503，错误徽标、详情标签、诊断正文均为 12px，实际文字对比度分别为 4.98、9.59、4.54。给 Optimize 接口返回一条合成发现后，证据和建议均为 12px、4.91:1。

在美国东部时区导出的四月热图中，所有有活动的小时格均与按 UTC−04:00 独立汇总的 SQLite 桶一致。使用 UTC 浏览器、在 URL 指定 Asia/Tokyo，分别打开当前和旧格式的离线包，两种语言都标明「导出端本地时区」或 “Exporter’s local timezone”。三种快照各有 41 个请求成功，均在独立静态服务内完成。50 个发布资产与冻结源码一致。新增离线时区回归后，`node scripts/ci-js.mjs` 的 84 项测试通过。

真实网页工具栏延迟约 195ms 放行启动请求，连续按三次 Enter 只创建一个作业。焦点留在按钮时，再按 Enter 成功取消；在等待中按 Tab 则焦点留在来源筛选。原生使用 `d298b8f` 的前端、同一 Rust 宿主，1280×800 实窗确认一次注入的轮询错误在下一次真实 Rust 响应后消失，而真实作业失败仍显示 SQLite 原因。[作业状态与键盘复验](./operations.md)

在 `a055ee0` 的冻结 CLI 上暂缓工具栏的启动请求，沿同步按钮焦点环上下边缘各取三处，与内外相邻像素比较。等待期间，浅色主题的最低对比度由 2.454:1 提升至 **4.754:1**，深色由 4.220:1 提升至 **8.921:1**。每种主题各实测两次，连续按三次 Enter 均只启动一个作业；保留焦点可直接按 Enter 取消，主动按 Tab 则焦点留在来源筛选。

具名会话联查、控制台读数、系统保存与取消、离线请求以及表内滚动采用实际应用入口。组件测试覆盖延迟 IPC、连续按键守卫、焦点移走后返回结果、旧查询迟到及空数据分支。HTTP 503、SQLite 写入错误与模拟旧浏览器的 CSS 功能检测是注入条件。

#67 的新鲜合成缓存提供 Codex 五小时窗口 67%（2026-12-01 18:00 UTC）、每周 41%（41/100 credits，2026-12-02 06:00 UTC）、附加窗口 0 credits（无重置时间）。真实原生窗口分别在深色中文和浅色英文中验证隐藏邮箱→显示→再隐藏，正文和可访问性树均符合选择。显式绕过缓存、网络失败与部分提供方可用的条件采用测试端点及 IPC／组件测试。[额度读数、网络注入与原生截图](./quota.md)

最终集成提交的 `just ci` 结果、提交 SHA 和两项独立代码复核记录见 [#68 验收评论](https://github.com/bahayonghang/llmuasage/issues/68)。

## 截图

<details id="capture-1" open>
<summary>1440×1100 产品截图</summary>

![1440×1100 产品截图](../../public/screenshots/web-dashboard-overview.png)

</details>

<details id="capture-2" open>
<summary>Windows 原生窗口</summary>

![Windows 原生窗口](./screens/acceptance-native-frame.webp)

</details>

<details id="capture-3" open>
<summary>原生会话日志</summary>

![原生会话日志](./screens/acceptance-native-logs.webp)

</details>

<details id="capture-4" open>
<summary>公开只读手机视图</summary>

![公开只读手机视图](./screens/acceptance-public-phone.webp)

</details>

<details id="capture-5" open>
<summary>静态 Explorer</summary>

![静态 Explorer](./screens/acceptance-static-explorer.webp)

</details>

<details id="capture-6" open>
<summary>网页深色应用／白色画布</summary>

![网页深色应用／白色画布](./screens/acceptance-web-forced.webp)

</details>

<details id="capture-7" open>
<summary>原生浅色应用／黑色画布</summary>

![原生浅色应用／黑色画布](./screens/acceptance-native-forced.webp)

</details>
