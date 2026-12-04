# 统计页导航与请求

2026-12-03 在 Windows 11、Edge 158.0.4370.45 上，从编译好的 CLI 运行 `llmusage serve --no-open`。使用独立的应用目录和空的来源目录。英文浅色网页为 1440×900，中文深色网页为 390×844；浏览器时区 UTC。

从 [23,040 条事件基线](../../spec-61/range-performance.md) 的合成库执行下面的命令，复制新目录中的 `llmusage.db` 到隔离的 `LLMUSAGE_HOME`。脚本同时生成按逐条事件标注的会话期望值。

```powershell
python tests/fixtures/spec-69-accounting.py RANGE/llmusage.db NEW_DIRECTORY
```

打开 `/?since=2026-10-31&until=2026-11-03&timezone=UTC&source=codex&model=ties&host_id=local&project_hash=north`。SQL 对此选择得到 79 条事件、55 个会话、2,860 Token。原版 dev `2e96ac2` 在同一网页操作下自动读取 11 个 API，其中包括会话排行。候选冷总览发出四次请求，各一次：`/api/dashboard`、`/api/home_overview`、`/api/trends_daily`、`/api/source-summary`。记录分页、会话排行和运维端点均为零次。首页、原生测试和浏览器测量各自记录了所用二进制。

| 操作 | 实屏与 HTTP 结果 |
| --- | --- |
| 总览 → 用量记录 → 会话 | 依次用键盘 Enter 选中三个目的地。总览 2,860 Token，记录首批 20 条，会话首名精确键为 `codex:tied-00`。记录请求保留日期、时区、来源、模型、主机和项目。浏览器后退返回记录，前进恢复会话与高亮。 |
| 从旧地址 `#top-sessions` 直达 | 390px 下会话导航选中，文档与视口同宽。初次实屏发现窄屏的 `#overview` 样式盖过隐藏属性，导致会话上方出现 345px 总览内容。修复后验证全部非活动统计区均无可见布局，会话页未发日志请求。 |
| 旧记录响应迟到 | 暂缓 `#logs` 首个真实日志请求，在会话排行可见之后放行。当前页仍为会话，日志行不可见。 |
| 公开深链接 | 在 `--public` 打开含无匹配项目及 `#logs` 的 URL。实际显示全库 3,028 Token，私有导航不可见，请求限于公开汇总接口。 |
| 旧静态数据 | 用基准版 CLI 生成的真实 `snapshot.json` 配候选静态资源，停掉 API 后在普通文件服务器上打开 `#logs`、`#top-sessions`。保留已捕获排行，两次打开均无 API 调用。旧版原始整包另行实测为 3,028 Token、42 次静态请求。 |

复验时令总览接口返回 HTTP 503，从窄屏旧地址仍可打开会话排行。首次加载只调用会话排行和时段分布各一次。解除拦截后，从当前会话页点击导出，实际下载的 CSV 为 647 字节，包含筛选后的 2,860 Token、项目、模型、来源与会话。

候选 CLI 的 SHA-256 为 `2e8b88955caf359528fe876b15bcec36ef53b469dafdb00c2e28661bfb2aa329`。请求参数、结果、筛选及页面错误见 [HTTP 轨迹](http-navigation.json)。[1440px 总览（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-69/70-web/overview.png) · [390px 会话](narrow-session.png)
