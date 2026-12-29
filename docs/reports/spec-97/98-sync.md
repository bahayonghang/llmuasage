# #98 压力库同步中浏览超时

[基线报告](./98.md) · [子票 #98](https://github.com/bahayonghang/llmuasage/issues/98) · `scripts/spec-97/stress_diagnosis/`

**同步中浏览仍未通过。** 固定版本 `22f0ef8dcc6e771af838dcc1ff44a2c94aa38ae9` 的五次原始超时全部保留。新增七次私有桌面重放也都超时。历史读数在独立探针上始终正确，但重计价和新分片写入期间，四组共 49 次读取的前后版本都不同。原版会丢弃此类结果。未找到保留负载、时序和断言且能稳定显示正确首屏的重放方法。本项诊断的有效前台计时为零。

## 版本与范围

- 原版 Windows Release SHA-256 为 `f21021b89eac6559194d1f1ac75efc13a65114fc0c4cdd6d4a3de09e21a65944`。Windows build 26300，120 DPI，客户区 1280 × 800 逻辑像素。工具链、依赖和已选热点沿用 `98.json`。本项不测候选。
- 独立探针及重放工具提交 `9b9a29279cac49aaaf971ac4856e303077fa57cc`。用基线 Rust 1.97.0 Release 的三个 rlib 重新链接探针，输入摘要逐个对照 `98.json` 的 `release.root.inputs`。原版 GPUI 进程使用已有 Rust 1.100.1 Release。未修改程序、价格缓存、查询参数或同步数据。
- 同一 230,400 条原库，64 个 Claude 文件各 512 条，新增 32,768 条、425,984 Token，时间都在 2026-11-15。同步前绑定 UTC 自定义范围 2026-01-01 至 2026-11-14。同时要求「取消」、日期范围、3,608,640 Token 和 157,440 条记录。驱动本身以「取消」和 Token 作为等待条件，`evidence.py` 另核对同一快照上的日期与条数，并排除已显示「再次同步」的结果。浏览点击后的等待预算仍为 22 秒，最多重载四次。

## 窗口与写入的对应关系

仓外证据根为 `../llmusage-spec-97-evidence/`。原五次见 `frames/stress-sync-{1,2,3,final,drill}/`。以下均相对 `diagnosis/`。每次独立启动，目录内保留 `receipt.json` 和各步骤的 UIA 快照。

| 目录 | 额外操作 | 浏览中观察 | 终态 |
| --- | --- | --- | --- |
| repro | 第一次直接用归档目录 | 校验发现各组多出 SQLite 辅助文件，未启动 | 不适用 |
| repro-2 | 仅使用清单原件的副本 | 四次重载，仍提示读取期间数据已更改 | 历史与全部通过 |
| observe | 只读连接每轮休眠 10 ms | 同上，四次重载发出时仍在重计价 | 历史与全部通过 |
| active、importing | 在重计价或导入时并行读首屏 | 两次均重载四次后仍见版本错误 | 历史与全部通过 |
| phase-1 | 把浏览点击推迟到部分新分片已提交 | 两次重载，最后仅在「再次同步」下看见正确历史 | 历史与全部通过 |
| recheck/importing | 使用整理后的导入探针 | 四次重载后仍见版本错误 | 历史与全部通过 |
| recheck/active | 使用整理后的重计价探针 | 四次重载，超时时显示正在读取 | 历史通过，全部未验证 |

`recheck/active` 在浏览已超时、历史读回成功后，`sync.all` 被 UIA 的进程校验中止，报 `Unexpected UIA process`。保留此错误，未放宽校验。其余六次最终全部时间均为 263,168 条和 5,708,384 Token。早期诊断用 `99f6faee8fb5b2a3f9e5202b005b08fb826ba541` 的 `frames.py`，`recheck` 使用 `984b85cabe09177a4ff3f74e17f0474cc2c2bb03` 的前台检查修订，两者的私有桌面同步操作相同。原始诊断命令已整理为脚本，早期运行的额外观测开销可能不同。整理后复跑了空闲、重计价及导入探针，单独轮询和推迟点击沿用首次运行的证据。

`observe/poll.jsonl` 共 3,416 行，每行是 QPC 开始与结束纳秒、事件修订号、同一连接的 SQLite data_version、是否重计价、已登记的文件数。相邻样本最大间隔 21.23 ms。观测会合并同一间隔内的变化。下表只统计观测到的跳变，不能把 data_version 的次数等同于提交次数。

| 阶段 | 事件修订号跳变 | 跳变间隔中位数 | data_version 跳变 | 跳变间隔中位数 |
| --- | ---: | ---: | ---: | ---: |
| 旧事件重计价 | 47 | 415.29 ms | 76 | 232.61 ms |
| 已登记 64 个文件后 | 16 | 662.51 ms | 34 | 313.79 ms |

以同步点击的发起时刻为零，0.91 秒点击浏览，2.97、5.19、8.06、9.76 秒重载。重计价标记到约 21.90 秒才消失。修订号从 230,592 增至 460,992，46 页各 5,000 条，末页 400 条。随后每个新分片增加 2,048，最终为 493,760。该次超时快照在 23.38 秒读到，仍见「取消」和版本错误。QPC 发起与 UIA 观察时间仅用于核对顺序。

`phase-1/change.jsonl` 另记每次变化，列依次为 QPC 起止、修订号、重计价标记、文件数和 data_version。该控制组在修订号 481,472 且同一修订号下 data_version 再次改变时点击浏览，相当于已新增 20,480 条。浏览阶段没有使用额外锁、暂停写入或延长重试。改变了点击的发起时机，因此单列该结果。

## 为何有正确数据却无法显示

基线 `desktop/native/src/model/records.rs` 的 `Reader::records` 先调用 `Dashboard::record_summary`，再用 `record_logs` 读取 20 行。`desktop/native/src/model.rs` 的 `State::validated` 在整个操作前后各观察一次版本。首屏通过 `Reader::project` 最多尝试两次，均发生变化就返回 `LoadError::Changed`。记录页提供「重新加载第一页」。这与现场提示一致。

独立探针用相同公开入口、同一历史范围及首屏大小。每次新建 Dashboard，同一进程保留一个 `UsageRevisionObserver`。下表为独立读取的耗时中位数，计时从调用汇总到取完首页为止。版本核对、连接建立和输出不计入耗时。表中两轮依次来自 `static`、`active`、`importing` 的 `reads.jsonl` 和 `recheck/` 下的对应文件。按每次读取开始时的修订号分阶段。

| 阶段 | 初测版本变动 | 初测汇总 / 首页 / 合计，ms | 复测版本变动 | 复测合计，ms |
| --- | ---: | ---: | ---: | ---: |
| 空闲原库 | 0 / 6 | 250.44 / 40.22 / 291.60 | 0 / 6 | 283.56 |
| 重计价中 | 13 / 13 | 345.72 / 47.94 / 388.98 | 13 / 13 | 408.30 |
| 新分片写入中 | 12 / 12 | 640.41 / 91.45 / 733.20 | 11 / 11 | 627.72 |
| 末分片提交后 | 0 / 4 | 622.33 / 86.02 / 708.34 | 1 / 5 | 585.58 |

70 次独立读取均得到正确历史条数、Token 和 20 行，单次合计最长 857.12 ms。冲突期间读到正确总数仍不能证明汇总和各行属于同一快照。重计价确实改变了原事件的费用。版本校验对整个数据库生效，新增事件即使在日期范围外也会使它失效。复测导入的第 12 次读取前后修订号均为 493,760，但文件标识与观察世代仍改变。完整标识的构成见 `src/store/usage_revision.rs` 和 `src/common/util.rs`。

这组证据支持真实版本冲突。独立探针会额外读取数据库，无法逐次还原窗口内部查询。UIA 轮询也可能漏掉短暂显示的内容。无法用采集结果排除所有显示抖动，不能把独立查询用时当作窗口查询或呈现耗时。保留同步期间的失败和终态读回两组记录。

## 重放

使用 [#98 基线](./98.md) 留存的同机封存清单、Release、Cargo JSON 和 rlib。原清单摘要为 `df2b853f0e0ad8ad61b4287ef4b02fc6fd21fefc90a1e73d53173a6a23af509a`。工具仅复制其列出的 135 个原件和清单，再按原算法校验。未移动或清理归档目录中的文件。首次运行选择全新的 `D`，各命令分开执行。出现当前超时时，窗口命令返回非零，必须保留原目录。

```bash
E=../llmusage-spec-97-evidence
B=../llmusage-spec-97-baseline
D="$E/diagnosis/replay-new"
S=scripts/spec-97/stress_diagnosis
python -B "$S/replay.py" "$E" "$D" prepare --checkout "$B"
python -B "$S/replay.py" "$E" "$D" static
python -B scripts/spec-97/frames.py --exe "$E/baseline/llmusage-native.exe" --fixtures "$D/fixtures" --profile stress --scenario sync --out "$D/repro-2"
python -B "$S/replay.py" "$E" "$D" observe
python -B "$S/replay.py" "$E" "$D" active
python -B "$S/replay.py" "$E" "$D" importing
python -B "$S/phase.py" "$E" "$D"
python -B "$S/evidence.py" "$E" "$D/repro-2" "$D/observe" "$D/phase-1" "$D/static" "$D/active" "$D/importing"
python -B -m unittest discover -s "$S" -p test_evidence.py
```

`evidence.py` 仅汇总现有数据，脚本成功退出表示完成读取。两项单元测试覆盖同步中正确历史、终态才正确、范围或总数错误以及忙碌和终态同时出现的情况。两项均通过。诊断目录的 Ruff 检查、格式检查和探针 rustfmt 检查均通过。

仓外 `diagnosis/summary-final.json` 保存原五次、额外七次、未启动一次及两次空闲探针的逐项摘要和原始证据哈希。文件 SHA-256 为 `5952d9c01e1495faff8f2a6406ae088d625de486b1a8381ca5613cb92cb333f9`。可用下列命令只读复核。

```bash
D="$E/diagnosis"
python -B "$S/evidence.py" "$E" "$E"/frames/stress-sync-* "$D/repro" "$D/repro-2" "$D/observe" "$D/phase-1" "$D/static" "$D/active" "$D/importing" "$D/recheck/static" "$D/recheck/active" "$D/recheck/importing"
```

## 仅对旧版压力库同步中浏览的决定

经用户确认，只有 `22f0ef8`、`stress`、`sync.browse` 这一格按已证实的旧版缺陷单列。保留 12 次超时和 49 次版本变化记录，有效样本 0，不填 p95，不按通过算，不用同步结束后的显示补样。此项不计算相对旧版的增幅。

候选必须修复并在原负载、同一查询和同步仍在进行的条件下实测至少 20 个有效样本，单列各阶段绝对值和最近秩 p95。首次反馈仍须在 100 ms 内，所有正确性、同步前后对账、显示证明和失败保留规则继续生效。其他规模、同步完成时间、共享热点和全部其他场景的门槛均保持原样。
