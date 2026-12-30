# CLI 参考

本页说明版本 `2.2.0` 的 CLI。顶层 help 使用紧凑表格；根命令、嵌套命令的帮助和参数诊断均跟随已保存的界面语言。

## 顶层 help

```powershell
llmusage help
llmusage --help
llmusage -h
llmusage --help --zh
llmusage help --zh
```

`llmusage help`、`llmusage --help`、`llmusage -h` 跟随已保存的语言。子命令帮助使用 `llmusage help <COMMAND>` 或 `llmusage <COMMAND> --help`。在任意帮助调用中加上 `--zh`（如 `--help --zh`、`-h --zh`、`help --zh` 或 `<COMMAND> --help --zh`）仅让本次帮助临时使用中文，不保存偏好。

## 界面语言

### `llmusage setting [language en|zh|zh-CN]`

```powershell
llmusage setting
llmusage setting language en
llmusage setting language zh-CN
llmusage --home .\work-profile lang zh-CN
llmusage --home .\work-profile daily --help
```

新 profile 和未设置语言的旧 profile 默认显示简体中文。已保存的英语偏好优先于系统语言。保存的语言代码为 `en`、`zh`；`zh-CN` 是别名，保存时规范化为 `zh`。此设置控制 CLI 帮助、参数错误、人读命令/报表/控制台文字、受支持的日志回放，以及新启动的 `dash`/`tui`。命令、参数名、枚举值、原因码、单位、模型名和用户数据保持原值。

偏好位于 `<runtime-root>/cli-settings.json`。根目录优先级为显式 `--home` > `LLMUSAGE_HOME` > `~/.llmusage`，因此各 profile 语言独立。`clean` 保留既有例外：使用显式 `--home` 或默认目录，忽略 `LLMUSAGE_HOME`。读取偏好、帮助、版本、参数错误和非交互 `setting`、`lang` 不创建根目录、日志或数据库。设置损坏或不可读时，CLI 用中文显示一次修复提示，读取后保留原文件。

stdin、stdout、stderr 都是终端时，`llmusage setting` 显示当前界面语言。用方向键将 `>` 移到 **简体中文** 或 **English**，Enter 保存，Esc 或 q 取消。重定向任一路时，它只打印当前值和可复制的命令，立即退出。`setting language` 与 `lang` 写入同一份偏好，保存成功后用目标语言确认。

兼容命令 `lang` 无需初始化、数据库或 worker lock。stdin、stdout、stderr 都是终端时，显示 `English` / `中文（简体）` 选单；空输入、`q`/`Q` 或 EOF 取消且不保存。否则只显示当前语言和显式设置命令，不读取 stdin。显式 `lang en|zh|zh-CN` 保存选择；保存失败会报错并保留旧文件的完整内容。

每次 CLI 调用读取一次设置。已运行的终端看板保持启动时语言，修改后需退出重开，不提供运行中的语言菜单。浏览器/桌面看板及导出 HTML 的语言保持独立。JSON/NDJSON/SSH/HTTP payload、持久化诊断和文件日志保持原始规范值；外部错误和缺少受支持展示元数据的历史日志可能保留原文。`--locale` 是独立的报表兼容值，不是界面语言开关。

## 全局参数

```text
Usage: llmusage [OPTIONS] [COMMAND]
```

