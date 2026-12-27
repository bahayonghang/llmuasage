# Windows Release 对照的重放方法

[第 78 号任务](https://github.com/bahayonghang/llmuasage/issues/78) 的旧版固定为 `1f0dfe753a006e40626b34a974e43c29b3b10538`，项目依赖截止时刻为 `2026-12-27T08:26:09Z`。按[维护者对 #77 的验收范围变更](../native-window.md)，本票接受当前 Windows 11 上的 Release 基线，已在[共享入口对照](../hotspots/README.md)冻结活跃分钟排行。原协议保留供复验；未测的安装、前台与同步数据不作性能结论。第 69 号任务的调试宿主耗时不参与判定。

在 Windows 11 x64 10.0.26300 上先用锁定的旧版 Release CLI 各跑了一轮回环查询。边界库的六组选择和逐页事件键、主库和压力库的摘要、交互查询、记录、活跃分钟排行与最近两页均通过对账。仓库中本页同级的 `edge-probe/`、`main-probe/` 和 `stress-probe/` 各有一份 `rounds.jsonl` 原始记录和一份 `run.json` 程序、脚本和输入摘要。采集后整理了驱动的导入顺序和字典写法。这三个单样本不计入下方统计。单版采样不代替 #93 和 #95 的最终配对。

## Win11 旧版回环查询

机器标签 `local-win11`，Python 3.14.7、psutil 7.2.2。主负载、压力负载依次按下文 `query` 命令各跑 20 轮，每轮独立副本，全部通过对账。用 `compare.py` 分别读取同级 `main-20/`、`stress-20/` 下的原始记录。下表为第 19 个顺序统计量，单位 ms，不合并两种负载。

| 负载 | 7 天交互 | 30 天交互 | 全部交互 | 全历史摘要 | 记录 | 活跃分钟排行 | 最近第一页 | 最近第二页 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 主负载 | 37.17 | 143.42 | 164.85 | 133.16 | 22.15 | 410.72 | 161.28 | 145.10 |
| 压力负载 | 125.86 | 424.79 | 291.20 | 535.11 | 38.04 | 1,837.42 | 707.66 | 614.04 |

主负载最大未压缩响应为 17,691 字节。排行 p95 **超过 400 ms**，其 `Server-Timing` 中 `sessions-query` 的 p95 为 410.10 ms。压力查询进程树采样峰值 103,624,704 字节，和桌面稳定内存无关。压力采集期间另有一次依赖安全审计，未并发编译。这些记录只描述本机旧版，不作为候选门槛通过的证据。

## 已构建的 Windows 11 旧版

在上述修订使用 Rust 1.97.0（`2d8144b7880597b6e6d3dfd63a9a9efae3f533d3`）、Visual Studio 18.13.12514.329、NSIS 3.13、Node 26.7.0、npm 12.2.3、Tauri CLI 2.11.4 和 Vite 7.3.6。先执行 `npm ci --prefix desktop`，再执行 `npm --prefix desktop run tauri -- build --ci --no-sign --bundles nsis -- --locked`。CLI 和数据生成器按下文的 Cargo 命令构建。`win11-build.json` 列出三个锁文件、生产资源、CLI、桌面程序和未签名 x64 安装包的 SHA-256。生成器 SHA-256 为 `2990b5259bdea002480228cda006029fef26b578829ea7dc2d7f35f5592a5a4b`。构建机使用 Core Ultra 9 275HX 和平衡电源模式，没有在这台主机上安装或运行桌面程序，不能据此认定渲染设备或安装行为。

[共享 Rust 入口测量](../hotspots/README.md) 单独记录打开连接和取得结果的时间，不与下述 HTTP 或画面耗时混用。

## 外部保留的第二次构建

首次构建的托管 `target` 链接后来找不到产物。上述摘要和原始样本保持不变。用相同产品源码、工具链和锁文件，把 `CARGO_TARGET_DIR` 指向托管缓存之外的独立目录，分别重新构建桌面和 CLI。四份前端资源与首次构建逐字节相同，可执行文件的 SHA-256 不同。没有把重建产物当成首次测量用过的文件。

| 重建文件 | SHA-256 |
| --- | --- |
| `llmusage_2.2.0_x64-setup.exe` | `9ff6beb3ce33fc43ad087e8765f8267859b9f878541614e8d4c95824d8daceab` |
| `llmusage-desktop.exe` | `9059234540ad10d5909065497af4434dabf4cd54c9e5f67668898af74260a6b1` |
| `llmusage.exe` | `c91c983780ad0db813e1efc57fbd83165c7249662df66483a1d41e243ba67a47` |
| `spec77_hotspots.exe` | `b6d7f8e18c6a2ae6d8dc6ac56104360d3b8c2b3f1275daa91a9869b9f46bf941` |

本次 CLI 与测量程序一同执行 `cargo build --locked --release --bin llmusage --example spec77_hotspots`。停止其他构建后，按同一封存输入和命令重新运行 `edge-rebuild/` 一轮、`main-rebuild/` 和 `stress-rebuild/` 各 20 轮，均通过对账。主负载 HTTP 排行 p95 为 154.68 ms，服务端 153.85 ms，最大未压缩响应 17,691 字节。压力排行 p95 为 1,163.73 ms，进程树采样峰值 103,194,624 字节。另见 `../hotspots/rebuild-rust-20.jsonl`，直接 Rust 入口摘要、排行、最近第二页 p95 分别为 42.80、137.35、53.58 ms。两次都是旧版，不能比较为优化收益。两组数据不混用，也不以第二次结果抹去首次的 400 ms 超限。

边界库另用保留的旧版执行 `python -B $r query edge @common --rounds 20 --output "$lab/edge-20"`。`edge-20/` 的 20 轮均通过全量、纽约夏令时回拨、滚动窗口、半开边界、计价零值和未定价六组对账。全量 p95 为 29.82 ms，其他五组均低于 5 ms。报价为零的记录保留 `0.0`，未定价组保留 `null`。这些小库结果不计入主负载性能门槛。

## 冻结输入

[生成器和工作负载校验记录](workload.json) 来自 Windows 11 x64、Python 3.14.7、SQLite 3.50.4 上的旧版 Release 示例。三份合成库的事件及桶合计已核对。按独立 SQL 排序，主库和压力库的活跃分钟首位均为 `claude:range-0-1`，320 Token、15 分钟。最近首位均为 `opencode:range-59-23`，400 Token。前 20 条事件键、排行前十和最近前两页均与独立预期相符。同步输入实含 32,768 个不同请求，复制后的初始库与主库逐字节一致，两个回环响应与缓存正文一致。这些是输入检查，不代表应用已执行同步。

在旧版独立检出中构建 CLI 和样本生成器。桌面按同一修订的 `desktop/package-lock.json` 执行 `npm ci --prefix desktop`，从仓库根运行 `desktop\node_modules\.bin\tauri.cmd build --ci --no-sign --bundles nsis -- --locked`，保留安装包及生产资源。两台机器分别记录操作系统版本和体系结构、CPU、内存、显卡与驱动、渲染设备、电源模式、缩放、屏幕刷新率、WebView2、Edge、编译器、SDK、NSIS、Node、npm、Python、SQLite、psutil 和 Pillow 版本。保存两份 Cargo 锁、桌面 npm 锁、前端产物清单、程序和安装包的 SHA-256。锁文件有变化就停止。不要用会执行安装的 `just tinstall` 代替构建。

以下 PowerShell 从含 `scripts/spec-77` 的仓库根运行。`$old` 指向上述独立检出。驱动在 Windows x64 上运行，需 Python 3.11 以上、psutil 7 和 Pillow。`$lab`、`$machine`、`$hostOld`、`$browser` 分别取包外目录、匿名机器标签、已安装旧版的绝对路径和 Edge 绝对路径。每次采集用新的输出目录。

```powershell
cargo build --manifest-path "$old/Cargo.toml" --release --locked --bin llmusage
cargo build --manifest-path "$old/Cargo.toml" --release --locked --features testing --example docs_dashboard_serve
$cli = "$old/target/release/llmusage.exe"
$d = "$lab/workload"
$r = 'scripts/spec-77/replay.py'
python -B scripts/spec-77/workload.py "$old/target/release/examples/docs_dashboard_serve.exe" $d
python -B -m unittest discover -s scripts/spec-77 -p test_replay.py
$common = @('--old', $cli, '--workload', $d, '--machine', $machine)
python -B $r query edge @common --rounds 1 --output "$lab/check-edge"
python -B $r query main @common --rounds 1 --output "$lab/check-main"
python -B $r query stress @common --rounds 1 --output "$lab/check-stress"
```

生成器只启动 `docs_dashboard_serve --rows 96 --port 0 --timeout-secs 10`，从本次临时目录做 SQLite 在线备份。`tests/fixtures/spec-63-ranges.py` 扩展日期，`tests/fixtures/spec-69-accounting.py` 另生成边界库和逐事件标注。不要把个人数据库传给驱动。生成一次后，封存同一个 `$d` 目录，每次校验 `manifest.json` 与文件哈希。重新生成时数据库内部身份和时间可能不同，不得把重建库混进同一对照。大文件和未脱敏的截图留在实验环境。

| 副本 | 独立核对依据 | 应得结果 |
| --- | --- | --- |
| `edge` | 创建时标注的会话、原始事件键和左右边界 | 96 条，63 个规范会话，3,028 Token。3 条有价格，已知费用 0.375 USD |
| `main` | [第 69 号任务的 SQL 期望](../../spec-69/baseline-receipt/fixture.json)，另核对全部通道、首批记录及有序会话 | 23,040 条，1,440 个半小时桶，1,440 个会话。7 天、30 天、全部为 61,728、264,160、528,240 Token。事件均未定价，摘要费用为 `null` |
| `stress` | 每小时复制为 10 个独立会话，每会话 16 个连续分钟，事件键唯一，桶合计同步放大 | 230,400 条，14,400 个会话，前三个范围依次为 617,280、2,641,600、5,282,400 Token |

主负载报告时刻为 `2026-12-03T12:00:00Z`。今天、连续 24 小时、旧 `1d` 分别为 8,848、8,896、17,648 Token。边界库另按纽约秋季回拨日核对 92 条、3,014 Token。连续窗口以 `2026-11-02T01:07:13-05:00` 截止，含左端、不含右端，91 条、2,887 Token，其中 `bounds` 只含 2 和 4 两条用量。`sonnet` 的费用为已计价零值，`ties` 没有已知价格。翻完每个范围的所有记录，核对每个事件键及其顺序。

## 先验旧版安装与操作

下列带 `--isolated-guest` 的命令只允许在获准的离线、无个人资料、无系统凭据的专用 Windows 客户机中运行。环境变量隔离不能替代空账户、网络边界与系统快照。禁用外网，保留回环网络，不连接真实提供方。每组采集从上述 UTC 参考时刻开始，关闭自动校时，不改宿主机时钟。桌面只计时不随当天秒数改变的日历范围，HTTP 固定传入 `as_of`。关闭其他实例，固定同一显示器和电源模式，禁止其他窗口或通知遮挡。

分别用旧版未签名 NSIS 在隔离系统安装，记录安装前后应用名、安装位置、卸载项、版本、快捷方式和实际可执行文件哈希。旧配置声明 `llmusage`、`2.2.0`、`com.bahayonghang.llmusage`。这是预期身份，不能替代安装观察。

```powershell
python -B scripts/spec-77/installed.py --isolated-guest --host $hostOld --workload $d --output "$lab/installed-old"
```

在前台按总览、用量记录、会话、行为分析、用量分析、运行状态、额度的顺序操作。核对 UI Automation 的名称、角色、焦点、值和选中项，分别保存树。每页核对后按 F9 截取客户区。额度只在最后一次主动进入，检查空凭据和离线失败表现。前三页用英语、全部日期、UTC，通过系统另存为在输出目录分别保存 `overview.csv`、`records.csv`、`sessions.csv`。导出应为同一份六段文件，955 字节、单个 UTF-8 BOM、47 个 CRLF、末尾不换行。沿用[第 76 号任务的导出核对](../../spec-69/76-compatibility.md)，与早期参考文件的唯一区别是第 3 行会话数从 66 改成 63。驱动逐字节比较，包括带公式前缀的模型名。

驱动最小化原窗口，再启动同一个程序，检查新进程退出和原窗口回到前台。切到中文、浅色后按 F9，等待关闭重启，确认语言和主题仍一致再按 F9。保留 `observations.json` 和裁掉本机路径的截图。脚本不代替人工检查页面内容、UI Automation 或注册表。

## 采集冷进程和热导航

先在每台机器、每个版本、每种负载各自校准。校准截图只作图像匹配依据，不能作性能样本。用 1280 × 800 逻辑像素的桌面客户区，固定 100% 缩放、深色英语、UTC、关闭刷新。Web 固定同一 Edge 版本和客户区。若要改浏览器外框尺寸，校准时传 `--outer-size 1440,900`。新旧客户区物理像素和 DPI 不同则拒绝配对。

```powershell
$native = @('--isolated-guest', '--old-host', $hostOld, '--old-layout', "$lab/old-native")
$web = @('--isolated-guest', '--browser', $browser, '--old-layout', "$lab/old-web")
python -B $r native main @common @native --calibrate --rounds 1 --output "$lab/cal-native"
python -B $r web main @common @web --calibrate --rounds 1 --output "$lab/cal-web"
```

1. 总览范围、来源和精确总数正确后按 F9。之后把鼠标移到目标上按 F8，实际点击，等正确内容可见再按 F9。顺序为 7 天、30 天、全部。Web 到此结束。桌面继续首次打开记录、返回总览、热返回记录、会话、活跃分钟排行、最近会话第 2 页、返回总览。若要滚动，记录滚轮位置和格数。先核对独立查询输出中的记录键、排行和两页成员，不能将错误画面定为期望。
2. 在生成的 `plan.json` 每个动作下添加 `content` 数组。除 `cold` 外另加 `feedback` 数组。数组各项为客户区物理坐标 `[左, 上, 右, 下]`，右下不含。用保存的 PNG 量取。反馈框只取明确的选中态或页码变化，避开悬停和动效。内容框须包含正确范围和完整数值。记录需首行与小计，排行需指标和首行，分页需页码和该页会话值。需要滚动时加 `scroll: [x, y, 格数]`，向下为负，点击坐标取滚动后位置。人工复核校准图与框，封存哈希，禁止按结果调框。
3. 重放脚本发送真实鼠标输入，计时从按下开始。反馈与正确内容各记第一次匹配的屏幕采集完成时刻。点击前目标已满足、丢失前台、窗口移动、超时或标志缺失均失败。保存核对区域和相邻抓屏间隔，计时是屏幕采样的上界，不能当成精确的 GPU 呈现时间。若采样分辨率不足以判定门槛，必须标为未验证并用更高帧率采集复核。不得用 DOM、窗口句柄出现、IPC 返回或请求派发代替正确画面。

`cold` 从调用进程创建到首次看见正确总览，`visible_ms` 仅指前台客户区出现。每轮新建用户目录、WebView2 目录及数据库副本，保留系统文件缓存。总览正确后第 5、6、7、8、9、10 秒各取一次 Private Bytes，单次先将客户端及其专属子进程求和，包括该实例的 WebView2，不计外部驱动、CLI 和无关进程。取六次合计的中位数，再取各轮中位数。压力场景另以 100 ms 间隔记录进程树，峰值是采样峰值。Web 客户端冷进程单列，不作为桌面启动值。

## 旧版和最终配对

```powershell
python -B $r query main @common --rounds 20 --output "$lab/query-old"
python -B $r sync main @common --isolated-guest --rounds 20 --output "$lab/sync-old"
python -B $r native main @common @native --rounds 20 --output "$lab/native-old"
python -B $r web main @common @web --rounds 20 --output "$lab/web-old"
python -B $r query stress @common --rounds 20 --output "$lab/query-stress-old"
python -B $r sync stress @common --isolated-guest --rounds 20 --output "$lab/sync-stress-old"
python -B scripts/spec-77/compare.py "$lab/query-old"
```

对 `native stress` 也要另建校准目录并执行相同轮数。候选出现后，在同一系统以 `--old`、`--old-host` 指向候选做单独校准，校准目录改为 `new-native` 和 `new-web`。正式比较仍保留原本的旧版参数，各命令另加 `--new $cliNew`，桌面同时加 `--new-host $hostNew --new-layout "$lab/new-native"`，Web 加 `--new-layout "$lab/new-web"`。每项另取输出目录。每轮顺序固定为旧、新，每侧至少 20 个有效样本。两版均须能追溯到实际安装内容。若安装身份冲突，不能拿一个正在更新的路径充当两版。

- `query` 每轮先完整预热一次，再逐项测一次。使用本轮启动且核验 PID 的回环 CLI，HTTP 计时从发送请求前到读完未压缩正文，解析、比对和服务启动不计入。记录 `scope=statistics` 六个范围、`scope=interactive` 三个范围、记录首批、带定价活跃分钟前十及最近会话前两页。第二页用本轮真实游标。`Server-Timing` 仅辅助区分排行服务端查询和 HTTP 开销。共享 Rust 热点另在本机用相同公开读取入口实测，不能以这里的 HTTP 或命中缓存代替。
- `sync` 从发起 `POST /api/jobs` 到首次读到终态，每 20 ms 轮询。固定 Claude、并行度 2、全量非重建。主库里的合成 Claude 历史标记为当前口径 2，边界库保持历史身份。每轮重放 64 个项目各 512 条 JSONL，共新增 32,768 条、64 个会话、425,984 Token。脚本用本地 HTTP 提供 LiteLLM 和 models.dev 固定响应，按产品缓存格式在计时前存入副本，关闭线上刷新。旧程序的上游地址写死，这是本地价格缓存重放，不含外网取价耗时。核对新增模型价格覆盖与费用 1.6384 USD，并对账历史加新增。压力库先发起同步，100 ms 后取消，记录取消时已提交条数，再从同一副本续跑，核对最终不重不漏。
- `native` 在热导航结束后，以同一隔离库另起外部写入者。作业开始 100 ms 后确认仍在运行，单击 7 天，再确认正确画面出现时作业仍在运行。输入日期固定在 11 月 15 日，不属于该范围。反馈和内容各有时间，新增事实另按全历史核对。并发写入耗时与单独的 `sync` 分开保存。

每组输出含 `run.json`、`rounds.jsonl`，前台组另有分轮图像。失败立即留档并停止，连同已完成轮次一起保存。不能删除失败轮、拼接不同机器或拿旧版单跑代替配对。重试用新目录，记录原因。对每个目录运行 `compare.py`。它拒绝缺轮、错序、失败、少于 20 轮或不完整内存窗口。p95 为升序第 `ceil(0.95 × n)` 个值。桌面启动 p95 与稳定内存中位数至少一项下降 20%，另一项最多涨 5%。每条保护路径 p95 增量不得超过旧值的 5% 与 5 ms 中的较大者。同步中反馈和 Web 操作反馈 p95 最多 100 ms，预热后的 Web 交互接口 p95 最多 400 ms，未压缩正文不超过 128 KiB。压力组只单列，不替代主负载。另核验冻结的活跃分钟排行 p95 在当前 Windows 11 上下降至少 15%。
