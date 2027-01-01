<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/xserial-icon-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="resources/icons/xserial.png" />
  <img src="resources/icons/xserial.png" alt="xSerial" width="72" height="72" />
</picture>

<h1>xSerial</h1>

<p><strong>面向嵌入式开发的 Windows 原生串口工作台——集高速日志、VT100 终端、Trice 实时解码与多通道波形于一体</strong></p>

<p>Rust 2024 · GPUI · Direct3D 11 &nbsp;·&nbsp; 零 Electron 开销 &nbsp;·&nbsp; 便携单目录离线可用</p>

<p>
  <a href="https://github.com/Hush-xv/xSerial/releases"><img src="https://img.shields.io/github/v/release/Hush-xv/xSerial?include_prereleases&style=flat-square&labelColor=161b22&color=0ea5e9" alt="Release" /></a>
  <a href="https://github.com/Hush-xv/xSerial/actions/workflows/release.yml"><img src="https://img.shields.io/github/actions/workflow/status/Hush-xv/xSerial/release.yml?style=flat-square&labelColor=161b22&label=CI%20%2F%20Release" alt="CI / Release" /></a>
  <img src="https://img.shields.io/badge/Windows-x64-1f2937?style=flat-square&labelColor=161b22" alt="Windows x64" />
</p>

<p>
  <a href="https://github.com/Hush-xv/xSerial/releases"><img src="https://img.shields.io/github/downloads/Hush-xv/xSerial/total?label=Asset%20downloads&amp;color=16a34a&amp;style=flat-square&amp;labelColor=161b22" alt="发布附件累计下载次数（含校验文件）" /></a>
  <a href="https://github.com/Hush-xv/xSerial/stargazers"><img src="https://img.shields.io/github/stars/Hush-xv/xSerial?label=Stars&amp;color=eab308&amp;style=flat-square&amp;labelColor=161b22" alt="GitHub Stars" /></a>
  <a href="https://github.com/Hush-xv/xSerial/forks"><img src="https://img.shields.io/github/forks/Hush-xv/xSerial?label=Forks&amp;color=64748b&amp;style=flat-square&amp;labelColor=161b22" alt="GitHub Forks" /></a>
</p>

<p>
  <strong><a href="https://github.com/Hush-xv/xSerial/releases">下载便携版</a></strong>
  &nbsp;&nbsp;·&nbsp;&nbsp;
  <a href="#核心能力">核心能力</a>
  &nbsp;&nbsp;·&nbsp;&nbsp;
  <a href="#界面与主题">界面与主题</a>
  &nbsp;&nbsp;·&nbsp;&nbsp;
  <a href="#快速体验">快速体验</a>
  &nbsp;&nbsp;·&nbsp;&nbsp;
  <a href="#源码构建">源码构建</a>
  &nbsp;&nbsp;·&nbsp;&nbsp;
  <strong>中文</strong> / <a href="README.en.md">English</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/01-workspace-trend.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/03-serial-terminal.png" />
  <img src="docs/screenshots/01-workspace-trend.png" alt="xSerial 主工作区与三路实时趋势曲线" width="100%" />
</picture>

<sub>串口日志 / 交互式终端 · 60 秒 RX/TX 速率 · 多通道数值趋势（随 GitHub 主题自动呈现深 / 浅界面）</sub>

</div>

---

## Trice 能让单片机多打多少日志？

固件只发送日志 ID 和参数，xSerial 用匹配的 `til.json` 字典在电脑上还原文本。配合 `li.json` 可以定位源码，还能直接选取数值参数绘图，从异常峰值回到原始日志。

**STM32H750 在 921600 波特率下，每秒从 3,399 条提升到 5,960 条，增加 75.3%。** 同一轮测试中，115200 和 3000000 波特率分别提升 77.6% 和 70.3%。

| 打印内容 | 每次平均周期，my_printf → Trice | MCU 周期节省 |
|---|---:|---: |
| 计时值 tick | 7,270 → 2,923 | 59.7% |
| 电压、电流 | 9,950 → 3,509 | 64.7% |
| 温度、电压、电流 | 13,725 → 3,949 | 71.2% |

