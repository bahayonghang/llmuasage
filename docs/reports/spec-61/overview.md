# Sky 概览与导航（#62）

两端均从[改前用量库的一致副本](./baseline.md)读取 2026-04-01 至 2026-04-04（UTC）。网页把精确的 **2,201 Token** 和期间移到筛选前，390px 首屏可完整读到数值；原有紧凑卡片仍显示 2.2K。桌面主概览保留 2,201 和 $0.01，并在另一组汇总卡标明按事件记录得出的 $0.00。固定样本的来源和各自用量与基线一致。

| 画面 | 浅色 | 深色 | 窄屏 |
| --- | --- | --- | --- |
| 网页 | [1440×900，中文](./screens/web-after-1440-light-zh.png) | [1440×900，英文（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-61/screens/web-after-1440-dark-en.png) | [390×844](./screens/web-after-390-dark-en.png) · [720×900（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-61/screens/web-after-720-dark-en.png) |
| Windows 原生窗口 | [1280×800，英文（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-61/screens/native-after-light.png) | [1280×800，中文（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-61/screens/native-after-dark.png) | [720×800](./screens/native-after-narrow.png) · [Windows 窗框](./screens/native-after-frame.png) |

## 主题和对比度

Vite 将网页嵌入的本地 CSS 同时打入桌面包。主题测试分别加载网页 shell 引用的样式和桌面入口样式，在深浅两组中读取正文、次要文字、输入/输出色以及主按钮的填充与文字。两端使用的同色值和按钮文字配对来自 父票附录中的 `DESIGN.md`。

用渲染截图取文字位置下方的实际底色，以线性化的 sRGB 相对亮度计算 WCAG 比值。键盘焦点使用可见描边像素及其外侧相邻像素。表中各列为本次首屏对应采样点的最低值。

| 入口 | 标题 | 时间范围 | 读数 | 单位／辅助说明 | 主按钮文字 | 焦点 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 网页浅色 | 12.57 | 5.14 | 12.21 | 4.98 | 5.48 | 5.16 |
| 网页深色 | 13.30 | 7.07 | 11.08 | 5.87 | 8.06 | 8.36 |
| 桌面浅色 | 12.57 | 5.10 | 11.71 | 4.76 | 5.48 | 5.17 |
| 桌面深色 | 13.33 | 7.09 | 12.05 | 6.38 | 8.06 | 8.46 |

网页日期控件边界对外侧背景的比值为 3.13（浅色）和 3.32（深色）。网页视口 DPR 1，Windows WebView2 以 DPR 1.25、100% 页面缩放实测。

## Windows 启动与恢复

移除无参数插件的空配置后，通过 `cargo build --locked --manifest-path desktop/src-tauri/Cargo.toml` 构建，启动时使用标准配置。真实窗口调用 `runtime_info` 返回隔离根 `D:/Temp/llmusage-s61-0c67ae67/native-revision` 下的 SQLite 文件。全新配置默认深色中文，用键盘切换主题和语言后，在新进程中恢复浅色、英文、自定义日期以及相同读数。截图使用原生开发宿主和目标版本的 Vite 构建，启动、偏好及用量查询走实际 IPC。

## 窄屏导航

网页最初在英文切回中文后保留了键盘焦点，但横向菜单没跟随较宽的标签滚动；390px 和 720px 视口中仅剩约 6px 按钮可见。修复后，在两个宽度分别从中、英文开始按 Tab 切主题、切语言并返回概览。44px 按钮全部可见：切成中文后按钮横坐标分别为 346–390 和 676–720，整个文档横向滚动量为零。原生 720px 窗口用 Tab、Enter 进入趋势；导航项为 44px，活动锚点为 `#trends`，文档的 clientWidth 和 scrollWidth 同为 705px。

## 回归路径

- 网页运行 `node scripts/ci-js.mjs`，72 项通过。新增回归覆盖取得当前汇总后的精确 Token 和期间。
- 桌面运行主题、布局、Shell 及偏好回归，33 项通过。分别临时更动一个客户端的颜色，两次均使相应的颜色配对断言失败。TypeScript 检查通过。
- Rust 执行网页库测试，113 项通过、1 项按原标记忽略。桌面原生 `ac8` 配置回归通过。配置修复后使用正常构建取得 Windows 画面。
- 涉及表格、日志、额度、实际 CSV 和离线托管的联合路径由后续工单记录。

## 独立评审后的复验

Standards 评审发现了浅色取消按钮的文字对比度、窄屏点击区域与状态行字体问题。对取消操作注入运行中的作业响应，在实际浏览器渲染中，文字对比度从 2.43:1 提升到浅色 7.20:1、深色 9.51:1。状态说明改用系统无衬线字体和等宽数字。Windows 720px 下测量的 34 个导航、筛选和顶栏控件均达到 44×44px；较宽视口保留紧凑排版。

Spec 评审发现失败后残留旧数字、公开模式日期不实、快照未交代期间，以及导航指示不随滚动更新。实际 Edge 先读到 2,201，切换到 Codex 后为该次核心请求注入 HTTP 503，首屏读数变为「—」并说明失败，重试真实接口后显示 702。真实公开接口忽略 `2026-02-31`，页面正确显示仅有截至日期；导出的原生快照显示「快照内全部记录」，存在可用起止字段时沿用所给范围。以上改变保留了原有公开 JSON 与导出格式。[注入 HTTP 503 后的网页](./screens/web-after-injected-load-failure.png)

Windows 1280×800 和 720×800 均用滚轮、指针及键盘检查了当前位置。在「趋势 → 手动滚回概览 → 按 Enter 再次选择趋势」路径上，片段地址保持相同，导航仍正确标记趋势；继续滚动时标记跟随可见章节，焦点保持在原控件。共 15 个原生导航检查点通过。

`design-atlas` 扫描网页源时记录到 3 处 Floor（日期预设高光、分段按钮和展开按钮的过渡），以及 12 处 House、10 处 Reflex。它们位于筛选、统计和运行状态等后续切片，联合验收按最终资产复查。扫描桌面源须同时传入 `src/web/assets/base.css`，其中包含桌面实际打包的 `:focus-visible`。该扫描的 Floor 和 House 均为 0，另有 6 处来源配色相关的 Reflex。实际描边采样见上表。

网页 390px 和 720px 另测 23 个导航、筛选和操作控件，均达到 44×44px；宽屏自动刷新按钮保留 32px 高度。
