# #80 保留的 JavaScript 依赖与工具

基准 `1f0dfe753a006e40626b34a974e43c29b3b10538`，统一截止时间 `2026-12-27T08:26:09Z`。文档锁文件中的 173 个包都达到兼容范围内的最高稳定版。Windows x64 实装 126 个，版本全部匹配。另 47 个是其他平台的可选包。**完整审计未通过**。维护者仅批准保留下述文档开发依赖链，禁止向网络开放开发服务器。

## 哪些入口需要 JavaScript

| 入口 | 实际调用与依赖 |
| --- | --- |
| 双语文档 | `docs/package.json` 唯一直接依赖是开发依赖 `vitepress`。`docs/.vitepress/config.ts` 配置英文和中文站点。`npm --prefix docs run docs:dev`、`docs:build`、`docs:preview` 分别调用 `vitepress dev .`、`build .`、`preview .`。`just docs` 调开发服务器，`just build` 和 `just ci` 调静态构建。 |
| 看板测试 | `just ci` 和 `Docs and dashboard JS` 工作流都调用 `node scripts/ci-js.mjs`。它用当前 Node 对两份基准脚本做 `--check`，再按文件名排序，用 `--test` 执行 `scripts/tests/*.test.mjs`。基准有 9 个测试文件，只导入本地模块和 Node 内置模块。 |
| 性能工具 | `node scripts/benchmark-top-sessions.mjs` 用 `fetch` 访问 `/api/sessions`。`node scripts/benchmark-dashboard-range.mjs` 还需要全局 `WebSocket` 和外部 Chrome 或 Edge，通过 CDP 采样。实际采样可用 Node 22 或更新版本，CI 的语法检查不会启动浏览器。两者都无需 npm 包。 |
| 历史复验 | `docs/reports/spec-69/` 下的 `baseline-receipt/drivers/measure.py`、`perf-followup/drivers/run_web_ranges.py` 和 `76-web-ranges.py` 通过 Node 调用范围基准。历史浏览器驱动用 Python Playwright，可注入本地 `baseline-receipt/drivers/probe.js`，没有额外的 npm Playwright 依赖。 |
| 运行时 | 本地看板、公开聚合和 `export html` 离线快照用 `src/web/assets/` 下的本地脚本，由 Rust 嵌入或导出。Codex Tracer 的脚本在 `src/commands/codex_tracer/dashboard/`。这些页面不从文档依赖树打包，也不需要安装 Node。 |

`.github/workflows/ci.yml` 的文档任务用 `actions/setup-node` v7.0.0，选 Node 20，以 `docs/package-lock.json` 为 npm 缓存键。它先跑看板测试，再执行 `npm ci --prefix docs` 和文档构建。锁中声明的 `engines` 均允许 Node 20.0.0 和 npm 10.0.0，本次没有抬高中英入门指南中的 Node 20+、npm 10+ 要求。这是版本约束检查，不代表在最低版本上实跑。旧 `desktop/` 的 Tauri、React、Vite、TypeScript 及专用测试、打包工具不计入本次升级。GitHub Actions 本身的版本、参考工程和代理技能也不计入 npm 包数。

## 版本依据和锁文件变化

同目录 `js-dependencies.json` 记录每个包的基准版本 `old`、不考虑父包约束的 `latestStable`、兼容上限 `target`、锁定版本 `locked`、Windows x64 实装版本 `installed`、发布时间和查询时间。`null` 表示基准没有该包或当前平台无需安装。`requires` 每项依次为调用方、依赖类型和版本范围。`removed` 单列移除项。锁文件 SHA-256 按 LF 换行计算。

