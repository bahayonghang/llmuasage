# 同步与事件日志验收（#66）

在 #62 的 `2539124` 上核对本地浏览器和 Windows Tauri 的同步、会话日志及诊断。浏览器最终实测使用 `df766ca` 的嵌入资源和 CLI（SHA-256 `dce225820705076eeb3aed3c6b84278fb2fb7f7041ffe5a7112822e7936c17b1`）。桌面截图和 IPC 记录来自独立的真实调试窗口，1280 × 800 逻辑像素、125% 缩放，深色英文。桌面原生演练后又保留了顶栏同步快捷入口、补上了翻页焦点和查询边界。这些收尾变更由最终组件与查询回归覆盖。浏览器使用独立的无头 Edge、UTC，1280 × 800，窄屏为 390 × 844。

## 同步与诊断

从 [命名会话样本](./baseline.md) 向每个入口做独立 SQLite 在线备份。原生和浏览器服务只收到合成用户目录和测试运行根。选择 `codex`，来源目录为空。取消演练用测试连接短暂取得 SQLite 写事务，让真实作业保持在可取消窗口。锁演练在副本写入有效的外部工作租约。失败演练在副本对新同步记录的写入注入错误。每次演练均释放测试事务、租约和进程。

| 操作 | 本地浏览器 | Windows Tauri |
| --- | --- | --- |
| 启动、取消 | 中心操作调用 `POST /api/jobs`，运行中显示取消；按 Enter 调用 `POST /api/jobs/{id}/cancel`，真实轮询读到已取消。启动后和取消完成时焦点均在中心按钮。 | 用中心按钮启动，看到 Running 和 Cancel sync，按 Enter 取消后显示 Cancelled 和结束时间，恢复可启动。 |
| 完成 | 下次启动完成，刷新后显示同步完成、完成时间和 32 条已存记录。 | 新作业完成后显示 Completed、时间和 32 条已存记录。 |
| 受锁及解除 | 中心显示已占用、测试持有者 `cli:6601`、原因及禁用按钮。删除测试租约并刷新后按钮可用。 | Lock busy 与持有者相邻。解除租约并刷新后 Sync 可用。 |
| 失败原因 | 运行中心给出“最近失败”链接。状态区在本次任务尚未写入历史记录时仍显示作业返回的 `Synthetic fixture write failure` 和 SQLite 错误 1811。 | 同步中心显示 Failed、结束时间和同一条 SQLite 错误。概览和已有日志可继续读取。 |

[网页锁定状态](./screens/operations-web-locked.webp) · [原生锁定与诊断](./screens/operations-native-locked.webp)

## 会话、游标与原始记录

独立发送公开的页面导航事件，载荷为 `{session: "codex:sky-session-a"}`。浏览器接收 `llmusage:session-select`，桌面接收 `llmusage:logs-navigate`。用自定义 4 月 1–4 日、UTC、`source=codex` 对照 SQLite。两个相似标签分别对应 23 条 / 501 Token 和 9 条 / 201 Token。

- 两端首批均为 20 条，键从 `codex:fixture:66` 每次减 3 到 `codex:fixture:9`。续页沿用服务器游标，返回 `6、3、0` 三条（相同键前缀），另一会话未混入。网页追加至 23 行，桌面用 3 行替换上一页。给 #68 的中英文文档口径为每页 **20** 条。
- 仅在副本为事件 66 加入含 `safe-66` 和 240 个连续字符的安全 JSON。对该行按 Enter 展开、再次按 Enter 收起；对 63 行按空格看到未保留原始记录，再按空格收起。未扩展的行没有原始记录请求。清除会话后两端均回到 20 行，首行变为 `codex:fixture:93`，日期、来源、时区仍有效。
- 浏览器请求中实际出现 `page_size=20&session=codex%3Asky-session-a`。续页带服务器游标，详情带精确 `event_key`；清除仅移除会话参数。WebView2 的 `http://ipc.localhost/logs` 请求也依次带入会话、66 和 63 的事件键、游标、最后的空会话。实际 DTO 的 `include_raw_json` 仅在两次详情读取为真，五次请求均传入相同的全局 filter。独立调用真实 Tauri `logs` 命令重放第一页与续页，返回键列表与窗口一致。
- 本地日志列表、详情错误均在所属面板内显示。浏览器公开模式的页面网络记录只含交互聚合查询，日志区说明只读视图未提供此项，同步按钮隐藏；直接请求 `/api/logs` 和 `/api/jobs` 均为 HTTP 404。停止两个 API 服务后从独立静态 HTTP 服务打开新导出的目录，日志区显示“事件日志仅在实时看板中可用”，同步按钮禁用，浏览器没有发出 `/api/` 请求。

[原生会话与分页](./screens/operations-native-logs.webp) · [网页展开长记录，浅色](./screens/operations-web-raw-light.webp) · [深色](./screens/operations-web-raw-dark.webp)

## 可读性与布局

