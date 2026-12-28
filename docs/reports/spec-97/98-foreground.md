# #98 固定程序的前台测量复核

[基础协议](./98.md) · [同步超时诊断](./98-sync.md) · [原始窗口清单](./98-windows.json)

保留原有冻结表。首次窗口记录对应旧版驱动，新版前台重放使用 `984b85cabe09177a4ff3f74e17f0474cc2c2bb03`。前台时段获准后，新增的 `--reserved` 允许在已预留的桌面启动。仍须全程检查窗口归属、焦点、遮挡、输入时刻和锁定状态。对开启 DirectComposition 的窗口，GDI 客户区直读可能返回黑图，改为仅读取未遮挡的客户区合成像素，排除圆角。观察到像素的时间仅作上界。

## 固定对象

基准为 `22f0ef8dcc6e771af838dcc1ff44a2c94aa38ae9`。对照机为 Windows 11 build 26300、120 DPI，客户区 1280×800 逻辑像素，合成夹具、初始计价和预选热点均未更换。下文相对仓外同级目录 `llmusage-spec-97-evidence`。重放在隔离运行目录进行。此轮使用 `diagnosis/fixtures`，与原 `98/fixtures` 的 135 个清单条目完全一致。原库对账后残留的四组空 WAL 与共享内存辅助文件已移出归档，重新核对清单通过。

原程序未改。通过 PE 的 RSDS 标识和 age 验证对应的 PDB。已检查 Cargo 指纹和真实静态符号。GPUI 构建未启用帧分析，桌面运行时也没有注册测试用 SQLite 跟踪回调。符号位置和线程生存期都不足以重建内部查询、布局和绘制的 QPC 区间。核对见 `timing-internal/audit.json`，重放说明见同目录 README。

## 显示反例

仅在受控基准进程前台窗口上记录合成元数据。六次 Tab 操作共取得七帧，七帧都能找到与其目标时刻精确匹配的合成记录。仅后两次操作有非零输出完成时间。DComp 统计查询自身的耗时中位数为 48.0 µs，最近秩 p95 为 75.5 µs。该开销不包含全部采集过程。

同一观测方式对完全离屏的图层也得到 12 帧精确时间匹配，其中两帧甚至对应非零输出完成记录。因此未将这些信号当成指定内容实际显示。前台数据为 `frames/watch-2/observe.jsonl` 和 `frames/watch-2/trace.json`。独立反例见 `display/repeat-2/visual.jsonl` 和 `display/README.md`。实际显示时延仍缺测，输入反馈 100 ms 预算没有得到验证。

## 双侧测量的范围

本轮用户明确允许在该修订的隔离源码副本和后续候选上应用同一组测量探针。另记程序、脚本、构建和运行开销。原始二进制、依赖锁、原始样本、热点、起止定义与验收门槛不变。两侧无法同样测得的指标保留缺样。不能证明实际显示的样本一律拒绝。探针不得用于发布产物。

## 原版空闲和探针试采

[分次摘要与文件校验值](./98-probes.json)。历史清单记录初次重放，后续结果追加在此。此前的失败不移除。

- 原版 `frames/idle-real-w1` 在 wide 库上完成 60 秒前台静止。区间内无输入、UIA 轮询或额外提交。DXGI 追踪头尾各有一次正控，单交换链，无事件和缓冲丢失。稳定后第 5 至 10 秒进程树 Private Bytes 的轮内中位数 82,683,904，峰值 82,718,720，CPU 时间 2,000 ms。原版另有 3 次未能取得前台、4 次中断。仅一轮完整，尚无轮间验收结论。
- 业务探针 `a62f80c61fa253f0461a43586f601b720fb73838`，帧探针 `57cd6f9a226f2624297ee0f900df54e8e3b00d9e`。隔离 Release `probes/b03` 有 77 个业务测点。构建时使用的 prepare.py 后续只整理了导入顺序，生成源码摘要以当次 inputs.json 为准。锁文件前后相同。仅在隔离目录开启，退出时写事件，记录满缓冲丢数。空闲和内存用原版。
- `frames/instrument-e1` 的边界库首屏与趋势有 58 个事件，两次读取分别为 0.4752 和 0.5247 ms。`frames/instrument-main-explore1` 主库完成 41 步，获得 1,991 个事件。频率 10 MHz，均无缓冲溢出。两个试次分别有 4 和 263 个提交编号，只取得 2 和 150 个不同的刷新编号。尚未证实与具体内容首次显示一一对应，均不进入显示时延。压力库首次探测未取得前台，首次迁移尝试在启动前因桌面有输入而跳过。
- 还需分开记录采集开销、确认具体结果与首次显示关联并补齐分组。唯一旧版例外见[压力库同步中浏览](./98-sync.md)。

在 #98 工作树根目录，设 `E` 为仓外证据目录的绝对路径，`REG` 为本机 Cargo registry/src 下带本次校验包的索引目录，`STAGE` 为未创建的仓外绝对路径。使用 Python 3.14。重放前应检查构建日志、锁和生成源码摘要，并封存独立程序。

```sh
python -B scripts/spec-97/frame_probe/prepare.py . 22f0ef8dcc6e771af838dcc1ff44a2c94aa38ae9 "$REG" "$STAGE"
cd "$STAGE/tree"
CARGO_TARGET_DIR="$STAGE/target" cargo +1.100.1 build --manifest-path desktop/native/Cargo.toml --config "$STAGE/overrides.toml" --release --locked --offline
cd -
python -B scripts/spec-97/frames.py --exe "$STAGE/target/release/llmusage-native.exe" --profile main --fixtures "$E/98/fixtures" --out "$E/frames/new-main" --scenario explore --measure --foreground
```

本轮使用自有窗口启动器时另传 `--launcher-socket` 指定独立的 cua-driver 管道，进入预留时段后传 `--reserved`。未取得前台则退出，不能将私有桌面读数填入缺项。
