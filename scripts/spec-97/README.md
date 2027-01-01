# #98 与 #116 窗口样本重放

在仓库根执行。夹具、程序和 Rust 探针按 [#98 基线报告](../../docs/reports/spec-97/98.md) 重建。只向新文件写结果。

```bash
E=../llmusage-spec-97-evidence
S=scripts/spec-97
F=docs/reports/spec-97/98.json
python -B "$S/check_baseline.py"
python -B "$S/compare.py" "$F" "$E/98/read-check.json" --scope rust --baseline-only --rust "$E/98/base/samples.jsonl"
```

`check_baseline.py` 在临时目录导出固定修订 `22f0ef8` 的桌面源码和 #77 驱动，再复制本次检出的 #98 脚本和冻结协议。这样即使候选移动了输入处理，仍可按原始位置测试探针。已归档证据默认来自同级 `llmusage-spec-97-evidence`，也可设置 `SPEC97_EVIDENCE`。未提供必要档案时，相关测试会显示跳过，不能作为基线验收。

窗口命令需要另行采集的前台事件。当前 `frames.py` 能记录语义回执、像素观察上界和空闲 DXGI 跟踪，单独运行它不能生成完整的窗口计时。缺少实际显示、查询和布局事件时保留未测状态。单元测试用临时合成数据验证比较器，不能计入基线。

## 双侧测量探针

所有命令行比较均校验冻结协议的文件摘要。窗口比较必须指定 `--base-probe` 和 `--stress-diagnosis`，双侧比较还需提供候选的构建摘要和测量目录。空闲、内存和 CPU 仍取未加探针的 Release，其他窗口计时只接受相应修订的测量程序。每条非空闲记录须有同一目录下的 `pm.json`、`pm.log`、`pm.csv` 及 `sandbox/user/.llmusage/spec97.tsv`。在事件文件的 `capture_sha256` 中按文件名记录前三个文件的字节摘要，TSV 对应回执的 `trace_sha256`。比较器用原始跟踪重算输入送达、查询、布局、绘制和实际显示时刻。

```bash
python -B "$S/compare.py" "$F" "$E/98/measured.json" --scope windows --baseline-only --windows "$E/frames/scenarios.jsonl" --stress-diagnosis "$E" --base-probe "$E/probes/b06"
python -B "$S/compare.py" "$F" "$E/116/measured.json" --windows "$E/116/scenarios.jsonl" --rust "$E/116/pair/samples.jsonl" --stress-diagnosis "$E" --base-probe "$E/probes/b06" --candidate-probe "$C" --candidate-revision "$REV" --candidate-release "$EXE" --candidate-sha256 "$EXE_SHA" --candidate-probe-seal "$SEAL"
```

原版可执行文件为 `$E/baseline/llmusage-native.exe`，摘要沿用冻结的 `98.json`。基准探针固定到 b06 的 `release.json` 字节摘要。b04、b05 等较早的试采单列。候选须另行封存未修改的可执行文件 `EXE`、测量目录 `C`、两者共同的 Git 提交 `REV`，以及从构建记录独立取得的原程序 SHA-256 `EXE_SHA` 和 `C/release.json` SHA-256 `SEAL`。这些外部摘要是信任起点，校验测量档案不能证明构建机自身可信。

每个探针目录保留 `release.json`、`inputs.json`、`build.log`、`llmusage-native.exe`、`tree/` 和 `deps/`。前者列出 `revision`、`sha256`、`locks`、`inputs`、`build_log`，后两项分别为输入清单与日志的字节摘要。按[隔离构建步骤](../../docs/reports/spec-97/98-foreground.md)准备，保留相同的工具和归档换行符。比较器核对原始 Git 归档、应用测点、GPUI 钩子、冻结的两份锁文件和当前 `frames.py` 的字节摘要。两侧原版与测量版程序均不可互换。

仅在测量模式下，`filter.open` 的四项选项查询可在同份回执中紧邻的 `filter.form` 发起后、打开列表输入送达前全部完成。反馈和内容仍从打开列表的输入送达时刻开始，不能把跨次操作、缺失查询或跨越输入送达的预取计入。

## 压力库同步中浏览

按 [#98 的单项决定](../../docs/reports/spec-97/98-sync.md)，原版窗口命令必须传入 `--stress-diagnosis` 指向仓外证据根。比较器校验冻结的 `98.json`（统一 LF）、`diagnosis/summary-final.json` 和后者索引的全部原始记录。缺档、修改场景或另交原版 `stress / sync.browse` 样本均会失败。保留旧版 12 次超时、49 次版本变化和证据索引。输出 `windows.stress["sync.browse"].base` 的 `status` 为 `failed`、`n` 为 0，无 p95 或相对增幅。比较器成功退出仅表示所选范围的规则已核对，旧版此格仍为失败。

候选在相同压力负载下至少提交 20 轮。五个阶段各报绝对毫秒值的最近秩 p95，反馈 p95 至多 100 ms。每轮 `sync.browse` 与同轮候选的 `sync.finish` 必须来自同一份成功回执。忙碌后点击浏览，在正确内容显示后仍需观察到可取消的任务，再核对完成和全部时间。UIA 只用于核对状态、范围与读数。反馈、显示和其他时延继续取原有前台事件。候选浏览事件 JSON 另需两项证据。

- `fixture_manifest_sha256` 为实际使用的原夹具 `manifest.json` 字节摘要，须与冻结清单一致。
- `uia_sha256` 将 `sync.initial`、`sync.start`、`sync.browse`、`sync.finish`、`sync.readback`、`sync.all` 六项分别映射到同目录对应的 `<动作>.uia.json` 字节摘要。保留原始快照。UTC 2026-01-01 至 2026-11-14 的历史数据为 157,440 条、3,608,640 Token。同步完成后全部时间为 263,168 条、5,708,384 Token。

仅在显式测量模式下，原版压力库的 `sync.finish` 可以使用带 `terminal_only_after_failed_browse: true` 的成功回执。比较器核对开始、浏览超时、独立完成、恢复和回读的动作顺序。保留超时的 `sync.browse.uia.json`，单独核对 `sync.finish.uia.json` 中的终态及 `sync.initial`、`sync.all` 两次对账。在以上六项之外，另存 `sync.recovery`，七份快照都须在事件的 `uia_sha256` 中列出。显示时间仍由同步完成后的首次实际显示决定。以后看到的 UIA 终态和恢复页面都不计作浏览成功。新增超时按轮次和回执摘要列入 `windows.stress["sync.browse"].base.terminal_timeouts`，先前 12 次超时继续保留。

`sync.finish` 仍须提交双侧交替样本，其他规模和场景沿用原门槛。仅独立设置页使用原有的 `candidate_only`。新超时、错数和缺样均不能用补采取代。

### 导出前复核

每次启动使用新目录，追加一行到同级 `series-<批次>-<段>.jsonl`。字段见 `test_attempts.py`，`attempt_id` 和 `folder` 均为唯一目录名。保留 `number`、`side`、`receipt_sha256`、`ok`、`error`，并将逐项拒绝原因写入 `rejected`。重试仍用原轮号和新的尝试 ID。比较器核对目录、日志、回执、导出的每次启动和排除原因。只有未启动时桌面繁忙、输入或窗口干扰、UIA 归属冲突和前台覆盖不足可作为采集干扰重测，应用超时或错数会阻止通过。结果的 `attempts` 保留日志摘要、拒绝记录与计数。早期无尝试 ID 的原驱动记录单列，禁止混入计时行。

非同步快照也要逐一归档。比较器依据封存的 `98/fixtures/manifest.json` 复核原始库和屏幕读数。会话页先等每日、每周和排行读完，滚动到排序按钮和首行均可见并留存 `sessions.ready`，点击后核对首行仍在屏内。后续下钻只能核对身份。两次翻页、会话排序、费用明细和切范围的首反馈必须在相应输入已派发并能关联到最终应用的查询后才开始布局。任何读回时间都不作显示时间。

用 `python -B -m unittest discover -s scripts/spec-97 -p test_stress_browse.py` 检查比较器。设置 `SPEC97_EVIDENCE` 可指定封存证据根，默认取仓库同级的 `llmusage-spec-97-evidence`。没有原始诊断时，依赖封存记录的测试会跳过，正式比较会拒绝缺档。测试的候选时序和快照均为合成数据。

每次成功启动须导出该模式的完整场景集，每项只出现一次。即使某项仍有 20 轮，也不能从额外的成功轮次中挑掉该项。已留下启动回执或跟踪的目录不能登记为未启动。复核时同时检查完整动作序列及每张快照的摘要。

独立设置的 `settings` 模式目前只支持候选数据的离线读回和导出。冻结的原版 `frames.py` 没有此采集模式，b06 也不产生设置页的第 8 个页面标识。#116 需要在候选侧接入并验证这一入口，保留共享计时边界，逐项核对探针等价性。原版没有对应样本，候选应单列绝对读数。

候选验收要求在同一客户区依次保存 `cold.overview` 和 `settings.open`，只导出后者，避免重复计入启动样本。总览须先读到夹具的 UTC 全时段数据。点击设置后，返回键应获焦，常规页显示简体中文，统计刷新行显示「关」。核对控件实际位置与设置页右侧实底的深色像素。仍按输入、绘制和实际呈现记录时间，不能用截图时间代替。

## 诊断构建

下列用例要看到普通构建里无法稳定出现的状态，程序须另加诊断改动。仓库不含读取这些变量的代码，改动只留在本机，不提交。

| 脚本 | 用例 | 需要的改动 |
| --- | --- | --- |
| `calendar_window.py` | `composition` | F8、F9，文字为 `2026-11` 和 `2026-11-01` |
| `calendar_window.py` | `contrast` | `CALENDAR_TWO_COLOURS` |
| `calendar_window.py` | `reads` | `CALENDAR_READS`、`CALENDAR_SLOW_DAY` |
| `popover_window.py` | `composition` | F8、F9，文字为 `ari` 和 `arial` |
| `popover_window.py` | `contrast` | `POPOVER_TWO_COLOURS` |
| `popover_window.py` | `loading` | `POPOVER_SLOW_FONTS` |
| `settings_forms_window.py` | `composition` | F8、F9，文字为 `ari` 和 `arial` |
| `overview_window.py` | `contrast` | `CALENDAR_TWO_COLOURS` |

环境变量由脚本自行设置。F8 和 F9 在两组用例里写入的文字不同，所以要构建两份程序，其余改动可以放在一起。路径均相对 `desktop/native/src/`。

1. `workbench/field.rs` 的 `Field::key` 开头。F8 写入一段尚未确定的输入法组字，F9 确定它。下面是日历用的文字，另一份换成 `ari` 和 `arial`。

   ```rust
   match event.keystroke.key.as_str() {
       "f8" => return self.replace_and_mark_text_in_range(None, "2026-11", None, window, cx),
       "f9" => return self.replace_text_in_range(None, "2026-11-01", window, cx),
       _ => (),
   }
   ```

2. `workbench.rs` 里 `let mut sky = Sky::new(prefs.light, prefs.oled, appearance.contrast);` 一行。设置变量后按高对比度绘制，只用黑白两色。

   ```rust
   let forced = ["CALENDAR_TWO_COLOURS", "POPOVER_TWO_COLOURS"]
       .iter()
       .any(|name| std::env::var_os(name).is_some());
   let contrast = forced.then(|| {
       let (background, text) = if prefs.light { (0xffffff, 0) } else { (0, 0xffffff) };
       crate::platform::Contrast { background, text, highlight: text, selected_text: background }
   });
   let mut sky = Sky::new(prefs.light, prefs.oled, contrast.or(appearance.contrast));
   ```

3. `workbench.rs` 的 `load` 中，紧接 `let importing = self.status.importing_overview();`。每次读取总览都向 `CALENDAR_READS` 指向的文件追加一行“预设 开始 结束”。结束日期等于 `CALENDAR_SLOW_DAY` 时，这次读取推迟 6 秒。后面的 `cx.background_spawn(async move {` 里第一句加 `pause.await;`。

   ```rust
   if let Some(path) = std::env::var_os("CALENDAR_READS") {
       use std::io::Write;
       let mut log = std::fs::File::options().create(true).append(true).open(path).unwrap();
       writeln!(log, "{} {} {}", scope.preset, scope.since, scope.until).unwrap();
   }
   let slow = std::env::var("CALENDAR_SLOW_DAY").is_ok_and(|day| day == scope.until);
   let pause = cx.background_executor().timer(Duration::from_secs(if slow { 6 } else { 0 }));
   ```

4. `workbench/settings/reading.rs` 里 `let enumerate = cx.background_spawn(async move {` 之前。设置 `POPOVER_SLOW_FONTS` 后，字体清单晚 12 秒读完。同样在异步块里第一句加 `pause.await;`。

   ```rust
   let pause = cx.background_executor().timer(std::time::Duration::from_secs(
       if std::env::var_os("POPOVER_SLOW_FONTS").is_some() { 12 } else { 0 },
   ));
   ```

在仓库根构建，把程序复制到仓外，随后撤销改动并确认 `git diff` 为空。正式用例仍用未改动的构建。

```bash
cargo +1.100.1 build --release --locked --manifest-path desktop/native/Cargo.toml
cp desktop/native/target/release/llmusage-native.exe "$D/calendar.exe"   # F8、F9 换字后另存为 popover.exe
python -B "$S/calendar_window.py" --exe "$D/calendar.exe" --db "$DB" --out "$D/reads" --case reads
python -B "$S/popover_window.py" --exe "$D/popover.exe" --db "$DB" --out "$D/loading" --case loading
python -B "$S/settings_forms_window.py" --exe "$D/popover.exe" --cli target/release/llmusage.exe --ssh "$SSH" --db "$DB" --out "$D/forms" --case composition
```

`DB` 是 edge 夹具的 `llmusage.db`，先把整个夹具目录复制出来再用，旁边须有 `manifest.json`。`SSH` 是 `fake_ssh.rs` 编译出的替身，可用 `rustc +1.97.0 --edition=2024 "$S/fake_ssh.rs" -o "$D/ssh.exe"` 生成。命令行程序用 `cargo +1.97.0 build --release --locked` 构建。`--out` 每次用新目录。窗口都开在私有桌面上，逐个运行，运行时不要编译。

`ssh_window.py --reload-busy` 和 `settings_forms_window.py` 的 `receipts` 用临时库里的触发器推迟写入回执，不需要诊断构建。触发器无法等待外部信号，只能靠计数拖延，次数按本机速度现算，约 1.5 秒。

## 联合验收的采集

`at_dpi.py` 把窗口放到指定缩放比例的显示器上，再运行任意一个窗口脚本。它不改显示设置，没有这种显示器时直接报错。

```bash
python -B "$S/at_dpi.py" 144 "$S/overview_window.py" --exe "$EXE" --db "$DB" --out "$D/overview-144" --case matrix
```

`acceptance_matrix.py` 按语言、主题、字号与缩放、窗口宽度逐一组合，每个组合保存总览、日历、设置三页和字体列表，并核对颜色对比度和横向溢出。文件名依次是语言、主题、字号与缩放、宽度和视图。高对比度用 `--contrast` 和 `CALENDAR_TWO_COLOURS` 诊断构建，只保存截图。

```bash
python -B "$S/acceptance_matrix.py" --exe "$EXE" --db "$DB" --out "$D/combinations"
python -B "$S/acceptance_matrix.py" --exe "$D/calendar.exe" --db "$DB" --out "$D/combinations-contrast" --contrast
```

`trend_feedback.py` 在私有桌面上点击统计粒度和柱高口径，连续读取窗口像素。得到的是从投递点击到读回画面的时间上界，含读取间隔，不是实际呈现时间。`--fixtures` 是整套已校验夹具的目录。

```bash
python -B "$S/trend_feedback.py" --exe "$EXE" --fixtures "$FIXTURES" --out "$D/trend" --profile stress --days 180
```

下面两个脚本占用用户的前台，运行前须先征得同意。它们只向自己的窗口投递输入，不改系统设置，原图只写到仓外的 `--out`。

```bash
python -B "$S/acceptance_foreground.py" --foreground --exe "$EXE" --db "$DB" --out "$D/foreground"
python -B "$S/taskbar_capture.py" --foreground --exe "$EXE" --db "$DB" --out "$D/taskbar"
```

- `acceptance_foreground.py` 约需三分钟。先点一次标题为 `llmusage test launcher 1` 的小窗口，把鼠标移到测试窗口以外，然后不要操作。脚本依次打开浅色、深色和 OLED 的材质与实色窗口，采集总览、日历、设置双栏和字体列表的合成像素，核对文字 4.5:1、图形和边界 3:1，再比较同一浮层在两种背景上的像素。中断的一轮会重试一次，已采集的图片会保留。`--only dark-mica dark-solid` 只采集指定的轮次。
- 同一脚本的 `--dry-run` 在私有桌面走完全部步骤，不占用前台，也不能证明合成像素。`--recheck <目录>` 用保存的图片重新判断。高对比度需要改系统设置，脚本不覆盖。
- `taskbar_capture.py` 约需一分钟。运行前退出 llmusage 并取消它在任务栏上的固定。脚本只读取自己按钮所在的矩形。倒计时开始后由用户按住 Alt+Tab，看到“已采集”再松开。`--skip-alt-tab` 只采任务栏。切换器里找不到自己的窗口时，可用 `--switcher-region` 保存整个切换器，图中会含其他窗口的标题，文件名带 `private`，不能直接提交。

像素判断由 `python -B -m unittest discover -s scripts/spec-97 -p "*_test.py"` 中的合成图片测试，不打开窗口。

## 文件关联

- `--windows` 所在目录是证据根。每行对应一次尝试，保留失败和超时。沿用同机 AB／BA 轮次与冻结的 `window` 场景、`oracle` 和 `metrics`。联合比较时两份 JSONL 的 `device` 一致。
- 每行的 `evidence` 为根目录内唯一的相对 JSON 路径，例如 `edge-01-base/records.next.json`。同目录保留原版 `frames.py` 的 `receipt.json`，空闲场景另存 `dxgi.json`。文件名使用字母、数字、点、下划线和短横线，禁止链接或目录回退。行内 `evidence_sha256` 对应原始事件文件的字节摘要。事件文件的 `receipt_sha256` 和空闲专用 `dxgi_sha256` 同理。
- 事件文件与行逐项匹配 `profile`、`scenario`、`round`、`side`、`device`、`clock`、`oracle`、`present_source`、`ok`、`foreground`、`unobscured`、`lost`。文件另存本次实际观察的 `result`，逐值核对冻结场景的 `reference`，保留整数精度。
- 事件文件用 `exe_sha256`、`pid`、`hwnd` 绑定同一次启动。用 `replay_start_qpc_ns` 关联回执中同名操作的 `start_qpc_ns`。空闲关联该次启动的 `cold.overview`。一个回执可包含不同操作。基准程序摘要取冻结清单的 `release.desktop`。同组比较固定驱动、每侧程序、DPI 和 1280×800 逻辑客户区。

同一规模、版本侧和轮次的 `cold.overview` 与 `overview.trend` 共享同一份启动回执、操作发起时间和进程创建 QPC 事件。两项均从进程创建计时。完整趋势可与正确总览同帧显示，也可更晚显示。时间先后按原始事件判断，不依赖清单里两个场景的书写顺序。

`sync.finish` 和同一回执的 `sync.start` 使用同一次同步输入。计时从该输入送达开始，送达时刻必须介于发起输入和首次观察到同步忙碌状态之间。终态的 UIA 观察时间不能用于延后计时起点。

## 原始事件

非空闲事件来自同一窗口、同一请求的显示跟踪（`etw_displayed` 或 `presentmon_displayed`）。在 `events_qpc_ns` 内保留 QPC 整数纳秒。行内毫秒值由下表端点差除以 1,000,000 得到，不预先舍入。仅提供该场景所需的端点。

| 指标 | 开始 | 结束 |
| --- | --- | --- |
| content_ms | start，进程创建或输入送达 | content，正确内容首次显示 |
| feedback_ms | start | feedback，相关反馈首次显示 |
| query_ms | query_start | query_end |
| migration_ms | migration_start | migration_end |
| layout_paint_ms | layout | paint |
| present_ms | paint | content |

回执的操作发起与 UIA 观察时间仅用于核对输入或创建事件所属的操作。保留原始跟踪供独立审查，摘要和事件一致性不能证明采集来源真实。

空闲用 `etw_dxgi`。行与事件文件均含 `quiet`、`recorder_control` 和回执的完整 `stable` 序列。按相同进程、线程和 60 秒区间从原始跟踪重新计帧。对照回执的 CPU、峰值、各秒进程树 Private Bytes 和正向控制帧。空闲提交计数仅用于空闲检查。
