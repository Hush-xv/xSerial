# xSerial V8.7 单实例互斥与二次启动唤回（M5）

参考只读的 `Reasonix-Desktop` 本地工作树（通用 UI 框架 M5 裁剪项：`instance.rs`）。不新增 crate，不改动 `Cargo.lock`，按产品边界暂不引入系统托盘、桌面悬浮窗、任务栏监控、全局热键或 C++ 探针。

## 移植内容与取舍

- **Win32 依赖特性**：[src-gpui/Cargo.toml](../src-gpui/Cargo.toml) 仅为既有 `windows = "0.62.2"` 追加内置 features `Win32_System_DataExchange`、`Win32_System_LibraryLoader`（`Cargo.lock` 未变动）。
- **单实例互斥与消息转发（[instance.rs](../src-gpui/src/desktop/instance.rs)）**：
  - 使用 `CreateMutexExW`（`SYNCHRONIZATION_SYNCHRONIZE` + `WAIT_ABANDONED` 异常退出接管）管理单实例所有权，默认标识 `Reasonix.xSerial`（支持 `XSERIAL_INSTANCE_ID` 环境变量用于隔离验证）；
  - 二次启动经隐藏接收窗口的 `WM_COPYDATA`（64 KiB 载荷上限、NUL 终止校验、最多 128 参数）转发 `cwd` 与启动参数后自动退出（退出码 `0`）；
  - 启动参数含 `--new-window`、`--virtual-pair` 或 `--motion-bench` 时自动跳过单实例互斥，保留工程师多开与隔离测试能力；
  - 裁剪掉 Argus 专属管理员提权交接，并将 `ChangeWindowMessageFilterEx` 设为尽力而为放行（修正受限令牌下返回 `E_ACCESSDENIED` 误毁接收窗口的问题）。
- **主窗唤回与日志路径打开（[desktop/mod.rs](../src-gpui/src/desktop/mod.rs)）**：
  - `run()` 启动最前获取单实例锁，主窗打开后注册接收窗口，收到激活消息立即恢复最小化并置前主窗；
  - 若二次启动参数包含 `.trp` / `.xlog` / `.csv` 轨迹路径（结合发送方 `cwd` 解析相对路径），主循环自动取出并调用 `Console::open_trace` 打开；
  - 所有窗口关闭退出时调用 `instance::shutdown()` 销毁接收窗口并随 `run()` 结束释放互斥锁。

## 验证记录

- **全量单元测试**：`cargo test --locked --offline --release --workspace` 退出码 `0`，**115 项全部通过**（`serial-app` 15、`serial-core` 8、`trice-protocol` 7、`xserial-lab` 85，含新增 `instance` 6 项：崩溃接管、重试边界、载荷校验、4 路并发转发、逃生参数、相对路径还原），0 警告。
- **正式构建**：`cargo build -p xserial-lab --locked --offline --release --bin xserial` 退出码 `0`。
- **双进程隔离实窗验收**（`target/v87-smoke`，隔离标识 `XSERIAL_INSTANCE_ID`，无残留进程）：
  - `P1_MINIMIZED_ICONIC=True` → 启动第二实例 P2 后 `P2_FORWARDED_EXIT=0` 且 `P1_RESTORED_VISIBLE=True ICONIC=False`（成功秒退并唤回最小化的主窗）；
  - 启动带 `--new-window` 的 P3：`P3_NEW_WINDOW_OPENED=True`，`P3_EXIT=0`，`P1_EXIT=0`（多开逃生正常）。
- **未验证项**：未在实窗中通过双击资源管理器关联 `.xlog`/`.trp` 文件触发端到端转发打开（相对路径解析与入队逻辑已由单元测试覆盖）。
