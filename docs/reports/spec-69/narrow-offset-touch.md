# 时间边界与末桶触控复验

同一脚本分别调用两个冻结的 Windows CLI，在临时目录执行 `llmusage init`，写入九条合成事件后启动回环 HTTP 服务。每次运行结束时关闭服务和无界面的 Edge，释放临时目录。无需提供个人数据库。

| 项目 | 修复前 37317be | 最终 8f520723 |
| --- | --- | --- |
| UTC 日选区与连续 24h 选区 | 父页漏掉当地时间写为前一天的有效事件，并包含次日 UTC 的事件。钻取后出现了父页没有的记录 | 两个父选区均取到预期两条。子范围只含预期的一条。最近会话页列出相同两位成员 |
| 小时顺序与成员 | 09:00、08:00 UTC | 08:00、09:00 UTC。每个小时的记录键与手工标注一致 |
| 390px 宽 Edge 最后 1ms 的控件 | 0 × 104 CSS px，图表内部宽 33,554,430px | 175.45 × 44 CSS px，图表内部最宽 360px，文档宽 390px |
| 键盘与边界 | 键盘可聚焦和激活，但控件宽度为零 | 由前一时段按 Tab 可达并有可读名称。Enter 仅选中 12:00:00.000Z 的记录，排除 12:00:00.001Z 的记录 |

## 复现

需要 Python 3.11 或更高版本、Python Playwright 包、可由 Playwright 以 `msedge` 通道启动的 Microsoft Edge，以及对应版本的 CLI。此次 Edge 版本为 158.0.4370.45。将脚本和 CLI 放在任意本地目录，在 PowerShell 下运行以下命令，路径可自行调整。

```powershell
py -3.14 -B narrow_offset_touch.py --exe ./llmusage.exe --output ./receipt.json
```

`--http-only` 可只执行两个 HTTP 用例。完整脚本运行时即使一项失败也会执行余下用例，写出收据后用退出码 1 标记未全部通过。

脚本固定时钟与报告时区，并从真实页面捕获按键触发的请求和结果。边界为 `[2026-11-02T12:00:00Z, 2026-11-02T12:00:00.001Z)`。宽度检查为本合成用例留出 25 个小时段、每段 88px 与额外一屏空间，用来识别数千万像素的溢出。各项实际几何尺寸随收据保存。

脚本 `narrow_offset_touch.py` · [修复前收据](narrow-offset-touch-before.json) · [最终收据](narrow-offset-touch-final.json)

修复前产品提交为 `37317be91f7a53c2d98dd4fe407430cbd6c31893`，CLI SHA-256 为 `a711e03aeaa758c9f922ec3ec89c4cd78f6dcd03be7394432ddc4ea543298506`。最终提交为 `8f520723e108e2c9373fc8f75bba697a0b0d573e`，CLI SHA-256 为 `b18f35f024ef1e4c8d032acde11f94c71886a9f0e8bf2140028c951328a4f1d0`。
