---
skill: tickets-review
version: 0.1.0
tracker: github
target: bahayonghang/llmuasage
scope_mode: spec-graph
scope_slug: github-spec-61
ticket_count: 8
tickets: ["#61", "#62", "#63", "#64", "#65", "#66", "#67", "#68"]
verdict: 需返回规划
blocking: 1
should_fix: 7
notes: 0
base_commit: 8a7dc01
generated_at: 2026-12-01T11:29:00-05:00
---

# Tickets 审阅报告

## 审阅范围

GitHub 仓库 `bahayonghang/llmuasage` 的 #61 和全部 7 张原生子票。8 张均为 open、均有 `ready-for-agent`，评论数均为零。预检成功，开放 PR 0，原生依赖无环。本地 dev 与远程 dev 均为 `8a7dc01`。工作区先前修改的 DESIGN.md 与父票附件正文一致；下文用其行号定位目标设计。票面没有指定更早的实现基线。

| 工单 | 主题 | 原生前置 |
| --- | --- | --- |
| #61 | Spec：llmusage 网页看板与 Windows 桌面端的轻盈毛玻璃设计 | 无 |
| #62 | 双端概览：统一 Sky 主题、导航与数字排版 | 无 |
| #63 | 双端筛选：时间范围、条件与刷新反馈 | #62 |
| #64 | 双端统计：趋势、热图、分布、会话排行与成本 | #62 |
| #65 | 双端用量分析与 CSV 导出：让查询范围和结果可核对 | #63 |
| #66 | 双端运行状态：同步控制、诊断与日志 | #62 |
| #67 | 桌面额度：提供方读数、缓存与邮箱隐私 | #62 |
| #68 | 联合验收：网页、离线包与 Windows 原生桌面 | #63、#64、#65、#66、#67 |

## 结论

**需返回规划 — 阻断 1 / 应修 7 / 提示 0。** 建议保留 Sky 配色和七票结构，先确定桌面需要新增哪些可见交互，再修订验收。阻断项影响双端票的签收标准；依赖图本身可以沿用。#62 是唯一可先启动的子票。

## 问题清单

### TKR-01 · 阻断 · 双端验收混合了现有交互与新增桌面功能

- Owner: cross-ticket
- Affected tickets: #61、#63、#64、#65、#68
- Location: #63 AC1–2、#64 AC1、#65 AC1、#61 测试决策
- Claim: 工单一方面要求沿用各端已有操作，另一方面用同一条款验收打开/关闭日期选择器、应用筛选，以及在 Explorer 里核对总计、排行和时间序列。
- Evidence: 网页有日期输入和弹层（src/web/shell.rs:294、src/web/assets/layout.css:222），Explorer 展示总计和时间序列（src/web/assets/render/explorer.js:109、183）。桌面自定义日期使用两个文本框，onChange 立即写入筛选状态（desktop/src/app/shell.tsx:564–592）。桌面 Explorer 的 DTO 带 totals/series（desktop/src/app/types.ts:383–394），组件却只绘制状态、原因和排行（desktop/src/features/explorer/ExplorerPanel.tsx:197–225）。桌面普通和每日趋势也分别是总量表、分量表（desktop/src/features/trends/TrendsPanel.tsx:12、desktop/src/features/trends/TrendsDailyPanel.tsx:42）。
- Impact: 一个实现者可以保留桌面交互并完成换肤，另一个验收者可按同一条款要求新日历、图表和结果区；双方无法按同一标准签收。
- Route: 先在父票和子票各写清 Web 与 Desktop 的用户动作和可见结果。建议按原能力等效验收，桌面用键盘编辑起止日期，Explorer 核对当前排名与状态，趋势表核对表头、单位和数值。如果要补齐桌面可视化、日期弹层或时间序列，明确选中的新增项、空状态及相应测试，再交付相关票。

### TKR-02 · 应修 · 给基线截图与实机额度演练一条可复现的样本路径

- Owner: cross-ticket
- Affected tickets: #61、#62、#63、#67、#68
- Location: #62 AC1、#63 AC4、#67 AC2–4、#68 AC1–3
- Claim: 基线、改后和原生窗口需使用同一套可控样本，额度截图使用合成账号。
- Evidence: examples/docs_dashboard_serve.rs:30–41 会打印临时数据根；src/testing/mod.rs:280–308 的样本事件固定在 2026-04，预设近一天不能证明有数据时的排版。额度生产命令用 QuotaInject::default()（desktop/src-tauri/src/commands/mod.rs:155–159），默认用户目录和生产端点独立于用量数据库（desktop/src-tauri/src/commands/runtime.rs:54–65）。首次读取可使用未过期缓存，显式刷新会跳过它（src/subscription/mod.rs:83–101，src/subscription/cache.rs:6、27）。Rust 测试已有临时凭据和注入端点（desktop/src-tauri/tests/quota.rs:305–318）。
- Impact: 两端默认范围可能呈现空图，也可能因额度刷新访问真实账号。拿测试替身截图会漏掉原生排版，用真实账号替代则无法公开和重放证据。
- Route: 把基线责任放入 #62，记录基线 SHA、同一合成数据根或副本、固定日期/时区、指标期望值和截图尺寸。按用途区分有数据的视觉样本与性能样本。#67/#68 可用隔离运行根及新鲜合成额度缓存观察原生显隐，用已有注入测试证明绕缓存、部分失败和总失败；若要求这些网络场景全部在实机重放，则须另行确认可控原生测试入口。

