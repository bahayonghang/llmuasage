# 架构说明

本页说明当前架构形态。设计决策见 [ADR](../adr/)，历史产品计划见 [PRD 历史档案](../prd/)。

## 运行时目录

运行时状态默认在 `~/.llmusage/`，可用 `LLMUSAGE_HOME` 覆盖。CLI 还可用 `--home <PATH>` 为本次命令指定优先级更高的目录。

- `llmusage.db` 保存 schema metadata、cursor、event、30 分钟 bucket、行为事实、项目元数据、source-file 诊断、价格元信息、worker lock 元信息和 run log。历史 `trigger_state` 与 `integration_install` 表只为旧库兼容而保留；只有实际遗留清理会追加 integration 审计行。
- `codex-tracer.db` 是 `llmusage codex-tracer` 的独立 SQLite 文件。它不是 `SyncShard` 写入目标，也不并入主 `Store`。
- `exports/` 保存静态 HTML 报告。
- `backups/` 保留历史集成配置备份以及价格/数据库恢复材料。
- `pricing/` 保存由 `catalog` 或 `doctor --refresh-pricing` 激活的内容寻址 base、overlay 和 effective 价格目录。

## Source Registry

`SourceKind` 当前包含 Codex、Claude、OpenCode、Antigravity CLI/IDE/App、Kimi Code、Pi、Oh My Pi、Cindy 与 Grok Build。`antigravity`、`antigravity_ide`、`antigravity_app`、`kimi_code`、`pi`、`omp`、`cindy`、`grok` 是稳定 CLI/API/SQLite 来源 id；`gemini-*` 字符串仍只是模型 id。

`SourceDescriptor` 是来源能力注册表，声明每个来源的稳定 id、别名、parser/passive-probe 能力、token 质量标签和本地隐私边界。Registry 是 parser 与 descriptor 的唯一 fan-out 点：

- `registered_parsers()` 驱动 `llmusage sync`。
- `registered_source_descriptors()` 驱动 capability/status 语义，并用测试防止 parser 漂移。

新增来源意味着新增 `SourceKind` variant 和 descriptor。只有 descriptor 的能力声明与测试证据支持时，才新增 parser。Passive reader 写入 usage 行之前还必须具备真实本地样本、fixture 覆盖、sync-twice 幂等、cursor/rebuild 行为、token 质量声明和隐私审查。Antigravity CLI、IDE 与 App 共享 SQLite decoder，并使用独立 source id；显式分阶段重建保留 hook 历史，见 [ADR 0017](../../adr/0017-antigravity-native-accounting)。

`PlatformMonitorDescriptor` 是更宽的监控目录：既描述 Kimi Code、Pi、Oh My Pi、Cindy、Grok Build、ZCode、Antigravity CLI、DeepSeek Harness 这类已注册 passive 来源，也描述 Reasonix、Gemini CLI、Cursor、Copilot、Zed、Kiro、Goose、Kimi shell/Qwen、Roo/Kilo/Cline、Codebuff、Crush、Warp/Oz、Amp、Hermes 和 Trae 等 parserless 候选。Monitor descriptor 可以在 `source-status` 与 `dash` 中展示 detected/unavailable 根目录、parser 支持状态、隐私类别、token 质量和下一步动作；只有同时具备已注册 `SourceKind` 与 parser 的 descriptor 才能写入 usage 行。

## 同步流程

1. 用户或进程内 Dashboard job 运行 `llmusage sync`。
2. 命令 bootstrap/migrate SQLite，并获取本地 `worker_lock`。
3. sync 按来源顺序执行注册的被动 parser：Codex、Claude、OpenCode、Kimi Code、Pi、Oh My Pi、Cindy、Grok Build。Antigravity CLI/IDE/App 原生 SQLite 按来源族解析并提交；hook 历史继续可见。
4. 每个 parser 产出 `SyncShard`。
5. `SyncRunWriter::commit_shard` 执行 reset、event 写入、cursor 写入、raw archive 写入、行为事实写入和 source-file 标记。
6. Store 保存 per-source sync status 与 run-log 记录。

