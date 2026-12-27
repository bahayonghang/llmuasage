# #94 Windows 原生候选包与回退验证

**只通过了打包、解包和输入核对。没有执行安装器、卸载器或包内程序。** 未在隔离系统验证安装、升级、单实例唤回、回退或卸载，不能据此放行 #95。按[已调整的验收范围](./native-window.md)，只验证当前 Windows 11 Pro x64 10.0.26300，不把其他系统或前台焦点记为通过。默认入口 `desktop-build` 和 `tinstall` 仍走 Tauri。

## 实测文件

在基准 `99b47afc0b170160a8b608393cc73dda169acf74` 的独立检出上，用 [#82 的锁定 Release](./native/scope/after.json) 测试打包，不是七页完整候选。桌面与根包均为 2.2.0。工具为 Python 3.14.7、SQLite 3.50.4、NSIS 3.11（#78 外部重建所用的编译器目录）、7-Zip 26.06 x64、just 1.60.0。没有更新锁文件或下载工具。

| 输入或产物 | SHA-256 |
| --- | --- |
| `llmusage-native.exe`，打包前后相同 | `55f657f15303e029a496d5ec0ab8563115bb2596d217f0353082f43537a551b5` |
| `desktop/src-tauri/icons/icon.ico` | `5bc676ffc271317b14fcc092964753cdde70645b52b2125a57ebdb6ea4df5738` |
| `llmusage_2.2.0_x64-native.exe`，5,554,293 字节 | `08068efbc6d66e99bc47ba9ee3451f086e799dfcb2439d347aa0c5f4a6ffa928` |
| 候选包内 `llmusage-desktop.exe` | `29093c4864f062f69ceb58f1a885528b1af59a4b85c7883442ea5b4f62759deb` |
| [#78 留存的旧安装包](./baseline/README.md) `llmusage_2.2.0_x64-setup.exe` | `9ff6beb3ce33fc43ad087e8765f8267859b9f878541614e8d4c95824d8daceab` |
| **旧安装包内** `llmusage-desktop.exe` | `2368cefab85dd5b407f4b13cb2d4a96ac91c7e9fbd35ad1993fd7a384bcaca44` |
| #78 旧版 Release 目录中单独的 `llmusage-desktop.exe` | `9059234540ad10d5909065497af4434dabf4cd54c9e5f67668898af74260a6b1` |
| #78 留存的 `llmusage.exe` | `c91c983780ad0db813e1efc57fbd83165c7249662df66483a1d41e243ba67a47` |

两个新目录分别打包，得到相同的安装包和客户端摘要。`7z t` 通过。NSIS 使用标准 x86 引导程序，安装目标限 AMD64，内含 x64 GUI 客户端、卸载器和 NSIS 临时插件 `System.dll`。没有 WebView2 引导程序、Tauri 插件、Node 或服务。安装器与客户端均未签名。只在暂存副本上加版本和图标资源，六幅图标与原 ICO 的对应图像逐字节相同，客户端 `.text`、`.rdata` 和应用清单与输入相同。静态检查不证明实际运行时行为。

初次核对把旧 Release 目录里的单独文件当成包内文件，检查失败。用 7-Zip 分别输出到管道和独立目录，均得到 `2368cefa…`。包内文件和单独文件的 `.text` 相同，`.rdata` 不同。**安装旧版和回退后都要匹配包内摘要，不能用单独文件替代。**

## 不安装的重放

从仓库根目录运行 PowerShell。`$lab` 指向外部实验材料根目录，子路径沿用本次留存布局。`$env:MAKENSIS` 可改为现有 Unicode NSIS 的绝对路径。普通构建用 `just native-package`，它先执行 `native-build`，再把唯一的未签名安装包写入原生 Release 目录下的 `bundle/nsis`。本次没有重编 Rust，直接用固定输入执行下列检查。`$out` 和 `$extract` 必须是不同的新目录。

```powershell
$env:MAKENSIS = "$lab/gates/release-ui78/user/AppData/Local/tauri/NSIS/makensis.exe"
$source = "$lab/82-release/llmusage-native.exe"
$oldRoot = "$lab/release-ui78/release"
$old = "$oldRoot/bundle/nsis/llmusage_2.2.0_x64-setup.exe"
$cli = "$lab/release-cli78/release/llmusage.exe"
$workload = "$lab/78/workload"
$out = "$lab/94-verified"
$extract = "$lab/94-old-extract"
python -B scripts/spec-77/package_test.py --exe $source --makensis $env:MAKENSIS --out $out
if ($LASTEXITCODE) { throw 'Candidate package check failed' }
New-Item -ItemType Directory -Path $extract -ErrorAction Stop | Out-Null
7z e "-o$extract" $old llmusage-desktop.exe
if ($LASTEXITCODE) { throw 'Old package extraction failed' }
Get-FileHash -Algorithm SHA256 -Path $old,"$extract/llmusage-desktop.exe","$oldRoot/llmusage-desktop.exe"
```

以下摘要仅对应上表的候选。换构建后，从独立检查过的构建记录取得两个新值。不要临时对收到的文件求哈希再把结果当成可信摘要。可在不安装的情况下核验旧包和新包、CLI、封存数据、数据库身份及事件基数：

```powershell
$setup = "$out/llmusage_2.2.0_x64-native.exe"
$sha = '08068efbc6d66e99bc47ba9ee3451f086e799dfcb2439d347aa0c5f4a6ffa928'
$payload = '29093c4864f062f69ceb58f1a885528b1af59a4b85c7883442ea5b4f62759deb'
$inputs = @('--setup', $setup, '--sha256', $sha, '--payload-sha256', $payload,
            '--old', $old, '--workload', $workload)
python -B scripts/spec-77/package_replay.py @inputs --cli $cli --audit-only
if ($LASTEXITCODE) { throw 'Input audit failed' }
```

本次 `--audit-only` 的 CLI 和 `--desktop-sync` 两种输入检查均通过。传错候选摘要时拒绝继续。合成主库 SHA-256 为 `b8b722ff8adf7e46ad7f2bd8bb40391bfa0d1b5c32b9d153c49bd4005360a023`，版本 25，修订 23,232，数据库身份 `02DAB1179805959098BC0C1CB480678F`。23,040 条历史事件共 528,240 Token。独立 SQL 核对 11 月 27 日至 12 月 3 日（含）为 2,688 条、168 个会话、61,728 Token。这里只读了封存库，没有执行同步。

## 隔离系统演练（未运行）

**这些步骤会改动安装状态。只允许在另行获准、可销毁的离线 Windows 11 x64 26300 客户机运行。** 两版均未签名，SmartScreen 可能拦截。不要关闭保护或绕过拦截，不能运行时应记录未验证。不要在个人主机运行 `tinstall`、安装命令或双击安装包。

1. 使用无个人文件、无系统凭据、无服务商登录、无共享用户目录的本地标准账户 `LLMUsageLab`。先在客户机准备仓库、上表的材料、64 位 Python、7-Zip、Windows PowerShell 5.1、pywin32 312、Pillow 13.0.0、psutil 7.2.2。旧版需要预装 WebView2，候选不应安装或加载它。断开所有非回环网卡，客户机时钟设为 `2026-12-03T12:00:00Z`，时区 UTC。保存未安装的干净快照。环境变量隔离和脚本检查都不能替代这些条件。
2. 在客户机重设上面的路径和摘要，先执行 `--audit-only`。单独试装用 `just native-install isolated-guest $setup $sha`。它不构建、不挑选最新文件，核验摘要并等待 NSIS 退出，非零退出即失败。单独试装后须还原干净快照再开始整轮演练，不能在一轮升级和回退之间还原快照。
3. 在解锁、无遮挡的桌面执行下面一条命令。`$lab/94-cli-run` 不得已存在。每次驱动提示后，人工核对当前窗口再在该窗口按 F9。若画面不符，关闭该窗口保留失败记录，不要按 F9。驱动没有自动确认人工观察。

```powershell
python -B scripts/spec-77/package_replay.py @inputs --cli $cli --isolated-guest --out "$lab/94-cli-run"
if ($LASTEXITCODE) { throw 'Upgrade or rollback failed' }
```

| 阶段 | 操作和通过条件 |
| --- | --- |
| 全新安装 | 候选的 `fresh` 和 `fresh-reopen` 都显示中文深色、528,240 Token。最小化后第二次启动应返回原窗口且不留下第二个实例。核对开始菜单、桌面快捷方式和系统应用列表。另一个副本的 `unsupported` 同时提示偏好原件已保留和数据库过新，文件不应被改写。卸载后再核对主库。 |
| 旧版 | 旧程序读取同一运行根，中文浅色、自定义 UTC 日期、60 秒刷新。先把总览导出到本轮输出目录的 `legacy.csv`，再按 F9。重开并检查。驱动持有客户端文件锁时尝试升级，预期退出码 32。释放锁后旧客户端、卸载器、注册项和数据应不变，旧版能再次打开。 |
| 原位升级 | 关闭旧程序后重试，在 `upgraded` 核对原范围、61,728 Token、中文浅色。驱动关闭客户端，用原有 `llmusage sync --source claude` 写入 64 个合成项目，每项目 512 条。价格取自 #78 本地缓存重放，关闭联网刷新。 |
| 修改偏好 | 在 `changed` 清除筛选，设 30 秒并应用，切换英文和深色。确认全部时间、954,224 Token，按 F9。关闭重开后仍应相同。 |
| 旧版读回 | 驱动关闭候选，以旧包 `/S /UPDATE` 原位覆盖，不先卸载、不重建、不恢复数据库。`rollback` 应直接显示英文深色、全部时间、30 秒刷新。保存 `rollback.csv` 后按 F9。核对 55,808 条、1,504 个会话、954,224 Token，其中新增模型 425,984 Token。重开旧版再卸载，数据库和偏好仍应保留。 |

安装位置沿用当前用户 `HKCU\Software\bahayonghang\llmusage` 的默认值，全新安装为 `%LOCALAPPDATA%\llmusage`。每个阶段应只有一个 `llmusage` 卸载项，指向同目录的 `uninstall.exe`，两个快捷方式都指向 `llmusage-desktop.exe`，AppUserModelID 为 `com.bahayonghang.llmusage`。不要用版本号区分这两个同版本构建。驱动检查实际路径、程序摘要、卸载项、快捷方式、残留进程、SQLite 文件身份、历史与新增事件逐行摘要及偏好。运行根、已知文件夹和凭据目录来自隔离副本，不使用个人数据。保存输出目录中的 `receipt.json`、窗口图和两份 CSV；另记系统应用列表和视觉检查结果。前台焦点单独记录。

若中止在确认页或文件锁检查，先核对旧文件和注册项，再关闭占用程序后重试。若替换文件期间中断，不假设两个文件和注册表能一起原子回滚。在同一隔离账户中，确认没有运行实例、旧包摘要正确、安装路径仍可信，再以旧包的“添加或重新安装”选项修复，保留用户数据。核对包内旧客户端摘要、应用列表、历史、增量和偏好后才可判定恢复。未知安装位置或身份不符时停止，不手删目录或注册表。

完整候选还需从干净快照另跑一轮，更新候选摘要后把 `--cli $cli` 换成 `--desktop-sync`，输出改为新目录。到 `changed` 先在运行状态中选择 Claude，执行非重建同步并等待完成，再回总览改偏好。CLI 演练不能代替桌面同步证据。
