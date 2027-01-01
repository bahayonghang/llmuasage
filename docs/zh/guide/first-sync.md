# 第一次同步

`llmusage sync` 会把本地用量导入 SQLite。报表命令不会自动 sync；数据库过旧时需要先同步。

未设置语言的 profile 默认显示简体中文。运行 `llmusage setting` 后用方向键选择，按 Enter 保存，或在脚本中用 `llmusage setting language en` 切换为英语、`llmusage setting language zh` 切回中文。选择属于当前运行时根目录，也适用于新启动的 `dash`/`tui`；已运行的 TUI 需退出重开。profile 选择与非交互行为见[界面语言](../reference/cli#界面语言)。浏览器和桌面看板语言保持独立。

## 导入所有来源

未设置策略时，下面的命令会尝试所有已注册的解析器。已保存[共享同步设置](../reference/sync-policy)时只处理启用的本地来源。

```powershell
llmusage sync
```

人读进度写入 stderr。启动阶段已精简：schema 迁移合并为一行 `✓ 数据库 schema 已升级到 vN（…）`，只有获取同步工作锁耗时 1 秒及以上时才保留锁的那一行。已完成的进度行会被清理，不会在摘要上方重复出现。

最终 stdout 摘要在同步完成后从数据库读取最近 7 个本地自然日（含今天）的用量，查询、时间窗和时区与 `llmusage daily` 相同；没有新数据的重复同步也会显示整周。日期在最左列、最新在上；每个日期下按费用排序、每个来源一行，同一日期有多个来源时追加 `小计` 行。日期之间用分隔线，`合计` 覆盖整个时间窗。`sync --source X` 只统计该来源。费用后带 `*` 表示该行含未定价事件，费用为下限。最近一周没有用量时输出 `最近 7 天没有用量。`，不画表。其他时间范围请用 `llmusage daily --since/--until`。

表格下方的一行概括本轮同步：文件、读取事件、写入事件、读取量与解析/写库耗时。“写入”包含变更文件被重新导入的事件。未检测到的来源在诊断前合并为一行 `未检测到：`。用量查询失败时同步仍然成功：stderr 输出一行 `用量汇总不可用`，stdout 保留概要行与诊断。

下面是隔离 profile 的 stdout 节选。夹具包含 Codex、Claude 和 Grok 的记录。重复运行 `llmusage sync` 时，本次写入 0 条事件。同窗 `llmusage daily --json` 的三来源合计为 16,804,288 个 Token，表中显示为 `16.8m`。12 月 1 日三行输入显示值之和为 22.4k，原始整数之和为 22,408，因此小计显示为 `22.41k`。

```text
同步完成：
用量 · 最近 7 天（2026-11-25 → 2026-12-01，本地时间）
┌────────────┬────────┬────────┬──────┬──────────┬──────────┬──────────┬────────────┐
│ 日期       │ 来源   │   输入 │ 输出 │ 缓存写入 │ 缓存读取 │ 总 Token │ 费用 (USD) │
├────────────┼────────┼────────┼──────┼──────────┼──────────┼──────────┼────────────┤
│ 2026-12-01 │ claude │     1k │   2k │       1k │      999 │       5k │      $0.04 │
│            │ codex  │     1k │  999 │        0 │      500 │     2.5k │      $0.01 │
│            │ grok   │  20.4k │ 1.7k │        0 │    13.6k │    35.7k │     $0.00* │
│            │ 小计   │ 22.41k │ 4.7k │       1k │    15.1k │   43.21k │     $0.05* │
├────────────┼────────┼────────┼──────┼──────────┼──────────┼──────────┼────────────┤
│ 2026-11-30 │ codex  │ 15.76m │   1m │        0 │        0 │   16.76m │     $29.70 │
├────────────┼────────┼────────┼──────┼──────────┼──────────┼──────────┼────────────┤
│ 合计       │        │ 15.78m │   1m │       1k │    15.1k │    16.8m │    $29.75* │
└────────────┴────────┴────────┴──────┴──────────┴──────────┴──────────┴────────────┘
* 含未定价事件，费用为下限。
其他时间范围：llmusage daily --since YYYYMMDD --until YYYYMMDD
扫描 5 个文件（变更 0，跳过 5）· 读取 0 条事件 · 写入 0 条 · 0 B · 解析 24ms · 写库 0ms · 明细：--verbose
```

五个 Token 列从 1,000 起以十进制 `k/m/b` 缩写，最多保留两位小数。小计和全周合计都先按原始整数求和，再舍入显示。运行 `llmusage daily --json` 可看精确整数。来源名采用固定颜色，小计使用终端默认前景色，全周合计在分隔线下加粗。重定向输出或设置 `NO_COLOR`、`LLMUSAGE_NO_COLOR` 时显示纯文本。窄终端先折叠两列缓存，再缩短来源名。数字保持完整。

### 管线明细（`--verbose`）

`llmusage sync --verbose` 用按来源的管线明细表替代用量表：一张十列闭合线框表，两种语言保持相同的来源顺序、计数、单位和精度：

```text
同步完成：
┌───────┬──────┬──────┬──────┬──────────┬──────────┬──────────┬────────┬──────┬──────┐
│ 来源  │ 文件 │ 变更 │ 跳过 │ 读取事件 │ 新增事件 │ 库存事件 │ 读取量 │ 解析 │ 写入 │
├───────┼──────┼──────┼──────┼──────────┼──────────┼──────────┼────────┼──────┼──────┤
│ codex │    1 │    1 │    0 │        1 │        1 │        1 │  431 B │  7ms │  1ms │
├───────┼──────┼──────┼──────┼──────────┼──────────┼──────────┼────────┼──────┼──────┤
│ 合计  │    1 │    1 │    0 │        1 │        1 │        1 │  431 B │  7ms │  1ms │
└───────┴──────┴──────┴──────┴──────────┴──────────┴──────────┴────────┴──────┴──────┘
```

`--verbose` 与 `--json-events` 互斥；NDJSON 使用方读取 `source_finished.stats`，其中含 `inserted_usage`（本轮写入事件的各 token 字段、`cost_micro_usd`、`unpriced_events`）。

如果内置定价目录自上次运行后发生变化，bootstrap 会在扫描来源前重算历史事件价格。进度会显示新旧目录版本、已处理/总事件数、汇总桶对账和最终耗时。对未固定的内置目录，这是一轮一次性升级；目录已是最新或已固定时会跳过。

`--verbose` 明细表会按来源显示 `files`、`changed`、`skipped`、`seen`、`committed` 和 `stored_events`。对文件型来源，`skipped` 表示已保存的 cursor、文件大小、mtime、头部 fingerprint、尾部签名和 offset 证明文件未变化。对 OpenCode，`skipped` 表示 SQLite 高水位 cursor 没找到更新行。`committed` 是 SQLite 去重后本次新增写入数；`stored_events` 是数据库中的持久总量。

其余列表示来源、reader 口径读取量及已记录的解析/写入时间。读取量（`BYTES`）不是物理磁盘 I/O，解析（`PARSE`）不是解析器 CPU 时间，各来源解析/写入耗时之和也不是整个命令的墙钟耗时。详见[指标边界](../reference/cli#llmusage-sync)。

诊断在摘要之后按来源组织。来源故障与格式错误/超大记录、有意跳过记录、accounting 信息分开。每个来源最多显示 8 个记录样本及省略数量，保留稳定原因码和安全定位，不打印私有路径或记录正文。这些计数不是失败来源数，也不一定是不同记录数；表格的跳过列统计文件。

## 只导入一个来源

Antigravity CLI 的会话库可能还没有产品标识。已识别的空会话计零 token，同步安静完成。有用量的请求需要按目录判定来源时，摘要会说明用量计入哪个产品。同步后可运行 `llmusage source-status` 核对会话样本。

```powershell
llmusage sync --source codex
llmusage sync --source claude
llmusage sync --source opencode
llmusage sync --source antigravity
llmusage sync --source antigravity_ide
llmusage sync --source antigravity_app
llmusage sync --source kimi_code
llmusage sync --source pi
llmusage sync --source omp
llmusage sync --source grok
# gemini 不再作为来源 id；gemini-* 模型名保持不变
```

合法来源与 `cargo run -- --help` 一致：`codex`、`claude`、`opencode`、`antigravity`、`antigravity_ide`、`antigravity_app`、`kimi_code`、`pi`、`omp`、`cindy`、`grok`。`gemini` 不再作为来源 id；`gemini-*` 仍只是模型名前缀。

Kimi Code 读取 `~/.kimi-code/sessions/**/wire.jsonl`（或 `KIMI_CODE_HOME/sessions`），只导入显式 turn-scoped `usage.record`。它分别映射非缓存输入、输出、cache read 与 cache creation，保留 `kimi-code/k3` 等原始模型名，并忽略聚合、零 token、非 turn 和损坏记录。

Pi 读取 `~/.pi/agent/sessions`（或 `PI_AGENT_DIR`），来源为 `pi`。Oh My Pi 读取 `~/.omp/agent/sessions`，来源为 `omp`。Cindy 读取正式 `{config_dir}/Cindy/pi-agent-home/sessions` 与 `{config_dir}/CindyGlobal/pi-agent-home/sessions`，来源为 `cindy`；`LLMUSAGE_CINDY_SESSION_DIRS` 会替换这些根，且不读取 `PI_AGENT_DIR`。三者共用一份解析实现。路径重叠时 `pi` 优先于 Oh My Pi，Cindy 跳过已被二者占用的文件。Cindy 也不导入 `sessions/shared`。Assistant usage 会保留 input、output、cache read/write、权威 total 与诊断型 reasoning token。普通 `sync` 保留存量旧版 `pi` 历史并跳过其写入，仅含 Pi 文件时运行 `llmusage sync --rebuild --source pi` 修复。若旧账含 OMP 文件，单独重建 Pi 无法回放这些记录。备份运行目录并核对所有输入后再运行 `llmusage sync --rebuild`，该操作也会重建其他来源。完成修复后，普通 sync 可将 `.omp` 文件导入 `omp`；后续 provider、project、成本、行为回填使用 `llmusage sync --rebuild --source omp`。当前准入证据包含本机 Oh My Pi 样本和脱敏 Pi-compatible fixture；本机没有 Pi-only 样本，因此 Pi 专属格式变化仍是显式证据缺口。

Grok Build 只读取 `~/.grok/sessions/*/*/`（或 `GROK_HOME/sessions`）会话根目录下的 sidecar。1.0.45 的 `usage.json` 按轮号记录用量增量。同时存在的 `updates.jsonl` 完成事件须能与账本对上。文件写到一半或对应关系不明确时，保留原有事件与游标，待下次同步重试。旧会话可单独读取完成事件，只有上下文计数时保留总量近似值。2.x 写入格式仍待原生样本验证。成本保持 `unpriced`。任一 sidecar 变化会整体重放该会话。已跟踪文件缺失时，普通同步会保留旧行。显式同意有损重建只允许清除可归于缺失输入的历史。仍在原处的文件若已截短，重建会保留旧账。

其他平台可能在 `llmusage source-status` 或 `dash` 来源选择器中以仅监控候选出现。它们在具备脱敏 fixture、token 语义、sync-twice 测试、cursor/fingerprint 回归测试和隐私审查之前保持 parserless。

Reasonix 继续保持 monitor-only：当前 session JSONL 没有可重放的逐 turn usage 字段，旧 telemetry sidecar 又是可改写的累计汇总。把 sidecar 当事件导入会引入弱 cursor 语义和重复计数风险，因此不会把它作为 parser fallback。

## 输出 NDJSON 进度

```powershell
llmusage sync --json-events
```

该模式会在 stdout 输出 NDJSON 生命周期/进度事件。定价升级会依次增加 `pricing_upgrade_started`、节流后的 `pricing_upgrade_progress`、`pricing_bucket_reconcile_started` 和 `pricing_upgrade_finished`，适合 wrapper 或 UI adapter 使用。

此模式下 `lang` 仅改变人读 stderr 上下文；stdout NDJSON 的键、代码、枚举值和数值语义保持机器契约，不混入语言菜单或人读摘要。持久化诊断/文件日志及 SSH/HTTP payload 也保留原始规范值；人读控制台和受支持的日志回放跟随所选语言。

在终端中，已处理数、总数和百分比在同一行更新，随后切换到汇总桶对账。重定向 stderr 时会逐行输出纯文本进度。超过 30 秒的重算会在文件日志中留下一条告警。设置 `LLMUSAGE_LOG=info` 可记录各阶段，`debug` 可记录每页进度。

最终摘要列出本轮跳过的每个旧版计数来源及其保留的历史事件数。Grok 会检查发现的输入，并单列可复制的重建命令。如果输入缺失，请先恢复 `~/.grok/sessions` 下的原文件或修正 `GROK_HOME`，再运行该命令。

在来源导入期间取消同步时，摘要会显示已取消，并列出已经提交的写入结果。

## recent-ready 信号

```powershell
llmusage sync --recent-days 1
```

`--recent-days` 只导入 UTC 事件时间落在窗口内的记录（合法范围 `1..=3650`）。仅靠文件 metadata 无法安全排除旧记录时，文件型来源仍会读取并按事件时间过滤；OpenCode 会把 cutoff 下推到 SQLite 查询。限时导入不会推进全历史游标。要补回更早的事件，请在**设置 → 数据与同步 → 同步范围与并发**中清空最近天数并保存，再运行不带 `--recent-days` 的 `llmusage sync`。可用 `--parallelism 1..32` 设置 parser worker 上限。

## 安全重建

```powershell
llmusage sync --rebuild
```

`--rebuild` 重新解析所选来源。Antigravity 会先完整读取原生 SQLite，再原子替换有文件归属的 parser 历史，保留未归属的 hook 行。缺失真源默认拒绝重建；`--allow-lossy-rebuild` 只允许缺失文件造成的损失，不跳过不可读或解析失败的数据库。

Token 统计口径按 parser 来源单独记录版本。含旧口径行的数据库仍可读取。普通
`llmusage sync` 默认会保留所选旧版来源的历史、cursor 和 accounting marker，
跳过该来源的导入，并提示需要显式重建。只有 stdin、stdout、stderr 都是终端，且没有
`--json-events`、`--rebuild` 或任何生效的天数限制（含已存设置）时，才能确认接受 `antigravity` 或
`antigravity_ide` 的丢失并在本轮重建；其他旧记账来源
保持跳过。其他口径已更新的来源仍可同步。

恢复提示说明来源、保留的历史事件数、当前/新增输入，以及物理缺失、仍存在但超出发现范围、不可读或发现不完整的输入。这些是覆盖事实，不是精确的丢失事件预测。`k`/`K`、空输入、EOF、读取失败或两次非法输入默认保留历史；`r`/`R` 明确接受丢弃缺失或范围外输入对应的历史，只从当前可解析文件重建。不可读或发现不完整时，必须恢复访问后重试，接受丢失不能绕过保护。CLI `--allow-lossy-rebuild` 不会让普通 sync 自动重建。

恢复缺失的源文件后，显式重建受影响的来源：

```powershell
llmusage sync --rebuild --source codex
llmusage sync --rebuild --source claude
llmusage sync --rebuild --source opencode
llmusage sync --rebuild --source antigravity
llmusage sync --rebuild --source antigravity_ide
llmusage sync --rebuild --source kimi_code
llmusage sync --rebuild --source pi
llmusage sync --rebuild --source grok
```

Antigravity 的版本 2 历史必须先完成修复（通过交互提示或显式命令），才能导入版本 3 数据。
CLI 和 IDE 重建会先完整读取并暂存原生 SQLite 快照，再原子替换有文件归属的 parser 行并推进
accounting marker。暂存或事务失败时，原有记录和 marker 保持不变。未归属的 hook
时代记录仍按原口径计入历史总量，并显示保留历史的警告；这些记录不会被转换为版本 3。

来源仍需重建时，`source-status` 和 diagnostics 会返回 `legacy_token_accounting`、
`token_accounting_version` 和可执行的警告信息。显式修复成功后，普通全量同步或有界
同步才能重新导入该来源。

`llmusage serve` 会在绑定 Dashboard 端口前检测旧版 parser 来源，保留其历史并显示
统计口径警告，不会重建这些来源，即使其原始输入缺失或无法解析。历史报表仍可读取，
Dashboard 可以启动；这些来源的普通导入会继续跳过，直到完成显式修复。
`--allow-lossy-rebuild` 永远不会自动启用。

只有明确接受清掉不可重建历史时才使用：

```powershell
llmusage sync --rebuild --allow-lossy-rebuild
```

建议先诊断：

```powershell
llmusage diagnostics --out .\llmusage-diagnostics.json
```

## sync 写入什么

- `usage_event`：标准化来源事件。
- `usage_bucket_30m`：报表和 Dashboard 使用的 30 分钟 UTC 聚合。
- `usage_turn` 与 `usage_tool_call`：隐私边界内的行为事实。
- `source_file`：用于诊断的 live/missing/deleted 源文件状态。
- `source_cursor`：增量 cursor。
- `run_log` 与 `source_sync_status`：运行状态。

Token 质量标签来自来源 descriptor，不是运行时猜测：`precise` 来源保留 input、output、cache read、cache creation/write、reasoning 和 total 通道；`total_only` 不声称子通道精确；`estimated` 明确表示近似；仅监控或阻塞来源会显示为 unavailable/parserless，而不是被导入。

对 precise 来源，`input_tokens` 表示非缓存输入，缓存通道单独展示，parser 写入的
`total_tokens` 是报表和 Dashboard 的唯一总量依据。Reasoning 是诊断子通道；当上游
output 或 total 已包含它时，不会再次相加。