| 参数 | 含义 |
| --- | --- |
| `--home <PATH>` | 覆盖 `LLMUSAGE_HOME` 和默认 `~/.llmusage` 运行时根目录 |
| `--since <YYYY-MM-DD\|YYYYMMDD>` | 报表命令的包含式开始日期 |
| `--until <YYYY-MM-DD\|YYYYMMDD>` | 报表命令的包含式结束日期 |
| `--json` | 支持的报表命令输出稳定 JSON |
| `--breakdown` | 在支持处包含按模型拆分的行或 payload |
| `--order asc\|desc` | 按周期/活动排序报表行 |
| `--timezone UTC\|local\|+08:00` | 报表时区。`local` 解析系统 IANA 时区，按各日期应用包含夏令时规则的偏移；解析失败时使用当前固定本地偏移。 |
| `--locale <LOCALE>` | 报表兼容值：`en-US`、`zh-CN`、`ja-JP`；不选择 CLI/TUI 语言，也不引入按地区变化的数字格式 |
| `--compact` | 使用更窄的表格布局 |
| `--no-cost` | 从报表输出隐藏成本列与成本字段 |
| `--source codex\|claude\|opencode\|antigravity\|antigravity_ide\|antigravity_app\|kimi_code\|pi\|omp\|grok` | 将顶层报表或同步命令限制到一个来源 |
| `--host <LABEL>` | 将报表限制到一个已注册主机 label |
| `-A, --by-agent` | 在统一报表 JSON 中加入嵌套来源行 |
| `--sections daily\|weekly\|monthly\|session` | 在一次组合输出中加入报表周期 |
| `--all` | daily 显示完整历史，而不是默认最近 7 天 |
| `--instances` | daily 按项目/实例分组 |
| `--project <PROJECT>` | 按项目 label、hash 或 reference 过滤 |

## 运行时日志

`llmusage` 默认把结构化运行诊断写到本地 NDJSON 分片 `~/.llmusage/logs/llmusage.ndjson.*`，每行一个 JSON 对象。

| 环境变量 | 含义 |
| --- | --- |
| `LLMUSAGE_LOG=off\|error\|warn\|info\|debug\|trace` | 控制本地 NDJSON 日志文件；默认 `warn` |
| `RUST_LOG=...` | 继续控制控制台 stderr 日志 |

文件日志不会写入报表 stdout，也不会改变 `sync --json-events` stdout。分片在进程运行期间达到 10 MiB 即轮转，总量最多保留 30 MiB、7 个文件和 7 天；`logs` 与 `diagnostics` 状态会包含保留文件/字节数、队列丢弃事件数和维护失败数。

stderr 为终端时，实时控制台中的 WARN／警告标签显示黄色，ERROR／错误标签显示红色。设置 `NO_COLOR` 或 `LLMUSAGE_NO_COLOR` 可禁色；重定向 stderr 和 NDJSON 文件不含 ANSI 转义码。`LLMUSAGE_PROGRESS` 独立控制进度渲染方式，不影响标签颜色。

人读控制台消息和受支持的 `logs` 回放根据稳定消息元数据跟随 `lang`。已保存的消息、字段、级别、过滤规则和历史记录不会被改写。未知或第三方详情会保留可辨识的原文。

## 报表命令

报表命令只读取本地数据库。

### `llmusage` / `llmusage daily`

```powershell
llmusage
llmusage daily --all
llmusage daily --source codex --since 20260501 --until 20260518
llmusage daily --json --breakdown
```

默认命令。展示 daily token 与估算成本。daily、weekly、monthly 的文本输出采用聚合行和来源行，标签跟随界面语言（英语为 `All` / `Agent`）；CLI JSON 使用 camelCase，传入 `--by-agent` 时会加入嵌套来源行。

### `llmusage weekly`

```powershell
llmusage weekly
llmusage weekly --since 2026-05-04 --until 2026-05-10
llmusage weekly --by-agent --json
```

按每周周一的起始日期分组。

### `llmusage monthly`

```powershell
llmusage monthly --breakdown
```

按月聚合用量。

### `llmusage session`

```powershell
llmusage session
llmusage session --id <ID>
llmusage session --project my-repo
```

按来源 session 聚合。`--id <ID>` 支持精确或部分 session id。

### `llmusage <source> <period>`

```powershell
llmusage claude daily
llmusage codex monthly --json
llmusage opencode weekly --no-cost
llmusage antigravity session
llmusage antigravity-ide session
llmusage antigravity-app session
```

