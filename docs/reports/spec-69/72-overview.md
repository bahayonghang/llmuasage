# 本地用量总览验收

在同一份 96 条合成事件上，Web HTTP、原生 IPC 及 Web 实屏的九组读数均与独立 SQL 相符。Windows 总览在该库上复验其中八组实屏。第九组的原生读数另在仅保留原始事件 `codex:exact` 的隔离副本上，以全局自定义日期核对。全部范围按纽约时区显示 3 个活跃日、96 条记录、63 个规范会话和 3,028 Token。其中 3 条有定价依据，已知费用合计 0.375 USD。[Web 对账、操作及独立 SQL 复现](72-web/README.md) · [原生 IPC 与实屏读数](72-native.json)

| 核对项 | 实测结果 |
| --- | --- |
| 构成 | 非缓存输入 2,945、缓存读 42、缓存写 6、输出 34。逐事件累计得到未分类 2、超出权威总量 1。推理诊断为 10。 |
| Codex 样本 | 60 非缓存输入、40 缓存读、30 输出，持久化权威总量为 130。输出中已包含 10 个推理 Token。缓存读取占比为 40%，全部 1 条记录已定价，费用为 0.125 USD。[原生明细](72-native-codex.png) |
| 费用与零值 | 来源报告样本显示 0.25 USD。可靠零定价显示 0.00 USD。无依据时显示破折号及覆盖条数。零输入时显示没有可计算的输入。 |
| 趋势与排行 | 时段和排行使用相同筛选。纽约回拨日两个 01 时带不同偏移。以实际桶起点布置横轴，无记录的时段断开线段。每个维度保留前五及剩余合计。 |
| 请求体积 | 全部范围的原生摘要 336 字节，Web 摘要含范围外层共 442 字节，Token 分布两端均为 1,414 字节。原生首屏没有查询事件、会话列表、额度或运维诊断。 |
| 交互与恢复 | 原生用 Enter 选择并清除来源与模型，用方向键移动时段读数。在仅 Codex 的空日期范围显示纽约时间 2026-11-02 01:07:13 的最近匹配记录。键盘选择 **View all time** 保留来源并恢复 3,016 Token。Web 实测覆盖新范围摘要失败、分布失败与各自重试。 |
| CSV | Web 的总览、用量记录下载与原生 Save As 均得到 955 字节。逐字节对照原金样，唯一变化是汇总会话从 66 更正为 63。SHA-256 为 `58a0195ee4057b2dd9df462fe94a5b91a2641440df8532dcd90c89bbc80504a5`。 |

1440×900 的浅色 Web 与 1280×800 CSS 像素的深色原生窗口，首屏均能读到范围、摘要、费用覆盖及趋势。390×844 的中文 Web 将趋势与排行按顺序堆叠。原生截图在 120 DPI 下为 1600×1000 像素。合入 #73 后，从全范围记录页的 20 条首批中按 OMP 来源下钻，结果为 1 条记录、9 Token。返回总览恢复全局 3,028 Token。[原生首屏（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-69/72-native-dark.png) · [Web 宽屏（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-69/72-web/overview-1440.png) · [Web 窄屏（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-69/72-web/overview-390.png)

## 复现原生对账

准备来自本规格基准记录的可移植 `baseline-receipt` 包，按 Web 对账说明生成 `NEW/edge/llmusage.db` 和 `NEW/views-oracle.json`。Windows Python 需安装 Playwright 和 psutil。本脚本使用包内的 `drivers/common.py`、`knownfolders.py`、`native_rect.py`、`probe.js`、`edge_csv.py` 和 `edge-csv.json` 中的原 CSV 金样。

```powershell
npm --prefix desktop run build
cargo build --locked --manifest-path desktop/src-tauri/Cargo.toml --bin llmusage-desktop
python -B docs/reports/spec-69/72-native.py --baseline BASELINE/baseline-receipt --fixture NEW --host TARGET/debug/llmusage-desktop.exe --dist desktop/dist --output OUT
```

将 `TARGET` 替换为桌面 crate 的目标目录。探针先核对 Windows 的 Profile、Roaming 和 Local 已知目录，再在临时用户目录下通过 SQLite backup 建立合成数据库副本。它从 43173 加载构建好的前端，连接真实 WebView2 和 Tauri IPC，用 Win32 操作应用拥有的保存对话框。原生 Codex 单条实屏使用第二份副本，仅保留完整夹具中同一个有效用量事件，日期为利马 2026-11-01。结束后关闭服务器及原生进程，移除临时用户目录。输出目录保留 JSON 和截图。

## 回归检查

独立复核定位的四处偏差已分别修正。SQLite 测试覆盖认证的 Antigravity v3 原生独立推理、推理已包含在输出中的历史样本，以及空范围最近事件的模型隔离。渲染测试覆盖 6 月 1、2、30 日的真实位置和断线。客户端测试与实屏操作覆盖新范围失败后隐藏旧排行、重试、空范围恢复和其余筛选保留。

单票阶段的定向统计查询 5 项通过。合入 #73 后，完整查询目标 17 项、看板 JS 91 项、桌面组件 93 项和桌面脚本 4 项通过，记录页另按 SQL 逐项核对全部 96 条日志及六种分布。另通过 TypeScript、Vite 和 VitePress 构建。Design Atlas 在共享总览样式与桌面总览组件上均为 0 FAIL、0 REFLEX、0 WARN。23,040 条事件的数据另用于检查交互基准读取的真实可见数字，完整性能取样见规格的整体验收。
