# #104 总览启动的专用内存

本页补充[总览验收记录](./104.md)的第四项，沿用 [#98 前台协议](./98-foreground.md)。修复涉及 [#99 自绘标题栏](./99.md)的首次窗口尺寸。原始回执在仓库同级 `llmusage-spec-97-evidence/`，下文以 `E` 表示该目录，`A` 为 `E/104/mem-attribution/`。

## 复现

早期真实前台试测用原版 `22f0ef8dcc6e771af838dcc1ff44a2c94aa38ae9` 对照 `37b121faecf1044c80332bcd3a67fffc90a420f4`。同规模各一轮，四个有效区间各静止 60 秒，额外呈现均为 0 帧。专用内存超出 5% 上限。

| 合成库 | 原版（字节） | 早期候选（字节） | 增幅 |
| --- | ---: | ---: | ---: |
| edge | 81,977,344 | 90,763,264 | 10.72% |
| stress | 82,542,592 | 90,249,216 | 9.34% |

记录见 `E/wave/run-idle-probe-f/`，有效数据见 `E/wave/take-idle-probe-f-000{2,3,4,5}-*/score.json`。第一次中断已排除。

## 在非输入桌面定位原因

Windows 11 build 26300、120 DPI、1280 × 800 逻辑像素。只向自有窗口发送操作。用 #98 的 `frames.py` 和隔离合成库副本，选择全部范围、UTC 并关闭自动刷新后启动，核对正确摘要和完整趋势。待 UIA 读到趋势后，在第 5 至 10 秒每秒取一次进程树 Private Bytes，先按点求和再求中位数。另在末次采样后用 `VirtualQueryEx` 统计本次被测进程的内存区域大小。仅用于查因，UIA 不能证明首帧呈现，私有桌面不能证明前台合成或空闲帧。

- `E/104/attr-red.log` 重放 edge。原版 78,487,552 B，#99 87,369,728 B，早期 #104 87,535,616 B。两个候选都多出一个 7,798,784 B 的私有分配区，见 `A/memory-red-*/receipt.json`。
- 以 `9b2e3a9a7af8256ce6b4d7fc378e0eabe5746f92` 的 Git 归档编译同一诊断版。只改一项的结果见下表及 `A/memory-trials-*/receipt.json`。换回系统标题栏只用于判断增量来自何处。

| 诊断条件 | 进程树专用内存（字节） | 7,798,784 B 分配区 |
| --- | ---: | --- |
| 保留原绘制 | 87,545,856 | 有 |
| 同一图标线条交给 SVG 绘制 | 87,138,304 | 有 |
| 使用实色背景 | 90,599,424 | 有 |
| 仅关闭 GPUI 透明标题栏 | 79,622,144 | 无 |

GPUI Windows 0.3.0 的 `window.rs` 先用 `CW_USEDEFAULT` 创建窗口。自绘标题栏在 `events.rs` 处理 `WM_CREATE` 时通过 `SWP_FRAMECHANGED` 重算客户区，触发 `WM_SIZE` 和 Direct3D 11 渲染器的首次尺寸调整。之后 `SetWindowPlacement` 才应用实际目标。窗口附加回调与 `show`、`focus` 等设置无法改变前一阶段的默认尺寸。把主窗改作弹窗或对话框会改变窗口样式或所属关系。

同一归档保留自绘栏，初始外框按 `AdjustWindowRectExForDpi` 得到 1616 × 1008，实际需要 1618 × 1009，仍有两块各 6,553,600 B 的私有分配，合计读数 86,120,448 B。跟随 GPUI 的本机 DPI 边框计算后，首次就得到 1618 × 1009，客户区保持 1600 × 1000，对照回到 78,229,504 → 79,509,504 B。见 `A/placement/geometry-*.txt`、`A/exact/geometry-*.txt`、`A/memory-origins-*/` 与 `A/memory-spatial-*/`。内存分配和尺寸的关联来自上述实测。未单独追踪驱动如何使用各分配区。

## 修复与复测

产品提交 `f9d6a80e2bfc7b459d2df046d2b005497885bd93` 保留普通应用窗、GPUI 自绘标题栏、原生按钮与命中区、Mica 和全部图标。仅给现有 Windows 绑定启用 `Win32_UI_HiDpi`，桌面和根锁文件不变。

- `desktop/native/src/platform/initial_size.rs` 在创建主窗期间，向本进程的当前 UI 线程注册 Win32 创建通知。只处理一次 `HCBT_CREATEWND`，限定 GPUI 主窗类、无父窗口、应用窗口、可缩放边框和默认创建尺寸。只写创建记录中的宽高。所有通知都交给下一处理者，不读取输入或其他应用的窗口。
- 使用受工作区限制的 GPUI 客户区尺寸，按创建窗口的 DPI 换算，补左右和底部边框。位置、窗口显示与后续缩放由 GPUI 正常处理。根视图创建时释放注册句柄，异步打开失败也随闭包销毁。不能注册、窗口不匹配或拿不到 DPI 时，沿用 GPUI 原流程，内存改善可能不生效。更换 GPUI 版本时要复查窗口类、创建顺序和非客户区边框。
- Windows x64 MSVC，Rust 1.100.1，未插桩 Release。构建回执 `A/worka/binary.json` 记录的是提交前的 HEAD，已逐项核对其中 297 份 Rust 源和两份锁与提交一致。原版二进制 SHA-256 为 `f21021b89eac6559194d1f1ac75efc13a65114fc0c4cdd6d4a3de09e21a65944`，修复版为 `d79d10d26de41d06e20ddd11c1e399d19de6c954f0b9bcba3bfcc67e1df62416`。两种规模共用 #98 夹具清单 `df2b853f0e0ad8ad61b4287ef4b02fc6fd21fefc90a1e73d53173a6a23af509a`。

| 非输入桌面单轮预检 | 原版（字节） | 对照（字节） | 相对原版 | 与 5% 上限比较 |
| --- | ---: | ---: | ---: | --- |
| edge，修复前 `9b2e3a9` | 78,426,112 | 87,486,464 | +11.553% | 超限 |
| edge，修复后 | 78,544,896 | 79,478,784 | +1.189% | 低于上限 |
| stress，修复后 | 76,800,000 | 77,258,752 | +0.597% | 低于上限 |

失败复现见 `A/red-9b2e3a9.txt`，修复前后各点见 `A/memory-before-*/receipt.json` 和 `A/memory-worka-*/receipt.json`。比较器会检查已完成的总览路径、夹具规模、二进制、初始尺寸、DPI 和六个采样点。上述预检未安排真实前台交替顺序或每版 20 轮，不据此判定 #104 第四项或 #116 通过。

### 真实窗口回归

同一未插桩程序在私有桌面运行。每次启动观测到的客户区均为 1600 × 1000 物理像素，外框为 1618 × 1009。未改系统设置或显示比例。

- `A/worka/matrix/` 的 16 步通过。检查中文深色和英文浅色在 1280 × 800 与 720 × 800 的总览图，摘要正确、侧栏按宽度收展，趋势和排行在窄窗堆叠。重放趋势首尾、排行焦点、键盘应用与清除来源、手动刷新。
- `A/worka/control-check.json` 用 #99 的 14 个区域核对两张宽屏图，深浅最低对比分别为 6.806 和 4.970，均通过各自阈值。与 `E/104/repairG/matrix/` 比较两种尺寸共 50 个标题栏和侧栏图标，按 UIA 定位、允许 1 物理像素对齐差异，前景强度图的最小余弦相似度大于 0.9999。
- `A/worka/keys/` 的 8 步通过，含反向 Tab、Enter 最大化、空格还原、Alt+F4 及焦点保持。另见 `A/worka/native/`。改尺寸前先断言初始客户区，验证四边和 13 次窗口命中判定、右键与 Alt+Space 菜单、单击最大化、双击还原、最小化后第二实例唤醒原窗口和关闭。未据此推断未遮挡前台的拖拽、贴靠或 Mica 合成。不同屏幕 DPI 间移动、注册失败和实际系统设置切换未单独测量。

### 离线检查

`cargo +1.100.1 fmt --manifest-path desktop/native/Cargo.toml -- --check`、锁定的 Release 构建和 `clippy --locked --all-targets`（警告视为错误）通过。桌面串行测试 136 项通过、0 失败。按本轮离线范围跳过匹配 `quota`、`remote`、`ssh` 和 `import_cancel_close_and_resume` 的 7 项。见 `E/104/attr-worka-{fmt,release,clippy,tests}.log`。本次窗口尺寸修改未运行全仓门禁。

## 重放

在本票工作树根目录使用仓外脚本。沿用 #98 已封存夹具、隔离工具和离线构建缓存。各次改用全新任务名与日志名，所有脚本仅允许私有桌面。以下命令依次构建、比较内存、重放窗口和运行本地桌面回归。操作会分别核对编译路径与被测文件摘要。

```sh
E=../llmusage-spec-97-evidence
A="$E/104/mem-attribution"
G="$E/resume2/guard.py"
python -B -X utf8 "$G" 104 replay-size-build raw python -B -X utf8 "$A/verify.py" replaya fmt release edge
python -B -X utf8 "$G" 104 replay-size-ui raw python -B -X utf8 "$A/visual_pass.py" replaya
python -B -X utf8 "$A/compare.py" "$A/memory-replaya-edge-00-base" "$A/memory-replaya-edge-01-replaya"
python -B -X utf8 "$A/compare.py" "$A/memory-replaya-stress-00-base" "$A/memory-replaya-stress-01-replaya"
python -B -X utf8 "$G" 104 replay-size-tests raw python -B -X utf8 "$A/verify.py" replaya clippy tests
```
