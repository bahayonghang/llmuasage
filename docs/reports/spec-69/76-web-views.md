# 真实 Edge 下的图表、会话与返回

Edge 158.0.4370.45 上，宽屏和窄屏都能从本地总览按模型进入准确的记录，从最近活动第二页进入排行外会话，再回到原图柱或原行。候选为 `8f520723e108e2c9373fc8f75bba697a0b0d573e`。两种视口使用同一份迁移后的 v25 合成库。每张图为真实页面的完整视口，以无损 WebP 保存。[二进制、数据库和独立期望值的 SHA-256 及逐项断言](76-web/trace.json)

| 实屏状态 | 1440 × 900，英文浅色 | 390 × 844，中文深色 |
| --- | --- | --- |
| 总览首屏，全部范围 | [首屏](76-web/1440-overview.webp) | [首屏](76-web/390-overview.webp) |
| 从 gpt-5 的十月图柱进入记录 | [十月记录（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-69/76-web/1440-chart-record.webp) | [十月记录](76-web/390-chart-record.webp) |
| 撤销后返回原图表 | [原图表（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-69/76-web/1440-chart-return.webp) | [原图表](76-web/390-chart-return.webp) |
| 从最近活动第二页进入记录 | [会话成员（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-69/76-web/1440-session-record.webp) | [会话成员](76-web/390-session-record.webp) |
| 返回第二页，原行有键盘焦点 | [返回行（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-69/76-web/1440-session-return.webp) | [返回行](76-web/390-session-return.webp) |

## 实屏读数与键盘操作

- **首屏。** 两个首屏均能读到仅本地、全部时间、纽约时区和 3,028 Token。总览对账得到 96 条事件、63 个去重会话、3 个活跃日。已知费用为 0.375 USD，有定价依据的事件占 3/96。每次冷开总览都只读取仪表板和统计分布各一次。两类专属分页和额度请求均为零。两种宽度下，从用量记录返回已预热的总览也能恢复 3,028 Token。
- **按时间桶核对成员。** 按 Enter 选择总览的 gpt-5 模型，再打开用量记录，读到 139 Token、6 条记录。纽约十月图柱查询的 UTC 区间为 `[2026-10-01T04:00:00Z, 2026-11-01T04:00:00Z)`，只显示 `codex:cross:0`，当地时间为 10 月 31 日 23:55，1 Token、未定价。按“恢复上一范围”后，原六条按原序恢复，模型仍为 gpt-5，焦点回到十月图柱并显示桶内读数。
- **连续后退与延迟。** 从未筛选的模型排行依次激活 gpt-5 和十月图柱。第一次浏览器后退回到图柱，在子层改用来源分组后第二次后退，焦点返回父层 gpt-5，分组恢复为模型。另一次显式刷新后，暂缓父层分布响应，再将焦点移至模型输入框。即使响应随后抵达，输入框仍保有焦点。10 月 31 日的日历格也能通过 Enter 进入同一条记录，再返回原日期。
- **排行外会话。** 两端口径相同的独立会话事实，在此用两个 Web 视口各验证一次。全部 63 个会话中，最近活动第二页为第 21–40 项。最终选择英文 “North Session 40”、中文“North 会话 40”，对应 `codex:tied-37`，没有进入 Token 前十。页面仅显示该会话的 `codex:tied:37:00`，共 18 Token。按“返回最近活动”后，原二十项按原序恢复，焦点位于第 40 项。截图中宽屏有 10 个完整行，窄屏有 7 个，页码 2 及前后页控件均可见。
- **缺数与重试。** 让总览下一次分布返回 503，摘要仍为 3,028 Token，键盘激活重试后趋势和排行恢复。再选择无匹配模型，总量为零，并显示与界面语言一致的无记录说明。两轮操作中均未发出额度请求或外部页面请求。

### 阅读与对比度

1440px 的总览趋势与排行并排，390px 向下排列。137 字符的合成模型名可聚焦、完整换行，在宽屏占三行、窄屏占四行。记录表和最近活动表的数字采用等宽数字并靠右。窄屏下记录表的 960px 内容装在 310px 区域内，实际可横向滚动 650px。会话表的 546px 内容装在 312px 区域内，可滚动 234px。全页保持 390px，浏览器没有水平位移。

总览趋势图的文字图例分别带实线、长虚线和点线标记，SVG 同时使用对应线型。非缓存输入为蓝色，输出为绿色。用量记录的分组图同时提供各组的文字名称、数值以及键盘聚焦时的分桶读数。

下表以 sRGB 相对亮度计算。文字采用浏览器实际前景色，背景取截图中文字上沿外三个位置的合成像素，报告最小比值。焦点环使用截图中的实线像素和外侧相邻像素。正文门槛为 4.5:1，焦点为 3:1。

| 实际区域 | 1440 英文浅色 | 390 中文深色 |
| --- | ---: | ---: |
| 总量 | 12.58:1 | 13.41:1 |
| 费用覆盖说明 | 5.10:1 | 7.04:1 |
| 输入图例 | 5.13:1 | 8.22:1 |
| 输出图例 | 4.93:1 | 8.50:1 |
| 会话行标签 | 12.63:1 | 13.47:1 |
| 返回行的 2px 实线焦点 | 5.14:1 | 8.27:1 |

验收前的候选在同一选区撤销后，焦点从 `#record-chart` 落到 `BODY`。宽屏浅色费用覆盖在渐变底场上仅 4.47:1。390px 初始窗口中的总量框底缘为 845.23px，略超出 844px 视口。修正后，原图柱获得可见焦点，费用覆盖置于玻璃衬底，窄屏数字底缘为 834.23px。窄屏的费用说明和趋势位于首屏下方。[修正前实测](76-web/regressions-before.json) · [修正后实测](76-web/trace.json)

