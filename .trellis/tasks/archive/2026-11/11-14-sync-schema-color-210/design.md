# Design

## Parser boundary

在 `sync_opencode` 打开只读连接后、cursor anchor 校验和任何 shard commit 前查询 sqlite_schema，选择 legacy message/session/project 或 v2 session_message/session_v2/project。完全空库通过 SourceSyncStats.last_error 和既有 SourceFailure::Other 明确降级，保留原 cursor/history。未知/残缺 schema 和真实查询故障保留错误传播；旧格式可选 part 沿用原策略。

用户后续生成真实样本，v2 读取不再因缺证据阻塞。type 列选择 assistant、JSON model.id 选择模型，tokens 复用既有归一化，event_at 取 time.completed。仅导入已完成消息，v2 以完成时间作为可见高水位（对照既有 ZCode 完成语义），重启从边界时间 id 空串扫描，跳过已处理 id，避免同毫秒较小 id 丢失。保留实际 time_created 用于 archive，recent cutoff 独立过滤。anchor 使用所选 schema 的同一高水位表达式，不一致则走既有代际重置；历史 event key保持 opencode:<id>。不新增数据库迁移或公开 cursor字段。

v2 工具来自已完成消息 content(type=tool,name,id,state,time)；转换为既有 tool evidence 形状并复用隐私指纹/安全预览。shell 属于 Bash 分类，skill 输入 id 对应具名 skill。session_part 无已验证载荷，不能再单独扫描并重复计算；session 缓存总数不导入。所有工具和消息数据仍以既有 shard writer 同事务提交。公开 JSON/wire schema不变。

## Console boundary

在 runtime console formatter 的呈现层着色，不把 ANSI 写入 common/i18n 的纯文本投影或文件日志。stderr TTY 且未设置 NO_COLOR/LLMUSAGE_NO_COLOR 时为 WARN/ERROR 标签添加黄色/红色并立即 reset。保留现有 progress sink 完整行路由；stdout/文件/JSON 结构不变。支持两种界面语言，避免对正文做全局字符串替换。

## Version boundary

先检查 `just version-sync` 的实现，复用既有版本同步脚本；仅更新自身包和对应 lockfile 元数据，不运行无界 cargo update。README/中英 CLI 文档已有未提交改动，补丁必须基于现有文件做小范围修改。

## Compatibility and rollback

旧 OpenCode 解析、token accounting、cursor 格式及事件 key不变；无 DB schema migration。回滚只涉及代码和产品元数据，普通 sync 不清理不兼容来源历史。显式 rebuild 的原有风险契约不扩大。

## Approved implementation file surface

- `src/parsers/opencode.rs`、必要的 `src/parsers/behavior.rs`、feedback、sync notice i18n/summary 文件：schema adapter、工具分类、空库可见反馈。
- `src/runtime/logging.rs`：控制台标签着色及内部单测。
- `tests/sync/{main.rs,sources/opencode.rs}`、相关 CLI/进度/日志回归文件：真实失败 fixture 与回归。
- `src/store/mod.rs`：仅更新现有 OpenCode cursor 字段注释，记录 v2 完成时间语义；不修改字段或 schema。
- 通过请求的门禁所需的原有 help 工作前置修正：`src/commands/help.rs` 一行测试导入与格式，`tests/cli/reports.rs` 仅格式，`tests/cli/language.rs` 将 selector 测试改为实际入口 schema 和有效的带连字符参数值夹具；不更改 help 产品行为。
- 根及 desktop Cargo/package/Tauri 产品版本文件及锁文件、README.md/README.zh-CN.md、docs/reference/cli.md/docs/zh/reference/cli.md。
- 对应 source-sync/runtime-log/token-accounting specs、docs/agents/passive-source-candidates.md 与任务 research：记录验证后的契约和真实样本边界。

用户明确批准实施并提供真实 v2 数据用于测试；以上调整消除了原计划的“无样本”条件。仍不追加猜测式 token/成本语义。
