# xSerial V8.3 宿主稳定性与启动保护（M1）

参考只读的 `Reasonix-Desktop` 本地工作树（通用 UI 框架 M1 批次：`graphics_startup.rs`、`window_state.rs`、`system_fonts.rs`）。保留 `xSerial` 的三栏工作区、串口传输、Trice 协议、`xserial.layout.json` 布局格式与离线锁定构建（不新增 crate、不改 `Cargo.lock`）。

## 移植内容与取舍

- **Win32 依赖特性**：[src-gpui/Cargo.toml](../src-gpui/Cargo.toml) 仅为既有 `windows = "0.62.2"` 追加内置 features（`Win32_Foundation`、`Win32_UI_HiDpi`、`Win32_UI_Shell`），未改动 `Cargo.lock`。
- **图形启动崩溃保护（`graphics_startup`）**：新增 [graphics_startup.rs](../src-gpui/src/desktop/graphics_startup.rs)，在程序目录维护一次性空标记 `graphics-start-<version>.pending`。
  - [desktop/mod.rs](../src-gpui/src/desktop/mod.rs) 启动前调用 `begin(&dir)`，检测到上次异常残留空标记时清除并临时调用 `set_windows_graphics_request(WindowsGraphicsRequest::Software)`（不改写用户永久设置）；
  - 主窗就绪后通过 `first_frame(w)` 在完成完整渲染轮次后由后台线程释放标记；设置中心（[settings.rs](../src-gpui/src/desktop/ui/settings.rs)）和 Trice 工具箱（[toolbox.rs](../src-gpui/src/desktop/ui/toolbox.rs)）打开次窗口时接入 `hold()` / `opened()`；所有窗口关闭退出时调用 `finish()` 兜底清理；
  - [performance.rs](../src-gpui/src/desktop/ui/settings/performance.rs) 图形渲染诊断页在回退生效时补充显示“启动保护：上次启动异常 · 本次已临时使用软件渲染”；
  - **取舍**：后台释放标记采用轻量 `std::thread` 而非新增 `smol` 直接依赖；本轮暂不移植 NVIDIA Smooth Motion 专用子进程探针（`graphics_startup/presentation.rs`）。
- **跨 DPI 窗口位置持久化（`window_state`）**：新增 [window_state.rs](../src-gpui/src/desktop/window_state.rs)，通过 `GetWindowPlacement` / `SetWindowPlacement` 读写 `rcNormalPosition`（物理工作区坐标）与 `maximized`，保留母版跨 DPI 双重恢复逻辑并通过 `SetWindowSubclass` 在 `WM_EXITSIZEMOVE`、`WM_CLOSE`、`WM_QUERYENDSESSION` 及 `WM_WINDOWPOSCHANGED` 500 ms 防抖后原子落盘。
  - **兼容策略**：独立存为 `xserial.window.json`，不改动 `xserial.layout.json` 的 `#[serde(deny_unknown_fields)]` 结构与 `.json.bak` 备份机制；首次无 `xserial.window.json` 时平滑沿用 `host::options` 逻辑坐标。
- **DirectWrite 系统字体枚举升级（`system_fonts`）**：升级 [fonts.rs](../src-gpui/src/desktop/ui/settings/fonts.rs) 至 `IDWriteFactory3` / `IDWriteFontCollection1`（与 GPUI 一致的 WWS 字体族），过滤 `IsSymbolFont()` 及缺失基础拉丁字母数字的符号/图标字体，等宽判定采用 `IDWriteFont1::IsMonospacedFont()` 结合设计字宽校验，保留中英文双语名称与搜索接口。

## 验证记录

- **工作区测试**：`cargo test --locked --offline --release --workspace` 退出码 `0`，共 **79 项全部通过**（`serial-app` 15、`serial-core` 8、`trice-protocol` 7、`xserial-lab` 49，含新增 `graphics_startup` 6 项、`window_state` 2 项、`fonts` 1 项）。
  - 首次运行因沙箱限制 `%TEMP%` 写入失败，改用与项目既有测试一致的 `tempfile::tempdir_in(std::env::current_dir().unwrap())` 后全部通过。
- **正式构建**：`cargo build -p xserial-lab --locked --offline --release --bin xserial` 退出码 `0`。
- **隔离实窗冒烟**（产物留存于 `target/v83-smoke`）：
  1. 正常启动 `--virtual-pair`：首帧后 `graphics-start-0.1.0.pending` 自动清除；移动窗口至 `[180, 120, 1360, 880]` 后 `WM_CLOSE` 正常退出（退出码 `0`），生成 `xserial.window.json` 与 `xserial.layout.json`；
  2. 预置 0 字节 `graphics-start-0.1.0.pending` 再次启动：异常标记被消费清除，窗口 `GetWindowPlacement` 的 `rcNormalPosition` 精确还原为 `[180, 120, 1360, 880]`，退出码 `0`。
- **未验证项**：未在物理双屏混合 DPI 真实硬件环境或真实串口设备上测试；未实窗截图逐项复核软件回退时设置中心「图形渲染」页文字排版。
