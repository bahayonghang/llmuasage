# 修复 serve 无法通过 Ctrl+C 退出

## Goal

Windows 用户运行 `llmusage serve` 后，能够用一次 Ctrl+C 结束前台服务、释放监听端口并返回终端。

## Background

- 用户在 Windows PowerShell、dev / v2.1.0 中运行默认 `llmusage serve`，看到 grok legacy accounting 警告和本地 Dashboard 地址，随后 Ctrl+C 和 Ctrl+D 都没有结束进程。
- 仓库起始提交为 `618f2f9`，工作区干净；PATH 指向 `C:/Users/lyh/.cargo/bin/llmusage.exe`。
- `src/commands/serve.rs:138` 已将 Tokio Ctrl+C 交给服务器 supervisor；`src/web/mod.rs:370` 已限制服务器 graceful shutdown 时间。仅增加信号处理器不能证明解决问题。
- 用户补充：在同一个终端使用 `serve --no-open` 时 Ctrl+C 能正常退出，将问题定位到自动打开浏览器路径。
- 对用户仍运行的 serve 控制台进行只读探测，发现输入模式为 `0x1f0`，processed / line / echo 均关闭；键盘 Ctrl+C 因此不会成为控制信号。Windows 浏览器启动器当前继承父控制台，需通过隔离 fixture 证明其能污染该共享输入状态。
- 通过 API 直接发送 CTRL_C_EVENT 的干净控制台探针能正常退出；它绕过键盘输入模式，不能作为用户按键路径通过的证据。
- 当前 Web server 合同规定 Ctrl+C 关闭；serve 不读 stdin。Ctrl+D 不是该服务的既有退出指令。

## Requirements

1. 通过隔离 Windows 进程/控制台复现并记录信号、启动子进程和服务关闭的实际顺序，再修改代码。
2. Windows 自动浏览器启动路径不得改变 serve 所在控制台的输入模式；一次键盘 Ctrl+C 能关闭已启动的 serve。
3. 保留服务器错误传播、有限关闭期限、serve run-log 生命周期，以及 `--no-open` / SSH 浏览器策略。
4. 保留 loopback / public 网络边界、来源同步与 legacy 历史保护语义。
5. 验证使用隔离 home / 临时 SQLite，不向用户控制台广播信号，不修改真实使用历史。

## Acceptance Criteria

- AC1：隔离 fixture 模拟会改变共享控制台模式的启动器；回归测试在修复前失败、修复后通过，覆盖浏览器启动边界。
- AC2：Windows 独立控制台/ConPTY 中启动服务、确认 HTTP 可用后发送一次键盘 Ctrl+C；进程在有限期限内结束，端口可重新绑定，运行记录正确结束。直接生成控制事件只作为额外对照。
- AC3：正常启动、`--no-open`、启动器失败、服务器提前退出/关闭超时的直接相关测试通过。
- AC4：Rust gate 通过；更新 CLI 说明时同步更新中英文 README 和对应 Dashboard 文档，并运行规定的跨表面 gate。

## Scope

处理 Windows serve 浏览器启动的控制台隔离、直接相关测试和文档。产品实现优先只修改 `src/commands/serve.rs`；不扩展到服务器或 Tokio runtime 重构。

不扩展 Ctrl+D/EOF 为退出功能，不执行 grok rebuild，不调整账务、数据库结构或网络暴露政策，不扩展到 codex-tracer 等其他命令。

## Authorization

用户明确要求“请创建 trellis 任务分析和修复”，已授权诊断、实现和验证。未授权 push、发布或修改真实使用数据。
在诊断证据和设计落盘后，用户进一步回复“按此方案实施”，批准 Windows 启动器隔离及其回归/原生验收；随后任务状态由 planning 切换为 in_progress。
