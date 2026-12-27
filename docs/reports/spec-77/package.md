# #94 Windows 原生候选包与回退验证

**按[维护者调整后的范围](./native-window.md)，#94 的 Windows 核心功能已通过。未运行安装器或卸载器。** 私有桌面和独立用户目录不能隔离注册表、快捷方式和已安装应用的修改。下文区分真实包内客户端的读写结果和未执行的系统安装演练。#94 验收时 `desktop-build` 和 `tinstall` 仍走 Tauri。

> 历史重放使用 `e6cec78f34aeca5bd6f943308df83bb674fccd6b` 及下文的包摘要。#96 后用 `just desktop-build` 代替 `just native-package`，原生检查为 `just desktop-check`。下述仅供授权隔离客户机的单独试装命令对应 `python -B scripts/spec-77/package_guest.py isolated-guest $setup $sha`，与面向用户的 `just tinstall` 不同。新版包及重测结果见[默认入口复核](./candidate.md#default-build)。

## 实测文件

七页候选源码 `4e90d8843262ca2f4a9955039cc921896528587f`，桌面与根包均为 2.2.0。`just native-build` 锁定构建 Release；`just native-check` 格式、Clippy 和 88 项测试通过。工具为 Python 3.14.7、SQLite 3.50.4、NSIS 3.11（#78 外部重建所用的编译器目录）、7-Zip 26.06 x64、just 1.60.0。