`claude`、`codex`、`opencode`、`antigravity`、`antigravity-ide`、`antigravity-app` 都挂载 `daily`、`weekly`、`monthly`、`session`。聚焦命令会注入对应来源筛选，数据与 `<period> --source <source>` 相同，并移除 `Agent`/`Detected` 对比层。其 JSON 不含 `agent` 或 `agents` 字段。重复传入同值 `--source` 可以接受；冲突值会被拒绝。`blocks` 有意不在这个命令树中。

这是 llmusage 的均匀扩展，不是逐来源复刻 ccusage 的能力矩阵。

### `llmusage blocks`

```powershell
llmusage blocks --active
llmusage blocks --recent
llmusage blocks --token-limit max
llmusage blocks --session-length 5
```

展示 5 小时用量窗口和 burn-rate 预测。

### `llmusage statusline`

```powershell
llmusage statusline
llmusage statusline --no-cache
llmusage statusline --refresh-interval 10 --cost-source llmusage
```

输出一行适合 statusline 的摘要。标签跟随 `lang`，模型名、单位和数值语义保持原样。缓存按语言分为运行时根目录下的 `statusline-cache/latest.en.txt` 和 `latest.zh.txt`，不会回退到另一语言缓存或旧 `latest.txt`。

## 设置与同步命令

### `llmusage init`

```powershell
llmusage init
```

创建本地运行时并初始化用量数据库，不修改第三方工具配置。

### `llmusage sync`

普通同步按[共享同步设置](./sync-policy)选择本地来源。`--source`、`--recent-days` 和 `--parallelism` 各自只覆盖一次，已有环境路径优先于已存路径，再按默认规则发现。清空本地选择不影响单独启用的远端。旧客户端会忽略此文件。

保存 7 天、并发 2 后，`llmusage sync --recent-days 1` 仍以并发 2 执行，`llmusage sync --parallelism 1` 仍导入最近 7 天。随后 `llmusage sync` 恢复两个已保存的值。重建不继承已保存的天数，仍受当次显式指定的 `--recent-days` 和原有回放检查约束。

```powershell
llmusage sync
llmusage sync --source codex
llmusage sync --source kimi_code
llmusage sync --source pi
llmusage sync --source grok
llmusage sync --rebuild --source grok
llmusage sync --recent-days 1
llmusage sync --recent-days 30 --parallelism 4
llmusage sync --json-events
llmusage sync --verbose
llmusage sync --rebuild
llmusage sync --rebuild --allow-lossy-rebuild
```

Grok 历史修复需要无时间窗口的重建。若本机 Grok 已是当前口径或没有历史，带时间窗口的重建仍可导入近期事件并同步其他来源，Grok 全历史游标和计数版本保持原值。首次按窗口导入后，普通同步可继续补齐历史。若近期精确记录会与已有上下文估算重叠，窗口同步保留估算，待无时间限制的重放核对相应轮次。普通同步会保留旧账并显示输入盘点。根目录或已跟踪文件缺失时，先恢复 `~/.grok/sessions`，或将 `GROK_HOME` 指向含 `sessions` 的目录。全量和 Grok 单来源重建都会先校验输入，再在同一事务内替换本机 Grok 用量、汇总桶、游标、源文件清单和计数版本。`--allow-lossy-rebuild` 允许丢弃现有输入无法重建的历史；整个根目录缺失时，可能清空全部本机 Grok 历史。读取失败、文件损坏、取消或提交失败都会保留原账。

`--source`、`--recent-days` 与 `--parallelism` 和 `POST /api/jobs`、公开 `JobRegistry` API 共用同一校验契约。非法值分别返回稳定错误码 `unknown_source`、`invalid_recent_days` 或 `invalid_parallelism`。

先导入本地来源，再拉取策略允许的已注册 SSH 远端。单台不可达主机会被跳过并告警；本地 sync 成功时进程退出码仍为成功。未联系成功的远端不会被扫成 `missing`，也不会阻断 `--rebuild`。`--json-events` 还会发出 `remote_host_started`、`remote_host_finished` 和 `remote_host_skipped`。

