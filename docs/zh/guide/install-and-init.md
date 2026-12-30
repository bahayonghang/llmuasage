# 安装与初始化

## 从仓库安装

```powershell
just install
```

`just install` 用 Rust 1.97.0 和根目录的锁文件从当前仓库安装 CLI。它不安装桌面端，桌面端请看 [Windows 桌面应用](#windows-桌面应用)。

开发时不安装也可以直接运行：

```powershell
cargo run -- --help
cargo run -- sync --source codex
```

## Windows 桌面应用

GPUI 原生应用面向 Windows 10 22H2 x64 和 Windows 11 x64，无需另装 CLI 或 WebView2。[核心功能验收](../../reports/spec-77/candidate.md)只在 Windows 11 x64 上运行了从未签名安装包中解出的客户端。Windows 10、实际安装与注册、升级、降级、卸载、前台焦点及完整性能指标均未验证。

### 从源码构建

准备 `just`、默认主机为 `x86_64-pc-windows-msvc` 的 rustup、Visual Studio C++ 构建工具和 Windows SDK。为原生依赖准备好 CMake。在仓库根目录运行：

```powershell
rustup toolchain install 1.100.1-x86_64-pc-windows-msvc --component rustfmt --component clippy
just desktop-check
just desktop-dev
```

`just desktop-check`（别名 `just desktop-test`）检查格式，运行 Clippy 和测试。`just desktop-dev`（别名 `just tdev`）直接启动应用，不安装。这些命令选用 Rust 1.100.1 和独立的 `desktop/native/Cargo.lock`。桌面端不需要 Node.js 或 npm。

打包时，`python` 需指向 Python 3.11 或更高版本。将 Unicode NSIS 3.11 的 `makensis.exe` 所在目录加入 `PATH`，或将 `MAKENSIS` 设为该程序的绝对路径。按需选择一条命令：

| 命令 | 作用 |
| --- | --- |
| `just desktop-build` | 按锁文件构建 Release，生成 NSIS 安装包，不运行 |
| `just tinstall` | 构建同一款安装包，只运行本次生成的文件，等待安装器退出并返回其退出码。确认安装会改变 Windows 安装状态 |

默认输出为 `desktop/native/target/release/bundle/nsis/llmusage_<version>_x64-native.exe`。设置 `CARGO_TARGET_DIR` 后，该目录替代 `desktop/native/target`。安装包和客户端均未签名，SmartScreen 可能告警或阻止运行。请确认来源，并用可信构建记录核对安装包摘要，不要为运行安装器关闭保护。

### 升级、回退和卸载

关窗前请先完成或取消 CSV 导出。临时钻取和预览只在当前窗口有效。回退到旧版桌面应用后，导出可能直接打开“另存为”，六段 CSV 格式保持不变。

1. 留好旧安装包及其可信的 SHA-256 摘要。旧包 `x64-setup.exe` 与新包 `x64-native.exe` 的版本号可能相同，不能只看版本号。实测文件见[安装包对照](../../reports/spec-77/package.md)。
2. 替换前关闭桌面应用。安装器面向当前用户，沿用应用名 `llmusage`、应用标识 `com.bahayonghang.llmusage`、程序名 `llmusage-desktop.exe` 和 `HKCU\Software\bahayonghang\llmusage` 记录的安装位置。全新安装默认写入 `%LOCALAPPDATA%\llmusage`。如果注册信息或路径不符，请停止安装，用原安装包修复，不要手动删除文件或注册表项。
3. 升级前后沿用同一运行时目录：`LLMUSAGE_HOME` 或默认的 `%USERPROFILE%\.llmusage`。CLI 的 `--home` 不会改变桌面设置。保留 `llmusage.db`、`desktop.json` 和 `sync-policy.json`，切换客户端无需重建数据库。遇到不支持的高版本库时，应用拒绝写入。偏好文件损坏时会提示并保留原件。
4. 要回退，关闭新版客户端，用已核验的旧安装包原位重装，保留用户数据。旧客户端需要 WebView2。重新打开同一份数据，核对新增用量和偏好，不要用升级前的数据库覆盖新记录。[客户端往返验证](../../reports/spec-77/package.md)确认旧端能直接读回新增记录和偏好，未实测系统降级安装。

回退前随运行目录备份[共享同步设置](../reference/sync-policy)。旧客户端可能忽略 `sync-policy.json`，重新扫描已停用的来源、改用自动发现位置或联系全部已登记的 SSH 主机。若不能接受这些范围，请勿用旧端同步。换回兼容版本后先核对来源、路径与 SSH 选择（`llmusage remote list`）再同步。相同标识重新登记后，旧授权无法启用新登记的主机。配置损坏时保留原件，恢复有效的版本 1 副本。直接删除文件会恢复更宽的默认范围。

本次工作台更新仍使用 v25 数据库。兼容 v25 的旧端可以直接读取更新后导入的记录，请保留包含这些记录的当前数据库。旧端能读账目，不代表它会遵守当前额度设置。若已停用某个服务商，不要在忽略这项设置的旧端打开额度页或刷新额度。

桌面外观偏好独立于 CLI。旧端仍能读取 `theme` 的 `light` 或 `dark` 值。选择**跟随系统**时，应用将当时的主题另存为 `follow_system_theme`。保留未知字段的旧端只修改语言时，新端重开仍跟随系统。若旧端切换为另一种主题，新端优先采用该手动选择。再次选择跟随即可恢复监听。

桌面应用在 `font_family` 保存本机字体名称，`text_size` 保存正文字号（12 至 18 的整数，单位 px），`ui_scale` 保存应用缩放（80 至 150 的整数百分比），`density` 保存密度（`compact`、`standard` 或 `relaxed`）。旧偏好缺少这些字段时，采用 Segoe UI、14 px、100% 和标准密度。本机缺少字体时临时替代，准备重装字体时可保留原名。回退到能保留未知字段的旧版时，它会忽略这些设置。

保存失败时更改仅本次生效。恢复目录写入权限后，在设置中选择**重试保存**。文件损坏时应用保持只读。请先备份原件，修复 `desktop.json` 再选择**重新读取**。通过校验后才恢复保存，当前报表范围和未提交的筛选草稿仍保留。

旧偏好默认不开启[定时导入](../reference/sync-policy#在-windows-上定时导入)。间隔和两项联网授权保存在 `desktop.json`，不写入共享策略。当前计划与磁盘设置不一致时不运行。回退前请关闭计划，确认保存成功。旧版可能保留这些字段但不显示。换回新版后请核对计划和两项授权，无需重建数据库。

报表中的**筛选**（`Ctrl+F`）会显示已应用范围和草稿。**今天**按报告时区划分，夏令时切换日可能不足或超过 24 小时。**滚动 24 小时**按截止时刻往前推整整 24 小时。**自定义**使用 `YYYY-MM-DD`，包含开始和结束日期。时区可填 `local`、`UTC` 或 `America/New_York` 等 IANA 名称。

搜索时用 `Ctrl+A`、`Backspace` 恢复完整列表。按 `↓` 后用 `Home`、`End` 定位首末项，按 `Enter` 选中。同名项目按标识区分。停用来源和已移除主机的历史仍可查询。**清除筛选**只重置草稿，**应用**才会更改报表。筛选不会启动同步或改变统计刷新设置。

卸载桌面应用可用 Windows 的**已安装的应用**或程序目录下的 `uninstall.exe`。卸载器的清理范围是程序、快捷方式和注册信息，不包括运行时目录。`llmusage uninstall` 用于清理旧版 CLI 集成。**不要用 `--purge` 卸载或替换桌面端**，它会删除整个运行时目录。

打开[桌面看板](../dashboard/#桌面应用)即可查看用量或发起同步。下方的更新命令仅适用于 CLI。

## 更新已安装版本

自更新命令使用 Git 和本机 Rust/Cargo 工具链解析、构建并安装官方更新目标：

```powershell
llmusage update --check
llmusage update
llmusage update dev
```

默认 `main` 渠道表示最高的稳定语义版本 release tag。llmusage 会从官方仓库
解析 tag 与 commit，显示两者和准确安装命令，然后请求确认。确认后会再次解析
目标；目标发生变化时立即停止。稳定渠道安装锁定到已显示的不可变 commit：

```powershell
cargo install --git https://github.com/bahayonghang/llmuasage llmusage --rev <resolved-sha> --locked --force
```

`--check` / `-c` 会联网解析官方 refs 并在预览后退出，绝不启动 Cargo。只有明确
需要尚未发布的改动时才使用 `dev`：预览会显示当前 dev commit，但 Cargo 仍会
跟踪可变的 `dev` 分支，该分支可能继续变化或暂时无法构建。

## 初始化 llmusage

```powershell
llmusage init
```

`init` 是本地设置命令。它只准备运行时目录并初始化数据库，不会写入第三方配置。

## 被动来源

| 来源 | 解析的本地数据 | 状态 |
| --- | --- | --- |
| Codex | OpenAI Codex rollout/session JSONL | 被动 parser |
| Claude | Claude Code project JSONL | 被动 parser |
| OpenCode | OpenCode 本地 SQLite 用量库 | 被动 parser |
| Kimi Code | turn-scoped `usage.record` 行 | 被动 parser |
| Pi | `~/.pi/agent/sessions` 或 `PI_AGENT_DIR` 中的 session JSONL | 被动 parser |
| Oh My Pi | `~/.omp/agent/sessions` 中的 session JSONL | 被动 parser |
| Cindy | 正式 `Cindy` / `CindyGlobal` profile 的 `pi-agent-home/sessions` JSONL | 被动 parser（`cindy`） |
| Grok Build | 会话根目录 sidecar | 被动 parser（`precise`，`unpriced`） |
| Antigravity CLI / IDE | `~/.gemini/antigravity-cli/conversations/*.db` / `~/.gemini/antigravity-ide/conversations/*.db`（`GEMINI_CLI_HOME` 指定 `.gemini` 根） | 独立 `antigravity` / `antigravity_ide` 被动来源；保留 hook 历史 |
| Antigravity App | `~/.gemini/antigravity/conversations/*.db` | 独立来源 `antigravity_app`，读取归属已验证的原生请求。 |
| ZCode | `cli/db/db.sqlite` 的 `model_usage` completed 行 | 被动 parser |
| DeepSeek Harness | `sessions/**/session.jsonl(.zstd)` | 被动 parser |

Google 本地 CLI 来源 id 仍是 `antigravity`；`gemini` 不作为来源 id。从会安装 hook 的旧版本升级后，应执行一次 `llmusage uninstall`。清理只移除 llmusage 自有的遗留命令、plugin 和 wrapper，保留同级用户配置与历史备份；除非传入 `--purge`，否则不会删除用量数据库。

## 运行时根目录优先级

运行时根目录按以下顺序解析：

1. `--home <PATH>`
2. `LLMUSAGE_HOME`
3. `~/.llmusage`

示例：

```powershell
llmusage --home .\.tmp-llmusage init
$env:LLMUSAGE_HOME = "D:\tmp\llmusage-home"
llmusage status
```

## 验证设置

```powershell
llmusage status
llmusage doctor
```

`status` 汇总本地数据库和来源状态。`doctor` 默认只读，除非显式传入 `--refresh-pricing <file>`。
