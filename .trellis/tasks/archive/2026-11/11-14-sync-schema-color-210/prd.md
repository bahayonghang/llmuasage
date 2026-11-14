# 修复 sync 缺表失败、日志着色并升级 2.1.0

## Goal

普通 sync 不再因 OpenCode v2 SQLite 表结构中止，基于用户新生成的真实样本导入已完成消息的用量及工具事实；控制台 WARN/ERROR 标签可辨识，产品版本统一为 2.1.0。

## Background

- 用户报告 2.0.1 普通 sync 先提示 grok legacy，再以 `no such table: message` 失败。
- `src/parsers/opencode.rs:132` 仅验证数据库能否打开；锚点查询（:443）及分页查询（:409）直接依赖旧表。SQLite 可打开不代表 schema 兼容。
- 最初只读 schema 检查确认新表为空；用户批准实施后，主动用 OpenCode v2 生成对话供测试，现为 20 条消息、14 条已完成 assistant、1 个会话。只读取结构和 token/model/time 元数据，不复制对话内容。
- `docs/agents/passive-parser-onboarding.md` 的样本前提现已满足：tokens 与旧格式一致，角色来自 type 列，model 为对象，19 个工具事实位于 content 数组；session_part 为空。继续保持原 token accounting 口径，不推测 reasoning 口径变更。
- 工作区已有 help/中文输出改动；本任务须保留，重叠 README/CLI 文档仅追加本任务必要变更。

## Requirements

- R1：解析前识别旧版和已确认的 v2 schema；v2 导入已完成 assistant 消息，正确读取 model.id、token 通道、时间、会话和内容中的工具调用。空/未初始化库明确降级，其他来源继续同步。
- R2：保留既有 OpenCode 历史，分页高水位和幂等性可续跑；未完成 v2 消息不得固化部分 token，完成后可以导入。同毫秒补入较小 id 的消息不可遗漏。recent-window 不写 cursor；源 DB 全程只读，不自动 rebuild。
- R3：识别 `message`、`session`、`project` 的缺失边界；未知/残缺 schema 仍明确失败，不扩大为吞掉任意 SQL 错误。可选 `part` 缺失保持现有兼容性。
- R4：交互 stderr 的 WARN/警告标签黄色、ERROR/错误标签红色。重定向、禁色变量及机器输出保持纯文本/原结构；文件 NDJSON 不含颜色控制码，正文不染色。
- R5：CLI、desktop/Tauri 产品元数据、对应 lockfile 的本地包条目、README 与 CLI 文档中的当前版本统一为 2.1.0。第三方依赖版本及历史版本说明不改。

## Acceptance Criteria

- AC1（R1-R3）：v2 fixture 在旧代码复现缺表错误，修复后正确导入消息/模型/工具/各 token 通道，二次同步无重复；空库降级可见且正常完成其他来源；旧 schema 幂等、替换库和可选 part 测试继续通过。
- AC2（R2）：覆盖 legacy→v2 代际切换并保留历史；未完成→完成、同时间较小 id、recent-window/后续完整同步、分页、raw archive 和只读边界。真实源与临时 llmusage home 的归一化计数/总数一致，二次同步为零新增。
- AC3（R3）：现有未知/损坏 schema 的失败作业和运行日志测试继续通过；缺 session/project 的未知/残缺结构明确失败。
- AC4（R4）：中英 WARN/ERROR 颜色、重定向无 ANSI、禁色、结构化日志无 ANSI、进度行边界均验证；终端实际运行提供可观察证据。
- AC5（R5）：`--version` 为 2.1.0，产品版本同步检查通过，无第三方依赖升级。
- AC6：相关定向回归先通过，再运行跨面 `just ci`；报告实际通过范围及环境阻碍。

## Out of Scope

- 未经样本证明的新格式字段、session 缓存总量导入、reasoning/成本口径改造、多数据库合并或发现顺序调整。
- grok legacy 历史重建、用户数据删除、安装/发布、提交/推送，以及已有 help 任务的实现变更。
