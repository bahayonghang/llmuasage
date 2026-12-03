# Windows 原生返修复验

产品提交为 `8f520723e108e2c9373fc8f75bba697a0b0d573e`。Windows 11、Core Ultra 9 275HX、WebView2 158.0.4370.45，真实客户区 1600 × 1000 物理像素（125% 缩放，1280 × 800 CSS）。旧版为 `2e96ac2`。两端分别使用各自 locked debug 原生宿主与 Vite 生产资源。数据库为同一合成库的副本，每次启动校验实际宿主 PID、应用隔离根和视口。[CLI、宿主、全部前端资源哈希](data/function-inputs.json) · [终版性能构建哈希](data/timed-inputs.json)

## 下钻、返回和导出

记录页从 Tokens / Model 排行选择 gpt-5（6 条、139 Token），在子页改为费用指标和 Source 分组，按 Enter 撤销。终版恢复原来的 Tokens / Model、96 条、3,028 Token，焦点回到 gpt-5 行。返修前留在费用/来源，键盘焦点丢失。[终版原行焦点实屏](data/76-native-review-undo.jpg) · [返修前实测](data/before-review.json)

九次真实 Windows 另存为中，七次全局全选均生成 955 B，SHA-256 为 `58a0195ee4057b2dd9df462fe94a5b91a2641440df8532dcd90c89bbc80504a5`。覆盖临时模型、来源、自然日、小时、记录第二页、最近会话第二页及从该页钻入单一会话。其余两次全局选中 gpt-5，从总览直接导出及再临时选日期导出均为 503 B，SHA-256 为 `79d55dc528c9cfff890727793e592318098c27d96216641ee94c541c320b8a06`（6 条、139 Token）。九份文件分别和最终产品的 Edge 实际下载逐字节相等。原三页各自的另存为也已在终版重跑，费用覆盖、UTF-8 BOM、CRLF 和公式及引号转义均通过。[逐次范围、控件及摘要](data/native-review.json) · [实际全选文件](data/model.csv) · [实际 gpt-5 文件](data/global-model.csv)

## 历史时刻与用量

96 条原始合成事件仍为 63 个会话、3,028 Token。终版现代排行中的 `codex:shared` 显示 30 输出 Token，两条事件共 135 Token、跨度 60 分钟、活跃 0 分钟；初版重复计入推理曾显示 40。九组选区的 54 种分布、事件顺序、定价和会话成员逐项通过。[原始事件、汇总与定价对账](data/76-native-oracle.json) · [真实现代排行字段](data/native-review.json)

将隔离库 `codex:exact` 的原 UTC 文本改为表示同一时刻的前日 −08:00。对全局 Codex/gpt-5，UTC 11 月 1 日的 Today、同一 24 小时滚动范围和精确半开日窗口均返回相同的 4 个事件键、137 Token。Today 与滚动范围的非空小时依照 03、04、05、06 UTC 排列，分别为 1、1、130、5 Token。中间提交 `37317be` 的普通窗口只得到 3 条、7 Token。[中间构建失败收据](data/before-date-fix.json) · [终版范围与逐桶原始结果](data/native-review.json)

另在一次性副本对比显式时区偏移、同秒相差 1 ns 的记录，以及正整分钟间隔的现有活跃算法。30:59 计 30 分钟，31:00 计零，额外 1:00 计 1；两个 31 分钟并列会话按 ID 升序。A 的总跨度为 62 分钟。最近会话以每页 1 行验证最新时刻和游标，事件日志按原生每页 20 行跨页验证实际时刻及稳定键；精确半开区间排除终点。仅有其他筛选匹配且日期为空时，返回最新历史时刻。无匹配模型和有结果选区的历史提示均为空。[独立整数纳秒期望与 IPC 结果](data/native-review.json)

终版完整回放也包括中英和亮暗、失败后重试、过期响应、真实隔离同步、最近活动第二页及原行焦点恢复。统计路径无额度调用，首页未读记录页或最近会话页。热切三页各一次版本核对；外部桶更新、事件更新、历史游标失效和在线恢复均从 SQLite 实读。 [原生调用与三个另存为](data/76-native-interaction.json) · [数据库版本、热切及恢复](data/76-native-cache.json) · [首屏](data/76-native-overview.jpg) · [排行外会话返回](data/76-native-recent-return.jpg)

## 冷启动与五轮范围切换

每个时段先交替启动两版各 5 次，再分别在旧版与候选上预热一轮后，测五轮相同的 7 天、30 天、全部（合计 15 次）。各时段均独占机器。相同截止时间为 2026-12-03T12:00:00Z；7 天、30 天和全部三项逐次比对独立期望，分别为 61,728、264,160、528,240 Token。DOM 统计指总量控件写入正确数值；RAF 指首次动画回调见到正确数值、可见样式与进入视口的布局。导航反馈与正确内容亦在动画帧读取。p95 使用最近秩次。[首轮协议与原始样本](../76-native-acceptance.md) · [本轮冷启动](data/76-native-cold.json) · [本轮旧版点击](data/76-native-baseline-perf.json) · [本轮终版点击](data/76-native-candidate-perf.json)

