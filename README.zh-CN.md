# llmusage

[English](./README.md) · [文档](https://bahayonghang.github.io/llmuasage/zh/)

> **命名说明：** crate 与二进制文件名为 `llmusage`；GitHub 仓库名为 `llmuasage`（多一个 `a`）。托管文档的链接使用仓库拼写。

本地优先的 AI CLI 用量分析工具。`llmusage` 会被动读取本机 Codex、Claude Code、OpenCode、Kimi Code、Pi、Oh My Pi、Grok Build、ZCode、Antigravity CLI、IDE、App 和 DeepSeek Harness 的本地记录，并写入本地 SQLite。命令行报表、终端和浏览器看板、[Windows 桌面应用](#桌面应用)及离线 HTML 导出共用这份数据库，不上传用量。`dash` 的 Usage 页和桌面额度页可用本机已有的 CLI 凭证查询订阅额度。

> 当前 crate 版本：`2.2.0`。

![llmusage 本地 Web Dashboard 概览](./docs/public/screenshots/web-dashboard-overview.png)

<small>本地看板显示 2026 年 4 月 1 至 4 日（UTC）的 96 次合成请求，共 2,201 Token。</small>

## 安装

```powershell
cargo install llmusage --git https://github.com/bahayonghang/llmuasage.git
```

开发时可在当前 checkout 中用 `just install` 安装，或用 `cargo run` 直接运行：

```powershell
just install
cargo run -- --help
```

已安装版本可通过 Cargo 从官方仓库更新：

```powershell
llmusage update --check
llmusage update
llmusage update dev
```

`update` 需要本机已安装 Git、Rust 和 Cargo。默认 `main` 渠道会从官方仓库
解析最高稳定 release tag，显示 tag 与 commit，并通过 Cargo 的 `--rev` 安装该
不可变 commit。确认后命令会再次解析目标；目标发生变化时拒绝继续。
`llmusage update dev` 会显示当前 commit，但仍明确跟踪可变的 `dev` 分支，不是
经过稳定发布验证的版本。`--check` / `-c` 会联网解析官方 refs 并打印计划，
但绝不启动 Cargo。

未设置语言的 profile 默认使用简体中文。运行 `llmusage setting` 用方向键选择界面语言，或用 `llmusage setting language en` 直接保存英语。升级时会保留已选语言。`llmusage lang en|zh|zh-CN` 仍可使用，两条命令都可在 `init` 前运行。帮助、参数错误、人读结果、控制台日志与新启动的 `dash`/`tui` 都跟随此设置。任意帮助命令加上 `--zh`（如 `llmusage --help --zh`、`llmusage -h --zh`、`llmusage help --zh`、`llmusage <COMMAND> --help --zh`）可仅让本次帮助临时使用中文。详见[界面语言参考](./docs/zh/reference/cli.md#界面语言)。

默认运行时目录是 `~/.llmusage/`，优先级为 `--home <PATH>` > `LLMUSAGE_HOME` > 默认目录。语言偏好保存在该根目录的 `cli-settings.json`，不同 profile 互不影响。`clean` 使用显式 `--home` 或默认目录，忽略 `LLMUSAGE_HOME`。
结构化运行日志只写本地 NDJSON 分片：`~/.llmusage/logs/llmusage.ndjson.*`。文件日志可用 `LLMUSAGE_LOG=off|error|warn|info|debug|trace` 控制（默认 `warn`）；`RUST_LOG` 继续只控制控制台 stderr 日志。分片在进程运行期间达到 10 MiB 即轮转，总量最多保留 30 MiB、7 个文件和 7 天。

## 最短路径

```powershell
llmusage init
llmusage sync
llmusage
llmusage serve
```

含义：

1. `init` 创建 `~/.llmusage/` 并初始化 `llmusage.db`，不会修改第三方工具配置。
2. `sync` 被动、增量解析本地真源，写入 usage 行、30 分钟 bucket、source-file 诊断和行为事实；本地 driver 之后还会拉取策略允许的已注册 SSH 远端。普通 sync 默认保留旧版 token accounting 历史、跳过该来源本轮写入，并提示显式修复；只有 stdin、stdout、stderr 都是终端，且没有 `--json-events`、`--rebuild` 或任何生效的天数限制（含已存设置）时，才会询问并同轮重建 Antigravity CLI/IDE。
3. `llmusage` 显示默认 daily 报表：所选时区下最近 7 个自然日。
4. `serve` 会保留已有用量和 token-accounting 警告，然后默认在 `127.0.0.1` 启动浏览器 Dashboard。它不会隐式 rebuild。只有明确需要远程访问时才使用 `serve --public`：它会暴露不带认证和 TLS 的聚合 Dashboard，但 project label、日志、诊断、job 状态和所有写路由仍只允许本地访问。

按 Ctrl+C 停止 `serve`。使用 `serve --no-open` 可自行打开终端打印的 URL。Ctrl+D 不会停止服务，因为 `serve` 不读取 stdin。

内置定价目录升级后的第一次 sync 会在扫描来源前重算历史事件价格。stderr 会显示目录版本、已处理/总事件数、汇总桶对账和完成状态；`sync --json-events` 会在纯 NDJSON stdout 中提供同一套定价生命周期。

OpenCode 同步同时支持旧版 SQLite 表和 v2 的 `session_message` 记录，导入已完成的 assistant 用量与消息内工具调用；本轮尚未完成的消息会在后续同步中导入。终端中的 WARN 标签为黄色、ERROR 为红色；设置 `NO_COLOR` 或 `LLMUSAGE_NO_COLOR` 可禁色，重定向输出和结构化日志文件不含 ANSI 样式。

在 Windows **设置 → 数据与同步 → 本地同步来源**选择解析器并检查路径。下一次 CLI、桌面、终端看板和本地网页普通同步会使用同一运行目录下的 `sync-policy.json`。在**设置 → 数据与同步 → 同步范围与并发**保存最近天数和并发数，两项都留空时不限天数、自动并发。先核对本地来源、UTC 时间窗、SSH 主机和价格联网提示，再选**开始同步**。若已确认的目录改指其他位置，请核对路径后重新确认。已提交的记录会保留。全关会停止本地扫描，历史仍可查询。报表筛选不限制导入。`--source` 和已有路径环境变量只覆盖本次对应项。旧客户端会忽略此文件，使用范围限制前请先升级。详见[共享同步设置](./docs/zh/reference/sync-policy.md)。

## 支持的本地来源

| 来源 | 本地记录 / 状态 |
| --- | --- |
| Codex | OpenAI Codex rollout/session JSONL |
| Claude | Claude Code project JSONL |
| OpenCode | OpenCode 本地 SQLite 用量库 |
| Antigravity CLI / IDE | `~/.gemini/antigravity-cli/conversations/*.db` / `~/.gemini/antigravity-ide/conversations/*.db`（可用 `GEMINI_CLI_HOME` 指定 `.gemini` 根）；分别使用 `antigravity` / `antigravity_ide`，被动读取 SQLite，保留 hook 历史 |
| Antigravity 桌面 App | 独立来源 `antigravity_app` 从 `~/.gemini/antigravity/conversations/*.db` 读取已验证的用量。保留身份的跨端副本只计一次。 |
| Kimi Code | `~/.kimi-code/sessions/**/wire.jsonl`（或 `KIMI_CODE_HOME`），只读取 turn-scoped `usage.record` |
| Pi | `~/.pi/agent/sessions/**/*.jsonl`（或 `PI_AGENT_DIR`），来源 id 为 `pi` |
| Oh My Pi | `~/.omp/agent/sessions/**/*.jsonl`，来源 id 为 `omp`。路径重叠时归 `pi`。普通 `sync` 会保留存量 `pi` 行并跳过 `pi` 写入；仅含 Pi 文件时可用 `sync --rebuild --source pi` 修复。若旧账包含 OMP 文件，先核对所有来源再做全量 `sync --rebuild`。后续 provider/project/成本/行为回填使用 `sync --rebuild --source omp`。 |
| Cindy | 正式 profile `{config}/Cindy/pi-agent-home/sessions` 与 `{config}/CindyGlobal/pi-agent-home/sessions`，来源 id 为 `cindy`。`config` 在 Windows 是 `%APPDATA%`，macOS 是 `~/Library/Application Support`，Linux 是 `$XDG_CONFIG_HOME` 或 `~/.config`。`LLMUSAGE_CINDY_SESSION_DIRS` 会替换这些根。与 Pi 或 Oh My Pi 重叠的文件仍归原来源。`sessions/shared` 不导入。 |
| Grok Build | `~/.grok/sessions/*/*/`（或 `GROK_HOME`），只读取会话根目录的 `updates.jsonl`、`signals.json`、`summary.json`、`events.jsonl` 和 `usage.json` sidecar |
| ZCode | `~/.zcode/cli/db/db.sqlite`（或 `ZCODE_HOME`）中 `model_usage` 的 completed 行 |
| DeepSeek Harness | `~/.dsh/sessions/**/session.jsonl.zstd` 或 `session.jsonl`（或 `DSH_HOME`）；按帧魔数分派压缩与否 |

Kimi Code、Pi、Oh My Pi、Cindy、ZCode、Antigravity CLI、DeepSeek Harness 和 Grok Build 都是 passive、`precise` 来源：保留原始模型名，通过来源级 cursor 保证增量与幂等重放，且不持久化 transcript 正文。Pi 与 Oh My Pi 共用一份解析实现，游标分开。Pi 支持由本机 Oh My Pi 样本和脱敏 Pi-compatible fixture 共同验证；Pi-only 的本机证据仍有限。Grok Build 读取经 1.0.45 验证的 `usage.json` 逐轮账本或旧会话的完成事件。快照冲突时保留原有用量。只有上下文计数的旧会话保留总量近似值。2.x 的磁盘用量格式仍待版本化样本验证。定价目录没有 grok 行，且不使用 `costUsdTicks`，成本保持 `unpriced`。`source-status` 和 `dash` 还会显示 Reasonix、Gemini CLI、Cursor、Copilot、Zed、Kiro、Goose、Kimi shell/Qwen、Roo/Kilo/Cline、Codebuff、Crush、Warp/Oz、Amp、Hermes、Trae 等仅监控平台。仅监控表示 llmusage 可以探测候选本地路径并说明为什么阻塞解析；不会写入 0 用量行，也不会写入未验证 token 行。

从曾安装 hook/plugin 的旧版本升级后，应执行一次 `llmusage uninstall`。该命令只清理 llmusage 自有的遗留条目和 wrapper，保留历史备份与用量数据；`--purge` 才会额外删除整个运行时根目录。

## 常用命令

```powershell
llmusage setting
llmusage setting language en
llmusage setting language zh
llmusage daily --source codex --since 20260501 --until 20260518
llmusage weekly --sections daily,monthly --no-cost
llmusage codex daily --since 2026-05-01 --until 2026-05-18
llmusage monthly --breakdown
llmusage session --project my-repo
llmusage blocks --active
llmusage source-status
llmusage remote add devbox user@devbox
llmusage --help --zh
llmusage help --zh
llmusage dash
llmusage codex-tracer
llmusage logs --limit 50 --level warn
llmusage catalog status
llmusage update --check
llmusage export html --out .\llmusage-report
```

报表命令只是只读 SQLite 查询；如果数据库过旧，先运行 `llmusage sync`。

在 Windows **设置 → 数据与同步 → SSH 主机** 中测试目标，保存后即可启用导入。用 `llmusage remote list` 核对跨端共享的选择。`sync` 和 `remote sync` 都跳过停用的主机，`remote sync --host devbox` 可仅在本次联系指定主机。移除登记后仍保留历史用量。重新登记会生成新身份，水位从空开始。若要换目标，请用新标识隔离旧历史。

## 报表

`daily`、`weekly`、`monthly` 和 `session` 共用 coding-agent 报表形状。daily、weekly、monthly 人读表格展示聚合行和按来源拆分的行，标签跟随所选语言；session 展示来源行。CLI JSON 使用 camelCase 字段，`--by-agent` 会把嵌套来源行加入 JSON。`weekly` 按每周周一的起始日期分组。`--locale` 保留报表兼容取值，不选择界面语言，也不改变数字格式。

报表日期筛选同时接受 `YYYYMMDD` 和 `YYYY-MM-DD`。`--sections daily,weekly,monthly,session` 可以在一次输出中组合多个周期段（当前命令周期始终排在最前）；`--no-cost` 会隐藏成本列与 JSON 成本字段，但不会改变 token 总量。

单来源视图使用 `llmusage <source> <period>`，例如 `llmusage claude daily` 或 `llmusage codex monthly`。支持的 source host 是 `claude`、`codex`、`opencode` 、`antigravity` 和 `antigravity-ide`，每个都支持 `daily`、`weekly`、`monthly`、`session`。它与 `<period> --source <source>` 的数据相同，但会从文本和 JSON 移除 Agent 对比层。`blocks` 有意继续作为顶层命令。这个均匀来源 surface 是 llmusage 的扩展，不表示每个来源都复刻 ccusage 的逐来源能力矩阵。

`llmusage dash` 使用 tokscale 风格的终端 Dashboard，启动时读取同一 profile 的语言一次。修改 `lang` 后需退出重开，不提供运行中的语言菜单。快捷键：`tab`/`shift-tab` 或 `1`-`9` 切换视图；`j`/`k`、方向键、Page Up/Page Down、Home/End 或鼠标滚轮选择行；`o` 循环可排序列，`O` 反转排序方向；`s` 打开来源选择器；`r` 刷新 Dashboard 数据，在 Usage 中还会绕过缓存刷新额度；`R` 切换数据自动刷新，不轮询额度 API；`m` 切换 Usage 邮箱隐藏；`y` 打开来源同步 / 平台监控；`x` 按共享设置运行 sync；`?` 打开帮助/设置；`q` 退出。详见 [dash 操作](./docs/zh/reference/cli.md#llmusage-dash)。

浏览器和桌面看板、导出 HTML 的语言保持独立。JSON/NDJSON/SSH/HTTP 数据、持久化诊断及历史/文件日志保留原始规范值；人读控制台和受支持的日志回放跟随 `lang`，第三方或未知历史详情可能保留原文。Statusline 标签跟随 `lang`，两种语言使用独立缓存。

浏览器看板包含行为分析面板和本地用量分析工作台，可按时间、指标和分组维度分析用量，并支持工具/非工具成本归因与离线快照导出。

## 桌面应用

GPUI 原生应用与 CLI 共用 `llmusage.db`。启动后直接打开**总览**，不启动 `llmusage serve`，不监听看板端口，也不加载 WebView2。**用量记录**和**会话**沿用当前筛选。在**会话**中可按 Token、费用或活跃分钟查看前十名，或打开**最近会话**查找全部匹配项。选择一行查看成员记录，按 `Esc` 返回原行。

在**总览**中先核对 Token 总量、范围和计价覆盖。用方向键查看趋势的各个时段。按 `Tab` 聚焦排行中的来源或模型，用左右方向键读完整名称。在可筛选行按 `Enter` 筛选报表。**滚动 24 小时**的截止点在自动更新时保持不变，选择**刷新**才会推进。

打开**用量分析**，对照排行和时间序列。选择**会话数**可查看整个范围的去重结果。同一会话可能出现在多个模型下。**本页筛选**只影响当前分析。

在**行为分析**中切换活动分类、工具使用、优化建议和模型比较。各区分别说明证据情况。单区读取失败时可以单独重试，继续查看同一版本的其他结果。

用左上角的导航按钮收起侧栏后，仍可通过图标切换页面。悬停或用 Tab 聚焦图标时，标题栏会显示名称。底部显示与**运行状态**一致的同步进度。用下方的**同步**按钮启动任务，也可在任一报表中取消任务。在**运行状态**的**诊断**中排查缺失文件，在**费用明细**中核对已计价记录数。在**用量记录**中，聚焦一行后按 `Enter` 查看完整时间、模型、会话、项目和已知费用的精确值，按 `Esc` 回到原行。

在**用量记录**中选择时段、排行里的模型或有活动的日期，查看对应事件。选择**撤销钻取**或按 `Esc` 逐级返回。在总览、用量记录、会话中选择**导出 CSV**，核对全局已应用范围和计价覆盖后，选择**另存为…**保存六段报表。临时钻取不影响导出范围。

在报表按 `Ctrl+F` 打开**筛选**。输入模型、来源、主机或项目的名称或标识。按 `↓` 进入列表，按 `End` 定位末项，用 `Enter` 写入草稿。选择**应用**后报表才会改变。按 `Esc` 逐层返回并放弃未应用的更改。

点击侧栏底部的**设置**或按 `Ctrl+,`，用中文或英文搜索界面语言、主题、窗口材质和统计刷新间隔。在**外观与排版**中预览本机字体，分别调整字号、应用缩放和密度。按 `Esc` 可逐级返回原报表。

在**设置 → 数据与同步 → 自动同步**选择每 15、30 或 60 分钟导入一次，也可查看下次运行时间和上次结果。计划默认关闭，只在窗口打开时运行。启用后默认仅导入本地来源，联系 SSH 主机和在线更新价格需分别允许。统计刷新不触发导入。

只有打开或刷新**额度**页时才可能查询服务商。在**设置 → 常规 → 额度服务商与缓存**中选择服务商和缓存有效期（默认 5 分钟），与同一运行目录下的 `llmusage dash` 共用。停用后即使刷新也不会读取该服务商的凭据或发起请求。两端展示新结果和显示邮箱前都会重新检查授权。终端会重新核验排队过久的结果。对已显示的读数，两端在下次检查时移除其他客户端停用的项目。该页默认隐藏邮箱，带时区偏移的重置时间统一显示为 UTC。手动**刷新**会跳过缓存，统计自动刷新不轮询额度。手动同步可能刷新公开价表，并从已启用的 SSH 主机拉取用量。

在 Windows x64 的仓库根目录运行以下命令。需要 `just`、Rust 1.100.1（MSVC）、C++ 构建工具和 Windows SDK。打包还需要 Python 3.11+ 和 NSIS 3.11。桌面端不需要安装 npm 依赖。

| 命令 | 作用 |
| --- | --- |
| `just desktop-dev` 或 `just tdev` | 直接运行原生应用，不安装 |
| `just desktop-check` 或 `just desktop-test` | 检查格式，运行 Clippy 和测试 |
| `just desktop-build` | 构建 Release，在 `desktop/native/target/release/bundle/nsis/` 生成未签名安装包，不运行 |
| `just tinstall` | 构建并运行本次生成的安装包 |

SmartScreen 可能告警或阻止安装。目标系统为 Windows 10 22H2 x64 和 Windows 11 x64。[核心功能验收](./docs/reports/spec-77/candidate.md)仅在 Windows 11 x64 上运行了解包后的客户端，未实测系统安装或升级。回退时请保留旧安装包并沿用原数据目录。详见 [Windows 安装与回退](./docs/zh/guide/install-and-init.md#windows-桌面应用)和[看板指南](./docs/zh/dashboard/index.md#桌面应用)。

## 模型价格目录

模型价格和上下文窗口默认来自内置 `static-v3` 目录；`llmusage sync` 会在本地自动拉取并刷新公开价表（LiteLLM 与 models.dev），不会上传任何用量，并有 1 小时本地缓存。该目录已为 Codex 和 OpenCode 加入 `gpt-6-astra`，为 Claude 和 OpenCode 加入 `claude-fable-5-1` 与 `claude-mythos-5-1`，并为 Codex 和 OpenCode 保留 `gpt-5.6-luna`、`gpt-5.6-terra`、`gpt-5.6-sol`（`gpt-5.6` 是 Sol 的精确别名）。Astra 和 GPT-5.6 在单请求提示 token 超过 272,000 时使用长上下文费率。

可以只写增量覆盖，不需要复制整份内置目录：

```powershell
llmusage catalog apply .\pricing-overlay.json
llmusage catalog status --json
llmusage catalog reset
```

覆盖层按稳定模型 id 新增、完整替换或删除模型定义。apply/reset 会重算已落库 event 成本和 30 分钟 bucket 定价。`doctor --refresh-pricing <PATH>` 继续作为完整 base snapshot 的兼容入口，不是增量覆盖。`llmusage sync` 会自动刷新两份公开价表（LiteLLM 与 models.dev），不会上传任何用量数据；拉取失败或离线时使用上一份成功缓存或内置目录。catalog apply/reset 继续使用本地文件。

定价重算时，终端显示已处理事件数、总数和百分比，然后切换到汇总桶对账。超过 30 秒会在文件日志中留下一条 `warn` 记录。设置 `LLMUSAGE_LOG=info` 可记录各阶段，`debug` 可记录每页进度。同步结束后，摘要按来源列出本轮跳过的旧账、保留事件数和恢复步骤。

## Codex Tracer

```powershell
llmusage codex-tracer
llmusage codex-tracer --port 9876
llmusage codex-tracer --no-open
llmusage codex-tracer --rebuild
```

`codex-tracer` 是一个只面向 Codex 的本地 Dashboard。它会从 `$CODEX_HOME/rollout/` 或 `~/.codex/rollout/` 读取 rollout JSONL，构建独立的 `~/.llmusage/codex-tracer.db`，然后启动带细粒度 token 会计和线程追踪的专用浏览器界面。

## 安全默认值

- 不需要账号登录、device token、上传队列或远端用量 API。SSH 远端导入是你触发的、从已注册主机拉取规范化字段，不会上传用量。
- 普通 `llmusage sync` 默认不会重建旧版 token accounting 来源。它会保留该来源已有的 event、raw、bucket、turn、tool、cursor、source_file 数据，跳过该来源本轮写入，并在表后提示修复入口是 `llmusage sync --rebuild --source <source>`。唯一例外是 stdin、stdout、stderr 都是终端，且没有 `--json-events`、`--rebuild` 或任何生效的天数限制（含已存设置）时，用户可明确接受 `antigravity` 或 `antigravity_ide` 丢失并在本轮重建；其余旧记账来源保持跳过。Claude Code、Codex、Grok Build、Kimi Code、Oh My Pi（OMP）均按普通同步与显式重建隔离。
- 普通 `llmusage sync` 遇到原始源文件缺失时会保留已导入 usage。
- sync 诊断分别显示来源故障、格式错误记录、跳过记录和不完整 token accounting。每个来源最多显示 8 个记录样本，并标明未展示数量。`sync --verbose` 管线明细表的 `SKIPPED` 单独统计文件跳过数。
- Antigravity CLI 空会话会安静完成同步。请求需要按 CLI 目录判定来源时，摘要会说明用量已计入。运行 `llmusage source-status` 可查看最近一次同步的样本。
- `llmusage sync` 结束时输出最近 7 天的 token 与估算费用，按日期和来源分组。Token 先求和再以十进制 `k/m/b` 缩写，可用 `llmusage daily --json` 查看精确整数。`llmusage sync --verbose` 改为显示按来源的管线明细（文件、事件、字节、耗时）。
- Antigravity 在解码 usage 前检查已跟踪输入的覆盖情况。所有选中产品均受阻时，同步保留历史并提前返回，不解码 usage；仍执行文件发现和 fingerprint。当前发现范围不包含的已跟踪路径与物理缺失文件分别报告。
- `llmusage sync --recent-days N` 只导入最近的 UTC 事件窗口（`1..=3650`），且不推进全历史游标。`--parallelism` 合法范围为 `1..=32`。每个选项只覆盖当次对应项，显式重建不继承已保存的天数。
- 共享设置或命令行限定天数时，普通同步跳过旧账并保留历史。如需交互选择 Antigravity CLI 或 IDE 的恢复方案，请清空共享 `sync.recent_days`，让三个标准流都连接终端，再运行不带 `--recent-days` 和 `--json-events` 的 `llmusage sync`。重定向时不会询问。
- `llmusage sync --rebuild` 默认拒绝有损重建，除非同时传入 `--allow-lossy-rebuild`。
- 普通同步会保留可查询的 Grok 旧账。将原会话恢复到 `~/.grok/sessions`，或将 `GROK_HOME` 指向包含 `sessions` 的目录，再运行 `llmusage sync --rebuild --source grok`。完整重放通过后，在同一事务中替换本机 Grok 历史和计数版本。即使同意丢弃某个缺失文件的历史，其余文件也必须覆盖各自已记录的轮次。
- `llmusage sync --rebuild --source antigravity` 会先完整解析，再在一次事务中修复 CLI parser 历史；旧 hook 行保留并显示历史语义提示。IDE 使用 `--source antigravity_ide`。普通 sync 遇到旧计数版本默认保留历史并提示显式修复，除非在人读交互终端中选择接受重建。
- `llmusage serve` 会保留并展示已有数据和 accounting 警告，不会隐式 rebuild。损坏的 legacy 来源不得阻止看板启动。
- 普通 sync 忽略命令行传入的 `--allow-lossy-rebuild`。请通过交互提示或显式执行 `llmusage sync --rebuild --source <source>`；只有在接受清空不可重建历史时才确认或传入 `--allow-lossy-rebuild`。
- `llmusage diagnostics --forget-file <PATH> --source <SOURCE>` 是显式忽略源文件的写入入口。
- `llmusage logs` 查询本地运行日志和最近命令审计记录，不改变报表 stdout 或 `sync --json-events` stdout 合同。
- `llmusage serve --public` 只暴露聚合看板的总量、趋势、模型、来源、成本和最小健康状态响应。项目、日志、诊断、任务状态、行为明细、用量分析和写操作必须使用默认回环地址监听，远程场景通常通过 SSH 隧道访问。
- `llmusage export html` 生成的 `snapshot.json` 不含运行目录和游标键。分享前请检查包中的项目标签、主机、用量合计和错误信息。
- `llmusage catalog apply <file>` 与 `doctor --refresh-pricing <file>` 只读取本地目录文件；URL 会被拒绝。

## 文档

- [指南](./docs/zh/guide/getting-started.md)
- [Codex Tracer 指南](./docs/zh/guide/codex-tracer.md)
- [Dashboard](./docs/zh/dashboard/index.md)
- [CLI 参考](./docs/zh/reference/cli.md)
- [安全说明](./docs/zh/safety/index.md)
- [架构说明](./docs/zh/architecture/index.md)

开发门禁：

```powershell
just ci
```
