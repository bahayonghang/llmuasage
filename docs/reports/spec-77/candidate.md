# #95 Windows 11 核心功能验收

下文区分 #95 候选、#96 首次切换和[评审修复后的交付包](#reviewed-build)。重放历史结果时，驱动和程序要使用对应的修订；旧记录不作为新程序的运行结果。

本次只判定[维护者确认的范围](./native-window.md)。候选为集成修订 `e6cec78f34aeca5bd6f943308df83bb674fccd6b`，其中客户端源码 `4e90d8843262ca2f4a9955039cc921896528587f`。构建工具、两份锁、版本、图标和回退包摘要见[包内兼容性记录](./package.md)。本次只认该记录中 SHA-256 为 `62a7aba2659500f7cb08a5f848913436356ef2578bbdf9a216745c9077dc1922` 的安装包。旧版回退必须使用该记录中 `9ff6beb3…` 的实际旧安装包，不能用另一份同版本程序替代。

## 重放

使用 Windows 11 x64、125% 缩放、Python 3.14 和[包内测试环境](./package.md)。从仓库根目录复用该文的 `$setup`、`$sha`、`$payload`、`$workload`、`$lab` 和 `@inputs`。`$cli` 为旧版 CLI，校验补价；`$current` 为 #93 新版 Release CLI，模拟竞争写入。各输出目录必须全新。驱动不会执行安装器。

```powershell
$current = "$lab/release-pair93/release/llmusage.exe"
python -B scripts/spec-77/terminal.py --old $cli --new $current --db "$workload/edge/llmusage.db" --out "$lab/terminal-repeat.json"
if ($LASTEXITCODE) { throw 'Terminal comparison failed' }
python -B scripts/spec-77/payload_window.py @inputs --cli $cli --out "$lab/payload-repeat"
if ($LASTEXITCODE) { throw 'Client round trip failed' }
python -B scripts/spec-77/core_window.py --setup $setup --sha256 $sha --payload-sha256 $payload --db "$workload/edge/llmusage.db" --cli $current --out "$lab/core-repeat"
if ($LASTEXITCODE) { throw 'Core acceptance failed' }
```

先验证安装包，提取 `llmusage-desktop.exe` 并验证内容，仅改文件名以复用 Release 窗口驱动。各场景在独立桌面运行，以不同临时运行根和空凭据目录启动进程，不接管个人窗口。入口是包内 GPUI 程序而非测试构建。每次先校验 96 条边界库再做 SQLite 在线备份。争锁与中断恢复场景丢弃测试副本，从空库导入。性能数据仅限明确列出的测量，不能把 UIA 步骤耗时当作前台帧时间。

## 实测判定

**当前 Windows 11 核心范围通过。** `native/core.zip`（SHA-256 `4351ec77a493fbea223718add93b49e667093a5d98617d06fa8e9e1931b0af50`）保留 91 个文件，包括失败记录、原始 UIA、截图、导出及 `terminal.json`。解压后按场景读取 `receipt.json`。`95-core1` 前 12 项通过，`95-core7` 以 `--scenario quota` 在相同程序、数据库与 CLI 摘要下通过剩余一项。共 251 步、42 张成功场景截图，18 个另存为对话框，中英各两份 CSV 长度和摘要与浏览器相同。持续写入期间已提交文件从 1,388 增至 1,926，20 次操作的反馈和内容 p95 分别为 35.649、50.273 ms；取消时 2,482 条、关窗时 2,521 条，重开后共 5,600 条、72,800 Token。

首轮额度记录停在返回总览，未捕获原因。`95-core2` 的 PowerShell 进程读取超时；改用一次启动的观察器。`95-core3` 至 `95-core6` 在切换页面或数据时读到不完整帧，最后一次确认缓存元素缺失有效进程号。现在整帧丢弃并在原时限内重新查树，遇到真实不同 PID 仍失败。`95-core7` 丢弃 5 帧后 21 步通过。未放宽金额、邮箱遮罩、缓存、键盘或刷新断言。终端驱动初次附加控制台及向继承句柄写入失败；改为等待专属控制台创建、显式访问 `CONIN$` 和 `CONOUT$` 后新旧均通过。错误的安装包摘要在提取前被拒绝。

## 用户故事与证据入口

