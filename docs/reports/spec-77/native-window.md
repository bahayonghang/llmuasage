# #81 Windows GPUI 首屏验收记录

## #77 验收范围变更

2026-12-27，维护者在核对 #78、#81 的阻塞项后决定：「只验证当前 Windows 11，其他环境不用验证，焦点问题后续再优化，关单继续实施」。本次 #77 及其余子票只在当前 Windows 11 Pro x64 10.0.26300 验证。其他系统、当前设备不具备的显示和系统设置，以及下述焦点问题不阻塞本次关单。保留失败和未测记录，不视作通过。

在核对 #94 的隔离安装条件后，维护者进一步决定：「不用管 hyper-v，只用测试在 Windows 上的核心功能」。#94、#95、#96 和父票以当前 Windows 上的核心功能为实测范围。验证真实 Release 包内客户端、七页、双向数据和偏好兼容、单实例、同步与导出，保留跨端对账、依赖、工程检查和双轴评审。实际安装注册、升级安装、降级安装和卸载、前台焦点与完整性能矩阵不作为本次切换门槛，**未测不计通过**。这不授权在个人系统试装、接触个人数据或发布。原安装演练方案保留，见[候选包验收](./package.md)。

**#81 按上述例外接受。** 在 125%（120 DPI）和 150%（144 DPI）实跑未安装的 Release 程序。它不是 #95 的安装候选。没有在个人主机上改动系统缩放、对比度、透明度或安装状态。默认构建仍是 Tauri。

## 依赖和构建

基准 `1f0dfe753a006e40626b34a974e43c29b3b10538`，统一依赖截止 `2026-12-27T08:26:09Z`，新包始于集成修订 `37040401575f36e72845eb4715d19c606d23b525`。下列窗口证据对应源码 `821ca111360193102f7fcb2a3e7e3107840b57d3`，程序 SHA-256 `bd5f44fcd24b80588120d0a0aed5df7dd91776d082bb236da7ddce05745878ee`。

- `desktop/native/Cargo.lock` 从根锁出发独立解析。`native/registry.json` 记录新增的 12 个注册表直接依赖、发布时间、目标、结果和锁摘要。以 crates.io 稀疏索引中的 `pubtime`、`yanked`、正式版本号和 `cksum` 核对：12 个均为截止时最新未撤回稳定版；801 个锁定注册表包均未撤回、无预发布版、未超过截止时刻且校验和匹配。根包及桌面都解析到 rusqlite 0.44.0。
- 快照解析时 `cargo +1.100.1 update --manifest-path desktop/native/Cargo.toml --verbose` 最终可更新数为 0。较新的三个同系列版本受精确约束：crypto-common 0.1.7 要求 generic-array 0.14.7；axum 0.8.9 要求 matchit 0.8.4；gpui_platform_web 0.3.0 要求 unicode-properties 0.1.3（仅锁内，不是 Windows 渲染引擎）。重放只用锁，不再执行更新。
- `cargo +1.100.1 metadata --format-version 1 --filter-platform x86_64-pc-windows-msvc --locked --manifest-path desktop/native/Cargo.toml` 解析 569 个包。官方 gpui、gpui_platform、gpui_platform_windows、gpui_renderer_d3d11 均为 0.3.0，Windows 平台使用 AccessKit 0.24.1 和 accesskit_windows 0.34.0。没有使用预发布引擎或额外组件库。
- 核心工具链 1.97.0 编译 GPUI 时 `std::mem::DropGuard` 报 E0658。候选单独使用稳定版 Rust 1.100.1；不更改根库 Rust 1.95 下限。`just native-check` 格式、Clippy 和 16 项测试通过，`just native-build` 生成锁定 Release。Cargo 1.100.1 提示根包的 homepage 和 repository 重复。`cargo audit --file desktop/native/Cargo.lock --json --no-fetch` 未列漏洞，缓存公告含 5 项无人维护警告：chrono、chrono-tz、chrono-tz-build、paste、ttf-parser。未运行远程 CI。

## 窗口实测

原始记录在 `native/foreground/receipt.json` 和 `native/structure/receipt.json`，PNG 是对应运行的客户区截图。所有输入都是合成数据，不包含个人库。两套记录的程序与边界库摘要相同。驱动使用 Windows PowerShell 5.1、Python 3.14、pywin32 312、Pillow 13.0.0 和 psutil 7.2.2。前台启动使用 Cua Driver 0.73.3 的独立管道，仅允许激活本次目标 PID/HWND；二次启动唤回不借助驱动激活。

| 实测项 | Windows 11，125% |
| --- | --- |
| 初始窗口、语言和主题 | 1280 × 800 逻辑客户区，默认中文深色；切换后重启恢复英文浅色 |
| UI Automation 与键盘 | 17 个步骤通过。总览为已选中的 TabItem，刷新、语言、主题为 Button；检查焦点、Tab、Shift+Tab、Enter、Space、Ctrl+R/L/T |
| 摘要 | 全部来源、全部时间、America/New_York；96 条、3,028 Token、63 个会话、3 / 96 计价、已知费用 0.375 美元；旧账提示可见。只修改副本后切换到 3,029，再还原到 3,028 |
| 系统窗口 | 最大化、还原、最小化、再次启动唤回同一窗口并保持焦点、关闭后退出。GUI 子系统，未见额外窗口、子进程、TCP 监听、WebView2 模块或常驻进程 |
| 前台材质 | 浅深色各 1280 和 720 宽共 4 次采集，前后均检查前台、可见范围及上层窗口遮挡；DWM 属性 38 均为 2（主窗口 Mica），属性 20 深色为 1、浅色为 0。不是从 PNG 推测材质 |
| 对比度 | Design Atlas 角色校验 6/6 通过。取客户区实色像素，深色正文、次要文字、输入、输出分别为 13.789、7.298、6.806、7.064；浅色分别为 13.471、5.498、4.970、4.792。侧栏极端底色另有 Rust 测试，不算完整系统设置实测 |
| 结构与错误 | 独立检查中文深色、英文浅色各 720、1280、1600 × 800。空库、版本过新、无法读取分别显示不同结果；较新和损坏的数据库字节未变，损坏的偏好文件保留且有提示 |

