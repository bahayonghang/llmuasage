# Antigravity 桌面端、CLI 与 Grok Build 的本地用量读取

## 当前结论

2026-12-02 补充核实（基于 2026-12-01 基线）：App 根目录下的唯一 `source=22` 数据库与同日同目录 `source=1` 库共享相同的 `antigravity/builtin`、`jetski` 特征与 `conversation_summaries.db` `app_data_dir='antigravity'`，而 `antigravity-ide` 仅含 `source=1`；据此 App 根目录下的枚举 `22` 已归属为 `antigravity_app`（非 App 根下的 `22` 仍保持 `unresolved_product_metadata`），并在本地诊断中按正规产品目录解析安全文件名。本机 Grok 1.0.100 已恢复 `~/.grok/sessions/` 并新建 1 个空会话，但旧 92 个已跟踪 sidecar 仍缺失；库内 34 条历史记录已逐条核验均为精确 `:usage:` 逐轮事件且与 30m 桶一致。[发现逻辑](../../src/parsers/source_files.rs) · [产品判定](../../src/parsers/antigravity/decode.rs) · [现有同步契约](../spec/llmusage/backend/source-sync-contracts.md)

## Antigravity 的三个客户端

Google 将 App 列为独立桌面产品。官方文档在三套目录的 `brain/<conversationId>/.system_generated/logs/transcript.jsonl` 下描述会话文本。llmusage 的用量证据来自会话 SQLite 的 `gen_metadata.data` 和 `steps.metadata`。CLI 导入 App 会话时会复制历史，两个根里存在同一请求的场景需要覆盖。[Google 发布稿](https://antigravity.google/blog/introducing-google-antigravity-2) · [官方目录](https://antigravity.google/docs/hooks#common-input-fields) · [CLI 会话导入](https://antigravity.google/docs/cli/commands/resume/) · [仓库 ADR 0017](../../docs/adr/0017-antigravity-native-accounting.md)

| 产品与本机版本 | 默认目录，相对于 `~/.gemini/` | 本次仅检查主库得到的结果 |
| --- | --- | --- |
| 独立 App 2.36.0 | `antigravity/conversations/` | 452 个 `.db`。451 个 `trajectory_meta.source=1`，另一个为 `22`。发现 4 个非空 WAL。 |
| CLI 1.5.20 | `antigravity-cli/conversations/` | 181 个 `.db`。175 个为 `17`，6 个为 `0`。这 6 个主库合计零条 generation 和带 metadata 的 step。 |
| IDE 2.9.0 | `antigravity-ide/conversations/` | 81 个 `.db`，均为 `1`。保留现有 IDE 来源和回归覆盖。 |

这次三个根之间未见桌面库与另两根同名。文件名无法排除客户端复制历史；非空 WAL 也可能含主库之外的提交。2026-09-19 的同一桌面目录曾混有 `.db` 和 `.pb`，当时抽选的 8 个 DB 均未成功解码。文件数只证明发现范围，历史 `.pb` 和备份目录仍需单独的格式证据。[历史原始盘点](archive/2026-09/09-19-upstream-antigravity-token-statistics/research/native-sqlite-findings.md) · [Google 对数据库、WAL、压缩备份的说明](https://antigravity.google/docs/cli/conversations/)

从本机 App 的 `resources/bin/language_server.exe` 和 CLI 的 `agy.exe` 读取内嵌 protobuf 描述符，两份 `ModelUsageStats` 都显示 `#1=model`、`#2=input_tokens`、`#4=cache_write_tokens`、`#5=cache_read_tokens`、`#9=thinking_output_tokens`、`#10=response_output_tokens`。`#3=output_tokens` 是输出小计。`ChatModelMetadata` 的 usage/retry 为 `#4/#17`，`CortexStepMetadata` 为 `#9/#28`。`CortexTrajectorySource` 定义 `0=UNSPECIFIED`、`1=CASCADE_CLIENT`、`16=SUBAGENT`、`17=CLI`、`21=GEMINI_APP`、`22=VSCODE`。这解释了为什么单看 `1` 或名字相近的 `21` 无法识别桌面 App。复查可按既有描述符提取方法核对二进制 SHA-256，App 为 `a8895eeba5c358b02ef369ce239e334aa4627b2a4e95763497b5242e098ebdee`，CLI 为 `60c16388d756f661f0286eef2a1911bda8d6e4ed82e810eee528803b2fed709d`。[提取方法与历史原生对账](archive/2026-09/09-19-upstream-antigravity-token-statistics/research/native-semantic-validation.md) · [已脱敏 fixture](../../tests/fixtures/antigravity-native-usage.json)

现有 SQLite 口径为 `total=#2+#4+#5+#9+#10`，完整记录满足 `#3=#9+#10`。优先采用各次重试的用量，用响应、消息等稳定身份合并 generation/step 镜像。Google 的 CLI headless 协议可作另一项核对：官方连续两轮示例中，第二个 step 的 input 为 278、output 为 4、cache read 为 30214、total 为 282，随后 `result` 的累计总数从 30388 增至 30670。对照时应逐字段核对并区分本步与累计值，否则会把 cache 或前序步骤算两次。[仓库计数契约](../spec/llmusage/backend/token-accounting-contracts.md) · [Google headless 示例](https://antigravity.google/docs/cli/headless/)

## xAI Grok Build 的版本差异

- 官方 2.0.5 于 2026-11-30 发布，统一版采用 Cursor 的新 agent harness。官方说明切换版本会保留会话，默认路径为 `~/.grok/sessions/`，由 `GROK_HOME` 覆盖根目录。这些文档确认切换后磁盘上的会话会保留。2.0 的逐轮用量文件模式仍需另行验证。另一个 `superagent-ai/grok-cli` 是独立社区项目。[变更日志](https://grok.com/product/build/changelog) · [升级说明](https://docs.grok.com/build/whats-new) · [Sessions](https://docs.grok.com/build/features/sessions) · [设置参考](https://docs.grok.com/build/settings/reference) · [社区项目自述](https://github.com/superagent-ai/grok-cli)
- xAI 于 2026-09-29 提交的公开实现使用 `sessions/<编码工作目录>/<会话 ID>/usage.json`。该账本顶层含 `sessionId`、`updatedAt`、`session` 和 `turns`，每轮含 `turnNumber`、`endedAt` 和扁平的用量字段。`grok usage <id> [turn]` 可供该版本逐轮核对；`session` 总数包含 fork/resume 继承历史。相同进程中同一轮可能更新，子代理用量也可计入父级账本。验证新读取路径时应覆盖重复快照、分叉和父子会话，整份账本不能再与事件流相加。[文件名](https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-grok-shell/src/session/storage/mod.rs#L34) · [账本结构与更新](https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-grok-shell/src/session/usage_file.rs) · [官方会话手册](https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-grok-pager/docs/user-guide/17-sessions.md#the-grok-usage-subcommand) · [父子账本](https://github.com/xai-org/grok-build/blob/2bdd1d6a6369de0e8c68132ea4539e9abd9e14a8/crates/codegen/xai-chat-state/src/usage.rs)
- llmusage 当前只读取固定两级下的 `updates.jsonl`、`signals.json`、`summary.json`、`events.jsonl`。优先取 `turn_completed` 的 `params.update.usage`，信任 `totalTokens`，缺失时用 `inputTokens+outputTokens`。输入扣除 `cachedReadTokens` 和 `cacheCreationTokens` 并在零处截断，输出保留已含的 reasoning。整场没有可用逐轮事件时才使用旧的 `_meta.totalTokens` 与 signals 回退。仓库已有 Windows 原生旧版样本支持此口径；仅见上下文占用的回退只能标为总量近似证据。[解析器](../../src/parsers/grok.rs) · [历史样本核查](archive/2026-08/08-21-grok-turn-usage/research/grok-turn-usage-evidence.md) · [计数契约](../spec/llmusage/backend/token-accounting-contracts.md)
- 本机未设置 `GROK_HOME`，标准会话目录缺失。库内有 34 条 Grok 历史记录，92 个已跟踪 sidecar 全部缺失。当前无法用同一批文件重建原账，也无法从本机样本判定 2.0 新会话的结构。获取可注明版本、带一次已完成用量的脱敏样本之后，再决定 2.0 的发现规则和账本优先级。[现有历史保护](../spec/llmusage/backend/source-sync-contracts.md) · [被动解析器接入条件](../../docs/agents/passive-parser-onboarding.md)

## 修复验收建议

1. Antigravity 用桌面、CLI、IDE 的正常、空、中断、重试样本独立对账。覆盖桌面及 IDE 共享 `1`、桌面根的 `22`、CLI 的 `0`、WAL 独占变化，以及跨根复制时同一请求只记一次。对不能证明归属的输入验证其诊断和历史保留行为，避免一份异类库造成整组冻结或静默误记。[原生计数决策](../../docs/adr/0017-antigravity-native-accounting.md) · [现有集成测试](../../tests/sync/sources/antigravity.rs)
2. Grok 分别对旧有逐轮事件、只有旧累计值、带 `usage.json` 的已知版本及目标 2.0 样本验收。用同一输入重复同步，验证输出时间、模型、各通道和总量；覆盖同一轮更新、会话分叉和缺失 sidecar。当前源文件缺失时，普通同步跳过、保留用量和游标，继续其他来源；不自动重建。用隔离数据验证现有显式修复与缺失文件保护。[Grok 集成测试](../../tests/sync/sources/grok.rs) · [旧账与显式修复契约](../spec/llmusage/backend/token-accounting-contracts.md)
3. Antigravity 的普通同步沿用已有产品级修复边界。仅在三路均为终端、未带 `--json-events`、`--rebuild`、`--recent-days` 且用户明确接受时，允许对所确认的现有产品处理可接受的文件缺失。发现不完整、不可读、解码失败或取消都应保留旧账，hook 时代无路径记录继续保留。验证须检查事务后的事件、游标与口径标记。[同步契约](../spec/llmusage/backend/source-sync-contracts.md) · [计数契约](../spec/llmusage/backend/token-accounting-contracts.md)