`SyncShard` 是 parser/writer 边界。Parser 不直接写 SQLite。

重复 sync 工作通过每个来源自己的 cursor 避免。Codex、Claude、Kimi Code、Pi、Oh My Pi 和 Grok Build 会在重解析前比较文件大小、mtime、头部 fingerprint、尾部签名和 offset；OpenCode 会比较 DB 身份和 message 高水位 cursor。Kimi 只导入 turn-scoped `usage.record`；Pi 读取 `~/.pi/agent/sessions`（或 `PI_AGENT_DIR`）记为 `pi`，Oh My Pi 读取 `~/.omp/agent/sessions` 记为 `omp`，Cindy 读取正式 profile 的 `pi-agent-home/sessions` 记为 `cindy`，共用一份解析实现，路径重叠归 `pi`，其次归 `omp`。两者以上游 total 为权威，并把 reasoning 保持为独立诊断通道。Grok 只扫描会话根 sidecar，任一 sidecar 变化时整体重放会话，核对 1.0.45 逐轮账本与完成事件（旧会话可回退为总量近似值），成本保持 unpriced。Sync stats 会把未变化工作显示为 skipped，把变化 artifact 显示为 parsed，把本次新增写入显示为 committed，把数据库持久总量显示为 stored events。

## Codex Tracer sidecar

`llmusage codex-tracer` 是独立 sidecar。它读取 Codex JSONL，并把状态写入同一运行时根目录下的 `codex-tracer.db`。它不产出 `SyncShard`，也不走主库 `llmusage.db` 的用量导入路径。不要把它并入 `Store`。

## 查询与 Dashboard 流程

报表命令、TUI（`llmusage dash`，隐藏的 `tui` 命令是 `dash` 的废弃别名）、网页看板、Windows 桌面应用和 HTML 导出都通过查询层读取本地 SQLite。

TUI Usage 在本机已有凭证文件时，可以向供应商端点发送只读配额请求（Claude、Codex、Grok Build、Kimi）。拉取器不会刷新 token、改写凭证文件、创建账号，也不会上传用量事件。

`Dashboard::snapshot(&QueryFilter)` 是看板的主要接口。`llmusage serve` 优先使用 `/api/dashboard`，通过一个核心快照加载概览、趋势序列、模型/来源/项目/成本排行、运行状态、诊断和默认用量分析数据。活动类型（`activity`）、工具使用（`tools`）、优化建议（`optimize`）、用量分析（`explorer`）和模型对比（`compare`）在来源明细不可用或查询超时时可以独立降级。

自定义用量分析查询使用 `Dashboard::explorer(&ExplorerQuery)` 和 `/api/explorer` 接口。用量分析叠加在固定看板快照之上：它支持时间粒度、指标、分组维度、结果上限、会话、工具和 Token 类型筛选，但仍返回后端聚合后的行与序列，不让浏览器透视原始事件。查询层会根据所选指标和维度选择事件、轮次或工具归因策略；每个响应都携带 `normalized`、`no_data`、`degraded` 或 `unsupported` 等内部能力状态。

### Windows 为什么只保留一个原生客户端