OpenCode 同时支持旧版 `message`／`session` 表和 v2 的 `session_message`／`session_v2`。v2 导入已完成的 assistant 消息，包括 `model.id`、token 各通道和消息内工具调用；未完成消息在完成后仍可导入。重复同步不会重复写入消息或工具事实，`--recent-days` 不推进持久游标。未初始化的 SQLite 库会明确报告并保留历史，未知或残缺结构仍明确失败。

扫描来源前，bootstrap 可能升级未固定的内置定价目录并重算历史事件价格。普通 sync 会检测所选的旧版 token-accounting 来源，保留该来源已有数据，跳过该来源本轮写入，并提示修复入口是 `llmusage sync --rebuild --source <source>`。只有 stdin、stdout、stderr 都是终端，且没有 `--json-events`、`--rebuild` 或任何生效的天数限制（含已存设置）时，才能确认接受 `antigravity` 或 `antigravity_ide` 的丢失并在本轮重建；其他旧记账来源保持跳过。Claude Code、Codex、Grok Build、Kimi Code、Oh My Pi（OMP）都按「普通同步 / 显式重建」区分。

人读 stderr 会显示目录版本、已处理/总事件数、汇总桶对账、远端主机跳过告警和完成耗时。`--json-events` 在纯 NDJSON stdout 写同一生命周期，包括远端主机事件和既有 pricing 事件。普通 sync 不会把 `token_accounting_repair_finished` 当作修复成功发出。目录已是最新或固定了 snapshot/overlay 时不会输出 pricing 事件。命令行上的 `--allow-lossy-rebuild` 必须显式配合 `--rebuild`。普通同步仅在三个流都是终端、没有 `--json-events` 且不限天数时，才可能询问是否接受 Antigravity CLI 或 IDE 重建损失。保存的天数和当次 `--recent-days` 都会阻止该询问。可保留旧账，或在核对备份后执行 `llmusage sync --rebuild --source <source>`。

设置 `LLMUSAGE_LOG=info` 可记录结构化的定价开始/对账/完成文件日志，`debug` 还会记录节流后的页进度。默认 `warn` 级别会在重算持续超过 30 秒时记录一次存活告警；终端进度不受文件日志级别影响。

默认的人读 stdout 摘要从数据库读取最近 7 个本地自然日（含今天）的用量，查询、时间窗和时区与 `llmusage daily` 相同，合计按 `llmusage daily --json` 中的精确整数求和。列为日期、来源、输入、输出、缓存写入、缓存读取、总 Token、费用 (USD)。日期倒序，日期只写在当日第一行；来源按费用排序；当日有多个来源时追加 `小计` 行；日期之间有分隔线；`合计` 覆盖整个时间窗。`--source` 只统计该来源。费用后带 `*` 表示该行含未定价事件（费用为下限）。最近一周无用量时输出 `最近 7 天没有用量。`；其他时间范围用 `llmusage daily --since/--until`。最后一行概括本轮同步（文件、读取事件、含重新导入的写入事件、读取量、解析/写库耗时）；未检测到的来源合并为一行 `未检测到：`。用量查询失败时同步仍成功，并在 stderr 输出 `用量汇总不可用`。启动阶段 stderr 会把 schema 迁移合并为一行 `✓ 数据库 schema 已升级到 vN（…）`，获取锁不足 1 秒时不输出。五个 Token 列的数值从 1,000 起使用十进制 `k/m/b`，最多保留两位小数，例如 999,999 显示为 `1m`。仅来源名使用强调色。小计使用默认前景色，全周合计在分隔线下加粗。重定向 stdout 或设置 `NO_COLOR`、`LLMUSAGE_NO_COLOR` 时输出纯文本。窄终端先折叠两列缓存，再缩短来源名，数字保持完整。修复提示中的命令不带引号或句末标点，可直接复制。

