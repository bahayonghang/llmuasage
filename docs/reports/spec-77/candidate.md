# #95 Windows 11 核心功能验收

本次只判定[维护者确认的范围](./native-window.md)。候选为集成修订 `e6cec78f34aeca5bd6f943308df83bb674fccd6b`，其中客户端源码 `4e90d8843262ca2f4a9955039cc921896528587f`。构建工具、两份锁、版本、图标和回退包摘要见[包内兼容性记录](./package.md)。本次只认该记录中 SHA-256 为 `62a7aba2659500f7cb08a5f848913436356ef2578bbdf9a216745c9077dc1922` 的安装包。旧版回退必须使用该记录中 `9ff6beb3…` 的实际旧安装包，不能用另一份同版本程序替代。

## 重放

使用 Windows 11 x64、125% 缩放、Python 3.14 和[包内测试环境](./package.md)。从仓库根目录复用该文的 `$setup`、`$sha`、`$payload`、`$workload`、`$lab` 和 `@inputs`。`$cli` 为旧版 CLI，校验补价；`$current` 为 #93 新版 Release CLI，模拟竞争写入。各输出目录必须全新。驱动不会执行安装器。

```powershell
$current = "$lab/release-pair93/release/llmusage.exe"
python -B scripts/spec-77/terminal.py --old $cli --new $current --db "$workload/edge/llmusage.db" --out "$lab/terminal-repeat.json"
if ($LASTEXITCODE) { throw 'Terminal comparison failed' }
python -B scripts/spec-77/payload_window.py @inputs --cli $cli --out "$lab/payload-repeat"
if ($LASTEXITCODE) { throw 'Client round trip failed' }
python -B scripts/spec-77/core_window.py --setup $setup --sha256 $sha --payload-sha256 $payload --db "$workload/edge/llmusage.db" --cli $current --out "$lab/core-repeat"
if ($LASTEXITCODE) { throw 'Core acceptance failed' }
```

先验证安装包，提取 `llmusage-desktop.exe` 并验证内容，仅改文件名以复用 Release 窗口驱动。各场景在独立桌面运行，以不同临时运行根和空凭据目录启动进程，不接管个人窗口。入口是包内 GPUI 程序而非测试构建。每次先校验 96 条边界库再做 SQLite 在线备份。争锁与中断恢复场景丢弃测试副本，从空库导入。性能数据仅限明确列出的测量，不能把 UIA 步骤耗时当作前台帧时间。

## 实测判定

**当前 Windows 11 核心范围通过。** `native/core.zip`（SHA-256 `4351ec77a493fbea223718add93b49e667093a5d98617d06fa8e9e1931b0af50`）保留 91 个文件，包括失败记录、原始 UIA、截图、导出及 `terminal.json`。解压后按场景读取 `receipt.json`。`95-core1` 前 12 项通过，`95-core7` 以 `--scenario quota` 在相同程序、数据库与 CLI 摘要下通过剩余一项。共 251 步、42 张成功场景截图，18 个另存为对话框，中英各两份 CSV 长度和摘要与浏览器相同。持续写入期间已提交文件从 1,388 增至 1,926，20 次操作的反馈和内容 p95 分别为 35.649、50.273 ms；取消时 2,482 条、关窗时 2,521 条，重开后共 5,600 条、72,800 Token。

首轮额度记录停在返回总览，未捕获原因。`95-core2` 的 PowerShell 进程读取超时；改用一次启动的观察器。`95-core3` 至 `95-core6` 在切换页面或数据时读到不完整帧，最后一次确认缓存元素缺失有效进程号。现在整帧丢弃并在原时限内重新查树，遇到真实不同 PID 仍失败。`95-core7` 丢弃 5 帧后 21 步通过。未放宽金额、邮箱遮罩、缓存、键盘或刷新断言。终端驱动初次附加控制台及向继承句柄写入失败；改为等待专属控制台创建、显式访问 `CONIN$` 和 `CONOUT$` 后新旧均通过。错误的安装包摘要在提取前被拒绝。

## 用户故事与证据入口

| 故事 | 场景与可观察结果 |
| --- | --- |
| 01、02 | `payload`：旧端自定义范围和偏好 → 原生端同步新增 32,768 条 → 直接重开旧端读出 55,808 条、954,224 Token 及新偏好。不恢复备份；保留高版本库与损坏偏好。 |
| 03 | `payload` 的第二实例退出且原窗口恢复；[首屏观察](./native-window.md)未发现看板监听、WebView2 或驻留子进程。 |
| 04、05 | `insights` 等场景的双语、浅深色、窄窗截图及 UIA、键盘操作。早期首屏 125% 和 150% 证据、失败记录与焦点限制见首屏观察，不外推为所有系统设置通过。 |
| 06、07 | `insights`、`scope`：3,028 Token、63 个会话，纽约 25 小时日期中重复的 01:00 分别为 130 与 17 Token，区分缺口与零。精确偏移与半开边界另见[独立对账](./hotspots/README.md)。 |
| 08、09 | `scope`、`insights`、`records`：组合筛选、快速切换、手动和定时刷新、外部改写与还原、局部重试，按结果而非请求次数判定。 |
| 10 | `records`、`drill`：趋势、排行、日历下钻，核对匹配行、详情和撤销后范围。 |
| 11、12 | `sessions`、`recent`：活动分布、排行切换、成员记录，最近会话分页、返回、变更提示与重载。 |
| 13、14 | `behavior`、`usage`：行为分类、工具与样本限制；切换归因维度、指标、粒度和工具条件，核对明细与合计。 |
| 15 | `status_report`、`status`、`status_lock`：完整分布和诊断、另一进程持锁，取消等待不终止写入者；真实写入中切换、取消、继续、关窗、重开后无重漏。 |
| 16 | `quota`：空账号目录，检查进入页面前后的行为、失败提示和脱敏。服务商混合结果与缓存使用受控端点，不登录个人账号。 |
| 17 | `export`：三页 Windows 系统另存为、取消、写入失败与重试、临时钻取和全局范围；用 [Web 下载摘要](./native/export/web.json)独立比较中英各两份导出。 |
| 18 | `terminal`：新旧 Release `dash` 在独立 Windows 控制台实际显示 `$0.38`、`gpt-5`、`33.3%`、`66.7%`，按 `q` 退出码均为 0。另见[跨端检查](./rust-dependencies.md)、[浏览器记录](./js-dependencies.md)与同一合成库的旧新 CLI 交替导出。公开视图拒绝 25 个私有请求，离线三页不访问 API；不将早期浏览器记录计为原生复验。 |
| 19 | `status` 的持续写入反馈，另见[预先冻结的排行榜热点](./hotspots/README.md)。20 对主负载排行 p95 从 121.20 降至 96.28 ms；28 项保护检查通过。230,400 条压力库对账一致，但 30 天摘要和记录两项变慢，不能推断所有路径都提速。 |
| 20、21 | [核心库](./rust-dependencies.md)、[原生依赖](./native-window.md)、[文档工具及审计例外](./js-dependencies.md)，共享库真实 SQLite、业务与架构测试；桌面争锁、取消和跨版本读写按最终数据核对。 |

**未验证：** Windows 10、真实安装/升级/降级/卸载及注册、全部缩放与系统辅助设置组合、前台焦点、Mica、空闲 60 秒呈现、启动与稳定内存的完整同机配对。不以解包运行或旧端结果替代这些检查。
