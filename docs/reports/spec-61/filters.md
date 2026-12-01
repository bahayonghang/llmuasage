# #63 日期筛选与自动刷新

两端使用 [#62 合成样本](baseline.md) 的独立 SQLite 在线备份。96 个事件分布在 2026-04-01 至 04-04，共 2,201 Token。以下日期均按 UTC 解读，进程使用隔离的配置、数据与浏览器目录。

## 网页

浏览器全流程使用嵌入网页变更的 `ba20085`，点击后直接键入、键盘跨月、鼠标翻月及窄屏操作在最终代码 `e795f54` 的嵌入二进制上复验。

在基线 `2539124` 的日期框按向下键后，日历显示了 4 月 1 日，焦点仍在文本框。修正后，在 Windows 11 的 Edge 158.0.4370.45 中通过真实的 `llmusage serve` 重跑，结果如下。[浏览器记录](filters-web.json)

| 操作 | 页面或请求结果 |
| --- | --- |
| 以 1440×900 打开 4 月 1–4 日，用方向键选择 4 月 2 日，按 Enter 确认，再次打开并按 Esc | 两次关闭都回到起始日期框。应用后期间为 4 月 2–4 日，共 1,657 Token |
| 选择 codex、模型 gpt-5 后应用，开启 30 秒刷新；把起始日期改为 4 月 3 日并 Tab 至结束日期，暂不应用 | 真实定时请求仍带 4 月 2–4 日、codex、gpt-5。页面保留 531 Token、4 月 3 日草稿和结束日期框焦点 |
| 延迟 7d 核心请求，再切到 30d 并应用 4 月 1 日 | 等待时 7d 已选中，旧的 531 Token 及对应期间可读。最终显示 4 月 1 日、171 Token；放行旧请求后结果保持一致 |
| 对 4 月 1–2 日的核心请求注入一次 HTTP 503，再用 Enter 激活页面重试按钮 | 页面显示失败提示和缺值标识。恢复真实后端后，同一来源与模型显示 347 Token |
| 在 390×844 选择长名称 deepseek_harness，Tab 到应用、重置，再用 Enter 重置 | 来源名完整可见，两个提交按钮均高 44px。重置恢复 1d、全部来源及空的日期框，焦点保留在重置按钮，页面宽 390px |

日历在窄屏显示 20px 模糊、2px 焦点描边和约 45×44px 的日期按钮。实色回退使用本地表面色。鼠标点日期框后仍可直接键入；键盘打开时，初始焦点落在所选日，方向键可跨月。[窄屏日历](screens/filters-web-calendar.png) · [筛选栏和重置焦点](screens/filters-web-controls.png)

独立评审发现，鼠标悬停会让已选预设的浅色文字对比度降至 1.00:1；点击翻月后，日历也会被误作外部点击关闭。修复后在实际 Edge 中，选中且悬停的浅色预设对比度为 5.48:1，深色为 8.06:1。输入 `0099-01-01` 后用方向键打开日历，来回点击翻月能定位公元 99 年的正确月份，焦点停在相应翻月按钮；Esc 后回到日期框。

在启动上述样本的本地服务后，可以单独重跑键盘、跨月和鼠标编辑回归。该检查需要本机的 Edge 和 Python Playwright。

```powershell
uv run --isolated --with playwright --python 3.12 python docs/reports/spec-61/check-filter-keyboard.py http://127.0.0.1:37421
```

20 次预设点击的独立实测、取样次序、二进制版本与复现方式见[预设反馈 benchmark](range-performance.md)。

## Windows 桌面

原生 Tauri 调试进程通过 WebView2 加载 Vite 构建产物，按程序窗口句柄连接，窗口客户区为 1280×800。使用实际 Rust IPC 和 SQLite。键盘切换 7d、自定义后，按钮立即报告已选中；在查询结束前仍可看到前次结果所属期间。逐项编辑 4 月 2 日与 3 日后，所有来源合计 1,104 Token，选中 codex 后为 357 Token。[原生记录](filters-native.json)

将刷新设为 30 秒，再把焦点移回结束日期。只向运行副本中 4 月 2 日的一个 codex 事件及其对应桶增加 37 个输入 Token。30.07 秒后，同一期间自动更新为 394 Token，结束日期仍有焦点。退出并启动新进程后，原生偏好恢复了两项日期、codex、自定义范围和 30 秒间隔，首屏显示 394 Token。[WebView2 实际画面](screens/filters-native-refresh.png)

桌面成功路径截图和定时器取自增加重试按钮之前的同一筛选实现。桌面核心查询失败与重试另由 Shell 组件通过 IPC 边界测试。真实窗口验证涵盖上述键盘、定时刷新及进程重启。原生失败注入和安装包启动未覆盖。

## 回归

- `node scripts/ci-js.mjs` 通过 72 项，包括刷新代际、取消、失败重试及概览已应用期间和来源。
- 在 `desktop` 运行 `vitest run src/app/shell.test.tsx src/app/load-state.test.ts src/app/filters.test.ts src/app/prefs.test.ts src/styles/layout.test.ts`，5 个文件的 41 项通过。选中状态及核心查询重试在修改前有对应红测。`tsc --noEmit` 和 `npm run build` 均通过。
- 更新中英文 Dashboard 筛选指南后，`npm --prefix docs run docs:build` 构建通过。
- 对 Web 资源运行 design-atlas `slop_check.mjs --scope app --design DESIGN.md`，仍报告 2 个 Floor、12 个 House、10 个 Reflex。两个 Floor 来自趋势分段和展开按钮上已有的 `transition: all`。桌面扫描同时传入实际导入的 `src/web/assets/base.css`，Floor 和 House 为零，另有 6 处既有来源色 Reflex。扫描没有运行时日期弹层，因此另以以上真实渲染检查。