以上数据来自本项目当时的 STM32H750 移植版本，主频 480 MHz，8N1，每种内容测 10,000 次。封帧和缓冲配置会影响结果，详见[移植测试记录](docs/trice-performance.md)。电脑端 Rust 解码器另测 COBS 约 **159 万条/秒**，仅计内存解码，不含串口与界面。

**没有开发板也能试** · 解压后在程序目录运行 `.\xserial.exe --virtual-pair --trice-demo`。

[演示和样例](docs/demo.md) · [实测数据与复测方法](docs/trice-performance.md) · [参与贡献](CONTRIBUTING.md) · [开发指南](docs/development.md)

## 核心能力

- **高吞吐日志与精准定位**：Windows `OVERLAPPED` 原生异步串口与热插拔监听，UTF-8 / GBK / HEX 零分配高亮；内置 `F2` 书签、概览标记轨、TX→RX 响应耗时与调试布局预设。
- **纯 Rust Trice v2.0.0 实时解码**：无需外挂 Go 进程，自动识别 `COBS / TCOBSv1 / NONE` 封帧，支持配置 XTEA 解密；支持字典热更新、IDE 源码直跳、异常预录抓拍与双 `.xlog` 离线对比。
- **十万级实时波形与 FFT 分析**：最多 8 路并行与极值保留降采样，支持设备侧时钟轴、数值预触发录波、无损衍生滤波通道、A/B 双游标工程指标（Vpp / RMS / 占空比）及后台 Radix-2 FFT。
- **交互式终端、烧录与多会话联调**：VT100 / xterm 真彩与 4 套嵌入式 Shell 预设、可取消硬件 `Break`、多行粘贴防误触、XMODEM / YMODEM 固件传输及 TCP / UDP 桥接时间轴对比。

<details>
<summary>查看完整功能与底层技术规格</summary>

| 模块 | 详细能力 |
|---|---|
| **串口日志与浏览** | Windows 原生 `OVERLAPPED` 异步串口、热插拔通知、突发小包聚合与边沿唤醒、空闲/定长/帧头帧尾分帧、多条件过滤视图、3 段阻尼弹簧滚轮与低频柔滑跟底、10 px 磁吸滚动条概览标记轨、日志最小高度保护、清空二次确认、分卷自动录制与多窗口配置冲突合并 |
| **交互式串口终端** | VT100 / xterm-256color / ITU T.416 真彩、DEC 线框字符集、备用屏、xterm SGR 鼠标上报（`Shift` 强制本地选字）、Win32 硬件 `Break`、多行粘贴确认与行延时、10,000 行回滚查找（`Ctrl+Shift+F`）与 `.txt` 导出、SecureCRT 选即复制/右键粘贴、快捷指令栏（复用常用位 `01–07`） |
| **Trice 实时解码** | 纯 Rust `trice-protocol` 引擎（与官方 `trice v2.0.0` 对照验证）、自动封帧识别、XTEA 解密、手动或 CI 脚本自动注册字典（`xserial-trice` CLI）、热更新冲突保护、IDE 源码行跳转、触发前后窗口抓拍、离线 `.xlog` 复盘与双文件对比 |
| **波形与信号分析** | 趋势图与 Trice 双波形统一交互及日志反向联动、极值保留降采样、多线程抗锯齿光栅化（`BandPool`）与两阶段 GPU 纹理缓存、设备侧硬件时钟轴、数值预触发（阈值/回差/斜率）、无损衍生数学与中值/EMA 滤波、区间指标（Vpp / AC RMS / P5–P99 分位数 / 过零频率与占空比 / 阶跃超调）及后台按需 FFT 频谱卡片 |
| **协议、传输与联调** | XMODEM-128 / XMODEM-1K / YMODEM / 原始流固件传输、128 条持久指令库（JSON 导入/导出）、自动应答与智能序列、二进制协议模板（COBS/SLIP 脱帧、LUT 校验与线性零偏校准）、TCP/UDP 非阻塞背压收发、受限串口桥接与多会话时间轴对比 |

