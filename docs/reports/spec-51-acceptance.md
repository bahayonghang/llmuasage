# 中文终端同步与本地用量验收（#51）

2026-12-01，Windows 11 专业版 x64（10.0.26300），本地时区为美国东部。基线为 `73178e1`，联合验收点为 `93d85de`。两者均报告 `llmusage 2.1.0`。联合运行使用 `6be121b` 构建的二进制，经 Git 核对，至验收点仅改动测试与文档。以下 12 组运行使用临时用户目录、独立的 `--home` 及本地定价目录 `static-v3`，覆盖语言、设置异常出口、首次启动、七日表、归属诊断、三端继承、逐轮镜像、同步故障、修复、取消、管道与真实终端。最终集成提交和全量门禁结果由验收票记录。[父规格 #51](https://github.com/bahayonghang/llmuasage/issues/51) · [联合验收 #60](https://github.com/bahayonghang/llmuasage/issues/60)

## 设置与真实终端

旧版干净 profile 的帮助显示 `Common commands:`，`setting` 返回 `Unknown command [InvalidSubcommand]`。新版新进程的帮助、首次 `sync` 和 `dash` 默认中文。Windows 后台独立控制台的浅底 42 列设置页实际读屏如下。

```text
设置
界面语言
当前： zh
> 简体中文
  English
↑/↓ 移动
Enter 保存   Esc/q 取消
```

按 ↓、Enter 得到 `CLI language saved: en`，重启后帮助显示 `Common commands:`，终端看板显示 `Overview`。↓ 后按 Esc 或 q 不写偏好，Ctrl+D/Z 取消。单独重定向 stdin、stdout、stderr 均给出脚本命令。保存写入被拒时，原文件逐字节相同。常规保存前后的 Win32 输入模式、输出模式、光标大小与可见性均为 `[503,7,[25,1]]`，关闭回显和 VT 后也恢复原状态。`setting language en|zh` 与 `lang` 共用偏好。[设置验收](https://github.com/bahayonghang/llmuasage/issues/52#issuecomment-7309617139)

Windows 全量门禁曾多次在保存设置时报告 `ReplaceFileW` 错误 1175。用独立进程拒绝删除共享可复现错误 32，短暂占用后释放时保存成功，持续占用时命令退出 1 并逐字节保留原文件，释放后再次保存成功。

七日表在中、英文各覆盖 116 列浅底有色、116 列深底有色、60 列深底有色、116 列浅底 `NO_COLOR` 四组。读取原生控制台字符及属性后，三种来源色可区分，小计为默认前景、周合计加粗，无色时所有数据行使用默认属性。旧版浅底三种来源的属性都为 240，周合计含固定亮黄 254。60 列的新版中文实际输出节选如下。[七日表验收](https://github.com/bahayonghang/llmuasage/issues/54#issuecomment-7309483841)

```text
│日期      │来源  │  输入│输出│总 Token│费用 (USD)│
│2026-12-01│claude│    1k│  2k│      5k│     $0.04│
│          │codex │    1k│ 999│    2.5k│     $0.01│
│          │grok  │ 20.4k│1.7k│   35.7k│    $0.00*│
│          │小计  │22.41k│4.7k│  43.21k│    $0.05*│
│2026-11-30│codex │15.76m│  1m│  16.76m│    $29.70│
│合计      │      │15.78m│  1m│   16.8m│   $29.75*│
终端过窄，已隐藏缓存列；可加宽终端或使用 llmusage daily。
```

## 七日窗口的精确账

从两天的 37 条构造用量独立求和，对照 `daily --json --since 20261125 --until 20261201` 及加 `--source claude|codex|grok` 的各次查询。普通 `sync` 连续两次得到同样的整数和费用，第二次写入 0 条。下表的费用为本机计价目录算出的美元下限，星号表示该行包含未定价用量。11 月 30 日只有一个来源，来源行也就是当日小计。

| 本地日期 | 来源 | 净输入 | 输出 | 缓存写 | 缓存读 | 总 token | 未舍入美元 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 12-01 | claude | 1,004 | 2,000 | 1,000 | 999 | 5,003 | 0.0363117 |
| 12-01 | codex | 1,004 | 999 | 0 | 500 | 2,503 | 0.0113075 |
| 12-01 | grok | 20,400 | 1,700 | 0 | 13,600 | 35,700 | 0* |
| 12-01 | 小计 | 22,408 | 4,699 | 1,000 | 15,099 | 43,206 | 0.0476192* |
| 11-30 | codex | 15,761,083 | 999,999 | 0 | 0 | 16,761,082 | 29.70134375 |
| 七日 | 合计 | 15,783,491 | 1,004,698 | 1,000 | 15,099 | **16,804,288** | **29.74896295*** |

例如，最后一天 Codex 的输入端报告 1,504，其中 500 为缓存读。按每百万净输入 1.25、缓存读 0.125、输出 10 美元计算，费用为 0.0113075。Grok 的 34 次完成事件每次 1,050 token，单价缺失。基线显示 `16,804,288`，新版显示 `16.8m`，两者的费用均显示 `$29.75*`。同一结账过程也使 999,999 显示为 `1m`。

## 慢定价、故障与输出通道

在同一 profile 保留 34 条旧版 Grok 事件，移开其会话根，准备空的 Antigravity CLI 库、损坏的 OpenCode SQLite 及 16,037 条待定价事件。对测试子进程施加 31.2 秒暂停并恢复，使其跨过慢定价阈值。旧版 stderr 输出过两类 WARN，分别为 `Pricing recalculation is still running` 与 `skipped legacy token accounting sources`。新版真实终端在同一行更新至 5,000、10,000，34.3 秒后完成 704 桶对账；重定向时进度按行写入 stderr，stdout 保留七日表及分组诊断。两条流均无 ANSI 或回车动画。摘录如下。

```text
正在更新价格 16,037 / 16,037（100%）
事件定价完成，正在对账 704 个 static-v3 汇总桶...
诊断 · opencode
  无法打开来源 SQLite 数据库；已保留历史。请恢复可读输入后重试同步。
诊断 · grok
  grok 使用旧版 token 计数，本轮未导入，已保留 34 条历史事件。
  会话根目录缺失。
  发现 0 个输入，已跟踪文件缺失 1 个、范围外 0 个，未覆盖历史会话 1 个。
  请先将原文件恢复到 ~/.grok/sessions，或将 GROK_HOME 设为包含 sessions 的目录。恢复后运行：
  llmusage sync --rebuild --source grok
```

这一轮普通同步退出 0。文件日志保留慢定价 `store.mod.02` 和旧账 `sync.engine.05`。随后 `sync --json-events` 的 stdout 为 26 个可单独解析的 JSON 对象，以 `started` 开始、`finished` 结束；旧账提醒写在 stderr。另行拒绝 SQLite 定价写入时，退出 1，显示错误原因并记录 `store.mod.07`；故意损坏汇总查询字段时，已完成的同步摘要保留，显示查询失败，退出 0。真实控制台 Ctrl+C 得到「同步已取消，已提交的数据已保留。」[进度与故障验收](https://github.com/bahayonghang/llmuasage/issues/53#issuecomment-7309945425)

## 原生来源与历史保护

**Antigravity。** 使用脱敏 SQLite metadata 还原库，在 `sync` 后逐来源执行 `daily --source <id> --since 20251231 --until 20260102 --json`，连续两轮相同。App 实际运行版本为 2.36.0，读取时其语言服务持有数据库且 WAL 非空。CLI 和 IDE 分别安装 1.5.20 和 2.9.0，历史对照库可能由早期版本生成。[取样、原生字段与归属依据](../adr/0017-antigravity-native-accounting.md)

| 来源 | 净输入 | 缓存写 | 缓存读 | 思考 | 可见输出 | 总 token |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| antigravity_app | 18,100 | 0 | 37,091 | 804 | 1,171 | 57,166 |
| antigravity（CLI） | 31,721 | 0 | 0 | 826 | 274 | 32,821 |
| antigravity_ide | 20,806 | 0 | 0 | 246 | 74 | 21,126 |

把同一 App 请求的脱敏记录放进 CLI 库并追加独立原生 CLI 调用后，基线将 89,987 全计入 CLI；新版分为 App 57,166 和 CLI 32,821，两个根中的共享请求只计一次。该继承关系是保留原 ID 的构造回放。实际导入前、导入后及续写后的同一会话三份原生样本仍缺，不能据此确定客户端是否改写身份。App 根枚举 22 的调用方仍未归属。产品为 0、无产品表、无产品行的三份空 CLI 库共 0 事件、0 诊断；有已入账用量的目录回退才出现一次归属摘要，`source-status` 或变更后的 `sync --verbose` 可看原因与文件名。[空库与归属验收](https://github.com/bahayonghang/llmuasage/issues/55#issuecomment-7309809114) · [继承回放](https://github.com/bahayonghang/llmuasage/issues/57)

**Grok。** Windows 官方 `grok 1.0.45 (c33bff361a6f)` writer 在隔离根重新序列化受控的两轮脱敏账本，分别以 `grok usage ledger 1`、`grok usage ledger 2` 独立核对。仅放 `usage.json` 时旧版扫描 0 文件、记 0，新版记 2 轮共 1,070。给每轮另放两条重复的完成镜像后重复同步，两次分别按下表入账。推理已包含在 Grok 输出中。旧 Windows 0.2.112 只有上下文近似量；后续 Windows 已完成事件样本缺精确构建号。Grok 2.x 仍缺可对照的原生逐轮样本。[样本及版本边界](../agents/passive-source-candidates.md#grok-build-usage-evidence)

| UTC 日期 | 客户端输入 | 净输入 | 缓存写 | 缓存读 | 输出 | 其中推理 | 总 token |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2026-01-06 | 1,000 | 600 | 0 | 400 | 50 | 20 | 1,050 |
| 2026-01-07 | 15 | 12 | 3 | 0 | 5 | 1 | 20 |

对含 34 条旧 Grok 记录的隔离库运行 `sync --rebuild --source grok`。在合法 JSONL 后追加半行时，旧版退出 0，改写事件、桶、游标、文件台账和口径标记。新版分别在缺根、上述半行、以及 SQLite 拒绝发布新标记时退出 1。逐行比较 `usage_event`、`usage_event_raw`、`usage_bucket_30m`、`usage_turn`、`usage_tool_call`、`source_file`、`source_cursor` 和 `meta` 中的 Grok 版本，三次均无变化。恢复输入并撤销故障后，显式重建退出 0，认证版本 4，普通重跑仍为 34 条、35,700 token。[原子重建与取消验收](https://github.com/bahayonghang/llmuasage/issues/59)

## 从检出复查

在仓库根目录运行以下 PowerShell 命令。七日夹具会按运行日和前一天生成相同的三来源数值，使用临时 home 连续执行两个 `sync`，并调用全源及各来源的 `daily --json`。将同一脚本指向基线二进制即可对照表格。下列 Cargo 回归自建隔离库，覆盖交互之外的故障和原生字段重放。

```powershell
cargo build --locked --all-features --bin llmusage
python tests/fixtures/spec-51-seven-day.py target/debug/llmusage.exe
cargo test --locked --all-features --test cli language -- --test-threads=1
cargo test --locked --all-features --test cli antigravity -- --test-threads=1
cargo test --locked --all-features --test sync grok -- --test-threads=1
cargo test --locked --all-features --test sync progress_io -- --test-threads=1
just ci
```

在 `93d85de` 的首次 `just ci` 中，Rust 库测试通过 1,051 项、忽略 19 项，旧账分组文案断言 `neutral_notice_projection_pairs_sources_counts_actions_and_original_details` 失败 1 项。修正 TUI 重复显示来源和该断言后，`9d9ac51` 的完整 `just ci` 通过。最终交付点的门禁记录见 [#60](https://github.com/bahayonghang/llmuasage/issues/60)。

## 全量评审后的复测

在 `e8b45ad` 的 Windows 二进制上重新运行上述 12 组入口，全部通过。另用六个隔离场景复核 Standards 和 Spec 评审发现。以下数字来自实际 CLI 子进程、只读查账和同一批次的运行回执。

| 场景 | 修复前 | 修复后 |
| --- | --- | --- |
| 34 条旧上下文记录缺掉末尾 33 条，余下 JSON 行仍合法 | 默认重建成功，剩 1 条、15 token，标记升为 4 | 默认重建拒绝，保留 34 条、510 token、标记 3 |
| 缺失一个无用量辅助文件，仍存在的完成事件文件少两轮 | 授权有损重建后剩 32 条、33,600 token | 即使带 `--allow-lossy-rebuild` 也拒绝，保留 34 条、35,700 token、标记 2 |
| 100 token 上下文估算之后出现 15 token 精确完成事件 | 七日窗口同步显示 115 | 窗口同步不会相加，随后完整同步为 1 条、15 token |
| 新库第一次进行七日有界重建，随后追加第二轮 | 普通同步误跳过，仍为 1 条、15 token | 普通同步能继续至 2 条、30 token；完整同步后标记为 4 |
| 看似空的逐轮账本缺少有效 `turnCount` | 既有 15 token 被清零 | 旧行仍可查，保持 15 token |
| Windows 独占打开桌面 App 候选数据库后再释放 | 两次 `source-status` 均称已检测到候选根 | 独占时显示输入受限，释放后显示已检测到候选根 |

Grok 两类无损拒绝和显式有损边界、上下文升级、窗口后继续读取的常驻回归位于 [Grok 重建测试](../../tests/sync/grok_rebuild.rs)。App 探测使用只读打开；已有三端去重与核账数字保持一致。

`3381576` 继续覆盖了由基线程序实际生成的旧 profile，以及两种同轮判断。该二进制重新通过 12 组联合入口和上表六个场景。

- 先用基线对空 Grok 根执行 `sync --source grok`，得到零行与标记 3。升级后加入一条近期和一条窗口外的完成事件，`sync --rebuild --recent-days 7` 得 1 条、15 token，保留标记 3。普通 `sync --source grok` 随后补齐为 2 条、30 token，标记升为 4。
- 旧账有 100 token 上下文记录。在它之前十秒插入独立的 15 token 完成事件，默认显式重建退出 1，保住 100 和标记 3。正向对照先出现上下文、再出现同轮精确完成时，仅记精确的 15。
- 原有 100 token 的上下文观测仍在，同一轮八秒后追加 150 的观测。默认显式重建退出 0，将该轮更新为 150 token、标记 4。

来源夹具位于 `tests/fixtures/antigravity-app-native.json` 和 `tests/fixtures/grok-build-1.0.45-usage.json`。中英文 README、首次同步、CLI 参考及 Trellis 的语言、显示、来源同步、日志和计数契约已更新。上述原生交互仅在 Windows 控制台核验，其他 OS 和终端模拟器未作实机验收。[首次同步（中）](../zh/guide/first-sync.md) · [First sync（英）](../guide/first-sync.md) · [CLI 参考（中）](../zh/reference/cli.md) · [CLI reference（英）](../reference/cli.md)
