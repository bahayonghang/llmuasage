# Windows 应用帧提交采样

本工具对一个已启动的隔离进程采集 `Microsoft-Windows-DXGI` 的 Present 开始和结束事件。输出类型为 `etw_dxgi`，适用于统计 GPUI 实际调用 DXGI 的次数，包含重复提交的相同画面。成功提交也可能发生在隐藏窗口，或在下一次刷新前被更新的帧替代。[DXGI 的显示统计](https://learn.microsoft.com/windows/win32/api/dxgi/ns-dxgi-dxgi_frame_statistics)区分提交次数和显示次数。

## 重建和自检

在本目录运行以下命令。使用 Windows 11 x64、Visual Studio x64 C++ 工具和 Windows SDK、Python 3.11+。将 `OUT` 指向仓库外新目录。命令示例适用于 fastsh，使用当前权限，不申请提权或更改系统设置。

```sh
OUT=D:/isolated-evidence/dxgi-run-01
./build.cmd "$OUT"
python verify.py "$OUT" "$OUT/stop.json" stop
python verify.py "$OUT" "$OUT/eof.json" eof
python verify.py "$OUT" "$OUT/target.json" target
```

每次自检同时运行两个隐藏的合成窗口，使用 DirectComposition、三缓冲、BGRA8 预乘透明和 flip sequential。两个进程各调用 12 次 `Present(0,0)`，前七帧颜色相同。脚本逐对检查目标线程、调用时间边界、另一进程被排除、超过 0.5 秒的暂停期间无提交、ETW 零丢失、Python 与 QPC 时钟一致。最后一轮让目标提前退出，预期记录器自动退出且拒绝该轮。自检覆盖采集器，不代替前台 60 秒验收。

## 接入驱动

1. 驱动只传入自己在隔离目录启动的 `llmusage-native.exe` 或自检 `synth.exe` 的 PID。用 stdin 和 stdout 管道启动 `present.exe --pid PID --out NEW.json`，指定尚不存在的文件。收到独占一行的 `READY` 后再开始计量。此前已有的提交无法回溯。
2. 记录器仅启用 DXGI 关键词 2，使用[进程和事件过滤器](https://learn.microsoft.com/windows/win32/api/evntprov/ns-evntprov-event_filter_descriptor)限定这个 PID 和事件 42、43。回调再校验一次。它不枚举其他应用，不发送窗口消息，不轮询 UIA 或截图。按线程配对开始和结束事件，交换链地址在输出中替换为本次采集的整数编号。
3. 保持目标存活，向 stdin 写入 `stop\n` 并刷新，或关闭写端。等记录器退出后再读 JSON 和关闭目标。避免强杀记录器，以便正常停止 ETW 会话。目标先退出会自动停止并返回 4。其他非零退出、启动权限不足、无 `READY` 或文件损坏都视为采集失败。
4. 时间均为原始 QPC。时长单位毫秒可用 `(end_qpc - start_qpc) * 1000 / qpc_hz`。与本机 Python `perf_counter_ns()` 对齐时先按自检夹读校准，再用 `ns * qpc_hz // 1_000_000_000`。每帧的起止只包围 DXGI 调用，无法分离之前的 GPUI 布局或绘制耗时，也不证明用户在何时看到了正确内容。

## 空闲判定边界

- 记录器退出码为 0 且 `trace_intact` 为真，只表示传输和配对完整。另验 PID、唯一业务窗口和唯一交换链、帧线程与 `GetWindowThreadProcessId(hwnd)` 一致、每帧 `flags == sync_interval == hresult == 0`。采样前后都要看到预期操作引发的成功提交。整轮无事件、多交换链、异常结果、无法归属目标窗口时保留异常，不能记作零帧。
- 驱动独立证明测量期间目标前台未遮挡，无任务、无刷新、无输入、无 UIA 轮询。正控操作放在稳定区间外，留足稳定时间。对完整覆盖的 60 秒区间 `[a,b)`，保守计入所有 `start_qpc < b and end_qpc >= a` 的提交。保留原始计数作为应用提交上界，不标为 `etw_displayed` 或显示时刻。不可把超过上界预算直接解释成实际显示次数。
- 在单独的校准轮评估开启和关闭记录器的开销。活动交互还需与同一时钟的目标窗口可见画面及内容正确性证据关联。采集器自身不会生成这类证据。