| 故事 | 场景与可观察结果 |
| --- | --- |
| 01、02 | `payload`：旧端自定义范围和偏好 → 原生端同步新增 32,768 条 → 直接重开旧端读出 55,808 条、954,224 Token 及新偏好。不恢复备份；保留高版本库与损坏偏好。 |
| 03 | `payload` 的第二实例退出且原窗口恢复；[首屏观察](./native-window.md)未发现看板监听、WebView2 或驻留子进程。 |
| 04、05 | `insights` 等场景的双语、浅深色、窄窗截图及 UIA、键盘操作。早期首屏 125% 和 150% 证据、失败记录与焦点限制见首屏观察，不外推为所有系统设置通过。 |
| 06、07 | `insights`、`scope`：3,028 Token、63 个会话，纽约 25 小时日期中重复的 01:00 分别为 130 与 17 Token，区分缺口与零。精确偏移与半开边界另见[独立对账](./hotspots/README.md)。 |
| 08、09 | `scope`、`insights`、`records`：组合筛选、快速切换、手动和定时刷新、外部改写与还原、局部重试，按结果而非请求次数判定。 |
| 10 | `records`、`drill`：趋势、排行、日历下钻，核对匹配行、详情和撤销后范围。 |
| 11、12 | `sessions`、`recent`：活动分布、排行切换、成员记录，最近会话分页、返回、变更提示与重载。 |
| 13、14 | `behavior`、`usage`：行为分类、工具与样本限制；切换归因维度、指标、粒度和工具条件，核对明细与合计。 |
| 15 | `status_report`、`status`、`status_lock`：完整分布和诊断、另一进程持锁，取消等待不终止写入者；真实写入中切换、取消、继续、关窗、重开后无重漏。 |
| 16 | `quota`：空账号目录，检查进入页面前后的行为、失败提示和脱敏。服务商混合结果与缓存使用受控端点，不登录个人账号。 |
| 17 | `export`：三页 Windows 系统另存为、取消、写入失败与重试、临时钻取和全局范围；用 [Web 下载摘要](./native/export/web.json)独立比较中英各两份导出。 |
| 18 | `terminal`：新旧 Release `dash` 在独立 Windows 控制台实际显示 `$0.38`、`gpt-5`、`33.3%`、`66.7%`，按 `q` 退出码均为 0。另见[跨端检查](./rust-dependencies.md)、[浏览器记录](./js-dependencies.md)与同一合成库的旧新 CLI 交替导出。公开视图拒绝 25 个私有请求，离线三页不访问 API；不将早期浏览器记录计为原生复验。 |
| 19 | `status` 的持续写入反馈，另见[预先冻结的排行榜热点](./hotspots/README.md)。20 对主负载排行 p95 从 121.20 降至 96.28 ms；28 项保护检查通过。230,400 条压力库对账一致，但 30 天摘要和记录两项变慢，不能推断所有路径都提速。 |
| 20、21 | [核心库](./rust-dependencies.md)、[原生依赖](./native-window.md)、[文档工具及审计例外](./js-dependencies.md)，共享库真实 SQLite、业务与架构测试；桌面争锁、取消和跨版本读写按最终数据核对。 |

**未验证：** Windows 10、真实安装/升级/降级/卸载及注册、全部缩放与系统辅助设置组合、前台焦点、Mica、空闲 60 秒呈现、启动与稳定内存的完整同机配对。不以解包运行或旧端结果替代这些检查。

## #96 默认入口复核 {#default-build}

`just desktop-build` 调用锁定的原生 Release 构建和 `scripts/spec-77/package.py`。`just tinstall` 另加 `--install`，等待本次实际产物返回退出码；只用 `just --dry-run tinstall` 核对，未运行安装程序。两条路径均不从输出目录挑选历史文件。保留原产品身份，版本来自根清单，并与原生清单核对。未签名包的确认提示和文件描述不再标为候选。

| #96 首次切换 2.2.0（已被下方交付包取代） | SHA-256 |
| --- | --- |
| 原生 Release 程序 | `477fbd4fe1196966f49f2780a6963aec50d4eab0b46e9fa3f84181b5c84fcaa7` |
| `llmusage_2.2.0_x64-native.exe`（8,221,378 字节） | `76893afcbda16772f8d49fbe31ceda5482272186ba6457b1a1f316bbbe2f78f0` |
| 包内 `llmusage-desktop.exe` | `0439fbb92b667937b74c70acb2ab03751ebb30838cab81bbac990916ed9cdd07` |
| `desktop/native/packaging/icon.ico` | `5bc676ffc271317b14fcc092964753cdde70645b52b2125a57ebdb6ea4df5738` |

