# Windows 记录页首开与 Web 时间范围查询复测

2026-12-04 UTC，Windows 原生记录页首次显示正确行和小计的中位数从 **157 ms 降至 68 ms**，p95 从 **172 ms 降至 73 ms**。Web 三个等价范围的核心 HTTP p95 从 **79.68 ms 降至 60.28 ms**，比旧版的 46.74 ms 高 13.54 ms。候选的 7 天和 30 天查询均快于旧版，剩余差距集中在全部历史。

同一台 Windows 11 26300、Core Ultra 9 275HX，Edge 158，Cargo locked debug，原生加载 Vite 生产资源。直接对照是 `d98e96b` 与其本地修改版本，历史对照是 `2e96ac2`。#76 正式受测的 `8f52072` 另有历史报告。范围库从 v24 备份后迁移到 v25，23,040 个事件、1,440 个半小时桶的逐行摘要在两库完全相同。另有 96 个事件的边界库。各次构建与计时串行。完整 SHA、二进制与前端资源哈希、时钟和独立 SQL 期望见[输入清单](inputs.json)。[历史验收](../76-acceptance.md)

## 原生记录页

两版各自从五个独立 Tauri 进程的 UTC 总览出发。1280 × 800 CSS 像素、125% 缩放。完成总览后再空闲 1.5 秒，以真实点击为起点，在动画帧读取选中反馈、正确的首个事件键与 528,240 Token 小计。每次首次进入后返回总览，再在同进程点一次记录。以下为中位数 / 最近秩 p95，单位 ms。五个样本的 p95 等于最大值。[dev 原始 IPC 和帧读数](native-records-dev.json) · [候选原始 IPC 和帧读数](native-records-candidate.json)

| 点击终点 | dev | 候选 |
| --- | ---: | ---: |
| 首次进入，导航反馈 | 12 / 13 | 10 / 15 |
| 首次进入，正确首行 | 28 / 34 | 20 / 26 |
| 首次进入，正确首行和小计 | 157 / 172 | 68 / 73 |
| 返回总览，正确读数 | 18 / 33 | 15 / 25 |
| 热切记录，正确内容 | 20 / 27 | 15 / 25 |

首开五个原始值为 dev **172、157、157、151、152**，候选 **66、69、68、62、73**。候选最慢一轮仍比 dev 最快一轮快 78 ms。两版首入都调用 5 次 IPC，响应中位分别为 40,720 B 和 40,722 B。热切时都只调用一次 `runtime_info`。这里的冷指新进程；操作系统文件缓存照常工作。

| 首次进入 IPC | dev 中位 / p95，ms | 候选中位 / p95，ms |
| --- | ---: | ---: |
| statistics_distribution | 141 / 158 | 49 / 53 |
| source_options | 28 / 32 | 7 / 11 |
| logs | 9 / 11 | 8 / 11 |
| heatmap | 10 / 12 | 11 / 12 |
| runtime_info | 8 / 10 | 9 / 10 |

图表的小计等待 `statistics_distribution`。原实现分别扫描事件来生成周期、模型、来源和拆分序列。候选在同一读取事务中按周期、模型、来源一次分组，按定价状态汇总费用，用补偿求和折叠各维度。全时段另读一次时间跨度，决定周期大小。来源选项只读取筛选范围内的桶投影，省去了求每个来源最后事件的查询。

候选在点击后中位 5 ms 即派发分布 IPC，54 ms 收到结果，68 ms 见到正确内容。这三个数各自取五轮中位数。首次见到的活动页面查询可与版本校验并发；已访问过的键在校验完成后再复用或重读。换版本时丢弃预发结果，换页面时取消旧读取。宿主在一个持久只读连接上读取 Schema、版本及有效 worker 锁。单独看 `runtime_info` 的 IPC 往返没有测得稳定加速。

## Web 请求

每版每个范围测五轮，每轮预热一次后发五个完整 HTTP 请求，表格每格 25 个样本。核心耗时含收到完整未压缩响应体，p95 取最近秩。旧版驱动显式注入 UTC。三版 7 天、30 天、全部逐项核对为 61,728、264,160、528,240 Token。旧版 1d 和新版今天、滚动 24 小时的读数分别为 17,648、8,848、8,896，仅作各自口径校验。[旧版原始值](web-ranges-legacy.json) · [dev 原始值](web-ranges-dev.json) · [候选原始值](web-ranges-candidate.json)