### TKR-03 · 应修 · 主题一致性与现有布局断言要在各自工单内验证

- Owner: cross-ticket
- Affected tickets: #62、#64、#66、#68
- Location: #62 AC4、#64 AC4、#66 AC1、#68 AC4–5
- Claim: 计划迁移旧色值断言，并用两端对照防止角色漂移。
- Evidence: desktop/src/styles/theme.test.tsx:39–59 比较桌面 computedToken 与硬编码常量；desktop/src/test/setup.ts:5–6 仅导入桌面的样式。src/web/mod.rs:3328–3332 固定日志滚动和表头，3584–3588 固定同步颜色表达式，3988–4011 固定宽屏布局、热图最小宽度及断点。desktop/src/styles/layout.test.ts:5–11 也锁定 248px/720px 及 overflow 声明。
- Impact: 仅更新桌面预期色值仍会漏掉网页独立资产漂移；只在最后跑全量 CI，后续票才发现某个视觉改动破坏了原有布局合同。
- Route: 由 #62 负责共享的明暗角色和按钮/文字配对，在两端实际入口或两份已加载样式上比较。涉及布局的子票各自执行相关 Rust/桌面断言，保留对应用户行为；要替换绑定 CSS 写法的断言时，给出相应可观察回归断言。#68 汇总结果。

### TKR-04 · 应修 · 100ms 的测量对象和通过条件需要写清

- Owner: #63
- Affected tickets: #63、#68
- Location: #63 AC4
- Claim: 两端范围切换沿用现有仪表盘 p95 反馈预算。
- Evidence: 仓库预算区分点击反馈、API 响应和包大小（.trellis/spec/llmusage/backend/dashboard-performance-contracts.md:12–14）。现有浏览器基准点击 Web 的 data-range-preset，计时到 aria-pressed 生效（scripts/benchmark-dashboard-range.mjs:235–247），输出逐次 feedback_ms（262–275）。--iterations 传入 HTTP 基准，结果 JSON 附 budgets 并打印（403–415）；桌面按钮使用另一组标记（desktop/src/app/shell.tsx:547–558）。
- Impact: 程序退出成功、HTTP p95 或一次桌面点击，都不能证明 Web 选中反馈 p95 达标。
- Route: 在 #63 写明现有数值门槛适用于 Web，固定样本、预设和重复次数，按仓库百分位算法聚合 browser.clicks[].feedback_ms 并与 100ms 比较；桌面验证立即出现选中反馈及最终结果。若两端均需量化，须先定义 Tauri 的观测点和采样方式。

### TKR-05 · 应修 · 对零用量、未定价和缓存分量分别给出可判定的例子

- Owner: #64
- Affected tickets: #61、#64
- Location: #61 用户故事 5、#64 AC1、AC3
- Claim: 验收要求区分真实零、无定价和无数据，并核对缓存。
- Evidence: 网页星期热图在有事件但 Token 为零时显示 recordedZero（src/web/assets/render/hour-of-week.js:15–18），桌面把 !max 和降级合为同一分支（desktop/src/features/heatmap/HourOfWeekPanel.tsx:53–55）。模型汇总有 pricing_status，但来源×模型的 CostLine 只有金额与计数（src/query/breakdowns.rs:47–52、109–119）；网页从模型状态识别 mixed/unpriced（src/web/assets/data/derive.js:132、148），桌面成本行显示四位小数（desktop/src/features/costs/CostsPanel.tsx:25）。每日输入、缓存读、缓存写、输出、其他及总量冲突处理已有定义（docs/dashboard/index.md:124–133）。
- Impact: 仅用一份全正数样本能通过大部分外观检查，却可能继续把有记录的零值显示为空，或从 $0.0000 推断未定价。
- Route: 把非空零 Token 和空数组配对；从提供定价状态的粒度验证未定价/混合状态；金额表只验现有精度和说明。给每日序列一行含缓存、含正余量的数据，核对分类之和与总量；保留网页已有的冲突提示。把鼠标、键盘或可读表格访问精确值的路径写入 #64（网页小时格现用 mousemove，桌面现用 title）。

### TKR-06 · 应修 · 交互跨票时明确验收归属，保留并行依赖图

