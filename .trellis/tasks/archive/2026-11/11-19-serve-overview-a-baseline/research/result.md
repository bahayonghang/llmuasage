# A · 基线结果

2026-11-19，Windows，源版本 `9b87c39`，`cargo build --locked --all-features` 的 dev profile，SHA-256 `e06c211be81389f432fc77dc3461f091d12933576fe2c352866931de78f05d78`。SQLite online backup 从只读连接生成，冻结原件的 SHA-256 为 `0975b20ba374d4f0d69d1dc44d611e84f8f71ce349ff7a6b71786bfa6fe877cc`。包含 47,272 个事件、42,553 个 turn、41,890 个 tool call、1,015 个半小时桶。每轮 serve 使用从该原件另复制的独立 home；未触发同步。服务启动本身可在副本写入运行记录。

## 可见旧行为

对照用户提供的原图和 [1d 首屏](before/overview-1d.png)、[1d 下方](before/overview-1d-lower.png)。实际有 12 个同式来源徽标，1d 命中 0 项，右侧为「正常、9 / 12、成功」，下方分别说明无汇总、分时、会话和 Token。切为 [7d](before/overview-7d.png) 与 [all](before/overview-all.png) 后都渲染了 6 个摘要卡、168 个分时格、10 行会话。截图只留页面本身与汇总，隐藏会话标题和副标题。[1d DOM](before/state-1d.json) · [7d DOM](before/state-7d.json) · [all DOM](before/state-all.json)

## 前测

所有 GET 都成功返回 HTTP 200。单端点在每个范围预热一次，再通过 loopback 串行读取完整未压缩 body 五次。所有 33 组的中位数、nearest-rank p95、字节、HTTP 状态、support 和原始样本见 [HTTP JSON](before/http.json)。无 support 字段时记录 null。1d 行为无匹配返回 no_data，compare 为 insufficient_models。

Chrome 157.0.8103.79 headless，1280×800 CSS 像素，dark、zh-CN、America/New_York。每批从新的 30d 页面进入，初始加载结束后依次点击 1d、7d、all。共五批，避免客户端同键缓存使计时缺少实际请求。与仓库范围基准相同，起点是调用实际范围按钮的 click，反馈为 aria-pressed 改变。以 8 ms 轮询读取本代完成渲染的 settledSections：汇总、分时、会话、Token 构成及可见日历全部就绪时为首页就绪；当前代 complete 且 secondaryRefreshing 清除为全部完成。网络时间取 Resource Timing。DOM 就绪不代表前台像素呈现。每项为中位 / p95，单位 ms。每次的全部请求发出、收完和解压字节见 [浏览器 JSON](before/browser.json)。

| 范围 | 点击反馈 | 核心收完 | 汇总发出 | 汇总收完 | 首页就绪 | 全部完成 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1d | 5.4 / 6.1 | 14.9 / 16.1 | 46.2 / 53.5 | 56.4 / 66.7 | 83.4 / 88.9 | 84.5 / 92.1 |
| 7d | 1.1 / 1.4 | 28 / 32.1 | 146.3 / 152.7 | 163.1 / 166.9 | 212.9 / 220.7 | 212.9 / 220.7 |
| all | 3.7 / 4.6 | 48.4 / 49.6 | 1222.4 / 1280.3 | 1525.4 / 1566.1 | 1892.8 / 1909.4 | 1892.8 / 1909.4 |

全部 15 轮中 activity 与 tools 抢先占据二级并发位；所有 1d 都请求隐藏日历。每个范围的 11 个 GET 完成。all 直接 GET 的 interactive、home、activity、tools 分别为 63.05、281.82、574.74、1298.36 ms 中位。

## 固定反例与复测

[合成夹具](fixture.py) 含仅远端导入的 Pi、旧 Claude、零 Token 的 Codex、秒整点、带毫秒的 Z 与等价零偏移表示、春季 23 小时与秋季 25 小时、跨日期及半开放范围。另有空库和为文件系统探测准备的测试用户目录，只有 OpenCode 的空数据根，未写入任何安装或同步历史。对真正的业务库，纽约 11 月 13–19 日的精确 UTC 边界计数为 2945，旧 compact API 为 2944。对合成数据，当地午夜后 329 ms 在当天漏收，前一天误收，开放端点同样出错；独立时区转换得到春季 5 次、62 Token，旧 API 为 3 次、162 Token。秋季的事件数相同，但旧 API 的 Token 30，正确值 15。[8 个实际对照](before/fixture.json)

临时工作目录为 `%TEMP%/llmusage-overview-20261119-A`。其中 `sample/llmusage.db` 是冻结原件；`baseline.exe` 是旧二进制；`fixture` 是合成业务库；`empty` 是空业务库；`user` 是合成来源探测根。向 fixture 进程注入 `OPENCODE_HOME=<user>/.opencode` 可构造仅目录证据。对其他本机来源的隔离需按 B 的探测入口配置测试进程。真实服务应使用新复制的运行 home，每轮在仓库根目录执行以下指令，端口和输出目录替换为该轮的值。

```powershell
cargo build --locked --all-features
.\target\debug\llmusage.exe serve --no-open --home <run-home> --port <port>
python <A-research>/measure-http.py <base-url> <output>/http.json
node <A-research>/measure-browser.mjs <base-url> <output> 5
python <A-research>/fixture.py --check <fixture-base-url> --output <output>/fixture.json
```

固定夹具支持用启动过的空服务库重建：`python <A-research>/fixture.py --seed <empty-fixture-db>`。端口和配置应彼此隔离。截图与浏览器计时最终均取项目基准使用的独立后台 Chrome。Ego Browser 能完成点击，但两次截图超时且测得的 CSS 视口有偏差，其试跑未计入对照数据。A 的三项临时服务与浏览器已停止；冻结原件和合成夹具留给父任务验收后清理。