| 范围 | 旧版中位 / p95，ms | dev 中位 / p95，ms | 候选中位 / p95，ms | 最大 JSON B，旧 / dev / 候选 |
| --- | ---: | ---: | ---: | ---: |
| 7 天 | 15.43 / 18.54 | 14.41 / 16.33 | 12.69 / 15.43 | 5,036 / 474 / 474 |
| 30 天 | 41.06 / 46.74 | 40.91 / 50.55 | 35.10 / 40.21 | 6,062 / 480 / 480 |
| 全部 | 41.75 / 47.07 | 69.44 / 83.42 | 53.86 / 65.93 | 4,866 / 468 / 468 |
| 合并，75 个样本 | 39.01 / 46.74 | 40.91 / 79.68 | 35.10 / 60.28 | 6,062 / 480 / 480 |

旧版 `scope=interactive` 从桶表汇总用量，另读最后事件时间、趋势、分组和健康信息。三个范围的桶费用依次为 0.2909808、1.246184、2.491524 USD。现版 `scope=statistics` 返回选区和事件摘要，按规范身份去重会话、计算当地活跃日期并逐事件对账。范围夹具的全部 23,040 个事件均缺少定价依据，三个范围的已知费用均为 null。独立查询分别核对了两种费用定义。

对同一源码的附加入口开启 SQLite PROFILE，逐个发送真实 HTTP 请求，保存参数化 SQL、实际绑定后的 SQL、各语句耗时与查询计划。全部范围下，旧版 23 条 SQL 合计 35 ms，其中按来源与主机求最后事件的两个查询合计 23 ms；dev 的事件摘要一条用 76 ms，候选核心 SQL 合计 43 ms。候选仍需扫描 23,040 条事实并为两个 DISTINCT 维护临时 B 树。在没有 v3 Antigravity 标记时，查询能在同一快照内省去逐事件认证分支；有标记时继续按主机和来源核对。UTC 常用格式取日期前缀，非零偏移继续转换。规范会话的 ASCII 边界快路径跳过 Unicode trim，其余复用同一套空白集合与回退规则。[三版字段、绑定、计划及分段测量](web-attribution.json)

| 全部范围，同一 SQL 的独立 SQLite 重放 | dev 中位，ms | 候选中位，ms |
| --- | ---: | ---: |
| 完整摘要 | 53.56 | 39.97 |
| 去掉规范会话 DISTINCT | 29.99 | 22.61 |
| 再去掉当地日期 DISTINCT | 27.42 | 18.50 |

每种消融预热一次、测五次。会话身份计算与去重合计在两版分别占约 23.56 和 17.36 ms，其余仍需读取事件、汇总通道与定价。SQLite 字节码将旧 SQL 的常量 `char(...)` 放在 `Once` 分支，不能据表达式出现次数推算每行创建空白字符集。独立重放使用 Python 所带 SQLite，与 Rust debug 服务的绝对时间有差异。三版独立建连、读 Schema 并关闭的中位数约 1.5–1.7 ms；读取已返回头部的全部响应体约 0.17–0.28 ms。Python 重新编码 JSON 的样本用于估计量级。PROFILE 的毫秒精度、探针写盘和宿主调度使各阶段无法精确加总为产品 HTTP 耗时。

| 候选 Web 预算 | 实测 | 上限 |
| --- | ---: | ---: |
| 25 次范围点击的可见反馈 p95 | 2.2 ms | 100 ms |
| 150 个摘要 HTTP 的 p95 | 54.33 ms，六个范围最高 65.93 ms | 400 ms |
| 摘要最大未压缩 JSON | 508 B | 131,072 B |

另对实际导航产生的 13 个分区各预热一次、采五次，最慢分区 p95 为 202.50 ms，最大响应 20,431 B。旧版和新版 DOM 计时终点不同，跨版本时间范围比较采用完整 HTTP 响应。[dev 导航](web-navigation-dev.json) · [候选导航](web-navigation-candidate.json)

## 调用边界与正确性