| 输入或产物 | SHA-256 |
| --- | --- |
| `Cargo.lock` | `658532755609dcc9544df3442d200c617e8d827397e03cecf15057bc8d6d9911` |
| `desktop/native/Cargo.lock` | `623bf7aa9637aa6cda3373243b3946af3b81895249a91b209ed30dafa28315af` |
| `llmusage-native.exe`，打包前后相同 | `650f75affaf71ff205f977d2e537bb27788fd9df9e75560043f1130fb00dafd5` |
| `desktop/src-tauri/icons/icon.ico` | `5bc676ffc271317b14fcc092964753cdde70645b52b2125a57ebdb6ea4df5738` |
| `llmusage_2.2.0_x64-native.exe`，8,219,726 字节 | `62a7aba2659500f7cb08a5f848913436356ef2578bbdf9a216745c9077dc1922` |
| 候选包内 `llmusage-desktop.exe` | `afffdcd1b6a73562091a2dc55189c44461d61b6e24ef7a88b043b98837b7528b` |
| [#78 留存的旧安装包](./baseline/README.md) `llmusage_2.2.0_x64-setup.exe` | `9ff6beb3ce33fc43ad087e8765f8267859b9f878541614e8d4c95824d8daceab` |
| **旧安装包内** `llmusage-desktop.exe` | `2368cefab85dd5b407f4b13cb2d4a96ac91c7e9fbd35ad1993fd7a384bcaca44` |
| #78 旧版 Release 目录中单独的 `llmusage-desktop.exe` | `9059234540ad10d5909065497af4434dabf4cd54c9e5f67668898af74260a6b1` |
| #78 留存的 `llmusage.exe` | `c91c983780ad0db813e1efc57fbd83165c7249662df66483a1d41e243ba67a47` |

两个新目录分别打包，得到相同的安装包和客户端摘要。`7z t` 通过。NSIS 使用标准 x86 引导程序，安装目标限 AMD64，内含 x64 GUI 客户端、卸载器和 NSIS 临时插件 `System.dll`。没有 WebView2 引导程序、Tauri 插件、Node 或服务。安装器与客户端均未签名。只在暂存副本上加版本和图标资源，六幅图标与原 ICO 的对应图像逐字节相同，客户端 `.text`、`.rdata` 和应用清单与输入相同。静态检查不证明实际运行时行为。

初次核对把旧 Release 目录里的单独文件当成包内文件，检查失败。用 7-Zip 分别输出到管道和独立目录，均得到 `2368cefa…`。包内文件和单独文件的 `.text` 相同，`.rdata` 不同。**安装旧版和回退后都要匹配包内摘要，不能用单独文件替代。**

## 不安装的重放

从仓库根目录运行 PowerShell。`$lab` 指向外部实验材料根目录，子路径沿用本次留存布局。`$env:MAKENSIS` 可改为现有 Unicode NSIS 的绝对路径。普通构建用 `just native-package`，它先执行 `native-build`，再把唯一的未签名安装包写入原生 Release 目录下的 `bundle/nsis`。以下检查复用上表锁定构建的输入。`$out` 和 `$extract` 必须是不同的新目录。`94-sealed` 是按 #78 清单复制的 70 个文件和原清单。首次使用原实验目录时，审计拒绝了压力库旁额外的空 WAL 和共享内存文件。保留原件，另建副本，未改清单或放宽校验。

```powershell
$env:MAKENSIS = "$lab/gates/release-ui78/user/AppData/Local/tauri/NSIS/makensis.exe"
$source = "$lab/release-native/release/llmusage-native.exe"
$oldRoot = "$lab/release-ui78/release"
$old = "$oldRoot/bundle/nsis/llmusage_2.2.0_x64-setup.exe"
$cli = "$lab/release-cli78/release/llmusage.exe"
$workload = "$lab/94-sealed"
$out = "$lab/94-package-replay"
$extract = "$lab/94-old-replay"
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
$sha = '62a7aba2659500f7cb08a5f848913436356ef2578bbdf9a216745c9077dc1922'
$payload = 'afffdcd1b6a73562091a2dc55189c44461d61b6e24ef7a88b043b98837b7528b'
$inputs = @('--setup', $setup, '--sha256', $sha, '--payload-sha256', $payload,
            '--old', $old, '--workload', $workload)
python -B scripts/spec-77/package_replay.py @inputs --cli $cli --audit-only
if ($LASTEXITCODE) { throw 'Input audit failed' }
python -B scripts/spec-77/package_replay.py @inputs --cli $cli --desktop-sync --audit-only
if ($LASTEXITCODE) { throw 'Desktop input audit failed' }
```

本次 `--audit-only` 的 CLI 和 `--desktop-sync` 两种输入检查均通过。传错候选摘要时拒绝继续。合成主库 SHA-256 为 `b8b722ff8adf7e46ad7f2bd8bb40391bfa0d1b5c32b9d153c49bd4005360a023`，版本 25，修订 23,232，数据库身份 `02DAB1179805959098BC0C1CB480678F`。23,040 条历史事件共 528,240 Token。独立 SQL 核对 11 月 27 日至 12 月 3 日（含）为 2,688 条、168 个会话、61,728 Token。这里只读了封存库，没有执行同步。

## 只解包，不安装：客户端往返

仅对上表已核验且获准运行的本地构建执行。旧端需要 WebView2；进程仅在独立桌面访问合成运行根和临时凭据目录。CLI 在**另一份**主库副本上生成计价对照，不向客户端测试库写入。驱动使用 7-Zip 提取并核验两个客户端，不执行安装包。

```powershell
python -B scripts/spec-77/payload_window.py @inputs --cli $cli --out "$lab/94-payload-replay"
if ($LASTEXITCODE) { throw 'Payload compatibility failed' }
```

[13 步窗口记录、5 次数据库检查和摘要](./native/payload/receipt.json)：

- 旧端和 GPUI 都读出 [UTC 自定义范围、中文浅色、61,728 Token](./native/payload/original-light-1280x800.png)。在总览选中 `claude`，确认同步中心显示“claude · 不限天数”，实际从桌面同步 64 个合成文件，新增 32,768 条、425,984 Token。清空筛选并改为 30 秒、英文、深色。GPUI 重开及旧端直接读回均为 [954,224 Token](./native/payload/imported-dark-1280x800.png)。全库 55,808 条，文件身份和数据库 ID 未变；未还原备份或重建。
- 首轮错误地要求补价前后所有字段逐字节一致。独立用旧、新 CLI 各同步一份 512 条的分片，均只改变历史事件的五个计价字段。现在同步前核对原行，之后把所有字段与旧 CLI 独立补价的结果比较，仅规范费率 JSON 的键序，拒绝重复键。历史非计价字段始终不变。补价后到重开和旧端读回之间，历史和增量各自的原始逐行摘要均未变。篡改费率、费用、历史或新增事件的反例均被拒绝。
- 较新数据库和损坏偏好均明确提示，切换主题也未覆盖原件。对照 SQLite `mode=ro` 和程序均只产生了 0 字节 WAL 与 32 KiB 共享索引。拒绝非空 WAL、数据库或原偏好字节变化。
- 之前原窗口已恢复，启动器却因未获前台权限弹出错误。修正后，最小化再启动恢复同一进程和窗口，第二进程退出码为 0；未改变系统焦点策略。这里不验证前台焦点、安装注册或卸载。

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

完整候选还需从干净快照另跑一轮。保留 `--cli $cli` 供独立计价对照，增加 `--desktop-sync`，输出改为新目录。到 `changed` 先在总览的来源排行选择 `claude`，到运行状态确认“claude · 不限天数”，执行非重建同步并等待完成，再回总览改偏好。CLI 演练不能代替桌面同步证据。
