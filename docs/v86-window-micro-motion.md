# xSerial V8.6 原生窗口过渡与交互微动效（M2）

参考只读的 `Reasonix-Desktop` 本地工作树（通用 UI 框架 M2 批次：`subclass.rs`、`window_motion.rs`、`frontend/bounce.rs`、`frontend/icon_motion.rs`、`frontend/fade.rs`、`frontend/theme.rs`）。不新增 crate，不改动 `Cargo.lock`。

## 移植内容与取舍

- **Win32 依赖特性**：[src-gpui/Cargo.toml](../src-gpui/Cargo.toml) 为既有 `windows = "0.62.2"` 追加内置 features `Win32_Graphics_Dwm`、`Win32_System_Threading`（`Cargo.lock` 未改动）。
- **ComCtl32 按序号子类查询（[subclass.rs](../src-gpui/src/desktop/subclass.rs)）**：通过 `#[link_ordinal(411)]` 导入 `comctl32.dll` 的 `GetWindowSubclass`，兼容缺少 ComCtl32 v6 激活上下文的系统环境。
- **原生窗口淡入淡出（[window_motion.rs](../src-gpui/src/desktop/window_motion.rs)）**：
  - 在窗口最小化/恢复时按 140 ms 淡出 / 180 ms 淡入原地过渡，仅在淡入淡出期间临时附加 `WS_EX_LAYERED` 与抑制 DWM 缩放动画，结束后自动清除，最大化与分屏保留系统原生动画；
  - 接入 [desktop/mod.rs](../src-gpui/src/desktop/mod.rs) 启动初始化与 [settings.rs](../src-gpui/src/desktop/ui/settings.rs) 动画偏好切换同步；
  - 与 [window_state.rs](../src-gpui/src/desktop/window_state.rs) 联动：在 `flush()` 与 `WM_WINDOWPOSCHANGED` 中检查 `window_motion::changing_visibility()`，避免把过渡态写入 `xserial.window.json`。
- **边缘弹性回弹（[bounce.rs](../src-gpui/src/desktop/ui/bounce.rs)）**：复用 `gpui_kit::base::ScrollBounce` 与 `Stretch` 边界去偏移，扩展 [scrollbar.rs](../src-gpui/src/desktop/ui/scrollbar.rs) `.stretch(...)` 并接入 [settings.rs](../src-gpui/src/desktop/ui/settings.rs) 设置页（遵循减弱动效偏好）。
- **图标微交互与图层交叉淡出（[icon_motion.rs](../src-gpui/src/desktop/ui/icon_motion.rs)、[fade.rs](../src-gpui/src/desktop/ui/fade.rs)、[theme.rs](../src-gpui/src/desktop/ui/theme.rs)）**：
  - 补齐 `theme::ease_enter` / `ease_in` / `ease_move` 三条 Fluent 缓动曲线；
  - 移植 `Motion` / `Pose` 姿态曲线与悬停触发器 `probe`，接入 [caption.rs](../src-gpui/src/desktop/ui/caption.rs) 主窗标题栏「置顶」按钮（`PinIcon`/`PinFilledIcon` 悬停摆动与切换入场，减弱动效时静默跳过）；
  - 移植 `fade.rs` 基于 `LiveTransform` 的互补透明度交叉淡出原语。

## 验证记录

- **全量单元测试**：`cargo test --locked --offline --release --workspace` 退出码 `0`，**109 项全部通过**（`serial-app` 15、`serial-core` 8、`trice-protocol` 7、`xserial-lab` 79，含新增 `window_motion` 3 项、`bounce` 3 项、`icon_motion` 5 项、`fade` 2 项）。
- **正式构建**：`cargo build -p xserial-lab --locked --offline --release --bin xserial` 退出码 `0`，0 警告。
- **隔离实窗验收**（`target/v86-smoke`，无残留进程）：
  - 启动 `--virtual-pair`：`INIT_VISIBLE=True ICONIC=False LAYERED=False`；
  - 发送 `WM_SYSCOMMAND(SC_MINIMIZE)` 淡出最小化后：`MIN_VISIBLE=True ICONIC=True LAYERED=False`（无 `WS_EX_LAYERED` 残留）；
  - 发送 `WM_SYSCOMMAND(SC_RESTORE)` 淡入恢复后：`RESTORE_VISIBLE=True ICONIC=False LAYERED=False`；
  - 发送 `WM_CLOSE` 退出码 `0`。
- **未验证项**：未在物理触控板上实测设置页 `ScrollBounce` 手势回弹；未实测快速连续悬停标题栏置顶图标的视觉帧率。