| 样本和指标 | 首轮旧版 | 首轮 f6a149b | 本轮旧版 | 终版 8f52072 |
| --- | ---: | ---: | ---: | ---: |
| 启动到正确 DOM p95，ms | 735.44 | 736.6 | 743.79 | 720.98 |
| 启动到正确可见 RAF p95，ms | 1,039.84 | 755.6 | 1,048.79 | 730.38 |
| 首字节到正确 DOM p95，ms | 220.1 | 266.2 | 249.6 | 241.4 |
| 首字节到正确可见 RAF p95，ms | 526.2 | 284.3 | 554.6 | 247 |
| 冷启动 IPC 往返 p95，ms | 96.6 | 85.2 | 98.1 | 95.3 |
| 每次冷启动 IPC / 请求 B / 响应 B | 17 / 1,189 / 109,778 | 5 / 440 / 2,701 | 17 / 1,189 / 109,874 | 5 / 440 / 2,733 |
| 15 次切换反馈 p95，ms | 15 | 16 | 19 | 17 |
| 15 次切换到正确内容 p95，ms | 61 | 24 | 62 | 22 |
| 该组全部 IPC 往返 p95，ms | 54 | 6 | 55 | 7 |
| 该组累计 IPC | 225 | 30 | 225 | 30 |
| 该组累计请求 B | 23,864 | 3,220 | 23,864 | 3,220 |
| 该组累计响应 B | 1,304,950 | 9,385 | 1,304,950 | 9,385 |

本轮终版热切 15 次只调用 15 次保存选项和 15 次数据库版本读取，核心摘要没有新 IPC 样本。去掉预热后的全部 IPC 往返 p95 为 7 ms。首次取 7 天、30 天、全部时，核心摘要分别是 12、34、61 ms，响应分别为 352、358、362 B。同期旧版 15 次核心摘要 p95 为 44 ms、最大 5,735 B。

## 真窗口首次与重复导航

首入每版每页 1 次。重复每版每目的地 5 次，时间为 p95。旧版已在首屏预取记录，首次点击是移到同一长页的锚点。候选首次进入记录才获取日志与图表；在热区间返回同一选择时均须核对数据库版本。旧版没有相同的独立会话页。

| 操作 | 首轮旧版 | 首轮 f6a149b | 本轮旧版 | 终版 8f52072 |
| --- | ---: | ---: | ---: | ---: |
| 首次进入记录（反馈 / 正确，单次 IPC 和响应） | 13 / 13 ms；0 次，0 B | 15 / 158 ms；5 次，40,709 B | 5 / 5 ms；0 次，0 B | 12 / 174 ms；5 次，40,709 B |
| 热切记录（反馈 / 正确，单次 IPC 和响应） | 15 / 15 ms；0 次，0 B | 23 / 25 ms；1 次，342 B | 15 / 15 ms；0 次，0 B | 17 / 28 ms；1 次，342 B |
| 热切记录后返总览（反馈 / 正确，单次 IPC 和响应） | 16 / 16 ms；0 次，0 B | 18 / 27 ms；1 次，342 B | 15 / 15 ms；0 次，0 B | 14 / 25 ms；1 次，342 B |
| 首次进入会话（反馈 / 正确，单次 IPC 和响应） | — | 15 / 191 ms；5 次，23,801 B | — | 15 / 192 ms；5 次，23,801 B |
| 热切会话（反馈 / 正确，单次 IPC 和响应） | — | 27 / 32 ms；1 次，342 B | — | 21 / 26 ms；1 次，342 B |
| 热切会话后返总览（反馈 / 正确，单次 IPC 和响应） | — | 15 / 26 ms；1 次，342 B | — | 17 / 27 ms；1 次，342 B |

旧版 1d 为昨天加今天（17,648 Token），候选今天为 8,848、连续 24 小时为 8,896。各项按自己的语义记录。

| 最终时段的范围 | 样本 | 反馈 p95，ms | 正确内容 p95，ms | 全部 IPC 往返 p95，ms |
| --- | ---: | ---: | ---: | ---: |
| 旧版 1d | 5 | 15 | 38 | 20 |
| 终版今天 | 5 | 16 | 22 | 6 |
| 终版连续 24 小时 | 5 | 17 | 17 | 7 |

## 在隔离目录复验

使用 Windows 125% 缩放、WebView2、Python 3.11 以上，安装 Playwright、psutil、websocket-client、pywin32、Pillow 和 tzdata。按[首轮原生收据](../76-native-acceptance.md)准备真实旧版 v24 及已升级的候选 v25 合成库、九组选区的独立期望、对应两版的 locked debug 宿主和 Vite 生产资源。`$web` 下放同一份 96 事件库上实际下载的英文 UTC 全选与全局 gpt-5 文件。新运行目录放在仓库外，43173 端口须空闲。计时期间不并跑另一个宿主、Web 基准或构建。

```powershell
$review = Join-Path $repo 'docs/reports/spec-69/76-native-review'
$common = @('--repo',$repo,'--package',"$repo/docs/reports/spec-69/baseline-receipt",
            '--cli',"$new/llmusage.exe",'--host',"$new/llmusage-desktop.exe",
            '--dist',"$new/dist",'--commit',$sha)
python -B "$review/replay.py" functional @common --output "$output/function" --database "$v25/edge/llmusage.db" --oracle $oracles --web-all "$web/all.csv" --web-gpt5 "$web/global_model_overview.csv"
python -B "$review/replay.py" timed @common --output "$output/timing" --old-db "$v24/range/llmusage.db" --old-host "$old/llmusage-desktop.exe" --old-dist "$old/dist" --new-db "$v25/range/llmusage.db"
```

每个系统对话框的窗口类、宿主归属、文件名控件和保存按钮均经 Win32 核验。驱动从实际选定的文件读取字节，与 Web 的两个实际下载文件逐字节比较。运行时的数据库是新建 Windows 临时用户目录中的 SQLite 副本。历史时刻检查仅改写该副本中的合成事件。文件哈希、UTC 时刻、宿主版本、DPI 和每次调用记录均可在生成的 JSON 中复核。
