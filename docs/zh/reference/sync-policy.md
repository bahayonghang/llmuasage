# 共享同步设置

在 Windows 应用打开**设置 → 数据来源**，用 **Ctrl+F** 搜索工具。选择**检测路径**，检查预期目录或文件是否可读、历史是否受旧口径保护。检测到目录仅表示可以访问，其中可能没有用量。仅监测的工具没有解析器，无法勾选。

更改会自动保存。同一运行目录的 CLI 普通同步、Windows **立即同步**、终端看板 **x** 和本地网页**同步**都从下个任务开始采用新设置。已启动的任务保持原范围。筛选只影响报表。停用保留记录和游标，换路径只改变后续用量文件的发现位置，不修改登录目录、额度或第三方配置。

## 选择运行目录

CLI 优先使用 `--home`，然后读取 `LLMUSAGE_HOME`，默认为 `~/.llmusage`。启动 Windows 应用时请使用相同的 `LLMUSAGE_HOME`。共享策略保存在该目录的 `sync-policy.json`，与 `desktop.json` 和用量数据库分开。旧客户端会忽略策略，可能按更宽的范围执行。依赖限制前请先升级各端。

没有配置时默认使用所有已注册的解析器。下面的配置只选两个本地来源并停用 SSH 拉取。

```json
{
  "version": 1,
  "sources": { "enabled": ["codex", "claude"] },
  "ssh": { "hosts": {} }
}
```

把 `sources.enabled` 设为空数组会关闭所有**本地扫描**。SSH 单独控制。省略 `ssh.hosts` 会沿用联系所有已登记主机的行为。显式填写映射后，只联系身份匹配且启用的主机。主机登记与水位仍以 SQLite 为准。字段、范围和身份校验见 [ADR 0019](../../adr/0019-runtime-policy)。

## 更换路径

使用**选目录**，OpenCode 还可以**选文件**。**恢复自动**会清除保存的路径。界面仅显示数量或类型，隐藏实际路径。选择互不重叠的本地绝对路径。解析器支持的非空环境变量优先，其次使用已存路径，最后自动发现。路径本身不会启用来源。

| 解析器 ID | 选择内容 | 进程环境变量 |
| --- | --- | --- |
| `codex`、`kimi_code`、`grok`、`deepseek_harness` | 包含 `sessions` 的工具根目录 | 依次为 `CODEX_HOME`、`KIMI_CODE_HOME`、`GROK_HOME`、`DSH_HOME` |
| `claude` | 项目记录目录 | 无 |
| `pi`、`cindy` | 1 至 16 个会话目录 | `PI_AGENT_DIR` 或 `LLMUSAGE_CINDY_SESSION_DIRS`，用英文逗号分隔 |
| `omp` | 会话目录 | 无 |
| `opencode` | 存储目录或单个 SQLite 文件 | 优先 `OPENCODE_DB`，其次 `OPENCODE_HOME` |
| `zcode` | 包含 `cli/db/db.sqlite` 的根目录 | `ZCODE_HOME` |
| `antigravity`、`antigravity_ide`、`antigravity_app` | 三个产品单独启停，在 `antigravity` 键下共用同一个 Gemini 根目录 | `GEMINI_CLI_HOME` |

## 临时覆盖与恢复

运行 `llmusage sync --source codex` 会在本轮只选 Codex，即使它平时处于停用状态。`--recent-days` 与 `--parallelism` 分别只覆盖对应项。未保存时默认不限天数、并发数自动确定。已保存的天数限制也会阻止交互式丢失确认。显式 `--rebuild` 仍按自己的参数及[原有重建保护](../guide/first-sync)执行。修复前先恢复原始文件并核对路径。

保存失败时请重新加载，检查路径重叠、并发编辑或写入权限。遇到损坏或版本不受支持的 JSON，请保留原件，恢复有效的 UTF-8 版本 1 副本后重新加载。读取失败时普通同步会停止，已有报表仍可查询。删除文件会恢复更宽的默认范围。文件中可能包含本地路径，请妥善保管，勿写入凭据。
