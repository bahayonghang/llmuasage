# 双端概览验收样本（#62）

改前版本为本地 `dev` 的 `8a7dc019a428d58af98319d62ac336860065c0a5`。以下数字可独立核对首次截图、改后截图、趋势表和看板 CSV。

## 复现样本

```powershell
cargo run --features testing --example docs_dashboard_serve -- --port 0 --rows 96
```

本次分配的地址是 `http://127.0.0.1:6421/`，程序打印的临时根为 `%TEMP%\.tmpxdd75O\.llmusage`。重新运行时使用新打印的地址和目录。在服务存活时用 SQLite 在线备份取得一致副本，将目标命名为新目录下的 `llmusage.db`。副本通过 `PRAGMA integrity_check`。两端均选 UTC、2026-04-01 至 2026-04-04，包含端点；来源和模型均选全部。

| 来源 | 模型 | 事件 | 输入 | 缓存读 | 缓存写 | 输出 | 推理输出 | 总 Token |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Claude | claude-sonnet-4 | 32 | 412 | 32 | 48 | 225 | 16 | 733 |
| Codex | gpt-5 | 32 | 415 | 0 | 48 | 223 | 16 | 702 |
| OpenCode | o3 | 32 | 416 | 64 | 48 | 222 | 16 | 766 |
| 合计 | | 96 | 1,243 | 96 | 144 | 670 | 48 | **2,201** |

每日 24 条事件，从 4 月 1 日起依次为 544、554、550、553 Token。96 个半小时桶均采用静态定价，考虑缓存为 $0.01038135，未考虑缓存为 $0.01053975。种子事件表上的金额为零，网页首屏读取事件口径的紧凑汇总，估算成本显示 $0.00；桶汇总按上述非零值取整。对照时保留各入口的口径和精度。

## 会话联查用的派生样本

在上述合成库的另一份副本中执行以下 SQL，为 Codex 事件增加名称。它保留首屏各来源的事件数、日期、用量和价格，也保留其余两个来源作为非目标记录。两条会话的相似标签用于核对从排行进入日志时传入的键。合成样本未保存日志原文，展开时应显示缺失提示。

```sql
UPDATE usage_event
SET session_id = CASE WHEN CAST(substr(event_key, 15) AS INTEGER) < 69
                      THEN 'sky-session-a' ELSE 'sky-session-b' END,
    session_label = CASE WHEN CAST(substr(event_key, 15) AS INTEGER) < 69
                         THEN 'Sky session / review' ELSE 'Sky session / review follow-up' END
WHERE source = 'codex' AND event_key LIKE 'codex:fixture:%';

SELECT session_id, count(*), sum(total_tokens) FROM usage_event
WHERE source = 'codex' GROUP BY session_id ORDER BY session_id;
```

`sky-session-a` 应有 23 条、501 Token，排行传出的完整键为 `codex:sky-session-a`，日志第一页 20 条，第二页 3 条。`sky-session-b` 应有 9 条、201 Token。

## 改前实测

网页以该版本的 CLI 从隔离环境执行 `llmusage serve --no-open --port 0`，服务地址为 `127.0.0.1:1353`。进程使用上述合成运行根和空的来源探测目录。Edge Chromium 158.0.4370.45 使用全新 profile、UTC、DPR 1 和 100% 缩放。系统浅色中文开页，键盘切为深色英文后刷新，保存的选择生效。紧凑概览显示 96 个会话、96 次请求、2.2K Token、4 个活跃日及 6.5% 缓存读取占比。390px 首屏的筛选占满了可见高度，Token 读数落在下方。

[网页 1440×900 浅色中文](./screens/web-before-1440-light-zh.png) · [同尺寸深色英文（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-61/screens/web-before-1440-dark-en.png) · [720×900（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-61/screens/web-before-720-dark-en.png) · [390×844（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-61/screens/web-before-390-dark-en.png)

Windows 原版在创建窗口前以 101 退出。Tauri 2.11.5 加载 `tauri-plugin-single-instance` 2.4.4 配置时报告 `invalid type: map, expected unit`。为取得视觉基线，仅在此次构建设置 `TAURI_CONFIG={"plugins":{"single-instance":null}}`；沿用基线提交的 Rust 注册、样式和前端资源。实际 Tauri 窗口通过 IPC 返回 schema 24 及运行根 `D:/Temp/llmusage-s61-0c67ae67/native-before`。在 1280×800 客户区用键盘填写两个日期，确认 2,201 Token，主概览显示 $0.01，另列的事件汇总显示 $0.00。初次启动为深色中文；切到浅色英文后在新进程中恢复该语言、主题、日期及读数。系统显示缩放 125%（DPR 1.25），页面缩放 100%；720×800 客户区另外检查了横向导航。

[Windows 原生窗口及标题栏](./screens/native-before-frame.png) · [1280×800 深色中文（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-61/screens/native-before-dark.png) · [1280×800 浅色英文（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-61/screens/native-before-light.png) · [720×800 窄导航（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-61/screens/native-before-narrow.png)