`package_test.py` 独立打包得到相同结果。解包核对六幅图标、版本、发布者、GUI 子系统和程序段，安装包内只有主程序、卸载器及 NSIS 临时插件。把上方重放命令的候选文件和两个摘要换成本节值，保留原旧包和旧 CLI。最终程序哈希不同，重跑全部 13 个窗口场景：251 步、42 张截图，18 次系统另存为，四份 CSV 摘要不变。持续写入时 20 次反馈 p95 37.798 ms，正确内容 p95 118.68 ms，后者不计作反馈。Design Atlas 严格检查 6 对颜色通过；另从实际窗口截图检查语义色。未把 Mica 属性当作前台合成证据。

旧客户端第一次已显示新增后的 954,224 Token、英文和深色，但关窗后旧进程树未在时限内退出，判为失败。停止并发窗口操作，保持相同摘要和退出断言完整重跑，13 步、5 次库检查均通过，包括重开和唤回、回读偏好、较新库及损坏偏好不写入。不能据此确定首次超时原因。

`native/final.zip`（SHA-256 `83a43a8e87b94b1b7e53c09e462205a442a59ae865a0e7657de4f7204256918f`）保留最终原始记录：`96-core1` 为完整单次 13 场景，`96-payload1`、`96-payload2` 为失败与通过的两次往返，`96-terminal.json` 为 `dash`，`96-browser2` 为双语文档和三种浏览器模式。后两项用这次 `just ci` 生成的 CLI，仅核功能。第一次预览指向非默认构建目录，服务没有启动，连接被拒；改为预览正常构建的默认目录后，双语路由无错误，本地三页导出与上述摘要一致，公开模式拒绝 25 个私有入口，离线三页通过。

### 首轮修复包（非交付包）

源码 `dbc90864ad85642e6bdbbda1fbb528da58e63ece`。在同一台 Windows 11 x64、125% 缩放、隔离桌面执行 `just desktop-check`（格式、Clippy、98 项测试）和 `just desktop-build`。NSIS 3.11 未签名。`package_test.py` 另行打包，逐字节摘要一致，图标未变。

| 2.2.0 | SHA-256 |
| --- | --- |
| Release 程序 | `47b2af604baeb911772583d9ce980a3d0506e843f3af185a82b293f4bf54b7ae` |
| `llmusage_2.2.0_x64-native.exe`（8,218,744 字节） | `02b52f8450268472641e40c7fbc1e8852cad17f34d85cb2d1651bc28f19ddc7a` |
| 包内 `llmusage-desktop.exe` | `5512870a09283025745983497b8b65d9649ffe5191e060c9f94114e703cf2410` |

复用上方重放命令，将安装包、安装包摘要和包内程序摘要换为本表值。`native/reviewed.zip`（SHA-256 `1f020de8196c15d0251e2cbc1b108685cc64230128bcca96209ec64a5cf7abbb`）保留 79 个脱敏文件。

- `96-core2`：七页 13 个场景、256 步、42 张截图。新增在第二页进入成员后从外部写入，返回时拒绝旧游标，能从首页恢复。未变更时仍回到原页和原行。18 次系统另存为，四份 CSV 与前次及浏览器摘要一致。
- `status`：持续同步中切换范围时已提交数从 1,143 增至 1,817，20 次操作反馈 p95 为 37.571 ms，正确内容 p95 为 52.361 ms。取消时 2,410 条，关窗时 2,415 条，恢复到 5,600 条、72,800 Token。
- `96-payload3`：旧端与新端往返 13 步、5 次数据库核对通过。新增 32,768 条、425,984 Token 后，旧程序直接读到 55,808 条、954,224 Token。使用同一旧包 `9ff6beb3…`，未运行安装程序。
- `96-terminal-r.json` 和 `96-browser3`：当前 CLI 用 `cargo build --locked --all-features --bin llmusage` 构建，仅核对功能。新旧 `dash` 实际显示一致并正常退出；双语文档、三页导出、25 个私有入口拒绝访问和离线三页通过。
- 另以真实 SQLite 核对项目更名后的排行及趋势。原实现将同键两条已计价记录拆成两名；修复后 2 和 1 合计为 3，同名异键的 0.5 进入其他。回环端点覆盖多凭据重试超时与其他服务商成功结果并存。未将这些功能用例外推到未测环境或前台性能。

### 第二轮修复包（非交付包）