加 `--verbose`（不可与 `--json-events` 同用）时，摘要改为一张十列闭合线框表：来源、文件、变更、跳过、读取事件、新增事件、库存事件、读取量、解析、写入（英语为 `SOURCE`、`FILES`、`CHANGED`、`SKIPPED`、`SEEN`、`COMMITTED`、`STORED`、`BYTES`、`PARSE`、`WRITE`）。它有外框、竖线、表头分隔和合计前分隔，每个来源一行；标签跟随 `lang`。已完成进度留在 stderr，不再成为重复的永久成功行。诊断只在底边框后按来源输出，来源故障与记录/accounting 信息分开。被保护或阻断的来源显示新增事件 0、保留的库存事件、变更 0、读取量 0、写入 0，文件列为只读覆盖发现的文件数。`skipped` 对文件型来源来自现有 cursor/fingerprint 证据，对 OpenCode 这种 DB 来源来自 SQLite 高水位 cursor；`committed` 是 SQLite 去重后本次新增写入数。重定向输出不含 ANSI，窄终端使用紧凑表头且不截断数值；完整数值仍可能超出极窄终端。参见[实际夹具输出示例](../guide/first-sync#导入所有来源)。

表格下方的记录诊断区分格式错误、超大记录、有意跳过和 accounting 异常。每个来源最多保留 8 个记录样本，摘要显示总数和未展示的样本数。同一个样本可以同时显示稳定原因码、定位值和安全文件名。JSONL 样本使用 `@` 标注非零字节偏移；ZCode 样本使用 `timestamp_ms=` 标注已有的毫秒时间戳定位值。不输出完整私有路径、路径哈希或记录正文。诊断中的 `skipped` 统计记录；表格中的 `SKIPPED` 统计文件。

Antigravity CLI 和 IDE 的产品表缺失、无记录或产品枚举为 0 时，可以按目录判定来源。已识别的空库会安静完成同步。本次导入的用量需要按目录归属时，每个受影响产品提示一次。`--verbose` 和 `source-status` 会展示代表性的原因及可定位的库文件名。分类总数包含重复原因，同一原因共用一个样本。库不可读或结构未知时，同步会报告故障并保留既有用量。

Codex 超过 4 MiB 上限的记录若前缀能证明不是 `token_count`（如超大用户消息或工具输出），会静默跳过且不计入跳过诊断，有界读取器继续处理后续 usage 记录；无法解析的 `token_count` 或未知前缀仍报告 `oversized` 故障。Pi、Oh My Pi 和 Cindy 的超限记录如果完整的 `usage` 落在 4 MiB 前缀内，会被恢复入库（Oh My Pi 把很大的 `providerPayload` 写在 `usage` 之后）；前缀能证明不是 assistant 消息的超限记录同样静默跳过。在此恢复逻辑之前已读过的行，可用 `llmusage sync --rebuild --source omp`（或 `pi` / `cindy`）补录。Antigravity 的 `metadata_unreadable` 故障会在同步时输出告警，带 `metadata_*` 原因码和完整原因，同时保存在 `llmusage logs --level warn` 中。Grok 的 `usageIsIncomplete` 记录保留已报告的 token 数值和 accounting 警告，解析器不会用 fallback 估计值替换已报告数值。这些信息类诊断不表示整个来源失败。

已跟踪的 Antigravity 数据库缺失等来源故障单独报告，不计入格式错误记录数。命令退出后，持久化来源状态仍保留故障。受阻来源保留已导入历史，不能被认证为无错误的 accounting 修复。文件库存反映最近一次完成的观察；持久化的 `live` 状态不保证路径当前仍存在。

记录诊断总数统计提示，不一定对应不同记录或失败来源。恢复提示默认保留历史：`k`/`K`、空输入、EOF、读取失败或两次非法输入都保留；只有满足上述终端/参数条件时，`r`/`R` 才明确接受丢失。提示区分保留事件、当前/新增输入、物理缺失、仍存在但超出范围的输入和不可读/发现不完整。这些覆盖计数不是精确的丢失事件估计；访问或发现失败必须修复后重试。

`WRITE` 表示已记录的 writer 经过时间。普通 shard 的计时包含 provider 映射、事务开始、reset、事实与 cursor 写入和 commit；host 前缀准备与内存中的 behavior 去重发生在该计时之前。Antigravity 分别记录每个产品的 apply 和 marker 写入时间，不含共享的组 reset、事务开始和 commit，因此分产品数值之和不能代表完整事务耗时。`PARSE` 是来源阶段总耗时扣除已记录 `WRITE` 后的余量，不能用来表示解析器 CPU 时间。`BYTES` 按各 reader 的输入口径统计，可能包含库存文件大小，不能用来表示物理磁盘读取量。

Antigravity 在发现 CLI、IDE 和 App 根目录并计算 fingerprint 后，检查已跟踪输入的覆盖情况。所有选中产品均受阻时，同步在解码 usage 前返回；预检仍执行文件系统操作。仅部分产品受阻时，继续跨根目录解码，以确定复制数据库和原生产品归属。

覆盖诊断区分物理缺失路径、存在但当前发现范围不包含的已跟踪路径（包括旧 JSON 输入或根目录变化），以及访问或发现失败。重试前应恢复受支持的原始输入，或修正根目录和访问配置。`--allow-lossy-rebuild` 仅与显式 rebuild 一起接受无法重建的历史损失；访问或发现失败仍阻止替换。覆盖检查失败不会推进 usage cursor 或最近一次成功库存观察。

### `llmusage remote`

```powershell
llmusage remote add <label> <ssh-target> [--command <path>]
llmusage remote list
llmusage remote remove <label>
llmusage remote sync
llmusage remote sync --host <label>
```

注册、列出、移除或导入 SSH 远端主机。`add` 会先探测 `ssh <target> <command> --version` 和 `remote handshake`，通过后才写入 host 行。`remote sync` 只走 importer，不跑本地 parser。`llmusage sync` 在本地 driver 之后包含策略允许的已注册 SSH 主机。

`remote list` 显示启停、最近成功联系、水位和状态。两种批量同步都会跳过停用主机。`remote sync --host <label>` 仅在本次联系指定主机。SSH 按每台主机自己的水位续传，本地最近天数不限制远端。

可以在 [SSH 设置](./sync-policy#管理-ssh-主机)中测试和启停主机。`remote add` 登记成功即启用。`remote remove` 保留已导入的历史，原标识下有历史时，更换目标请使用新标识。只有在移除时明确同时指定 `--delete-usage --yes` 才会删除该主机已导入的记录。

## 状态与诊断

### `llmusage status`

```powershell
llmusage status
```

输出人读的数据库、来源和最近运行摘要。

### `llmusage source-status`

```powershell
llmusage source-status
```

按主机分组输出解析器支持的来源与仅监控平台状态。每台主机只有只读三态：`never_contacted`、`unreachable`、`idle`。`live` 只出现在 sync 事件里。

使用 `llmusage sync --source antigravity_app` 导入 `~/.gemini/antigravity/conversations/*.db` 的已验证桌面元数据，设置 `GEMINI_CLI_HOME` 可替换基目录。使用 `llmusage daily --source antigravity_app --json --all` 查看桌面历史。桌面原件和 CLI 副本若保留相同的响应或提供方请求 ID 且各通道一致，该请求只计入桌面一次。CLI 新增的独立调用计入 CLI。原生导入是否改写 ID 仍待验证。

如需核对旧账，对相同日期范围分别运行三次 `daily --source <id> --json`。限定来源的同步若发现所有者变化，会提示运行无来源、无日期限制的 `llmusage sync`。先在隔离副本中保留三个产品的正规目录和已存数据库，再比较全量同步前后三端分项与合计。完整证据能复现旧记录时，同一事务会更正归属。App 根的原生枚举 1 与 22 均归属 `antigravity_app`；App 根缺失/未指定元数据或非 App 根下的枚举 22 归属未明，见 `source-status` 的 `unresolved_product_metadata` 并显示安全文件名。缺少原件或发生冲突时保留旧账。

SSH 分片接收端若是无法识别 `antigravity_app` 的旧版本，会拒绝列有该 ID 的流头。读取既有 CLI/IDE 时可指定对应来源，读取三端时需更新接收端。

### `llmusage diagnostics`

```powershell
llmusage diagnostics
llmusage diagnostics --out .\llmusage-diagnostics.json
llmusage diagnostics --forget-file <PATH> --source codex
```

输出机器可读诊断。`--forget-file` 会把源文件标记为 `deleted_by_user` 并移除 cursor 行。

### `llmusage doctor`

```powershell
llmusage doctor
llmusage doctor --json
llmusage doctor --refresh-pricing .\litellm-prices.json
```

执行健康检查。`--refresh-pricing <PATH>` 会校验完整的内部 v1、catalog v2 或原生 LiteLLM base snapshot，在 `~/.llmusage/pricing/` 下保存内容寻址副本，清除当前 overlay，并重算 event 成本；URL 会被拒绝。该参数替换完整 base，不是增量覆盖。

### `llmusage catalog`

```powershell
llmusage catalog apply .\pricing-overlay.json
llmusage catalog status
llmusage catalog status --json
llmusage catalog reset
```

`catalog apply` 校验并激活本地 v2 overlay。overlay 始终与记录的 base 合并，因此第二次 apply 不会叠加在上一个 effective catalog 上。已有 `id` 的模型会被完整替换；`remove_models` 引用未知 id 时会失败。激活会保存内容寻址的 base/overlay/effective 文件，先重算已落库 event 和 bucket 成本，再切换 catalog metadata。

`catalog status` 区分 base、可选 overlay 和 effective catalog。JSON 输出包含每层声明版本、运行时身份、schema 版本、文件、模型数、展开后的来源规则数和 `rebase_available`。

`catalog reset` 移除 overlay 并恢复它记录的 base。snapshot base 会继续固定；embedded base 会回到当前二进制内置目录。没有 overlay 时 reset 幂等成功。

最小 overlay：

```json
{
  "schema_version": 2,
  "kind": "overlay",
  "version": "team-pricing-2026-07",
  "models": [
    {
      "id": "team-model",
      "sources": ["codex", "opencode"],
      "matches": [
        { "value": "team-model", "mode": "exact" }
      ],
      "rates": {
        "default": {
          "input_per_mtok": 1.0,
          "cached_per_mtok": 0.1,
          "cache_creation_per_mtok": 1.25,
          "output_per_mtok": 6.0
        },
        "tiers": [
          {
            "name": "long_context",
            "prompt_tokens_above": 272000,
            "input_per_mtok": 2.0,
            "cached_per_mtok": 0.2,
            "cache_creation_per_mtok": 2.5,
            "output_per_mtok": 9.0
          }
        ]
      },
      "context_window": 1050000
    }
  ],
  "remove_models": []
}
```

`exact` 只匹配规范化后的完整模型 id；`family` 还接受 dash/dot 规范化后的家族后缀。exact 优先于 family，同模式下最长 matcher 优先。`version` 只用于审计，不控制文件路径。tier 阈值按单条 `usage_event` 的 input + cache-read + cache-creation token 选择；bucket 总量不会再次触发 tier。

### `llmusage logs`

```powershell
llmusage logs
llmusage logs --limit 50 --level warn
llmusage logs --command sync --json
```

查询本地结构化运行日志和 SQLite `run_log` 最近命令记录。过滤条件会应用到本地运行日志文件和 `run_log` 命令标签；不会倾倒 usage raw JSON、prompt 或 response。

## 本地界面命令

### `llmusage dash`

```powershell
llmusage dash
```

交互式终端 Dashboard。旧的隐藏 `tui` 命令是已废弃别名。两者在启动时读取当前运行时根目录的语言一次，覆盖九个面板、导航、帮助/设置、来源选择、同步覆盖层、额度和加载/空/错状态。修改 `lang` 后需退出重开，没有运行中语言开关。浏览器和桌面语言保持独立。

快捷键：`tab`/`shift-tab` 或 `1`-`9` 切换视图；`j`/`k`、方向键、Page Up/Page Down、Home/End 或鼠标滚轮选择行；`o` 循环可排序列，`O` 反转排序方向；`h`/`l` 在适用视图切换时间窗口；`s` 打开来源选择器；`r` 刷新 Dashboard 数据；`R` 切换数据自动刷新；`m` 切换 Usage 邮箱隐藏；`y` 打开来源同步 / 平台监控；`x` 通过现有 sync worker lock 按共享设置运行 sync；`?` 打开帮助/设置；`q` 退出。Daily/Monthly 按 Enter 打开明细、Esc 返回；Stats 按 Enter 选中日期，点击图格打开当天明细，Esc 关闭选择。

进入 Usage 时只获取[已启用服务商](./sync-policy#额度)的额度。选中账号的详情显示读数来源和 UTC 更新时间。缓存有效期默认 5 分钟。`r` 跳过时效检查，停用项仍不会读取凭据、发起请求或显示旧读数。没有返回读数的服务商会在账号表上方逐项显示状态。单项失败时保留其他读数，旧缓存中无法识别的错误原文会隐藏。`m` 会先核对权限再临时显示邮箱，离页后恢复隐藏。`R` 不轮询额度 API。现有 CLI 凭据只读，邮箱默认隐藏，provider/model/account 值保持原样。`y` 覆盖层展示来源同步与仅监控平台。`x` 不会自动接受有损重建。语言设置不改变快捷键、排序、选择、鼠标导航、主题或 NoColor 行为。

### `llmusage serve`

```powershell
llmusage serve
llmusage serve --port 37421
llmusage serve --public --no-open --port 37421
```

默认在 `127.0.0.1` 启动完整 Web Dashboard 和本地 JSON API。启动时保留已有用量并展示 token-accounting 警告，不会隐式 rebuild；无法解析的 legacy 来源不得阻止看板启动。`--public` 会绑定 `0.0.0.0`，但只暴露只读聚合 Dashboard allowlist（`/`、静态资源、`/api/dashboard` 和 `/api/health`）；projects、日志、diagnostics、jobs、行为/Explorer 明细和写操作仍只限 loopback。public 聚合视图不提供认证或 TLS。`--no-open` 会关闭浏览器启动；SSH 会话也会自动跳过浏览器启动。远程需要完整本地 API 时，应通过 SSH 隧道访问 loopback 监听。

SSH 也可以作为数据通道：`llmusage remote add` / `llmusage sync` 从用户自有主机拉取规范化 shard。这条路径与 Dashboard 隧道是分开的。

### `llmusage codex-tracer`

```powershell
llmusage codex-tracer
llmusage codex-tracer --port 9876
llmusage codex-tracer --no-open
llmusage codex-tracer --rebuild
```

启动只面向 Codex 的本地 Dashboard。它会从 `$CODEX_HOME/rollout/` 或 `~/.codex/rollout/` 读取 rollout JSONL，写入独立的 `codex-tracer.db`，并提供带细粒度 token 会计和线程追踪的专用浏览器界面。

### `llmusage export html`

```powershell
llmusage export html
llmusage export html --out .\llmusage-report
```

导出静态看板。`snapshot.json` 不含 `archive_root` 和 `cursor_key`，但保留游标状态和最近的失败记录。导出不会改变本机同步游标。

## 卸载

### `llmusage uninstall`

```powershell
llmusage uninstall
llmusage uninstall --purge
```

清理由旧版 llmusage 留下的 hook、plugin、wrapper 和原子写入残留。只移除 llmusage 自有条目，保留同级用户配置与历史备份；无清理对象时不会创建备份或 integration 审计行。从会安装 hook 的旧版本升级后，应执行一次本命令。`--purge` 还会删除运行时根目录及其中的用量数据库。