初次实测时，网页浅色表格在浅底上继承了旧深色表格的近白文字。修改后，使用各元素的计算前景色和实际元素截图内侧背景像素测量 WCAG 相对亮度。下表对应已展开上述长原始记录的实测。

| 浏览器元素 | 浅色 | 深色 |
| --- | ---: | ---: |
| 时间戳 | 12.59:1 | 13.34:1 |
| 固定表头 | 5.35:1 | 6.95:1 |
| 原始记录正文 | 12.02:1 | 10.93:1 |

网页日志区高 558px，原生高 560px。向下滚动 100px 后两端列标题距离容器顶部分别为 1px 和 0px。390px 网页内，960px 表格在 310px 容器中横移 200px，页面文档仍为 390px。原生诊断区的像素对比度见下文。

design-atlas 以 `DESIGN.md`、app 范围扫描 `src/web/assets`，结果为 3 个 Floor、11 个 House、10 个 Reflex；#62 对应基线为 3、12、10。保留的三个 Floor 来自 `.seg button` 和 `.show-more` 的全属性过渡以及 `.range-presets` 的颜色字面量。扫描 `desktop/src` 加实际导入的 `src/web/assets/base.css` 得到 0 个 Floor、0 个 House、6 个 Reflex，均为共享来源/色系色值。全应用的最终静态验收归 #68。

## 回归记录

红灯包括网页取消期间显示可启动按钮、桌面“已完成”被旧失败覆盖、启动操作与本地状态不相邻、标签包含另一会话 ID 时混入记录。实测后又补上浅色文字回归、局部诊断和翻页键盘焦点。

| 命令 | 结果 |
| --- | --- |
| `node scripts/ci-js.mjs` | 同秒回归加入后 74 项通过 |
| 桌面 Vitest 的 shell、StatusPanel、LogsPage、theme 四个测试文件 | 首次 29 项通过，合入 #63 并补测外部作业后 31 项通过 |
| 桌面 `tsc --noEmit`、`npm run build` | 通过 |
| `cargo test --locked --all-features --test query logs:: -- --test-threads=1` | 3 项通过，包括大小写相近的 canonical ID、标签包含另一 ID、缺少会话元数据的事件键 |
| `cargo test --locked --all-features --lib web::tests:: -- --test-threads=1` | 113 项通过，1 项按仓库设置忽略 |
| `cargo test --locked --all-features --test sync jobs -- --test-threads=1` | 8 项通过 |

## 独立复核后的实测

复核修复分别在 `9b76dec`（查询兼容）、`aa3cb58`（桌面作业时序）与 `bfe778e`（网页轮询、键盘及窄屏操作）提交。此处使用包含这三个变更的冻结 CLI，SHA-256 为 `751d0d9ac86b4149268f352e72923b840e8922fee8d952826e10d39bf54839c1`。

- SQLite 查询先识别数据库中实际存在的 canonical 键，无匹配时保留原始会话 ID 和标签查询。回归样本中，`codex:raw-id` 命中存储的原始 ID，而完整 canonical 键为 `codex:codex:raw-id`。另一个查询 `codex:deploy` 命中仅存在于标签中的词。大小写不同的两个真实会话仍能精确区分。
- 桌面测试先完成本地作业，再通过正常筛选刷新收到外部失败作业。按整秒时间验证了外部作业在本地完成的同一秒启动并稍后结束，以及外部作业在下一秒启动两种情况。网页按相同规则处理，同起止秒或较早的存储记录保留当前本地结果。状态切换为失败，最近结果显示新的结束时间，诊断区给出外部错误原因。
- Windows 上运行 `python docs/reports/spec-61/check-sync-recovery.py <冻结的 llmusage.exe>`。真实作业启动后注入一次 HTTP 503，页面显示原因；用 Enter 取消，收到成功响应，下一次 GET 读到 cancelled，按钮恢复可用，错误提示清除。此次共两次轮询。修改前在同一流程只有第一次 GET，取消后一直停留在等待状态。[可重复执行的浏览器检查](./check-sync-recovery.py)
- 在 390 × 844 的真实网页内，开始与取消按钮的高度均达到 44px。用 Shift+Tab 返回一行未保留原始 JSON 的事件，长模型名、会话名和项目名在各自 150、198、116px 的单元格内全部换行显示。三个单元格的滚动宽度均等于其内容区宽度，文本高度分别为 163、122、245px。Enter 继续展开原始记录缺失说明。
- 原生窗口加载复核后的 Vite 产物，以新建隔离数据库保存一条长诊断和精确时间戳。在 1280 × 800 逻辑视口，连续标识自然换行至三行，919px 可用宽度内无横向溢出。按前述像素方法，浅色错误文字 / 时间戳为 **6.72:1 / 12.69:1**，深色为 **8.65:1 / 13.32:1**。这次启动复用已验证的 #66 Rust 宿主，后续查询兼容变更单独由 Rust 测试和冻结 CLI 检查覆盖。[原生浅色诊断](./screens/operations-native-diagnostic-light.webp) · [原生深色诊断](./screens/operations-native-diagnostic-dark.webp)
