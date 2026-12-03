# #75 最近活动分页验收

本机网页与 Windows 桌面均能在会话排行之外找到记录。96 条合成事件对应 63 个会话。以每页 13 个会话遍历时，两端的页长均为 13、13、13、13、11，逐行顺序与独立枚举一致。使用 ties 模型、local 主机、north 项目时，55 个同刻会话跨五页，逐项核对规范会话键、最后活动时刻、记录数、持久化 Token、已定价记录数和费用。[HTTP 明细](75-web.json) · [IPC 明细](75-native.json)

## 范围、版本与返回

- 对照九组范围，覆盖跨日、部分定价、有依据的零费用、无结果、无原生 ID、跨来源同名、纽约夏令时回拨及连续 24 小时。各选区遍历总数与 #74 的独立去重数一致。另在协调验收中对 UTC 的 `Z`、`+00:00` 与相差 1 纳秒的历史表示重复九组比对。真实 HTTP 回归也覆盖同一瞬间的两种写法和相邻 1 纳秒。
- 最近活动页使用独立的 HTTP `/api/statistics/recent-sessions` 与桌面 IPC `recent_sessions`。默认 20，最多 100。记录详情继续使用当前选区和规范键，不依赖人类标签。两端从第二页打开排行之外的 `codex:tied-18`，只得到 `codex:tied:18:00`。界面返回、浏览历史后退和同筛选侧栏导航都回到第二页同一行，键盘焦点恢复。改成 Codex 筛选后从侧栏进入则显示 Codex 首页。Windows 另验证连续窗口截止点在记录页从 08:00Z 刷新至 09:00Z 后，侧栏进入会话保留 09:00Z。
- 两端通过实际自动刷新回调重读当前历史页。外部 SQLite 连接只改一条标签即可使旧游标失效；HTTP 返回 409，IPC 使用 `stale_cursor`。两端显示重新加载按钮，按 Enter 回到新首页。分页和失效按钮在定时刷新后仍可保持焦点。协调验收另验证事务回滚后游标仍然有效，提交同记录数、同最近时刻的修改后失效，跨日期、模型等筛选重用会被拒绝。
- 浏览器故障注入中，第二页 HTTP 503 后键盘重试使用原游标；改变筛选后迟到的旧应答没有覆盖新首页。延迟“下一页”响应、同时触发 30 秒刷新，在返修前复现停在第一页，返修后抵达请求的第二页，Next 焦点可跨过下一次定时刷新。
- 本机读请求接受旧库前，先以 `llmusage init` 将测试副本从 v24 升级至 v25。每次启动均由 SQLite backup 创建副本，升级前后按事件键比对完整行的 SHA-256。协调验收另外运行两次 init，事件表与桶表的全行校验均相同。公开路由返回 404。使用本版资源读取当前与历史快照时仍显示捕获的 1,375 Token 排行与本机实时列表提示，三个静态页的 API 请求均为零。

## 迁移与写入回归

集成门禁最初在四项 Rust 单测失败。历史 v11 夹具只保存同步状态表。v25 现沿用旧迁移对缺失事件表的处理，原夹具可完整升级。另三项失败发生在成功重放时，路径重置实际删除并重插事件，观察到的修订号增量分别为 28、48、12。重放检查按写入器报告的实际删除和插入数核对增量，逐列比较数据库中的其余字段。对照两种写入器和八个故障注入点时，仍逐列比较完整数据库，包括数据库标识与修订号。

真实 HTTP 入口在原地写回相同标签与 Token 后曾错误地返回 409。修复后同值更新与回滚均保留原游标，提交标签变化则返回 409。协调验收另用真实 CLI 读取 55 份合成 Codex 日志。原输入重复同步后，事件数、Token、修订号分别保持 55、275、55，旧游标返回 200。添加第 56 份日志并同步后，三项变为 56、280、56，旧游标返回 409，新游标返回 200。

返修实测通过 30 项迁移测试、7 项写入器测试、真实 HTTP 游标用例和有界查询用例。写入器测试含两个实现各八个事务回滚点。该测试组另有六项需单独启用的性能测量，本轮沿用其默认跳过设置。

## 实际画面

