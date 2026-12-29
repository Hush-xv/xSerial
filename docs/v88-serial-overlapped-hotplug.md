# xSerial V8.8 串口 OVERLAPPED 异步收发、CancelIoEx 与热插拔推送

不新增 crate，不改动 `Cargo.lock`，不修改系统环境、注册表或驱动，未触碰真实物理串口设备。

## 改动内容

- **依赖特性**：[crates/serial-app/Cargo.toml](../crates/serial-app/Cargo.toml) 为既有 `windows-sys = "0.61.2"` 追加内置 features `Win32_Foundation`、`Win32_Security`、`Win32_System_IO`、`Win32_System_Pipes`、`Win32_System_Threading`（`Cargo.lock` 未改动）。
- **Win32 `OVERLAPPED` 异步收发与 `CancelIoEx` 取消（[native.rs](../crates/serial-app/src/transport/native.rs)、[transport.rs](../crates/serial-app/src/transport.rs)）**：
  - `connect` 改用 `FILE_FLAG_OVERLAPPED` 打开 `\\.\COMn`，保留既有 DCB 参数配置、回读校验、流控、超时与 `ClearCommError` 5 类线路异常计数；
  - `Port` 持有独立人工复位事件（`read_event` / `write_event`）与受短锁保护的共享取消门控（`CancelGate`）：`Port::drop` 在锁内先清空句柄再关闭 `File`，`Link::close()` 在锁内读出有效句柄后调用 `CancelIoEx` 并触发取消事件，杜绝句柄关闭复用竞态；
  - `finish_overlapped` 挂起取消时先 `CancelIoEx(h, ov)`，并强制阻塞调用 `GetOverlappedResult(h, ov, &mut transferred, TRUE)` 等待内核彻底放弃对调用方缓冲区的引用后才返回；
  - 写取消或部分写入严格保持既有安全语义（回报已确认字节或“写入结果未知，未重发”），绝不自动重发；读取消在关闭路径正常退出。
- **事件驱动串口热插拔（[native.rs](../crates/serial-app/src/transport/native.rs)、[desktop/mod.rs](../src-gpui/src/desktop/mod.rs)）**：
  - 封装 RAII `PortWatcher`，通过 `CM_Register_Notification` 监听 `GUID_DEVINTERFACE_COMPORT` 到达/移除事件；回调内仅执行无锁 `AtomicU64::fetch_add(1)`，`Drop` 时调用 `CM_Unregister_Notification` 等待在途回调全部返回后再释放计数器；
  - [desktop/mod.rs](../src-gpui/src/desktop/mod.rs) 在 100 ms 节拍检测 `watcher.changed()` 立即触发 `scan(cx)`，并保留 5 秒低频兜底（若系统注册失败则自动回退 1 秒轮询）；仍严格按 `Device.instance` 匹配，不自动切换或写入其他设备。
- **版本号同步**：[desktop/mod.rs](../src-gpui/src/desktop/mod.rs) 将 `VERSION` 更新为 `"V8.8"`。

## 验证证据（模拟与隔离环境）

- **全量单元测试**：`cargo test --locked --offline --release --workspace` 退出码 `0`，**117 项全部通过**（`serial-app` 17、`serial-core` 8、`trice-protocol` 7、`xserial-lab` 85），0 警告：
  - `transport::native::tests::overlapped_pipe_read_write_and_cancel_interrupts_immediately`：验证 Win32 `FILE_FLAG_OVERLAPPED` 双工管道异步读写数据一致，且阻塞读在 `CancelGate::cancel()` 后立即返回 `ErrorKind::Interrupted`；
  - `transport::native::tests::port_watcher_registers_and_unregisters_cleanly`：验证 `CM_Register_Notification` 正常注册与 `Drop` 干净注销。
- **正式构建**：`cargo build -p xserial-lab --locked --offline --release --bin xserial` 退出码 `0`。
- **隔离实窗冒烟**（`target/v88-smoke`，`--virtual-pair`，无残留进程）：`V88_TITLE=xSerial V8.8`，`V88_EXIT=0`。

## 真实物理串口待测清单（未在本机执行）

以下场景涉及真实硬件，需在接入物理 USB-TTL / 开发板后按项复核：

1. **硬件流控（RTS/CTS）阻塞取消**：开启 RTS/CTS 且对端拉低 CTS，发起大包/文件发送后立即点“断开连接”或关闭窗口；预期毫秒级中断退出、界面报告“写入结果未知，未重发”或已确认字节数，不卡死 UI、不自动重发。
2. **USB 串口热插拔响应**：在物理串口页插入/拔出 USB-TTL（含两台同型号 VID/PID 设备）；预期设备列表 < 200 ms 自动刷新，已连接口拔出后明确断连，不会误切到同型号另一台设备。
3. **高波特率双工长稳**：921600 / 3 Mbps 下连续双工收发并开启自动分卷录制，观察链路健康水位、线路异常计数与内存占用稳定。