早期运行发现 UIA 所见的普通按钮没有选中状态，初次激活也可能早于辅助功能适配器；改用标签页语义并在适配器就绪后请求激活。驱动曾遇到 Windows 拒绝将后台进程转到前台、焦点被抢走、直接发送键盘消息绕过 GPUI 消息泵的问题。最终用真实前台和目标消息队列复验。以上不是计时样本，未用于计算性能收益。

## 跨屏缩放与焦点

`native/structure-150/` 记录了移到现有 144 DPI 显示器后的六次截图与 UI Automation 结果。中文深色、英文浅色在 720、1280、1600 × 800 逻辑尺寸下的客户区分别为 1080、1920、2400 × 1200 物理像素。空库、较新库和损坏库的提示也通过。结构检查不证明前台可操作。

150% 前台键盘流程**未通过**。`native/attempts/` 保留三次尝试：

- `150-01`：按 Enter 刷新后恢复了 3,028 Tokens，但焦点检查失败；这一版驱动没有逐步记录前台归属。
- `150-02`：移窗后已达 144 DPI，但窗口失去前台，驱动中止，不再发送按键。
- `150-03`：尚未移窗，首次启动时窗口在前台，「总览」已选中，UI Automation 却未报告任何控件获得焦点。不能把三次失败都归因于缩放。

两台显示器分别为 120、144 DPI。`100-missing` 记录了请求 96 DPI 时在启动应用前拒绝采样；未用其他缩放代替 100%。

### 七页版焦点回归

上面的三次失败保留为 #81 原型的记录。七页版从「总览」按 Tab 先到「用量记录」，经过其余导航项、「收起导航」和「同步」才到「刷新」。焦点移动不应切换页面。现在的驱动分别检查前台窗口、Windows 输入队列和 UI Automation 唯一焦点，不再替应用激活窗口。可选的 Cua Driver 只用于首次激活测试启动器。

在本机 Windows 11 上，用隔离配置的启动锁暂停冷启动、唤回普通窗口和唤回最小化窗口。等待期间切到另一个测试窗口，再释放锁。修复前，三种情况下 llmusage 都抢回了前台。修复后，窗口正常显示，前台和键盘焦点留在新选的窗口。再次主动唤回时，原窗口保留之前选中的控件。

## 重放

在 Windows 隔离环境中，以 `$db` 指定 #78 生成的封存 `edge/llmusage.db`，其 SHA-256 为 `4d42762da9b96ce4d527e2e8f3117490898d9546c2f9de5c1122cb7d436b367a`。`$out` 指向库目录之外的实验目录，两个子目录不得已存在。前台检查时保持桌面解锁、不操作键鼠。以 `$exe` 指向本次构建得到的 `llmusage-native.exe`，不要传安装程序。

```powershell
just desktop-check
just desktop-build
python scripts/spec-77/first_window.py --exe $exe --db $db --out "$out/structure" --structure-only
python scripts/spec-77/first_window.py --exe $exe --db $db --out "$out/foreground"
```

加 `--scale 150` 选择已有的 144 DPI 显示器，移窗后核验实际 DPI；每次重放使用独立的输出目录。后台启动者没有前台权限时，可在最后一条命令加 `--cua-socket $pipe`，传入本次验收专用且已启动的 Cua Driver 管道。检查 `foreground_clear` 与 DWM 值后才可判定材质；`--structure-only` 不提供键盘或前台证据。100%、真实高对比度、透明关闭、减少动效和 Windows 10 实色尚无实机记录。未运行安装器或 `just tinstall`，不据此放行切换。

## #82 筛选与刷新

在上述边界库运行 `py -3.14 -B scripts/spec-77/scope_window.py --exe $exe --db $db --out "$out/scope"`。该命令只在新建的非输入桌面启动 Release 程序；读取目标进程的 UIA 子树，按控件位置投递窗口消息，不抢占当前桌面。`$out/scope` 必须不存在。以下为本机 120 DPI、720 × 800 逻辑像素的结果，不作为前台焦点或呈现频率的证据。

- [改动前](./native/scope/before.json)：#81 恢复纽约 2026-11-01 的自定义日期后错误显示全部 96 条、3,028 Token。
- [改动后](./native/scope/after.json)：`992266535280c6cc8edb80202bd3d172ab34af95` 的 [Release 窗口](./native/scope/dark-720x800.png) 显示该 25 小时日的 92 条、3,014 Token。清除后显式时区回到 `local`，在本机仍解析为纽约。快速切换五次范围后只显示最后选择的全部 96 条。修改副本的事件和桶后，30 秒自动刷新读到 3,029，撤回后手动刷新读到 3,028。
- 重启前核对自定义扩展整数、完整筛选和刷新间隔，并先在副本持有 `BEGIN IMMEDIATE`。窗口显示忙锁而不是旧统计或零值；释放后点刷新恢复 3,028。两次启动均未加载 WebView2、监听 TCP 或留下子进程。
- `just native-check` 覆盖非法日期、旧 `1d`、夏令时、精确边界、损坏和中断保存、外部提交、同身份在线恢复、文件替换和取消。最多四个并发读取，超时先返回，未退出的工作仍占名额。定时刷新、页面操作沿用原截止时刻，只有手动刷新推进它。