本轮源码 `d579bc0739f2703ff3fafa341be0f90c9acb01ef`，同一 Windows 11 x64、125% 隔离环境。`just desktop-check` 通过格式、Clippy 和 104 项原生测试。`just desktop-build` 与独立 `package_test.py` 的 Release 2.2.0 产物一致。沿用上述图标和未签名 NSIS 3.11。重放时，使用本表的安装包及两个对应摘要，旧包不变。

| 交付文件 | SHA-256 |
| --- | --- |
| Release 程序 | `46a5e8490ed8923a4e3b031848dbd7cbd8d5d01922498f817935fb03b1fe2bb5` |
| `llmusage_2.2.0_x64-native.exe`（8,263,735 字节） | `31123c47b9035440f114aec44e31d19ba7fc0e41c811cfe7b8b2c24807887e52` |
| 包内 `llmusage-desktop.exe` | `907d6fb215e3ffcdc22b319083a772ee9d81f42e967d525c5b72b1537d51464c` |
| `native/delivery.zip`（82 个脱敏文件） | `8c6755e827bdd9a294b7b433d4ffb5b91a554048880fba1b407aa301cafd3e6f` |

- `96-core3`：13 个场景、256 步、42 张截图、18 次系统另存为，四份导出校验不变。非空同步中 20 次交互反馈 p95 29.662 ms、内容 p95 29.877 ms。切换期间已提交 1,269 → 1,881 条，取消时 2,434 条，关窗时 2,513 条，重开最终 5,600 条、72,800 Token。
- `96-payload4`：切回旧客户端时 UIA 拒绝不在进程名单中的元素，原因未确定，未采信此次回读。相同程序和所有权断言下，`96-payload5` 完整重跑 13 步、5 次库检查通过。仍为新增 32,768 条、425,984 Token，旧端直接读出 55,808 条、954,224 Token 和偏好。两次均保留，不执行安装。
- `96-terminal-c.json`、`96-browser4`：用本轮 CLI 复核新旧终端显示和正常退出、双语页面、本地导出、公开限制与离线读取。此处仍只比较功能。
- 真实 SQLite 回归覆盖同名模型 `__other__` 与合成其他项的独立价格覆盖、首次会话读取的版本竞争及失败后的恢复。两个后台查询占满时，前台仍能取数。双色调色板测试覆盖图形与选中标记，并非实机切换系统主题的证据。

### 跨端趋势复验包（非交付包）

源码 `fae1670118032ff1a788c727adca1c13cd699dda`。Windows 11 Pro x64 10.0.26300、125% 隔离桌面。`just desktop-check` 通过格式、Clippy 和 104 项测试；`node scripts/ci-js.mjs` 通过 95 项。`just desktop-build` 与独立 `package_test.py` 得到相同的未签名 NSIS 3.11 包。重放时替换上文命令中的安装包及摘要，旧包和图标不变。

| 交付文件 | SHA-256 |
| --- | --- |
| Release 程序 | `c1cf1309d5b74ff8ec1cecb5474729b29a9f6c36cc112c03422e809c35a679d1` |
| `llmusage_2.2.0_x64-native.exe`（8,259,630 字节） | `1213da5f96b6ee1209ea7dd2349f9c2db175b5dc7563437a7212d8683beb31e4` |
| 包内 `llmusage-desktop.exe` | `7b137ea747e060b450227303c2c1435b2a50272bc908f94f0e6b2b130ca3b2e2` |
| `native/verified.zip`（81 个脱敏文件） | `bae2cd09bc1269f2533c0a80f65b8a66fc6881d3fd51dd9f8147d0f6d5289317` |

- `96-core4`：七页 13 个场景、256 步、42 张截图、18 次系统另存为，四份 CSV 与前次一致。同步中 20 次操作反馈和内容 p95 分别为 38.970、52.615 ms。切换时已提交数从 846 增至 1,426，取消时 1,937，关窗时 1,965，恢复到 5,600 条、72,800 Token。另用真实 SQLite 验证会话首次读取失败后刷新会重读，成功后才校验版本。
- `96-payload6`：13 步、5 次库检查通过。新端新增 32,768 条、425,984 Token 后，旧端直接读到 55,808 条、954,224 Token 和原偏好，没有恢复备份。只运行包内程序，未验证系统安装、卸载、前台激活或其他系统。
- `96-terminal-d.json`、`96-browser5`：新旧终端显示和退出码一致。双语文档、本地三页 CSV、公开模式拒绝 25 个私有请求、离线三页通过。
- `96-chart`：复制边界库，把 `usage_event`、`usage_bucket_30m` 中的 `ties` 模型改名为 `__other__`。Edge 选择全部时间、UTC、模型、调用数、按日、前 1 项并合并其他项。真实模型和合成项分别显示两条曲线；逐日峰值 79 和 13，与按 UTC 日期独立汇总的结果一致。其他项跨两天共 17 次，不是单日峰值。

