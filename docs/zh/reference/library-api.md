# 库 API

crate 暴露了一组较小的适配层接口，用于本地桌面集成和测试。它仍遵循本地优先边界：适配层读写的是 CLI 使用的同一个本地 SQLite 运行时。

## 稳定性约定

2.0 主版本声明 v1.2.0 之后已有的公开 API 变化。下游升级前请阅读
[2.0 迁移说明](./migration-v2)。

嵌入时优先使用 root façade：

```rust
use llmusage::{
    AppPaths, Dashboard, JobRegistry, QueryFilter, ReportTimezone, Result, SourceKind, Store,
    JobStartError, SyncOptions, SyncRequestErrorCode, ValidatedSyncRequest,
};
```

当前兼容稳定集合是：

- Runtime/store：`AppPaths`、`Store`、`BootstrapOptions`、`HolderKind`、`WorkerLock`
- Query：`Dashboard`、`QueryFilter`、`ReportTimezone`、Dashboard payload、Explorer payload/query 类型、logs payload/query 类型
- Sync jobs：`JobRegistry`、`SyncOptions`、`ValidatedSyncRequest`、`SyncRequestErrorCode`、`JobStartError`、`JobSnapshot`、`JobStatus`、`JobEvent`
- Domain/error：`SourceKind`、`LlmusageError`、`Result`
- 启用 `features = ["testing"]` 时的测试辅助：`Fixture`、`SeedEvent`

`commands`、`parsers`、`integrations`、`runtime`、`web`、`tui` 等实现命名空间仍保持 public。嵌入时优先使用上述适配层 API。移除公开项目需要相应的主版本边界。

## 打开 Store

```rust
use llmusage::{AppPaths, Result, Store};

fn open_store(root: std::path::PathBuf) -> Result<Store> {
    let paths = AppPaths::with_root(root)?;
    let store = Store::new(&paths)?;
    store.bootstrap()?;
    Ok(store)
}
```

CLI 入口的路径解析顺序是 `--home <PATH>`、`LLMUSAGE_HOME`、`~/.llmusage`。

## Dashboard 查询

```rust
use llmusage::{
    Dashboard, ExplorerDimension, ExplorerFilters, ExplorerGranularity, ExplorerMetric,
    ExplorerQuery, QueryFilter, Result, Store,
};

fn load_dashboard(store: &Store) -> Result<()> {
    let filter = QueryFilter::default();
    let dashboard = Dashboard::open(store)?;
    let _snapshot = dashboard.snapshot(&filter)?;
    let _activity = dashboard.activity_breakdown(&filter)?;
    let _tools = dashboard.tool_breakdown(&filter)?;
    let _optimize = dashboard.optimize(&filter)?;
    let _compare = dashboard.model_compare(&filter, None, None)?;
    let _explorer = dashboard.explorer(&ExplorerQuery {
        filter,
        granularity: ExplorerGranularity::Day,
        metric: ExplorerMetric::AttributedCostUsd,
        group_by: ExplorerDimension::Session,
        filters: ExplorerFilters {
            tool_name: Some("Read".to_string()),
            ..Default::default()
        },
        limit: 8,
        include_other: true,
    })?;
    Ok(())
}
```

`Dashboard::snapshot(&QueryFilter)` 是 Web 看板和静态导出的稳定接口。它包含固定看板区块和默认用量分析数据。自定义用量分析查询使用 `Dashboard::explorer(&ExplorerQuery)`，用于切换指标、分组维度、结果上限、会话筛选、工具筛选和 Token 类型筛选。

要取得与 Windows 应用一致的结果，调用 `Dashboard::explorer_analysis(&ExplorerQuery)`。返回类型为 `llmusage::query::ExplorerAnalysis`，其中 `report` 包含报表、支持状态和计价覆盖。

`ExplorerAnalysis.counts` 的类型为 `Option<ExplorerCounts>`。有值时，`total`、`rows` 和 `series` 按报表顺序提供精确的 `ExplorerCount`，包括按工具分摊的 Token 小数。用这些值显示和比较读数，可避免 `f64` 舍入。`Display` 实现保留完整的整数部分，最多显示 12 位小数。末尾的 `…` 表示还有未显示的数字，比较时仍使用精确值。

分析会在整个范围、每个分组、“其他”所含分组的并集和每个时间点内分别去重会话。不同来源的同名会话 ID 分开计数。按工具分析轮次时也会为重叠分组分别去重。原有 `explorer` 和 `explorer_with_coverage` 方法保留原来的分组汇总方式。

