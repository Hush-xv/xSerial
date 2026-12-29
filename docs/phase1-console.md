# xSerial 第一阶段 · V4 离线控制台

## 启动与操作

在项目根目录运行 `.\target\release\xserial.exe`。本地依赖已缓存时，可用 `cargo run --release --locked --offline -p xserial-lab --bin xserial` 重新构建并启动。模拟设备名称、线路、日志时间和协议内容均为示例。整个过程无需连接硬件。

- 初始打开 COM7 和 COM12。各会话独立保存日志、草稿、发送格式和历史。点加号最多开到四个会话，Ctrl+Tab 切换，断开后才可关闭，保留最后一个会话。
- 从常用条或右侧「全部指令」选取指令，只填入编辑器。可按名称或内容搜索，也可固定侧栏。编辑后检查目标、预览字节和结束符，点「发送」或在编辑器中按 Ctrl+Enter。普通 Enter 换行。
- 接收区默认使用 B 等高虚拟列表。点 UTF-8 旁的折行图标切到 C2 按需测量，切换 HEX 查看原始字节。查找会切回文本并暂停跟随，Ctrl+F 打开查找，F3 跳到下一处。「恢复跟随」显示积压数据并回到底部。
- 标题栏切换浅色和深色，右侧可查看历史和统计，F11 切换专注视图。Esc 优先取消草稿替换、关闭查找、退出专注或收起未固定的面板。

## 本轮实现范围

[桌面入口](../src-gpui/src/bin/xserial.rs) 与 [实验室入口](../src-gpui/src/main.rs) 复用 [日志视图](../src-gpui/src/lib.rs) 和 [分块存储与分页索引](../crates/serial-core/src/lib.rs)。模拟器通过 append_record 保留收发记录边界，即使没有结束符也不向原始字节插入额外换行。暂停时保留当前文档，后续数据追加到共享已完成页的快照，恢复时切换文档。

[模拟器](../src-gpui/src/desktop/simulation.rs) 每个已连接会话预置 27 行，此后约每秒追加一条样例，周期性插入长行。速率按每次定时更新的字节增量估算。单次输入限制 8 KiB，单会话下一条记录会超过 16 MiB 或 10 万行时停止模拟并保留已有数据。发送支持 UTF-8 和 HEX，结束符支持 CR + LF、LF、CR 和无。

与 [V4 设计稿](ui/v4/README.md) 相比，标题栏提供直接切换主题的按钮，日志沿用 20 像素行高。侧栏可折叠、固定，暂不支持拖动调宽。主题、收藏和历史只在本次运行中保留。串口配置及 DTR、RTS 只读，波形分析、协议和定时发送入口未启用。

## Windows 模拟验证记录

两组实窗截图与本次 Release 可执行文件的 [SHA-256](../evidence/v4-20261220-165946131/build.txt) 一致。下表链接为本机证据，原始分辨率截图与预览同目录。

| 核查项目 | 实际观察 |
| --- | --- |
| 窗口与主题 | 150% 缩放下检查 [默认](../evidence/v4-20261220-165946131/main-view.png)、[指令库](../evidence/v4-20261220-165946131/commands-view.png)、[浅色](../evidence/v4-20261220-165946131/light-view.png) 和 [紧凑窗口](../evidence/v4-20261220-165946131/small-view.png) |
| 指令与隔离 | 搜索 adc，选择 adc read 并发送，含 CR + LF 的 TX 从 42 B 增至 [52 B](../evidence/v4-20261220-165946131/sent-view.png)，收到模拟读数。[切换到 COM12](../evidence/v4-20261220-165946131/tab-view.png) 仍保留原草稿和 42 B |
| 日志状态 | [长行折行](../evidence/v4-20261220-165946131/wrap-view.png)、[暂停](../evidence/v4-20261220-165946131/pause-view.png) 后待显示字节继续增长，[HEX](../evidence/v4-20261220-165946131/hex-view.png) 偏移量只显示一次，[恢复跟随](../evidence/v4-20261220-165946131/resume-view.png) 返回最新数据，[断开](../evidence/v4-20261220-165946131/disconnected-view.png) 后禁用发送 |
| 查找与面板 | [VBUS 高亮](../evidence/v4-20261220-170115415/find-view.png)、[会话统计](../evidence/v4-20261220-170115415/stats-view.png)、[专注视图](../evidence/v4-20261220-170115415/zen-view.png) 中待显示数据从 126 B 增至 252 B，显示行数保持 27 |

Release 构建、格式检查、严格 Clippy 检查、工作区 13 项已有测试通过。[实验室回归记录](../evidence/reflow-20261220-170016407/result.txt) 覆盖 B 与 C2 各三组 64 KiB、1 MiB、16 MiB 单行，另有 C2 百万行混合样本，共七组。上述回归运行在 xserial-lab.exe。新控制台尚未实测百万行、四路高吞吐、60 FPS 或八小时稳定性。未进行系统剪贴板、输入法组字及真实硬件验收。