</details>

---

## 界面与主题

<p align="center">
  <img src="docs/screenshots/05-prism-themes.png" alt="四套 Prism 主题全览" width="100%" />
  <br />
  <sub>内置经典浅/深色与 4 套 Prism 主题（琉璃浅 · 暖白 · 黑曜深 · 暖碳深），光影、磨砂与伙伴互动均可按需开关</sub>
</p>

<p align="center">
  <img src="docs/screenshots/02-trice-decode.png" alt="Trice 实时解码界面" width="100%" />
  <br />
  <sub><strong>Trice v2.0.0 原生实时解码</strong> · 自动封帧识别、等级/源文件筛选、源码直跳与预录抓拍</sub>
</p>

<details>
<summary>查看设置中心与主题实时预览</summary>

<p align="center">
  <img src="docs/screenshots/04-settings-themes.png" alt="设置中心与主题预览" width="100%" />
  <br />
  <sub>可视化设置中心 · 浅/深色分组主题预览、80%–150% 缩放、在线更新检查与全局快捷键定制</sub>
</p>

</details>

---

## 快速体验

按 **Ctrl+O**、拖入文件或将路径作为启动参数，直接在主日志区打开 **LOG、TXT、CSV、TRP、XLOG**。回放不写入串口日志，也不发送文件内容。

- **切换** 回放时保留原串口会话和草稿，暂停使用发送区。点「返回实时」恢复原会话，再点文件夹旁的播放图标继续查看。**Ctrl+W** 关闭文件。当前会话有定时、文件或自动化发送任务时，请先停止任务再进入回放。
- **选择** 单击选行，拖动可选部分正文或跨行选择。**Ctrl+C** 复制所选正文，未拖选时复制当前行正文。**Ctrl+Shift+C** 按可见列顺序复制完整行。**Ctrl+A** 全选当前筛选结果。

- **播放** 支持 0.1× 到 100×、循环和逐条定位。日志区聚焦时，空格播放或暂停，左右键逐条查看。拖动时间轴会暂停并定位。启用“跳空闲”会将大于 2 秒的间隙压缩到 2 秒再应用倍速，时间轴仍使用源时间。
- **曲线** 在日志正文中拖选字段或数值（支持十六进制），右键选「添加到曲线」。单击一行后右键可选择该行字段或全部添加。实时和文件共用「数值趋势」，文件独立保存通道和视口。单击曲线定位采样行，专注模式下双击返回原文。支持通道分组、缩放、区间测量与 A/B 游标。波形聚焦后方向键逐点移动，Enter 定位，Home 查看全程，End 恢复跟随。筛选保留文件时间轴。波形默认使用完整日志，选择「跟随筛选」后才会按可见记录重建曲线。重建成功时同步更新列表和曲线，取消或失败时保留上次生效的结果。导出范围不会随播放头移动。
- **波形 CSV** 同名通道按收发方向和单位区分，导出保留原始通道名。按源行号或相对时间定位时，优先选取当前通道的可见记录，其次选取同一源行或时刻的首条可见记录。
- 文本支持 UTF-8 和 GBK。可识别日期加时分秒、纯时分秒、毫秒以及 RX / TX / SYS。系统行保留原始时间，不推进播放时钟。无有效时间差时标明模拟节奏，每行 100 ms。文本上限 64 MiB、50 万行，单行解码后最多 256 KiB。
- CSV 支持 xSerial 原始串口记录以及带 time、time_ms 或 timestamp 列的 UTF-8 文本和数值表。数字时间按毫秒解释，每行一条记录。单行文本最多提取 64 个键值对，文件最多索引 1024 个字段，预索引超过 200 万个采样点时按需重读所选字段。文件曲线使用独立的 256 MiB 分块预算，空间不足会提示，不能只展示部分历史。


