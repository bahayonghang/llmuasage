# #79 核心依赖兼容性记录

**本次交付只验 Windows。** 2026-12-27，维护者在 #77 实施期间明确将 #79 及后续各票的系统门禁限定为 Windows，其他操作系统出现实际问题时再处理。以下检查实跑于 Windows 11 x64 10.0.26300。Ubuntu、macOS 只解析了依赖，没有执行构建与测试，不计为通过。此决定不删除仓库的跨平台 CI，也不替代 Windows 安装、回退和真实窗口验收。没有推送或运行远程 CI。

基准 `1f0dfe753a006e40626b34a974e43c29b3b10538`，统一截止 `2026-12-27T08:26:09Z`。根库最低 Rust 1.95，常规工具链 1.97.0。仓库的 `docs/reports/spec-77/rust-dependencies.json` 列出直接和传递版本、注册表校验、最低版本、平台、解析约束、构建命令和外部调用方。35 个直接依赖中 25 个升级，10 个原本已是最新稳定版。根锁的 423 个注册表包已核对。没有用预发布版，也没有版本例外。常规检查不执行 `cargo update`。

## 兼容边界

- 仅将根库的 `rusqlite` 改成 `^0.44` 会使锁定 0.40.2 的调用方同时要求两套声明 `links = "sqlite3"` 的原生库，Cargo 退出 101。根库接受 `>=0.40.2, <0.45`，本地测试和桌面采用 0.44.0，两份锁各有一个 `libsqlite3-sys` 0.41.0。正常构建不依赖测试的可变 SQL 跟踪接口。外部调用方分别锁定 0.40.2 和 0.44.0，实测临时库写入、重新打开、读取合计 36、空看板和可匹配的数据库错误。六个允许版本的关键模块通过 1.95 类型检查，不等于六套构建都运行过全量测试。
- WalkDir 3 默认不再限制打开的目录数，两处扫描保留原上限 10。syn 3 改变 trait 实现节点，旧访问器编译报 E0308，迁移后原架构测试 12 项通过。保留多线程 Tokio、rustls、现有终端和时区行为。旧桌面只跟进 SQLite 链接和必要解析，不引入 GPUI。

## 本机门禁

| 命令 | 结果 |
| --- | --- |
| `cargo +1.95 check --locked --all-features` | 通过。 |
| `python scripts/ci-rust.py` | 格式、Clippy、全特性单线程测试和 rustdoc 通过。1,425 项通过，19 项忽略。 |
| `npm ci --prefix desktop`、`just desktop-check` | 锁定安装，103 项前端、4 项启动工具、36 项 Rust 测试通过，TypeScript 与生产构建通过。 |
| `npm --prefix desktop run tauri -- build --ci --no-sign --bundles nsis -- --locked` | 保留的 Tauri 旧端生成未签名 x64 NSIS。未安装，非升级回退或原生窗口证据。 |
| `cargo audit` | 退出 0，仍有 3 项无人维护警告：chrono 0.4.46、chrono-tz 0.10.4、chrono-tz-build 0.5.0，对应 RUSTSEC-2026-0543、0555、0559。审计未列可修复版本。 |
| `cargo semver-checks --baseline-rev v1.2.0` | 0.52.0 退出 0。1.2.0 → 2.2.0 已跨主版本，跳过全部 279 项，不视作接口相同。 |

补跑 `cargo semver-checks --baseline-rev 1f0dfe753a006e40626b34a974e43c29b3b10538 --release-type minor`，208 项通过，71 项跳过。将同一条命令的基准换为 `v1.2.0`，在升级前和升级后分别运行，均有 12 类破坏性差异和 1 类警告，退出 100。包括 `SyncRunOptions` 自动 trait 改变、结构字段与枚举变动、移除的公开入口和 `SourceKind` 顺序警告。消去本机检出路径后，两份失败及警告明细完全一致。这些是既有跨主版本差异，不是本次新增的兼容性承诺。

复现时使用独立用户目录，不给所有 CLI 测试覆盖同一个 `LLMUSAGE_HOME`。初次外层强制统一目录造成 33 项失败，改为各测试自行选取临时库，89 项 CLI 测试均通过。并发编译期间，万条总览测试曾测到 179.5882 和 162.2688 ms，超过本地 150 ms 限制。停止其他构建后原门禁通过，没有设置 `CI` 抬高阈值。MSVC 曾在缓存重定向的深目录中报 LNK1181，另一次临时目标构建 `aws-lc-sys` 退出 2。SemVer 和打包改用短的外部 `CARGO_TARGET_DIR`，保留项目工具链与原检查参数。

复验前后 SHA-256：

| 文件 | SHA-256 |
| --- | --- |
| `Cargo.lock` | `56ca158dbbe3792527fd4a8744f769b70b2395da93501b2dc04ba3914ddc5294` |
| `desktop/src-tauri/Cargo.lock` | `7979484b3b299c1f30f8a1a267b198122bed9c7414e56dc73f09ebfd0990bb18` |
| `desktop/package-lock.json` | `c3cf59694c48a0b0841345ef8f892158b89f093322b32ccb7572b01a009c1bc7` |

升级依赖后 `llmusage-desktop.exe` 为 `01a3da3f0fdcdf81c3c466cc8b41ab457fd36e7b0814a17f61724bf2acb1b9a0`，`llmusage_2.2.0_x64-setup.exe` 为 `422747012429982173f794735415db2588dbdb3d4d3b1d69a07d53821bfe9504`。生产 HTML、图标、CSS 和 JS 与 #78 旧版逐文件摘要一致。

## 业务复验

在 Windows 使用 #78 的 `edge` 合成库，`$old` 为固定基准的锁定 Release CLI，`$upgraded` 为本票全特性测试生成的 CLI。这里只验数据兼容性，不计入性能样本。`$out` 为实验目录。需要 #76 的 Edge 与 Python Playwright 环境。

```powershell
py -3.14 -B docs/reports/spec-77/79-reopen.py --edge $edge --old $old --upgraded $upgraded --out "$out/reopen.json"
```

`79-reopen.json` 记录旧、新、旧、新四次 `export html` 共用一份临时 SQLite 备份。每次都读取上一次导出时刻，成功记录从 0 增至 4，事件和桶的原始行摘要不变，均为 96 条、3,028 Token、63 个规范会话、已知费用 0.375 USD。

另从 #80 集成检出运行 `80-browser.py`，把 `--cli` 指向本票测试产物，命令与 #80 相同。`79-browser.json` 记录独立临时库与 Edge 上的本地、公开和离线行为。三页 CSV 与 #80 一致，25 个私有请求被拒绝，离线页不访问 API。去掉每次生成和导出的时刻，公开聚合正文与基准相同。两次功能验证使用的二进制摘要各见相应收据。