行为查询和 Explorer 在所选指标或维度需要时会使用标准化 `usage_turn` 与 `usage_tool_call` facts。它们会返回显式 `normalized`、`no_data`、`degraded` 或 `unsupported` 支持状态，而不是把缺失事实伪装成 0。

导入期间可用报表的同一个 `store::UsageRevisionObserver` 调用 `Dashboard::open_record_first(&store, &observer, timeout, window)`。返回的 `RecordFirstRead` 持有只读数据库连接并借用原观察器。注册其 `interrupt_handle()` 后调用一次 `read(&filter, &scope, page_size)`，汇总、记录和版本均来自同一已提交快照。任一步返回 `None` 时，丢弃本次结果并在原截止时间内重新打开。既有游标仍限原版本使用，同步完成后刷新。

## 进程内 sync jobs

制作确认界面时，先调用 `llmusage::sync::SyncPreview::load(&store)`，展示本地来源及路径数量、UTC 时间窗、并发数、SSH 主机和价格联网提示。预览不会发起网络请求。目标非空并经用户确认后，调用 `preview.start(&jobs, &store)` 再次校验，返回任务 ID 与事件接收端。若输入有变，请重读并再次展示预览。同一目录有多个 OpenCode 通道库时还会校验实际选中的数据库。

若任务在启动后失败，用本次任务 ID 调用 `jobs.preview_invalidated(&id)`。输入路径变化、SSH 主机被移除或替换都会触发 `LlmusageError::StaleSyncPreview`。先刷新报表显示已提交的记录，再加载新预览并请用户确认。失效原因随任务保存在内存中。事件流和序列化快照的格式不变。

预览和确认使用 `SharedPolicy::try_load`，交互式编辑器可调用 `policy.try_save(&changes)`。所需的策略锁被占用时，两者都立即返回错误，避免编辑器关闭后仍有修改排队等待写入。`try_save` 与 `save` 执行相同的冲突检查和原子替换。

`SyncOptions::default()` 使用当前运行目录的[共享策略](./sync-policy)。调用者可传入单个 `source`、`recent_days` 或 `parallelism` 仅覆盖本轮的对应项。`JobRegistry` 在接收请求时固定策略，配置损坏会产生失败任务，解析器不会运行。用 `llmusage::runtime::policy::SharedPolicy::load` 读取快照，只将变化的 `PolicyChange` 交给 `save`。发生冲突时重新读取，再核对修改。

`JobRegistry` 提供进程内 sync job 的 start/get/cancel。它不是持久 job 队列；重启后的可恢复状态仍来自 SQLite 中的 usage、cursor、source-file diagnostics 和 run log。

调用方需要区分 admission 与输入校验错误时，应使用 `JobRegistry::try_start`。CLI、Web 和公开 Rust API 共用 `ValidatedSyncRequest`：未知 source、超出 `1..=3650` 的 `recent_days` 或超出 `1..=32` 的 parallelism 都会在创建 job 前失败，并分别返回稳定错误码 `unknown_source`、`invalid_recent_days` 或 `invalid_parallelism`。

```rust
use llmusage::{JobRegistry, JobStartError, Store, SyncOptions, SyncRequestErrorCode};

fn reject_invalid_source(registry: &JobRegistry, store: &Store) {
    let error = registry.try_start(
        store,
        SyncOptions {
            source: Some("not-a-source".to_string()),
            recent_days: Some(30),
            parallelism: Some(4),
            ..Default::default()
        },
    ).expect_err("invalid source must fail before creating a job");

    if let JobStartError::InvalidRequest(error) = error {
        assert_eq!(error.code, SyncRequestErrorCode::UnknownSource);
    }
}
```

CLI 与 library/Dashboard sync 共用同一把 `worker_lock`。嵌入自定义 sync 路径时使用 `Store::acquire_worker_lock_with`。

## 测试 fixture

下游测试中启用 feature：

```toml
[dev-dependencies]
llmusage = { path = "../llmusage", features = ["testing"] }
```

然后用隔离数据，不触碰真实用户 home：

```rust
let fixture = llmusage::testing::Fixture::new()?;
fixture.seed_dashboard(12)?;
let snapshot = llmusage::Dashboard::open(fixture.store())?.snapshot(&Default::default())?;
```