- **实机即用（双击启动）**：前往 [GitHub Releases](https://github.com/Hush-xv/xSerial/releases) 下载 `xSerial-*-win-x64.zip`（附 `SHA256SUMS.txt`），解压到任意可写目录后双击 `xserial.exe` 即可连接真实串口，无需安装运行库或命令行。
- **无硬件体验（命令行 `--virtual-pair`）**：没有真实串口板卡时，可在程序目录打开终端，运行下列任一命令体验内置虚拟对连与演示样例：

> [!TIP]
> `--virtual-pair` 会在内存建立 `VIRT1 <-> VIRT2` 虚拟对连，不访问任何物理 COM 口。

```powershell
# 双虚拟串口对连（可直接互发文本 / HEX 与体验交互式终端）
.\xserial.exe --virtual-pair

# 虚拟对连 + 三路实时数值趋势曲线演示（电压 / 电流 / 温度）
.\xserial.exe --virtual-pair --trend-demo

# 内置 Trice 实时解码样例（自动识别 TCOBSv1-d16 封帧并展示多等级日志）
.\xserial.exe --virtual-pair --trice-demo
```

<details>
<summary>实机调试工作流（终端预设 / Trice 字典注册 / 波形与 FFT）</summary>

#### 1. 调试嵌入式 Shell / U-Boot / Linux 终端
1. 在左侧栏选择串口并核对波特率与 `8N1`，点击 **打开串口**，在顶部模式栏切换到 **终端**。
2. 点击底栏 **终端选项 ▾**，按目标板一键套用预设：
   - **Linux / U-Boot**：无回显 · `\r` · `DEL 0x7F`
   - **RT-Thread / FreeRTOS CLI**：LF→CRLF · `\r\n` · `BS 0x08`
   - **AT 模组**：本地回显 · `\r\n` · `BS 0x08`
   - **裸机 UART**：本地回显 · LF→CRLF · `\r\n` · `DEL 0x7F`
3. 高频操作留在底栏一键直达：`Ctrl+C` 中断、`Break`（250 ms 硬件中断）、`同步尺寸`（`stty`）、`快捷` 指令条与 `传文件`（XMODEM / YMODEM）。

#### 2. 接入 Trice 工程字典
- **手动接入**：右侧 **Trice 设置 → 字典管理 → 添加工程**，选择 `til.json`（可选配 `li.json` 与源码根目录），开启自动加载与更新监听。
- **编译后自动注册（IDE / CI Post-Build）**：

```bat
set "PROJECT_NAME=DemoBoard"
xserial-trice.exe register --til "C:\work\DemoBoard\Tools\trice\til.json"
```

#### 3. 实时波形、衍生通道与 FFT 分析
- **文本 / 二进制串口**：打开 **通信监视器 → 日志观察 → + 数值**，配置正则或二进制协议（支持 COBS/SLIP 脱帧、线性零偏校准、设备时钟轴与预触发录波），并按需叠加功率/差分/中值滤波衍生通道。
- **Trice 日志**：单击任意含数值参数的记录，点击 **添加到波形**，支持滚轮缩放、拖拽平移、`F11` 专注模式、`A/B` 双游标工程指标与冻结区间后台 FFT 频谱。

</details>

<details>
<summary>快捷键速查表（全局 / 日志 / 终端）</summary>

| 场景 | 快捷键 | 功能 |
|---|---|---|
| **全局** | `Ctrl+,` | 打开设置中心（主题、Prism 光影、缩放、更新检查、快捷键） |
| **全局** | `Ctrl+/` | 打开应用内快捷键速查面板 |
| **全局** | `F11` / `Esc` | 波形专注模式切换 / 关闭浮层与查找条 |
| **日志** | `Ctrl+F` / `Ctrl+L` | 查找日志 / 清空日志（有数据时原地 3 秒二次确认防误触） |
| **日志** | `F2` / `Shift+F2` | 跳转下一条 / 上一条行书签 |
| **日志** | `Home` / `PageUp` / `PageDown` | 主日志区丝滑翻页与定位 |
| **终端** | `Ctrl+C` | 立即发送 `0x03` 中断信号（同时中止待粘贴队列） |
| **终端** | `Ctrl+Shift+C` / `V` | 复制选区 / 粘贴（≥ 3 行自动弹多行粘贴确认） |
| **终端** | `Ctrl+Shift+F` | 打开 10,000 行回滚历史内联查找条（`Enter` / `Shift+Enter` 跳转） |
| **终端** | `Ctrl+Shift+R` | 复位 VT100 终端状态机（解除乱码/反色/备用屏卡死） |
| **终端** | `Shift+PageUp` / `PageDown` / `End` | 翻阅终端回滚历史 / 一键跳回最新输出 |
| **终端** | `Shift+右键` / `Shift+拖拽` | 呼出终端右键菜单 / 在鼠标上报模式下强制本地选字 |

</details>

---

## 源码构建

需要 **Windows 10 / 11 x64**、**Rust（edition 2024，`rust-version = 1.100`）**、**Visual Studio 2022 C++ Build Tools & Windows SDK**（离线打包需 Python 3.11+）。

```powershell
# 编译 Release 主程序与 Trice CLI 工具
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo build --locked --offline --release -p xserial-lab --bin xserial --bin xserial-trice

# 运行全工作区单元测试与协议回归测试
cargo test --locked --offline --release --workspace
```

<details>
<summary>仓库目录结构与离线打包说明</summary>

```text
xSerial/
├── crates/
│   ├── serial-core/         # 无 UI 核心层：串口文档缓冲、数值/DSP/FFT 引擎、VT100/xterm 终端
│   ├── serial-app/          # Windows OVERLAPPED 异步串口、TCP/UDP 传输、热插拔与后台观察器
│   ├── trice-protocol/      # 纯 Rust Trice v2.0.0 TREX 解码器、COBS/TCOBSv1、XTEA 与字典解析
│   ├── prism/               # Prism 光学材质、壁纸调度与伙伴动画核心
│   ├── argus-gpui-kit/      # 桌面通用交互组件库
│   └── argus-gpui-logic/    # 无 UI 通用波形、表列布局、选区与搜索逻辑
├── src-gpui/                # GPUI 桌面宿主（日志、终端、Trice、示波器、XMODEM/YMODEM、自动化）
├── resources/               # 应用图标与 Prism 媒体素材
├── packaging/               # Windows x64 离线打包脚本、预设与第三方开源许可清单
├── .github/workflows/       # GitHub Actions Windows x64 自动测试与打包发布工作流
└── docs/                    # 专题指南、界面截图与历史更新日志
```

编译产物位于 `target\release\xserial.exe` 与 `target\release\xserial-trice.exe`。如需生成离线完整分发包（含 `xSerial-Full-win-x64.zip`、`xSerial-Source.zip` 与 `SHA256SUMS.txt`），请参阅 [packaging/BUILD.txt](packaging/BUILD.txt) 并执行 `python -I -B packaging/build.py`。

</details>

---

## 更多文档

- [离线构建与打包说明](packaging/BUILD.txt) — 离线分发包构建与校验流程
- [版本更新日志](docs/CHANGELOG.md) — 各版本发布说明与架构演进记录

---

## 许可与致谢

xSerial 尚未为自研部分另行授予许可。第三方代码、移植和修改部分及资源保留各自适用的许可、署名和声明。本说明不限制这些许可已授予的权利。

- 桌面框架与界面组件基于 **GPUI** 与 **Argus**（AGPL-3.0 / Apache-2.0，详见 `packaging/licenses/vendor/` 与 `packaging/licenses/crates/`）。
- Prism 光学、壁纸与伙伴交互适配自 **Obsidian Prism**（© 2026 RMvdesi）与 **Codex Prism**（XiGuaOhh，GPL-3.0，详见 `packaging/licenses/Codex-Prism/`）。
- Trice 协议兼容规范与随附官方工具来自 **rokath/trice v2.0.0**（MIT，详见 `packaging/licenses/Trice/` 与 `crates/trice-protocol/TRICE-LICENSE.md`）。
- 完整 Rust 依赖许可清单见 `packaging/licenses/Rust-dependencies.txt`。本项目独立开发，与上述上游项目作者无隶属关系。
