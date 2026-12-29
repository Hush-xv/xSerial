# xSerial V9.2 UI/UX 与桌面交互工程全量精修报告

一次性完成 UI/UX 审核报告中的全部 17 项整改（P0 × 5、P1 × 7、P2 × 5），保持既有分层与零新增外部依赖（`Cargo.lock` 未改动）。

## 一、整改总览

| 编号 | 级别 | 改动摘要 | 源码位置 |
| --- | --- | --- | --- |
| P0-1 | P0 | 新增 `open_rail()`，物理串口空态按钮仅展开左栏不触发 `connection()`，保护自动重连与故障回执 | `ports.rs`, `ui.rs` |
| P0-2 | P0 | 清空按钮前后分隔线隔离；未开启自动记录时点击 / `Ctrl+L` 触发原地 3 秒两段确认「确认清空？」 | `mod.rs`, `ui.rs`, `trice.rs` |
| P0-3 | P0 | `DropdownMenu` 改为 `MenuTrigger` + `prepaint` `Bounds` 锚定与打开态高亮；`ShowContextMenu` 安全视口锚定 | `menus.rs` |
| P0-4 | P0 | `ColumnDraft` 接管与还原 `FocusHandle`，补 `Role::Dialog`、`aria_label("管理列")` 与遮罩点击关闭 | `columns.rs`, `mod.rs` |
| P0-5 | P0 | 提取 `resolve_status_message` 拆分持久错误/告警与选区计数槽位；`#session-status` 补全文 Tooltip 与点击复制/跳转监视器 | `ui.rs` |
| P1-1 | P1 | 窄窗（`< 1280 px`）波形侧栏改浮层抽屉；底栏按 `< 1120` / `< 980` 分层；`device_browser` 居中并按视口 clamp | `ui.rs`, `device_browser.rs`, `dialogs.rs` |
| P1-2 | P1 | `mono()` 与展开态发送框统一复用 `log_font()` / `log_size()`；发送工具带增加功能分组分隔线 | `ui.rs` |
| P1-3 | P1 | `Pending` 记录起始时间，写入阻塞 `>= 250 ms` 显示「等待写入回执…」；细化 7 类发送禁用提示 | `ports.rs`, `ui.rs` |
| P1-4 | P1 | 实时主日志补 `Home`/`PageUp`/`PageDown`/`↑`/`↓` 键盘导航；主日志 / Trice / 离线表统一 `.focus_visible` 焦点环 | `lib.rs`, `trice.rs`, `offline.rs` |
| P1-5 | P1 | 根窗口、设置窗口、Trice 工具箱行高改为 `(size * 1.45).round()`，适配 125%–150% 高缩放 | `ui.rs`, `settings.rs`, `toolbox.rs` |
| P1-6 | P1 | 修复 `trend_panel` 容量升序（`4 K / 64 K / 128 K / 256 K / 自定义`）与真实量程勾选态；`scope_panel` 补 Y 轴 min/max 刻度并统一 `a`/`b`、`Shift+←/→`、`End` 快捷键 | `trend.rs`, `trend_panel.rs`, `scope_panel.rs`, `mod.rs` |
| P1-7 | P1 | 「更多」菜单补回显勾选与独立快捷键；模拟/虚拟标签与底栏加 `[模拟]`/`[虚拟]` 徽标；「停止自动保存」加 `.danger()`；「关闭并移除本地历史」加二次确认 | `ui.rs`, `practical.rs`, `tools.rs` |
| P2-1 | P2 | 移除菜单、下拉框、设备列表行的泛化 `.cursor_pointer()` | `menus.rs`, `select.rs`, `device_browser.rs` |
| P2-2 | P2 | `TabPreview` 与标题栏图标块改用主题 Token（`p.primary` / `p.on_danger`），移除硬编码 `rgb(...)` | `ui.rs` |
| P2-3 | P2 | 表单校验错误移出禁用按钮；菜单快捷键改独立右对齐列；星标与波形关闭改用 `I::Bookmark` / `I::X` 矢量图标并补 `accessibility_label`；弹窗菜单项补 `…` | `menus.rs`, `trend_panel.rs`, `device_browser.rs`, `scope_panel.rs`, `ui.rs` |
| P2-4 | P2 | 底栏收发与链路健康、`monitor_panel` 均/峰摘要、`watch_panel` 频率与耗时统一等宽字体，补全 10 s / 60 s `Hz` 单位 | `ui.rs`, `monitor_panel.rs`, `watch_panel.rs` |
| P2-5 | P2 | `Toasts` 动态避让展开态发送区与右侧抽屉；指令删除确认指名目标并补独立「取消删除」按钮 | `dialogs.rs`, `ui.rs`, `panels.rs` |

## 二、验证结果

- **工作区全量测试**：`cargo test --locked --offline --release --workspace`（带官方 `trice.exe` v2.0.0）→ **140/140 通过**，0 失败，0 告警（新增 `p0_5_status_priority_keeps_errors_and_warnings_above_disconnect`、`p1_6_trend_default_capacity_matches_ascending_64k_slot`、`p1_5_proportional_line_height_never_clips_at_high_scale`）。
- **Release 构建**：`cargo build --locked --offline --release -p xserial-lab --bin xserial` → 成功，0 告警。
- **V2 实窗截图验收**：启动 `--virtual-pair --trend-demo` 截取实窗并核查后已自动关闭临时进程。