### 评审修复后的交付包 {#reviewed-build}

源码 `02d6a9c176a2238a282fd26f903ab805b456afbb`。本轮只改原生会话的刷新和对应窗口验收。`just desktop-check` 格式、Clippy 和 105 项测试通过。`just desktop-build` 与 `package_test.py` 独立打包结果相同。按上文步骤重放，改用以下未签名包及对应摘要。

| 交付文件 | SHA-256 |
| --- | --- |
| Release 程序 | `32f40eb72960224cc728009557349888940d6c6c60df39e9009a36868f6779fa` |
| `llmusage_2.2.0_x64-native.exe`（8,260,131 字节） | `49bcbcaec36f0b2f8e27621c0f5e940dc3a5379fc793af5799dd64af71a1a4ff` |
| 包内 `llmusage-desktop.exe` | `9e8dfcef1be49c5ceecf7d1bebec94ea1742a78932e97ab4fe9a49b1b0b48c92` |
| `native/sync-recovery.zip`（87 个脱敏文件） | `d61c94753b5939787286bab43726cd4b67af7ab67b8873cb489ce3ce374b4245` |

- `96-core7`：同一 Windows 11 x64、125% 隔离桌面，七页 13 个场景、258 步、43 张截图、18 次系统另存为，四份 CSV 摘要不变。同步中 20 次反馈和内容 p95 分别为 36.873、38.430 ms。切换时已提交 942 → 1,540 条，取消时 2,046 条，关窗时 2,053 条。
- 续传至 2,057 条时确认仍持有工作锁，切到会话。UIA 先读到选中的会话页、“取消”和“重新读取会话”，未点击重读。同步结束后自动显示 1 个会话、72,800 Token、5,600 条未计价记录，总览和 SQLite 一致。最近会话的失效游标仍需主动重开。
- `96-core5` 在工作锁建立前取样，`96-core6` 在活动过期时等待已被提示替换的内层标签。两次驱动失败均保留，不计入成功样本。改为等首个新提交后核验写锁，按导航选中态确认页面，最终仍要求活动标签、精确总数和价格覆盖。
- `96-payload7`：新旧包往返 13 步、5 次库检查通过。新增 32,768 条、425,984 Token 后，旧端直接读到 55,808 条、954,224 Token 和偏好，没有恢复备份。终端、浏览器代码未变，沿用上节同一 CLI 的记录。未实测系统安装、卸载、前台激活或其他系统。

### 截止快照与覆盖移交

依赖截止 `2026-12-27T08:26:09Z`，基准 `1f0dfe753a006e40626b34a974e43c29b3b10538`。`final-dependencies.json` 记录按 LF 计算的锁摘要、实际 Windows 图中的不同包名数和最终直接依赖。与 #81 相比，原生端增加已由核心使用的 Tokio 1.55.0。两份 Rust 锁的所有 423 / 801 个注册表包分别核对稀疏索引中的发布时间、未撤回、无预发布及校验和；两套直接依赖 35 / 13 个均为截止上限。两个工具链 `cargo update --offline --dry-run` 均报告 0 个包更新。`cargo metadata --locked --all-features --format-version 1 --filter-platform x86_64-pc-windows-msvc` 确认根库不带 GPUI，原生 Windows 图有 GPUI、D3D11 与 AccessKit，无 Tauri、Wry 或 WebView2。锁内跨平台 `notify-rust` 的 `tauri-winrt-notification` 不在该 Windows 图中。保留的 npm 包为文档锁中的 173 项，在本机安装 126 项；只接受 [#80 限定的开发服务器风险](./js-dependencies.md)。打包用 Python 标准库和外部 NSIS 3.11，7-Zip 仅用于检查，无新增 Rust 或 npm 打包库。

迁移时在原生业务测试中保留春季夏令时跳变、回滚不污染记录页、Antigravity 三来源分离、额度提供商全部失败及缓存读回。其余可观察行为由上表窗口和共享库验证，不保留只检查旧桥接或 React 组件的断言。`just desktop-check` 格式、Clippy、90 项测试通过。隔离副本执行 `just version-sync`：拒绝非法版本，空注册表失败后还原，2.2.0 → 2.2.1 → 2.2.0 后十个文件逐字节一致。此显式操作不升级注册表依赖。
