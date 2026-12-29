# xSerial V8.5 滚动条、键入即搜与列表翻页（M4）

参考只读的 `Reasonix-Desktop` 本地工作树（通用 UI 框架 M4 批次：`frontend/scrollbar.rs`、`frontend/type_search.rs`、`frontend/tables/paging.rs`）。不新增 crate，不改动 `Cargo.lock`，不引入 Argus 系统业务表格（进程/服务/启动项/连接）。

## 移植内容与取舍

- **统一滚动条与全局滚动条主题（[scrollbar.rs](../src-gpui/src/desktop/ui/scrollbar.rs)）**：
  - 移植 10 px 透明轨道 + 4 px 圆角滑块（悬停/拖拽即时加宽至 6 px，最小 17 px），支持滑块拖拽、点击轨道按 87.5% 翻页、长按轨道 250 ms 起振 + 50 ms 步进、触控取消回退、`wheel_glide` 平滑滚轮捕获与 `Shift+滚轮` 横向轴映射；
  - 在 [ui.rs](../src-gpui/src/desktop/ui.rs) `Palette::apply` 调用 `scrollbar::style_library`，使 GPUI Kit 内置 `ScrollbarTheme` 与自绘滚动条风格一致；
  - 接入设置中心 4 个滚动页（[settings.rs](../src-gpui/src/desktop/ui/settings.rs)）与设备浏览器列表（[device_browser.rs](../src-gpui/src/desktop/ui/device_browser.rs)）；
  - **取舍**：保留 [desktop/scroll.rs](../src-gpui/src/desktop/scroll.rs) 既有百万行日志/HEX/离线/Trice 虚拟列表与 `Pan` 路径，零吞吐回归。
- **键入即搜与 IME 首字路由（[type_search.rs](../src-gpui/src/desktop/ui/type_search.rs)）**：
  - 移植 `Route`、`route_marked`、`route_commit`、`end_of`、`Settled`、`settled` 状态机及通用 `SearchComposer` / `composer_element`；
  - 接入设置中心（[settings.rs](../src-gpui/src/desktop/ui/settings.rs)），在未聚焦搜索框且未处于快捷键录入/关闭确认时，直接键入 IME 首字自动聚焦并路由到设置搜索框；不覆盖主窗日志区既有单键快捷键。
- **通用列表平滑翻页（[paging.rs](../src-gpui/src/desktop/ui/paging.rs)）**：
  - 仅剥离提取零业务耦合的 `scroll_top_for` 与 `glide_to_row`，接入字体选择器（[picker.rs](../src-gpui/src/desktop/ui/settings/picker.rs)）的 `PageUp / PageDown / Home / End` 键盘导航；列宽与排序继续由既有 [columns.rs](../src-gpui/src/desktop/ui/columns.rs) 承担。

## 验证记录

- **全量单元测试**：`cargo test --locked --offline --release --workspace` 退出码 `0`，**96 项全部通过**（`serial-app` 15、`serial-core` 8、`trice-protocol` 7、`xserial-lab` 66，含新增 `scrollbar` 4 项、`type_search` 4 项、`paging` 4 项），0 编译警告。
- **正式构建**：`cargo build -p xserial-lab --locked --offline --release --bin xserial` 退出码 `0`。
- **隔离实窗验收**（`target/v85-smoke`，无残留进程）：
  - 深色模式下 `Ctrl+,` 成功唤出设置中心并捕获 `settings-dark.png`，确认布局整洁、无滚动条遮挡内容，关闭设置中心与主窗退出码均为 `0`；
  - 浅色模式首轮因前台焦点时序未捕获到 `Ctrl+,` 打开的设置窗口（退出码仍为 `0`），已如实记录。
- **未验证项**：未实测中文 IME 真实输入法组合首字路由、设置页溢出滚动时的滑块拖拽/长按翻页，以及字体选择器 `PageUp/PageDown` 实窗滑行手感。
