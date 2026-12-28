# #98 与 #116 窗口样本重放

在仓库根执行。夹具、程序和 Rust 探针按 [#98 基线报告](../../docs/reports/spec-97/98.md) 重建。只向新文件写结果。

```bash
E=../llmusage-spec-97-evidence
S=scripts/spec-97
F=docs/reports/spec-97/98.json
python -B "$S/compare.py" "$F" "$E/98/read-check.json" --scope rust --baseline-only --rust "$E/98/base/samples.jsonl"
python -B "$S/compare.py" "$F" "$E/98/window-check.json" --scope windows --baseline-only --windows "$E/98/scenarios.jsonl"
python -B "$S/compare.py" "$F" "$E/116/paired.json" --rust "$E/116/pair/samples.jsonl" --windows "$E/116/scenarios.jsonl"
```

窗口命令需要另行采集的前台事件。当前 `frames.py` 能记录语义回执、像素观察上界和空闲 DXGI 跟踪，单独运行它不能生成完整的窗口计时。缺少实际显示、查询和布局事件时保留未测状态。单元测试用临时合成数据验证比较器，不能计入基线。

## 文件关联

- `--windows` 所在目录是证据根。每行对应一次尝试，保留失败和超时。沿用同机 AB／BA 轮次与冻结的 `window` 场景、`oracle` 和 `metrics`。联合比较时两份 JSONL 的 `device` 一致。
- 每行的 `evidence` 为根目录内唯一的相对 JSON 路径，例如 `edge-01-base/records.next.json`。同目录保留原版 `frames.py` 的 `receipt.json`，空闲场景另存 `dxgi.json`。文件名使用字母、数字、点、下划线和短横线，禁止链接或目录回退。行内 `evidence_sha256` 对应原始事件文件的字节摘要。事件文件的 `receipt_sha256` 和空闲专用 `dxgi_sha256` 同理。
- 事件文件与行逐项匹配 `profile`、`scenario`、`round`、`side`、`device`、`clock`、`oracle`、`present_source`、`ok`、`foreground`、`unobscured`、`lost`。文件另存本次实际观察的 `result`，逐值核对冻结场景的 `reference`，保留整数精度。
- 事件文件用 `exe_sha256`、`pid`、`hwnd` 绑定同一次启动。用 `replay_start_qpc_ns` 关联回执中同名操作的 `start_qpc_ns`。空闲关联该次启动的 `cold.overview`。一个回执可包含不同操作。基准程序摘要取冻结清单的 `release.desktop`。同组比较固定驱动、每侧程序、DPI 和 1280×800 逻辑客户区。

同一规模、版本侧和轮次的 `cold.overview` 与 `overview.trend` 共享同一份启动回执、操作发起时间和进程创建 QPC 事件。两项均从进程创建计时。完整趋势可与正确总览同帧显示，也可更晚显示。时间先后按原始事件判断，不依赖清单里两个场景的书写顺序。

`sync.finish` 和同一回执的 `sync.start` 使用同一次同步输入。计时从该输入送达开始，送达时刻必须介于发起输入和首次观察到同步忙碌状态之间。终态的 UIA 观察时间不能用于延后计时起点。

## 原始事件

非空闲事件来自同一窗口、同一请求的显示跟踪（`etw_displayed` 或 `presentmon_displayed`）。在 `events_qpc_ns` 内保留 QPC 整数纳秒。行内毫秒值由下表端点差除以 1,000,000 得到，不预先舍入。仅提供该场景所需的端点。

| 指标 | 开始 | 结束 |
| --- | --- | --- |
| content_ms | start，进程创建或输入送达 | content，正确内容首次显示 |
| feedback_ms | start | feedback，相关反馈首次显示 |
| query_ms | query_start | query_end |
| migration_ms | migration_start | migration_end |
| layout_paint_ms | layout | paint |
| present_ms | paint | content |

回执的操作发起与 UIA 观察时间仅用于核对输入或创建事件所属的操作。保留原始跟踪供独立审查，摘要和事件一致性不能证明采集来源真实。

空闲用 `etw_dxgi`。行与事件文件均含 `quiet`、`recorder_control` 和回执的完整 `stable` 序列。按相同进程、线程和 60 秒区间从原始跟踪重新计帧。对照回执的 CPU、峰值、各秒进程树 Private Bytes 和正向控制帧。空闲提交计数仅用于空闲检查。