[Windows 桌面应用](../dashboard/#桌面应用)直接链接根目录的 `llmusage` 库。GPUI 负责交互和展示，后台线程调用 `Dashboard` 和 `Store` 读取本地数据，通过进程内的 `JobRegistry` 执行同步。各端因此共用范围计算、定价、归因和写入锁逻辑。桌面端不需要 CLI 子进程、看板服务器、WebView 或常驻服务。

保留两套桌面端意味着要分别维护筛选和导航状态，还得保留命令桥接、两套打包流程和兼容性测试。需要[回退](../guide/install-and-init#windows-桌面应用)时用留存的旧安装包。浏览器看板和离线快照仍用内嵌的网页资源，不依赖 Windows 客户端。

`desktop/native/Cargo.toml` 和同目录的锁文件属于独立的 Rust 包，桌面工具链为 1.100.1。GPUI 不进入根包依赖树，根目录开发工具链仍为 1.97.0，核心库最低支持 Rust 1.95。

## 价格目录流程

内置 `pricing/static-v2.json` 是默认 base，当前身份为 `static-v3`，统一保存稳定模型 id、来源展开、exact/family matcher、默认/阈值费率和上下文窗口，并覆盖 GPT-6 Astra、Claude Fable 5.1 与 Claude Mythos 5.1。Parser 写入 SQLite 的原始模型字符串不变。

可选用户层是通过 `catalog apply` 显式激活的 v2 `overlay`。合并顺序固定：校验 base，执行严格 `remove_models`，按稳定 id 完整替换或追加定义，最后校验 effective catalog。不做字段级深合并。Exact matcher 优先于 family matcher，同模式下更长 matcher 优先。

`~/.llmusage/pricing/` 下的目录文件使用 SHA-256 文件名：

- `base-<sha256>.json`：固定的 base 副本；
- `overlays/overlay-<sha256>.json`：用户 overlay；
- `effective-<sha256>.json`：规范化合并后的目录。

SQLite meta 记录 active、base、overlay 的身份和文件。已选择文件缺失、被修改或无效时会 fail closed，不会回退内置目录。apply 先写入并校验文件，再逐条重算 `usage_event`、协调 30 分钟 bucket 定价，最后在一个事务中切换全部 catalog metadata。`doctor --refresh-pricing` 复用同一激活服务导入完整 base snapshot。

阈值费率按 event 的 input + cache-read + cache-creation token 选择。Bucket 和报表只汇总已落库 event 成本。Context-pressure 查询加载当前活动目录，因此配置模型会使用其配置的上下文窗口。

## 行为事实

当前版本增加了标准化行为表：

- `usage_turn`：活动类型、优化建议、模型对比和轮次型用量分析查询使用的轮次级明细。
- `usage_tool_call`：工具使用、优化建议、模型对比和工具归因型用量分析查询使用的有限工具/操作明细。

隐私边界：行为事实不得保存完整 prompt、完整 assistant 文本或文件内容。`safe_preview` 只能是有界展示文本。

## Store façade

`Store` 是 paths、connections、worker locks、bootstrap、rebuild/reset 和 sync writer 创建的 façade。领域 store 通过 borrowed view 暴露，例如 `CursorStore`、`HostStore`、`RunLog`、`SyncStatusStore`、`SourceFileStore`。当前没有活动 hook worker 或 trigger-state 写入 API。

## JobRegistry

`JobRegistry` 是供 library/web adapter 使用的进程内 sync job registry。它提供 start/get/cancel snapshots，但不是跨进程持久队列。持久恢复仍来自 SQLite usage 行、cursor、source-file diagnostics 和 run logs。

## Schema migrations

Schema migration 显式按版本推进。当前线包含：

- 原始 usage 表的 baseline migration，
- cache/cost/pricing 元数据，
- source-file state，
- raw archive opt-in，
- worker lock metadata，
- Antigravity 来源注册，
- active/base/overlay 价格目录元数据，
- 行为事实表，
- v13 `gemini` → `antigravity` 来源 id cutover，
- 对历史 `source_sync_status.stored_events` 漂移的兼容修复。

`schema_version` 本身不被当成完整安全证明；部署数据库发生漂移时，可以通过幂等兼容 migration 修复。

## 本地优先保证

- 不生成 device token。
- 不登录账号。
- 不建立上传队列。
- 用量事件、报表、浏览器 Dashboard 和 HTML 导出都留在本地 SQLite。llmusage 不上传用量数据。
- TUI Usage 和桌面额度页共用[只读额度查询与本地缓存](../safety/#不上传什么)。统计刷新不轮询额度。
- 价格目录同步会自动拉取公开价表而绝不上传用量；手动价格目录激活（`catalog apply`/`doctor`）只读取用户提供的本地 JSON 文件。
- 浏览器 Dashboard 默认绑定 `127.0.0.1`；`serve --public` 会显式改为监听 `0.0.0.0`，但不会添加认证或 TLS。