保持现有玻璃面板，沿用 Magpie 固定版本的紧凑列标题、文字行与数值列顺序。窄屏将表的横向滚动限在表内，时间、Token 和费用各有文字列标题。浏览器实测 1440 × 900 与 390 × 844。Windows Tauri/WebView2 使用 1280 × 800 逻辑像素，120 DPI 下 Win32 客户区为 1600 × 1000。截图中仅将桌面测试账户目录替换为 “Isolated test directory”。[网页宽屏](75-web.png) · [网页窄屏](75-web-narrow.png) · [Windows 深色](75-native.png)

## 代表库的调用与查询计划

23,040 条事件的母库来自基线提交 `2e96ac2a6b06a1f677eb39e43cec4dc905fd6090`，文件 SHA-256 为 `252e764b7d5c84c7ffbdf3aeb9f0611f43b6b9bf7d36902e803dc382eb584215`。协调验收对 1,440 个会话的全部 72 页逐行比对独立 SQL。下面为 debug 构建实际打开最近活动与翻到下一页的单次未压缩响应读数。窗口计数从打开 Sessions 开始，待该页其他分区均已返回才触发下一页。[HTTP 收据](75-web-representative.json) · [IPC 收据](75-native-representative.json)

| 平台 | 首次进入的目录调用 | 首批行 / 字节 | 下一页全部调用 | 下一批行 / 字节 |
| --- | ---: | ---: | ---: | ---: |
| Web | 1 | 20 / 4,901 | 1 | 20 / 4,714 |
| Windows | 1 | 20 / 4,901 | 1 | 20 / 4,714 |

网页首次一共读取四个会话页分区。Windows 首次读取五个分区，另观察到 cancel_queries 和 runtime_info。两端翻页均只读取最近活动。首次打开总览时最近活动请求为零。测试期间未进入额度功能。代表库单次首批/下一页读数为网页 87.8/82.7 ms、Windows 84.1/82.4 ms；#69 的成对延迟分位数归整体验收。

两端使用同一个 Rust 查询。对代表库运行实际查询构造器的 EXPLAIN QUERY PLAN，首、次页均依次得到 `CO-ROUTINE sessions`、`SCAN e`、`USE TEMP B-TREE FOR GROUP BY`、`SCAN sessions`、`USE TEMP B-TREE FOR ORDER BY`。每页在同一个读事务先查一次版本，再执行一次分组查询。无筛选时，SQLite 仍须扫描事件、分组并排序。最终 SQL 使用 `LIMIT page_size + 1`，最多读取 101 个分组结果作为额外一行探针，返回最多 100 行。翻页不传输已读第一页。分页查询不加载成员明细或原始归档。

## 复验

与 [#74 环境与合成夹具说明](74-sessions.md) 使用相同的 Python、Playwright、Edge、构建二进制与基线驱动。启动前验证隔离进程的三个 Windows Known Folders，原生启动后通过真实 runtime_info 核对数据库根目录。脚本在退出时停止此次测试进程并清理临时目录。以下命令假定 `$fixture` 含 edge 子目录与 session-oracle.json，`$baseline` 为 baseline-receipt，`$binaryDir` 含匹配的 debug CLI 与桌面宿主。

```powershell
npm --prefix desktop run build
foreach ($mode in 'web','native') {
    python docs/reports/spec-69/75-verify.py $mode --baseline $baseline --fixture $fixture --bin $binaryDir --dist desktop/dist --output $output
}
$env:LLMUSAGE_RECENT_REPRESENTATIVE = "$baseline/../range/llmusage.db"
foreach ($mode in 'web','native') {
    python docs/reports/spec-69/75-verify.py $mode --baseline $baseline --fixture $fixture --bin $binaryDir --dist desktop/dist --output $output
}
$env:LLMUSAGE_RECENT_PLAN_FIXTURE = $env:LLMUSAGE_RECENT_REPRESENTATIVE
cargo test --locked --all-features --lib recent_query_plan -- --nocapture
cargo test --locked --all-features --test query recent_sessions_bounds -- --test-threads=1
```

本机 HTTP 正常入口回归从 404 失败开始，加入路由和查询后通过。Web Rust 单测 117 项通过，另有一个按项目约定单独运行的基准；查询入口覆盖 100 行上限、定价、精确成员及首页游标过期。看板 JS 92 项、桌面组件 93 项、桌面启动脚本 4 项、TypeScript 检查、两端 debug 构建与 VitePress 构建通过。完整项目门禁在集成分支执行。