2026-12-27 08:32:35 至 08:32:51 UTC 从 [npm 注册表](https://registry.npmjs.org/) 逐包读取 `versions` 和 `time`，只选截止前仍有发行包的稳定版本。用 `semver` 7.8.5 对每个包取满足所有上游范围的最高版本，不用覆盖值倒推目标。共核对 286 条约束，包括 1 条直接开发依赖、224 条普通依赖、51 条可选依赖和 10 条已解析的同伴依赖。未安装的可选同伴依赖有 25 条，不新增无调用方的包。所有锁定版本均未标记弃用，`integrity` 与注册表一致。

`docs/package-lock.json` 保持格式 3。82 个包升级，90 个不变。Rollup 4.71.1 新增 `@rollup/rollup-android-x64`，`copy-anything` 4.1.5 不再依赖 `is-what` 5.5.0。

| 包 | 基准 | 目标、锁定与实装 | 选择依据 |
| --- | --- | --- | --- |
| [VitePress](https://registry.npmjs.org/vitepress) | 1.6.4 | 1.6.4 | 最新稳定版，保留 `^1.6.4`。`next` 为 `2.0.0-alpha.21`，不选预发布。 |
| [PostCSS](https://registry.npmjs.org/postcss) | 8.5.26 | 8.5.35 | 满足 Vite `^8.4.43`、Vue 编译器 `^8.5.32` 和 VitePress `^8`。保留精确覆盖，防止重新解析到有[源映射文件读取风险](https://github.com/advisories/GHSA-r28c-9q8g-f849)的旧版本。 |
| [nanoid](https://registry.npmjs.org/nanoid) | 3.3.18 | 3.3.20 | PostCSS 要求 `^3.3.20`，不能换成 6.0.2。按项目安全约定继续精确覆盖，旧于 3.3.18 的版本有[零长度生成死循环风险](https://github.com/advisories/GHSA-2v37-7h3g-55p8)。 |
| Vue、`@vue/server-renderer` | 3.5.32 | 3.5.48 | 超过 [3.5.42 修复线](https://github.com/advisories/GHSA-g2v6-rqmx-r4w6)。 |
| `source-map-js` | 1.2.1 | 1.3.0 | 超过 [1.2.2 修复线](https://github.com/advisories/GHSA-68fv-2mgg-jv7q)。 |

## 审计与限定批准的风险

`npm --prefix docs audit --json` 前后均退出 1。按 npm 的受影响包计数，基准为 2 个中危、3 个高危、1 个严重，升级后为 2 个中危、1 个严重。Vue、服务端渲染器和 `source-map-js` 的 3 个高危包报告消失，两项覆盖在升级前后都未触发告警。各公告的严重性、受影响范围和来源见 JSON 的 `audit`。单个包可能有多条公告，Vite 仍同时涉及高危及严重公告。

- `vitepress@1.6.4` 要求 `vite@^5.4.14`，最高为 5.4.21。向网络开放开发服务器可能导致[远程代码执行](https://github.com/advisories/GHSA-p4f5-76q4-ffq7)。6.x 修复版 6.4.6 和最新稳定版 8.4.6 都超出范围。
- `vite@5.4.21` 要求 `esbuild@^0.21.3`，最高为 0.21.5。[开发服务器跨站读取风险](https://github.com/advisories/GHSA-67mh-4wv8-2f99)的修复版 0.25.0 超出范围。VitePress 自身的报告来自 Vite。
- 在候选锁的副本上执行 `npm audit fix --dry-run --package-lock-only --ignore-scripts --before=2026-12-27T08:26:09Z`，退出 1，新增、删除、变更均为 0。三个包的 `fixAvailable` 均为 `false`。`npm --prefix docs audit --omit=dev --json` 退出 0，因为文档依赖全部属于开发依赖，不能据此判定开发服务器安全。

2026-12-27，维护者在 #77 实施时明确批准 #80 的例外：仅限当前兼容上限 `vitepress@1.6.4 → vite@5.4.21 → esbuild@0.21.5`。不得向网络开放 `docs:dev`，分享文档只用静态构建产物。此批准不适用于其他包或其他版本。基准工程约定提及的 Vite 6.4.3 仍受上述严重漏洞影响。没有强制覆盖 Vite 或 esbuild，也没有切换到预发布版本。静态页面和 Rust 看板不运行该开发服务器。

## 复现

本次用 Windows x64、Node 26.7.0、npm 12.2.3。在空目录只放候选 `docs/package.json`，运行以下命令生成锁文件，以免现有 `node_modules` 影响其他平台的可选包。常规安装只用已提交的锁文件。

```sh
npm install --package-lock-only --ignore-scripts --before=2026-12-27T08:26:09Z --no-audit --no-fund --fetch-retries=1
```

回到仓库根目录，在清洁安装后检查解析与实装。两条 `ls` 在候选上均退出 0。审计使用查询当日的公告库，日后可能有新结果。

```sh
npm --prefix docs ls --all --package-lock-only --json
npm --prefix docs ls --all --json
npm --prefix docs audit --json
npm --prefix docs audit --omit=dev --json
```

## 浏览器复验

`npm ci --prefix docs` 前后锁文件逐字节相同。`node scripts/ci-js.mjs` 通过两项语法检查及 94 项测试。`npm --prefix docs run docs:build` 生成中英文静态站点。Edge 159.0.4402.78 在两种语言下分别从首页点击入门指南、再进入 Dashboard，页面语言和标题正确，未发现加载失败或跨站资源请求。

仓库中的 `docs/reports/spec-77/80-browser.json` 保存浏览器原始记录。本地页读到合成留存标记，三页下载相同的六段 CSV，96 条事件、3,028 Token、63 个规范会话。公开页拒绝 25 个私有请求，12 种筛选未改变聚合结果，4 个私有深链均未显示私有数据。离线三页各读取一次 `snapshot.json`，未请求 API、外部资源或出现页面错误。记录和会话页显示本地能力限制，会话前十与静态文件一致。首次运行在快照读取次数断言处中止，未记录当时次数，原因未确定。单独跟踪三页及原断言不变的完整复跑均通过。这里只验证浏览器行为，不把调试版 CLI 计入性能或桌面证据。

在独立终端运行 `npm --prefix docs run docs:preview -- --host 127.0.0.1 --port 45180`。使用 Windows、Edge、Python Playwright 1.66.1 和 #69 的 96 条合成边界库。`edge` 目录须包含 `llmusage.db` 和 `expected.json`。以下复验会短暂启动仅含合成数据的公开聚合端点，不接受个人库。

```powershell
cargo build --locked --bin llmusage
py -3.14 docs/reports/spec-77/80-browser.py --docs http://127.0.0.1:45180 --cli target/debug/llmusage.exe --edge ../edge --out ../browser-results
```
