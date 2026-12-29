<div align="center">

<img src="resources/icons/xserial.png" alt="xSerial Logo" width="84" height="84" />

# xSerial

**面向嵌入式开发者的 Windows 高性能串口调试工作台、交互式终端与 Trice 实时分析工具**

基于 **Rust 2024 · GPUI · Direct3D 11** 构建 · 零 Electron 开销 · 原生异步串口 · 离线可用

[![Platform](https://img.shields.io/badge/Platform-Windows%20x64-0078D6?style=flat-square)](#环境与构建)
[![Language](https://img.shields.io/badge/Rust-2024%20Edition-DEA584?style=flat-square)](#环境与构建)
[![Renderer](https://img.shields.io/badge/UI-GPUI%20%2B%20D3D11-2D7D9A?style=flat-square)](#界面展示)
[![Tests](https://img.shields.io/badge/Workspace%20Tests-339%20Passing-2EA043?style=flat-square)](#环境与构建)

[核心特性](#核心特性) · [界面展示](#界面展示) · [快速上手与演示](#快速上手与演示) · [快捷键速查](#快捷键速查) · [源码构建](#环境与构建) · [开源致谢](#许可与致谢)

</div>

---

## 简介

**xSerial** 是一款为单片机、RTOS 与嵌入式 Linux 调试打造的一体化串口上位机。它把**高吞吐串口日志监控**、**SecureCRT 风格 VT100/xterm 交互式终端**、**原生 Rust Trice v2.0.0 解码**、**十万级采样点实时示波器/趋势图**、**XMODEM/YMODEM 固件传输**与**多会话联调自动化**整合在同一个轻量原生桌面工作台中。

---

## 界面展示

### 1. 主工作区：实时日志、多通道趋势图与速率监视（暖碳深 · Warm Carbon）
支持虚拟对连与真实串口多标签会话、零分配语法高亮、60 秒 RX/TX 实时速率曲线与多通道同步数值趋势观测。

![xSerial 主工作区与三路实时趋势曲线（暖碳深）](docs/screenshots/01-workspace-trend.png)

### 2. Trice v2.0.0 原生实时解码与工程字典管理（黑曜深 · Obsidian Dark）
无需外挂 Go 进程，内置纯 Rust TREX 解码器，自动识别 `COBS` / `TCOBSv1` / `NONE` 封帧，支持等级筛选、源文件过滤、一键跳转源码行与异常触发预录抓拍。

![xSerial Trice 实时解码界面（黑曜深）](docs/screenshots/02-trice-decode.png)

### 3. SecureCRT 风格 VT100 / xterm 交互式串口终端（暖白 · Warm Alabaster）
专为 `RT-Thread FinSH`、`Zephyr Shell`、`U-Boot`、`BusyBox` 与 `Linux vim / top / menuconfig` 打造：支持真彩、DEC 线框、Windows 原生中文输入法、硬件 UART Break、快捷指令栏与 4 套嵌入式一键预设。

![xSerial SecureCRT 风格串口终端（暖白）](docs/screenshots/03-serial-terminal.png)

### 4. 四套 Prism 主题全览（琉璃浅 · 暖白 · 黑曜深 · 暖碳深）
除经典浅色与经典深色外，内置 **4 套 Prism 主题**（浅色 2 套 + 深色 2 套），并支持按需开关 Prism 光影、磨砂玻璃与伙伴互动。

![xSerial 四套 Prism 主题全览](docs/screenshots/05-prism-themes.png)

### 5. 设置中心与主题实时预览（琉璃浅 · Crystal Light）
提供浅/深色分组可视化主题预览卡片、界面缩放（80%–150%）、字体配置、Prism 光效调节与全局快捷键定制。

![xSerial 设置中心与主题预览（琉璃浅）](docs/screenshots/04-settings-themes.png)

---

## 核心特性

| 模块 | 主要能力 |
|---|---|
| **串口收发与分帧** | Windows 原生 `OVERLAPPED` 异步串口与热插拔通知、突发小包自动聚合、UTF-8 / GBK / ASCII / HEX 显示、空闲/定长/帧头帧尾分帧、零分配关键词与语法高亮、多条件过滤视图、定时循环发送与分卷自动录制 |
| **交互式串口终端** | VT100 / xterm-256color / ITU T.416 真彩、DEC 线框字符集、备用屏、xterm SGR 鼠标上报（`Shift` 强制本地选字）、Win32 可取消硬件 `Break`、多行粘贴防误触与行延时、10,000 行回滚查找（`Ctrl+Shift+F`）与 `.txt` 导出、SecureCRT 选即复制/右键粘贴与上下文菜单、快捷指令栏（复用常用位 `01–07`）与 4 套嵌入式预设 |
| **Trice 实时解码** | 纯 Rust `trice-protocol` 引擎（与官方 `trice v2.0.0` 对照验证）、自动封帧识别、XTEA 加密解密、手动/编译脚本自动注册工程字典（`xserial-trice` CLI）、字典热更新冲突保护、IDE 源码直跳、异常触发前后窗口预录抓拍、离线 `.xlog` 复盘与双 XLOG 对比 |
| **实时波形与示波器** | 多 ID 最多 8 路并行、十万级采样点极值保留降采样、多线程抗锯齿光栅化（`BandPool`）与两阶段 GPU 纹理缓存、双游标精确区间测量、点击曲线定位原始日志与报文 |
| **传输与自动化联调** | XMODEM-128 / XMODEM-1K / YMODEM / 原始流固件传输、128 条持久指令库（支持导入/导出 JSON 与常用位）、自动应答与智能序列、二进制协议字段解析、TCP/UDP 与受限串口桥接、多会话时间轴对比 |

---

## 快速上手与演示

### 方式 A：零硬件立即体验（内置虚拟对连与样例）

无需接任何真实串口板卡，直接运行编译后的 `xserial.exe` 即可体验核心功能：

```powershell
# 1. 启动双虚拟串口对连（VIRT1 <-> VIRT2，可直接互发文本/HEX/指令与体验终端）
.\xserial.exe --virtual-pair

# 2. 启动虚拟对连 + 三路实时数值趋势曲线演示（电压 / 电流 / 温度）
.\xserial.exe --virtual-pair --trend-demo

# 3. 启动内置 STM32H7 Trice 实时解码样例（自动识别 TCOBSv1-d16 封帧并展示多等级日志）
.\xserial.exe --virtual-pair --trice-h7
```

### 方式 B：常见实机调试工作流

#### 1. 调试嵌入式 Shell / U-Boot / Linux 终端
1. 在左侧栏选择串口并核对波特率与 `8N1`，点击 **打开串口**。
2. 点击顶部模式栏切换到 **终端**，进入 VT100/xterm 全交互模式。
3. 点击底栏 **终端选项 ▾**，一键套用对应目标板预设：
   - **Linux / U-Boot**：无回显 · `\r` · `DEL 0x7F`
   - **RT-Thread / FreeRTOS CLI**：LF→CRLF · `\r\n` · `BS 0x08`
   - **AT 模组**：本地回显 · `\r\n` · `BS 0x08`
   - **裸机 UART**：本地回显 · LF→CRLF · `\r\n` · `DEL 0x7F`
4. 高频操作全部留在底栏一键直达：`Ctrl+C` 紧急中断、`Break` 发送 250 ms UART 硬件中断、`同步尺寸` 发送 `stty`、`快捷` 展开常用指令按钮栏、`传文件` 直达 XMODEM/YMODEM 固件传输。

#### 2. 接入 Trice 工程字典（支持两种方式）
- **手动接入**：在右侧 **Trice 设置** 中点击 **字典管理 → 添加工程**，选择固件工程的 `til.json`（可选配 `li.json` 与源码根目录），开启自动加载与更新监听即可。
- **编译后自动注册（CI / IDE Post-Build）**：在 MCU 工程编译成功后调用随附的 `xserial-trice.exe`：

```bat
set "PROJECT_NAME=DemoBoard"
xserial-trice.exe register --til "C:\work\DemoBoard\Tools\trice\til.json"
```

#### 3. 实时波形与双游标测量
- **文本串口**：打开右侧 **通信监视器 → 日志观察 → + 数值**，添加正则提取规则即可同步绘制多路趋势图。
- **Trice 日志**：单击任意含数值参数的 Trice 记录，点击 **添加到波形**，支持滚轮指针缩放、拖拽平移、`F11` 专注模式及 `A/B` 双游标区间测量。

---

## 快捷键速查

| 场景 | 快捷键 | 功能 |
|---|---|---|
| **全局** | `Ctrl + ,` | 打开设置中心（主题、Prism 光影、字体缩放、快捷键） |
| **全局** | `F11` / `Esc` | 波形专注模式切换 / 关闭浮层与查找条 |
| **终端** | `Ctrl + C` | 立即发送 `0x03` 中断信号（同时中止待粘贴队列） |
| **终端** | `Ctrl + Shift + C` / `V` | 复制终端选区 / 粘贴（≥ 3 行自动弹多行粘贴确认） |
| **终端** | `Ctrl + Shift + F` | 打开终端 10,000 行回滚历史内联查找条（`Enter` / `Shift+Enter` 跳转） |
| **终端** | `Ctrl + Shift + R` | 复位 VT100 终端状态机（解除乱码/反色/备用屏卡死） |
| **终端** | `Shift + PageUp / PageDown / End` | 翻阅终端回滚历史 / 一键跳回最新输出 |
| **终端** | `Shift + 右键` / `Shift + 拖拽` | 呼出终端右键菜单 / 在鼠标上报模式下强制本地选字 |
| **日志** | `Ctrl + F` / `Ctrl + L` | 查找日志 / 清空日志（未录制时一键直清，录制或保护态防误触） |

---

## 环境与构建

### 依赖环境
- **操作系统**：Windows 10 / 11 x64
- **编译工具链**：Rust（edition 2024，`rust-version = 1.100`）、Visual Studio 2022 C++ Build Tools & Windows SDK
- **打包脚本（可选）**：Python 3.11+

### 编译与测试

```powershell
# 编译 Release 可执行程序（主程序 xserial.exe 与 Trice CLI 工具 xserial-trice.exe）
cargo build --locked --release -p xserial-lab --bin xserial --bin xserial-trice

# 运行全工作区测试（共 333 项单元测试与协议回归测试）
cargo test --locked --release --workspace
```

编译产物位于 `target\release\xserial.exe` 与 `target\release\xserial-trice.exe`。如需离线打包完整分发包（含 `xSerial-Full-win-x64.zip`、`xSerial-Source.zip` 与 `SHA256SUMS.txt`），请参考 [packaging/BUILD.txt](packaging/BUILD.txt) 并运行 `python -I -B packaging/build.py`。

### 仓库结构

```text
xSerial/
├── crates/
│   ├── serial-core/         # 无 UI 核心层：串口文档缓冲、数值提取、VT100/xterm 终端引擎
│   ├── serial-app/          # Windows OVERLAPPED 异步串口、TCP/UDP 传输、热插拔与后台观察器
│   ├── trice-protocol/      # 纯 Rust Trice v2.0.0 TREX 解码器、COBS/TCOBSv1、XTEA 与字典解析
│   ├── prism/               # Prism 光学材质、壁纸调度与伙伴动画核心
│   ├── argus-gpui-kit/      # 桌面通用交互组件库
│   └── argus-gpui-logic/    # 无 UI 通用波形、表列布局、选区与搜索逻辑
├── src-gpui/                # GPUI 桌面宿主（日志、终端、Trice、示波器、XMODEM/YMODEM、自动化）
├── resources/               # 应用图标与 Prism 媒体素材
├── packaging/               # Windows x64 离线打包脚本、预设与第三方开源许可清单
└── docs/                    # 专题指南、界面截图与完整历史更新日志
```

---

## 更多文档

- [自动化与二进制协议使用指南](docs/serial-automation.md) — 虚拟对连、智能序列、自动应答、协议工作区、条件触发与离线曲线
- [多会话联调指南](docs/serial-joint.md) — TCP、UDP、受限桥接、批量脚本、逐步报告与时间轴对比
- [离线构建与打包说明](packaging/BUILD.txt) — 离线分发包构建与校验流程
- [历史版本更新日志](docs/CHANGELOG.md) — V6.6 – V9.7 完整架构演进与工程验收记录

---

## 许可与致谢

- 桌面框架与界面组件基于 **GPUI**、**Reasonix Desktop** 与 **Argus**（AGPL-3.0 / Apache-2.0，详见 `packaging/licenses/vendor/` 与 `packaging/licenses/crates/`）。
- Prism 光学、壁纸与伙伴交互适配自 **Obsidian Prism**（© 2026 RMvdesi）与 **Codex Prism**（XiGuaOhh，GPL-3.0，详见 `packaging/licenses/Codex-Prism/`）。
- Trice 协议兼容规范与随附官方工具来自 **rokath/trice v2.0.0**（MIT，详见 `packaging/licenses/Trice/` 与 `crates/trice-protocol/TRICE-LICENSE.md`）。
- 完整 Rust 依赖许可清单见 `packaging/licenses/Rust-dependencies.txt`。本项目独立开发，与上述上游项目作者无隶属关系。
