# 本地 Web 总览验收

Windows 11 上用 Edge 158.0.4370.45 打开从源码编译的 `llmusage serve --no-open`，使用隔离的运行目录和合成 SQLite 库。逐条事件标注提供规范会话归属，独立 SQL 计算下表中的期望值。对每组条件读取一次摘要，再分别按 Token、记录数和估算费用请求分布。将每个桶的实际成员、每个命名排行及剩余项与 SQL 对账，并在浏览器读取页面上的数字。

| 选择 | 记录 | 规范会话 | Token | 已定价记录 | 已知费用（USD） |
| --- | ---: | ---: | ---: | ---: | ---: |
| 全部 | 96 | 63 | 3,028 | 3 | 0.375 |
| Codex | 91 | 59 | 3,016 | 1 | 0.125 |
| ties 模型、本地主机、north 项目 | 79 | 55 | 2,860 | 0 | — |
| sonnet，已定价的零消耗 | 1 | 1 | 0 | 1 | 0.00 |
| OMP 来源报告的费用 | 1 | 1 | 9 | 1 | 0.25 |
| 无匹配模型 | 0 | 0 | 0 | 0 | — |
| 冻结的连续 24 小时 | 91 | 63 | 2,887 | 2 | 0.25 |
| 纽约回拨日 | 92 | 63 | 3,014 | 3 | 0.375 |
| 利马自然日与滚动窗口交集内的 Codex 样本 | 1 | 1 | 130 | 1 | 0.125 |

全部记录在纽约时区覆盖 3 个自然日。输入 2,945、缓存读 42、缓存写 6、输出 34。展开明细可见推理诊断 10、未分类 2、异常超额 1。利马的单条记录显示 60 非缓存输入、40 缓存读、30 输出和 40% 缓存读取占比，已含在输出中的 10 个推理 Token 没有重复计入总量。[单条 Codex 样本](codex-130.png)

## 网页操作

- 1440×900 英文浅色下，范围、总量及趋势均在首屏。趋势与排行左右并列。390×844 中文深色下，向下滚动可见上下排列的趋势及排行，页面没有横向溢出。[宽屏首屏（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-69/72-web/overview-1440.png) · [窄屏统计区（归档）](https://github.com/bahayonghang/llmuasage/blob/d98e96b5065c77144d344f44d0e3caf198a0cb16/docs/reports/spec-69/72-web/overview-390.png)
- 聚焦 Codex 来源并按 Enter，总数从 3,028 变为 3,016。聚焦清除按钮并按 Enter，总数恢复为 3,028。
- 暂缓分布 HTTP 响应时，总数已显示 3,028。令分布返回 503，摘要继续可读，点击该面板的重试按钮后趋势恢复。另从全部来源改选 Codex，让摘要接口返回 503，旧总数与排行都已收起，重试后显示 3,016。选择没有记录的今天时可读到最近一条匹配记录，点击查看全部时间仍保留 Codex 筛选。独立公开服务忽略私有项目选择，仍显示 3,028。公开分布路由返回 404。[请求、读数与导出结果](observations.json)
- 全部、UTC、英文条件下，从总览和记录两处实际下载的 CSV 逐字节一致。与改版前的 955 字节文件相比，仅汇总区的会话数由 66 更正为 63。两端均保留单一 UTF-8 BOM、CRLF、字段顺序、引号及公式防护。Windows 原生端读数另见[原生记录](../72-native.json)。

## 复现

从已有 23,040 条事件的基准库执行以下命令，`NEW/edge` 须为尚未创建的目录。Python 环境需提供 IANA 时区数据库。第二条命令只读取夹具，输出的 JSON 含九组 HTTP 参数、逐项期望、分桶和有序事件键。脚本位于本报告同目录的 `accounting-oracle.py`。

```powershell
python tests/fixtures/spec-69-accounting.py RANGE/llmusage.db NEW/edge
python docs/reports/spec-69/72-web/accounting-oracle.py NEW/edge NEW/views-oracle.json
```

将夹具复制到隔离用户目录后，用每组参数请求 `/api/dashboard?scope=statistics` 与 `/api/statistics/distribution`。另在 23,040 条代表性数据上执行 `node scripts/benchmark-dashboard-range.mjs --url http://127.0.0.1:PORT --as-of 2026-12-03T12:00:00Z --iterations 1`，核对网页实际显示 61,728、264,160、528,240、8,848、8,896 Token。快速连点最后显示全部的 528,240。本次单轮验证用于确认基准测量了可见数字，计时预算在整体验收中单独取样。