## 复验

使用与候选源码匹配的 debug CLI、安装版 Microsoft Edge、Python 3.11 或更高版本以及 Playwright、Pillow、tzdata。本次 Python 包版本分别为 1.65.3、13.0.0、2026.6。参数 `--db` 指向通过候选正常迁移的 96 条合成事件库。脚本只读原库，使用 SQLite backup 建立运行副本，创建临时浏览器配置，在随机回环端口启动服务，退出时释放进程和临时目录。浏览器脚本为同目录的 `76-web-views.py`。

```powershell
python docs/reports/spec-69/72-web/accounting-oracle.py "$fixture/edge" "$fixture/views-oracle.json"
python docs/reports/spec-69/74-oracle.py "$fixture/edge" "$fixture/views-oracle.json" "$fixture/session-oracle.json"
python docs/reports/spec-69/76-web-views.py --exe $cli --db "$migrated/edge/llmusage.db" --views "$fixture/views-oracle.json" --sessions "$fixture/session-oracle.json" --out "$output/76-web"
```

`$fixture/edge` 包含原始合成库与逐事件标注 `expected.json`。期望值由独立 SQL 和标注生成。浏览器使用 `America/New_York`，固定 JavaScript 时间和查询截止时刻为 2026-11-02T06:07:13Z。服务进程使用 UTC。测试主动禁用自动刷新，覆盖的动作中另有按需重试。定时刷新、统计性能及实际 Windows 宿主分别见本规格的专项收据。

## Design Atlas 源码检查

Design Atlas 0.10.0 使用仓库的 Sky Airy Glass 设计。检查桌面时同时纳入入口实际引入的 `base.css`、`statistics.css` 和 `records.css`。以下结果以相同工具对照基线 `2e96ac2`。全局命令在存在 Reflex 时返回 1。[扫描摘要及定位](76-web/design-atlas.json)

| 范围 | 文件 | Floor / House | Reflex | WARN / NOTE |
| --- | ---: | --- | ---: | --- |
| 基线 Web / 桌面全局 | 4 / 35 | 0 / 0 | 各 6 | 0 / 0 |
| 候选 Web / 桌面全局 | 6 / 38 | 0 / 0 | 各 6 | 0 / 0 |
| 候选两份共享统计样式 | 2 | 0 / 0 | 0 | 0 / 0 |
| 候选桌面六个统计组件及两份共享样式 | 8 | 0 / 0 | 0 | 0 / 0 |

在 `a4d7482`，两端共同使用的 `records.css` 第 32–34 行各带一个 token 之外的颜色字面量。Gate 48 报三个 Floor。移除重复的备用色后两端的三个发现消失，正常主题继续从已定义的变量取色。

两个全局扫描均保留 gate 74 的六条 Reflex，均来自 `src/web/assets/base.css` 的浅色变量。工具给出的 waiver 为零。

| 行 | token | 三视图影响 |
| ---: | --- | --- |
| 42 | `--accent-purple` | OpenCode 身份色；用量记录图也用此色表示第三个分组。图上有逐桶文本读数，排行显示名称及同组数值。 |
| 47 | `--source-claude` | Claude 来源色；来源文字仍可读。 |
| 50 | `--source-kimi-code` | Kimi Code 来源色，合成样本没有此来源。 |
| 51 | `--source-pi` | Pi 来源色，合成样本没有此来源。 |
| 54 | `--source-antigravity` | Antigravity CLI 来源色，合成样本没有此来源。 |
| 55 | `--source-antigravity_ide` | Antigravity IDE 来源色，合成样本没有此来源。 |

这六个 token 均已存在于基线。DESIGN.md 指定保留来源身份色及相应名称。记录图的第三组还需靠名称、键盘读数和排行数值辨认。以上检查不等同于整站零 Reflex。[基线逐色说明](../spec-61/acceptance.md#样式扫描与动态渲染)

本次 Web 目检按两个指定视口逐张查看。Gate 3 的行归属以原行的实际成员与返回位置验证；40/41 的正文和焦点以合成像素验证；44b 的主读数在两个首屏均完整可见；73 的长名在两种宽度均未遮挡同行数字；DA2 的图例、单位与费用覆盖仍可见。端到端检查保留了未定价提示、来源标签及可操作的返回按钮。本报告覆盖以上 Web 路径与双端源码，真实 Windows 窗口另由原生收据核验。未对其他浏览器、系统高对比度、读屏软件或所有宽度逐项作结论。

```powershell
$scan = node -p "require('node:fs').realpathSync(process.argv[1])" "$atlas/scripts/slop_check.mjs"
$shared = @("src/web/assets/statistics.css", "src/web/assets/records.css")
$components = @("desktop/src/features/overview/OverviewPanel.tsx", "desktop/src/features/logs/RecordChart.tsx", "desktop/src/features/logs/LogsPage.tsx", "desktop/src/features/sessions/SessionAnalysisPanel.tsx", "desktop/src/features/sessions/TopSessionsPanel.tsx", "desktop/src/features/sessions/RecentSessionsPanel.tsx")
node $scan src/web/assets --scope app --design DESIGN.md --json
node $scan desktop/src src/web/assets/base.css @shared --scope app --design DESIGN.md --json
node $scan @shared --scope component --design DESIGN.md --json
node $scan @components @shared --scope component --design DESIGN.md --json
```

在最终版本的两个视口重跑点击与返回，表内读数、像素对比度及主读数在首屏的位置与表中一致。390px 的排行和指标按钮可点击高度均达到 44px。连续窗口的末桶只有 1 毫秒时，以可聚焦的时段列表保留精确区间。[极短时段实测](narrow-offset-touch.md) · [历史及临时下钻导出](76-web-review.md)
