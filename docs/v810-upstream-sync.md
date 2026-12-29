# V8.10 · 母版同步（`Reasonix-Desktop 7be60201`）与移植收尾

## 1. 概述

本批次完整执行 **A → F** 六阶段任务，同步了母版 `Reasonix-Desktop` 最新提交 `1fbfc5c5`（六套主题 + 缓存式 Prism 光影）与 `e5c33a12`（主窗口启动失败统一报告），修复了 P1 单实例连续打开日志丢失请求缺陷，并完成已复制通用组件（`appearance`、`fade`、`scrollbar`、`bounce`、`type_search`、`paging`）的业务接入与清理。全程零新增 crate，`Cargo.lock` 未变动，未修改系统环境。

## 2. 分阶段改动清单

| 阶段 | 内容 | 涉及文件 |
| --- | --- | --- |
| **A** | **单实例连续打开日志串行队列（P1）**：新增 `TraceQueue` 串行 FIFO 队列与批次失败汇总；`open_trace` / `enqueue_traces` / 拖拽在 `offline.busy` 时入队不丢弃，任务结束与主循环空闲拍自动续消；前序失败摘要不被后续成功覆盖；支持启动命令行多日志参数 | [offline.rs](../src-gpui/src/desktop/ui/offline.rs)、[mod.rs](../src-gpui/src/desktop/mod.rs) |
| **B** | **主窗口启动失败统一报告（同步 `e5c33a12`）**：新增 `startup_notice` 模块（线程私有 UTF-16 `WINDOW_NOTICE` 单次消费，建窗错误与 panic hook 共享最多弹一次 `MessageBoxW`，成功建窗或退出即 disarm，`--motion-bench` / 测试自动跳过）；替换 `desktop::run()` 中 `open_window(...).detach_and_log_err(cx)` 为异步等待错误并规范退出码 `1` | [startup_notice.rs](../src-gpui/src/desktop/startup_notice.rs)、[mod.rs](../src-gpui/src/desktop/mod.rs) |
| **C** | **六套主题与缓存式 Prism 光影（同步 `1fbfc5c5`）**：保留既有 `system / light / dark` 默认配色与配置文件完全向后兼容，新增 4 套 Prism 预设（`琉璃浅 crystal`、`暖瓷浅 alabaster`、`黑曜深 obsidian`、`暖碳深 warm`）；新增纯 Rust 零新依赖缓存光影 [prism.rs](../src-gpui/src/desktop/ui/prism.rs)（`192×112` / `192×32` 静态 PNG 掩膜按预设单次缓存）；`PaletteKey` 纳入预设 ID；Prism 仅作用于窗口 chrome 与设置页，日志主区、HEX、离线表和波形区保持平坦纯色不透明底面 | [prism.rs](../src-gpui/src/desktop/ui/prism.rs)、[theme.rs](../src-gpui/src/desktop/ui/theme.rs)、[ui.rs](../src-gpui/src/desktop/ui.rs)、[settings.rs](../src-gpui/src/desktop/ui/settings.rs)、[mod.rs](../src-gpui/src/desktop/mod.rs) |
| **D** | **接通 `appearance.rs` 与 `fade.rs`**：`Appearance::default()` / `valid()` 与设置中心字号步进器全面改用 `appearance::{SCALE, UI_BODY, LOG_SIZE}` 并清理死代码；`fade::cross_fade` 接入 Trice 工具箱切页与离线日志查看器切页（遵循减动效开关，不触碰实时串口日志区） | [appearance.rs](../src-gpui/src/desktop/ui/appearance.rs)、[fade.rs](../src-gpui/src/desktop/ui/fade.rs)、[settings.rs](../src-gpui/src/desktop/ui/settings.rs)、[rail.rs](../src-gpui/src/desktop/ui/settings/rail.rs)、[toolbox.rs](../src-gpui/src/desktop/ui/toolbox.rs)、[ui.rs](../src-gpui/src/desktop/ui.rs) |
| **E** | **统一滚动、回弹、翻页与键入即搜**：设备管理器接入 `bounce` + unstretched `scrollbar` + `type_search` + `PageUp/PageDown/Home/End`；指令库列表接入 `command_scroll` + `bounce` + `scrollbar`；Trice 字典浏览器与离线日志表接入 `paging::glide_to_row` + `PageUp/PageDown/Home/End` + `type_search`（保留主日志/HEX 虚拟化自绘滚动条不动） | [device_browser.rs](../src-gpui/src/desktop/ui/device_browser.rs)、[dialogs.rs](../src-gpui/src/desktop/ui/dialogs.rs)、[panels.rs](../src-gpui/src/desktop/ui/panels.rs)、[toolbox.rs](../src-gpui/src/desktop/ui/toolbox.rs)、[browser.rs](../src-gpui/src/desktop/ui/toolbox/browser.rs)、[offline.rs](../src-gpui/src/desktop/ui/offline.rs)、[type_search.rs](../src-gpui/src/desktop/ui/type_search.rs) |

## 3. 验证与边界

- **自动化测试（含官方 `trice.exe` v2.0.0 `TRICE_EXE` 交叉对照与 6 Mbps 虚拟串口测试）**：
  - `cargo test --locked --offline --release --workspace`：**129 / 129 全部通过**（`serial-app` 17、`serial-core` 8、`trice-protocol` 11、`xserial-lab` 93），0 警告，退出码 `0`。
- **发布构建**：
  - `cargo build -p xserial-lab --locked --offline --release --bin xserial`：退出码 `0`，0 警告，`Cargo.lock` 未变动。
- **V8.10.1 复核修复**：
  1. 顶部设置下拉菜单改用 `resolve_settings_menu(index)` 按 `THEMES.len()` 动态映射（彻底修复第 4~7 套新增主题误入快捷键帮助的 P1 缺陷），并补充全索引回归单测。
  2. 单实例参数解析由 `trace_from_args`（`find_map`）升级为 `traces_from_args`（`filter_map`），首次启动与二次启动转发共用同一解析函数，并经隔离实窗多文件转发验证。
  3. 低频多页视图（Trice 工具箱）补齐 `begin_page_fade` / `compose_page_fade` 双层互补透明度交叉淡入淡出（同时驱动 `Fade::transform()` 与 `Fade::under()`，静止态零额外图层）。
  4. 已完成 4 套新增 Prism 主题（`crystal` / `alabaster` / `obsidian` / `warm`）与单实例 3 文件转发的隔离实窗 V2 截图核验。