- Owner: cross-ticket
- Affected tickets: #63、#64、#65、#66、#68
- Location: #64 会话/热图、#65 导出、#66 事件日志、#68 联合路径
- Claim: 分票逐区验收，跨区筛选、会话跳转和导出限制没有形成具体步骤。
- Evidence: desktop/src/app/shell.test.tsx:415–438、493–502 覆盖热图选择同一天再还原，以及排行使用 canonical session 进入日志。网页日志可按键展开原始详情（src/web/assets/render/logs-viewer.js:33）；两端分页常量是 20（src/web/assets/data/fetch.js:371、desktop/src/features/logs/LogsPage.tsx:15），英文说明 docs/dashboard/index.md:152–153 仍写 50。公开 CSV 只含允许公开的段，已有回归断言（scripts/tests/dashboard-csv-export.test.mjs:28–36）。
- Impact: 按钮和布局各自通过也可能丢失全局范围、把显示名当查询键，或让公开导出含私有段。旧文档还可能被误用为新验收基线。
- Route: 由 #64 验热图选日/还原和排行发出会话键，#66 验日志接收、分页、展开和清除，#65 验公开 CSV 缺少项目、每日和会话段；#68 用一个具名会话贯穿。#63 维护全局筛选，功能票维护各自界面；共享 CSS 由 #62 给出角色约定。保留 #64 和 #66 的并行，#68 汇总并修正受影响的文档。

### TKR-07 · 应修 · 桌面额度缺少有重置时间时的正向验收

- Owner: #67
- Affected tickets: #67
- Location: #67 What to build、AC1、AC4
- Claim: 目标要求读到重置时间，AC 明确检查的却是缺失重置时间的情况。
- Evidence: desktop/src/app/types.ts:431–436 定义每个额度窗口的可选 resets_at。desktop/src/features/quota/QuotaPage.tsx:140–145 遍历各窗口时只渲染 label、remaining_label 或百分比。服务端已有带两个不同重置时间的样本（src/subscription/mod.rs:219–220）。
- Impact: 只测缺失值，即使界面一直不显示任何重置时间也能签收。
- Route: 为同一提供方安排两个不同的非空时间，核对时间与对应窗口、显示时区；另用一个缺值验证占位。复用现有额度 DTO 和合成样本，并保留默认隐藏邮箱及显式刷新行为。

### TKR-08 · 应修 · 说明离线包的启动方式及允许的资源请求

- Owner: #68
- Affected tickets: #61、#68
- Location: #68 AC1、#61 Testing Decisions
- Claim: “断开服务后打开”未指明关闭哪个服务、从哪个 URL 打开。
- Evidence: 导出目录分别写 index.html、snapshot.json、assets（docs/guide/export-html.md:15–21）；页面入口是外链 ES module（src/web/shell.rs:660），快照用相对 URL fetch('snapshot.json')（src/web/assets/data/fetch.js:21、108）。
- Impact: 实现者可能使用仍连着 live API 的页面，或按 file:// 双击来验收，从而把浏览器的模块/读取策略与离线数据回归混为一谈。
- Route: 明确停止 llmusage API，只在 loopback 静态托管导出目录，使用真实浏览器确认同源静态资源成功、无 /api 或外网依赖，再检查旧快照和 live-only 控件。若目标包含直接双击文件，须明确新增这种交付模式及兼容范围。

## 未能核实

本轮审查对象是规划。新界面的最终合成对比度、手机首屏、真实键盘焦点、Windows WebView 渲染、原生文件对话框及 p95 均待实施时实测。未运行完整 just ci 或原生程序。目录和源码证据足以说明快照的资源依赖，本轮未在特定浏览器上验证 file:// 行为。

## 可靠部分

- **设计覆盖。** #61 区分数据系列、状态和文字层级。浅色辅助文字直接放在底场的最弱对比是 4.28:1，面板上为 5.02:1（DESIGN.md:183–211）。将小字放回面板、给状态加文字、在实际合成背景复测，是可操作的设计要求。#68 区分机械检查与动态 DOM、原生窗口和人工视觉验收，应予保留。
- **主题与交付。** 网页先恢复保存值或系统偏好，桌面默认深色（src/web/assets/theme.js:14–30，desktop/src/app/prefs.ts:13–19）。网页用内嵌资源，Tauri 的独立构建与 IPC 都已有入口。#62 先交付角色体系、#65 等待全局筛选、#68 等待所有功能票，符合代码边界。#68 对 #63 的直接边虽可经 #65 传递，也明确了它负责筛选验收，不阻碍并发。
- **标签。** 预检仅提示父票也带执行标签。本仓 to-spec 流程明确给父票加 ready-for-agent（.agents/skills/to-spec/SKILL.md:19）。依赖遍历应从 #61 的子票中选取，可以保留现有标签。
- **数据与操作边界。** 公开路由与本地路由分开（src/web/mod.rs:532–548），桌面 CSV 经系统保存并支持取消（desktop/src/features/export/save.ts:9–19）。#65 分清看板 CSV 和 Explorer 查询，#66 保留作业锁与只读操作边界，都有代码依据。
- **本轮实跑。** 对网页 CSV、日志查看器及渲染生命周期三份现有 Node 测试执行定向回归，36 项通过、0 项失败。覆盖内容包括公开 CSV 限制、会话标识与迟到的渲染结果。这份结果只反映当前基线。

## 盲区

AI Agent 审阅由 Agent 或团队撰写的 tickets 并非独立的人类评审；审阅者与起草者可能共享相似盲区。零发现仅代表本轮代码核对未发现矛盾，不等于需求完备或已获批准。请将本报告作为修订分诊清单，而非最终签收。
