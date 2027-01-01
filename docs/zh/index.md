---
layout: home

hero:
  name: "llmusage"
  text: "本地优先的 AI CLI 用量分析"
  tagline: "用本地记录、SQLite 和 Rust 追踪 Codex、Claude、OpenCode、Antigravity、Kimi Code、Pi 与 Grok Build，全程不上传。"
  actions:
    - theme: brand
      text: 从指南开始
      link: /zh/guide/getting-started
    - theme: alt
      text: 查看 Dashboard 文档
      link: /zh/dashboard/
    - theme: alt
      text: English Docs
      link: /

features:
  - title: 全本地数据链路
    details: sync 只被动读取本地产物；不安装 hook/plugin，也没有登录、同步服务或远端用量 API。SSH 远端导入是你已有主机之间的直连拉取，只传输规范化字段。
  - title: SQLite 单一真源
    details: cursor、usage event、30 分钟 bucket、行为事实、source-file 诊断和 run log 都放在本地数据库里。
  - title: 五种界面共用一套查询
    details: 命令行报表、llmusage dash、llmusage serve、Windows GPUI 应用和离线 HTML 导出共用 Rust 查询层。
---

## 按任务选择入口

| 任务 | 入口 |
| --- | --- |
| 安装并初始化本地数据库 | [安装与初始化](./guide/install-and-init) |
| 导入本地用量 | [第一次同步](./guide/first-sync) |
| 查看 token 与成本报表 | [第一次报表](./guide/first-report) |
| 查看 Codex 专属调用明细 | [Codex Tracer](./guide/codex-tracer) |
| 使用浏览器 Dashboard | [Dashboard](./dashboard/) |
| 运行 Windows 桌面应用 | [安装与回退](./guide/install-and-init#windows-桌面应用) · [桌面看板](./dashboard/#桌面应用) |
| 导出静态报告 | [导出 HTML](./guide/export-html) |
| 检查破坏性边界 | [安全说明](./safety/) |
| 查精确参数 | [CLI 参考](./reference/cli) |

## Dashboard 预览

`llmusage serve` 默认在 `127.0.0.1` 启动浏览器 Dashboard；使用 `--public` 才会显式开启远程监听。

![llmusage 本地 Web Dashboard 概览](/screenshots/web-dashboard-overview.png)

<small>本地看板显示 2026 年 4 月 1 至 4 日（UTC）的 96 次合成请求，共 2,201 Token。</small>

## 当前产品表面

- 版本：`2.3.0`。
- 来源：被动读取 Codex、Claude Code、OpenCode、Kimi Code（`kimi_code`）、Pi（`pi`）、Oh My Pi（`omp`）、Cindy（`cindy`）、Grok Build（`grok`）、ZCode（`zcode`）、Antigravity CLI（`antigravity`）和 DeepSeek Harness（`deepseek_harness`）。
- 报表命令：`daily`、`monthly`、`session`、`blocks`、`statusline`。
- 本地界面命令：`dash`、`serve`、`export html`。
- 安全/运维命令：`status`、`diagnostics`、`doctor`、`uninstall`。

## 开发命令

```powershell
just install
npm ci --prefix docs
just build
just docs
just ci
```
