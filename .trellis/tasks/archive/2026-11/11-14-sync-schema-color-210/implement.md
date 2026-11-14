# Implementation plan

1. 根据 schema 研究补充无对话内容的 fixture；定向运行，记录旧代码 `no such table: message` 的红灯证据。
2. 用户批准后已生成 v2 真样本：委派 trellis-implement 实现 legacy/v2 schema adapter、完成时间可见高水位、消息模型和内容工具映射；空库降级，未知 schema 仍失败；保留历史/幂等/recent/readonly/真实失败记录测试。
3. 同一实现者完成 runtime console WARN/ERROR 标签着色和 TTY/禁色/中英/NDJSON测试。
4. 主会话使用既有版本同步流程升级 2.1.0，更新双语说明；仅改自身包锁定元数据。
5. 先运行 `cargo test --locked --all-features --test sync -- --test-threads=1` 及相关 logging/CLI 定向测试；终端运行隔离夹具验证颜色/进度。使用真实本机 OpenCode DB做只读输入和临时 llmusage home验证不再缺表崩溃，不运行真实库 rebuild。
6. 主会话运行跨面 `just ci`；委派独立 trellis-check 对照 AC1-AC6审查并自修复授权文件，避免与实现者并发写相同文件。
7. 记录红绿测试、同类查询扫描、版本/锁文件检查、实际验收范围；更新必要 specs。用户未授权 commit/push/install/release，本次不执行。

## Phase transition

用户已明确回复“同意，按这个方案开始实现，修复后跑完相关测试和 just ci”，并主动生成 OpenCode v2 对话供测试。任务已 start，新增真样本使 v2 读取可实现，主会话已说明证据和实现边界。

## Validation scope

针对本次 schema/console/version 改动及直接回归；不扩展窗口/DPI/多平台原生矩阵。`just ci` 的现有失败需辨明是否预存，不能隐藏或虚称通过。