- Web 新服务总览就绪并停留 1.5 秒，dev 与候选都只有摘要和分布 2 个请求，共 1,861 B。候选五次原生冷进程也都只有偏好读写、运行信息、摘要和分布 5 次 IPC。进入记录之前，日志、近期会话、排行、详细用量、每日趋势和额度调用均为零。Web 完整导航及原生统计页操作均未调用额度。[Web 轨迹](web-navigation-candidate.json) · [原生轨迹](native-records-candidate.json)
- 96 个事件共 3,028 Token、63 个规范会话。九个选区、54 组指标与维度组合核对了事件顺序、费用覆盖和会话成员。Playwright 对真实 WebView2 的首屏、来源筛选、模型下钻、日期筛选、撤销及焦点恢复做了逐键比较；五页记录分别有 20、20、20、20、16 行。[独立 IPC 对账](native-accounting.json) · [可见记录与返回](native-record-checks.json)
- 同一窗口内依次外部改桶、改事件、翻页并使历史游标失效、用 SQLite 在线备份 API 还原。所有步骤通过，恢复后总数回到 3,028。连续外部写入后重返总览只重新读取一次摘要。[缓存复验](native-cache-check.json)

## 复现

从仓库根目录运行。按[母库生成方法](../baseline-receipt/README.md)生成旧版 v24，备份后运行 dev 的 `llmusage init` 生成 v25。旧版依赖真实 UTC 日期。重跑其他日期时按同日重建两库，更新独立期望与下列时钟。原始测量日的期望保存在 `inputs.json` 的 `oracle`。固定日期的复验需同日系统环境。

```powershell
$r = 'docs/reports/spec-69'
$d = "$r/perf-followup/drivers"
$base = "$r/baseline-receipt"
# $py 指向装有 Playwright、psutil、pywin32、tzdata 的 Python
# $old、$dev、$cand 各自包含对应的 locked debug 程序，原生版本另含生产 dist
# $v24、$v25 为范围库文件，$edgeDb 为 96 事件库文件，$out 位于仓库外
$clock = '2026-12-04T12:00:00Z'
$oracle = "$r/perf-followup/inputs.json"
& $py -B "$r/76-web-legacy.py" --repo $oldCheckout --cli "$old/llmusage.exe" --fixture $v24 --edge $edge --output "$out/legacy.json"
foreach ($bin in @($dev,$cand)) {
  $id = Split-Path -Leaf $bin
  & $py -B "$d/measure_native_records.py" --label perf --revision $id --package $base --database $v25 --host "$bin/llmusage-desktop.exe" --dist "$bin/dist" --clock $clock --output "$out/$id-native.json"
  & $py -B "$d/run_web_ranges.py" --cli "$bin/llmusage.exe" --fixture $v25 --edge $edge --revision $id --clock $clock --oracle $oracle --output "$out/$id-ranges.json"
  & $py -B "$d/navigation.py" --cli "$bin/llmusage.exe" --fixture $v25 --edge $edge --revision $id --clock $clock --output "$out/$id-navigation.json"
}
$native = @('interaction','--package',$base,'--database',$edgeDb,'--host',"$cand/llmusage-desktop.exe",'--dist',"$cand/dist",'--output',$out)
& $py -B "$r/76-native-drivers/cache_check.py" @native
& $py -B "$d/record_checks.py" @native
$edgeDir = Split-Path -Parent $edgeDb
& $py -B "$r/72-web/accounting-oracle.py" $edgeDir "$edgeDir/views-oracle.json"
& $py -B "$r/74-oracle.py" $edgeDir "$edgeDir/views-oracle.json" "$edgeDir/session-oracle.json"
& $py -B "$r/76-native-drivers/oracle_check.py" @native --oracle $edgeDir
```

在每个版本的临时检出中将 `drivers/perf_trace.rs` 复制为 `examples/perf_trace.rs`，串行运行 `cargo build --locked --example perf_trace`。探针只在归因运行中使用。以下命令分别以 `legacy` 和 v24、`dev` 和 v25、`candidate` 和 v25 执行，读取对应的可执行文件。

```powershell
& $py -B "$d/web_attribution.py" --mode $mode --cli $traceExe --fixture $db --oracle $oracle --output "$out/attribution-$mode.json"
```

产品构建顺序为 `cargo build --locked --bin llmusage`、`npm --prefix desktop run build`、`cargo build --locked --manifest-path desktop/src-tauri/Cargo.toml`。定向检查覆盖根 crate 的 query、api、store 及桌面 Vitest、TypeScript、Vite 和 Tauri 测试。

完整 `just ci` 在 Windows 上通过，涵盖根库（1,065 项通过，19 项忽略）、8 个集成测试目标、Web 检查、桌面 Vitest（103 项）、Tauri 测试和 VitePress 构建。首轮有一项 Explorer 测试将首屏请求计入切换指标后的请求数。改为等面板就绪后计数，仍断言切换只调用一次 Explorer。两个相关用例连续三轮通过后，从头重跑了完整门禁。
