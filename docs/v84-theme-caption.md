# xSerial V8.4 主题语义缓存、外观工具与原生标题栏（M3）

参考只读的 `Reasonix-Desktop` 本地工作树（通用 UI 框架 M3 批次：`frontend/theme.rs`、`frontend/appearance.rs`、`frontend/caption.rs`、`frontend/widgets.rs`）。不新增 crate，不改动 `Cargo.lock`，保持原有串口业务与 `xserial.appearance.json` 兼容。

## 移植内容与取舍

- **主题缓存与语义角色（[theme.rs](../src-gpui/src/desktop/ui/theme.rs)、[ui.rs](../src-gpui/src/desktop/ui.rs)）**：
  - 为 `Palette::get(cx)` 引入 `thread_local!` 按 `(ThemeMode, primary, foreground, background)` 键控缓存（`theme::cached`），避免每帧重复构造 25+ 个语义色；
  - 扩展 `flyout`、`stroke_strong`、`hover_strong`、`danger_active`、`on_danger` 与 `theme::LABEL_WEIGHT`，并同步 `secondary_hover`、`secondary_active`、`danger`、`danger_active`、`danger_foreground` 至 `Theme::update`，保留既有串口业务配色不变。
- **外观数值校验与步进（[appearance.rs](../src-gpui/src/desktop/ui/appearance.rs)）**：
  - 移植母版 `Setting`（`SCALE` 80–150、`FONT_SIZE` 11–20）范围校验、小数舍入解析与 Chromium 风格步进逻辑（`valid` / `parse` / `spin`），并封装 `apply_content_zoom` 留作未来平台缩放统一入口；
  - **取舍**：因 `xSerial` 当前布局全量基于 `settings::current().scale()` 手动缩放，本轮不叠加调用 `window.set_content_zoom`，避免双重缩放。
- **原生标题栏与置顶按钮集成（[caption.rs](../src-gpui/src/desktop/ui/caption.rs)、[widgets.rs](../src-gpui/src/desktop/ui/widgets.rs)、[ui.rs](../src-gpui/src/desktop/ui.rs)）**：
  - 替换主窗 `TitleBar::new()` 为 `Console::title_row`，使用 Windows 标准 46 px 宽、`WindowControlArea::Min / Max / Close / Drag` 原生控制按钮（保留 Windows 11 Snap Layouts 与红底关闭反馈）；
  - 标题栏按下时调用 `GlobalState::suppress_text_selection(cx)` 防止拖拽误触正文选区；控制按钮区通过 `deferred(...)` 保持在遮罩层之上；
  - 将主窗「窗口置顶」按钮整合至最小化按钮左侧（含 `Role::Button`、`aria_label`、`aria_toggled`、动态快捷键提示与 `p.accent` 置顶高亮），移除工具条内重复入口；
  - **视觉对齐微调**：首轮截图复核发现 32 px 贴顶按钮与 40 px 标题栏内居中控件存在 4 px 落差，已调整为等高（`h_full()`）居中对齐并复核通过；设置中心与工具箱维持既有系统标题栏。

## 验证记录

- **全量测试**：`cargo test --locked --offline --release --workspace` 退出码 `0`，**84 项全部通过**（`serial-app` 15、`serial-core` 8、`trice-protocol` 7、`xserial-lab` 54，含新增 `theme` 2 项 + `appearance` 3 项）。
- **正式构建**：`cargo build -p xserial-lab --locked --offline --release --bin xserial` 退出码 `0`。
- **隔离实窗 V2 截图验收**（产物位于 `target/v84-smoke`，无残留进程）：
  - 首轮核对浅色正常、按 `F7` 置顶（Win32 `WS_EX_TOPMOST` `False → True`、标题栏图标高亮切换为蓝色 `PinOff`）、最大化（右上角方框自动切换为 `WindowRestore` 双框图标）与深色正常；
  - 修正 4 px 垂直对齐后，复核 `light-aligned.png` 与 `dark-aligned.png`：浅色与深色模式下标题栏整行标签、工具按钮、置顶按钮与原生窗口控制按钮严格居中齐平，退出码均为 `0`。
- **未验证项**：未实测弹窗遮罩打开时拖拽标题栏或点击 Windows 11 Snap Layouts 悬浮菜单；未实测高 DPI（150%/200%）下的标题栏截图。
