# V6.5 高级图形渲染 · 独立验证记录

## 已确认的边界

当前工作区使用 GPUI Kit 1.0.0、GPUI 0.3.0。Windows 显卡清单中 Intel UHD Graphics (32.0.101.6881) 和 NVIDIA GeForce RTX 4060 Laptop GPU (32.0.15.6094) 状态均为 OK。V6.4 的实窗证据见 evidence/v64-check/gpu.png。显卡清单和历史截图都不能代替两张卡各自的创建设备测试。

| 检查点 | 结果 |
| --- | --- |
| 现有应用 | src-gpui/src/desktop/mod.rs 第 1215 行先创建应用，回调内再读取外观。若要决定首次设备，渲染偏好必须在创建应用前可用。 |
| 官方渲染器 | [D3D11Session](https://docs.rs/crate/gpui_renderer_d3d11/0.3.0/source/src/gpui_renderer_d3d11.rs) 的启动和设备重建均调用 DirectXDevices::new。构造参数只控制 DirectComposition。 |
| 设备选择 | [directx_devices.rs](https://docs.rs/crate/gpui_renderer_d3d11/0.3.0/source/src/directx_devices.rs) 按 DXGI 顺序尝试设备，要求 BGRA、特性级别 11.1/11.0/10.1 之一和 StructuredBuffer 能力。未发现公开的强制 WARP 或指定适配器参数。 |
| 恢复边界 | gpui_platform_windows 0.3.0 的 platform.rs 第 482 行与 events.rs 第 1357 行在设备监视或窗口恢复返回错误后会 panic。仅更改设备排序无法保证运行中无中断恢复。 |
| 现有测试 | 单独运行官方渲染器的 directx_atlas 测试，离线解析缺 gpui_bench_metrics，未进入测试。该测试在 WARP 创建失败时可提前返回，不能作为软件渲染验收。 |

## 推荐路线

1. 保留发行版 GPUI 时，显示当前设备和 Windows 图形首选项入口。系统偏好不保证选择结果，以窗口实际报告为准。不要把关闭 DirectComposition 当作关闭硬件加速。
2. 若必须指定设备，先验证仅扩展 gpui_renderer_d3d11 的启动选择点，优先尝试上游接口。将自动、指定硬件和软件渲染作为互斥模式，下一次启动生效。不要在串口通信中主动重启应用。图形偏好错误不应导致字体和主题丢失。
3. 硬件选择记录厂商、设备、子系统与可用的 PCI 位置。相同设备无法唯一匹配时提示并转自动。枚举序号不持久化，LUID 只用于本次会话核对和排除。
4. 指定硬件失败后尝试其他硬件，再尝试 WARP。软件模式直接尝试 WARP，失败时给出明确的硬件恢复入口。所有候选均失败时终止启动并保留原因，禁止循环重启。保留原偏好并单独报告实际设备、回退原因。
5. 启动保护只覆盖图形初始化窗口。区分正常退出、上一实例仍在运行和启动中断。在主窗口首帧成功后撤销标记。运行中设备丢失另做资源重建与多窗口验证，避免把普通程序崩溃归因于显卡。

## 独立验证判据

- 每个候选在独立子进程内创建 D3D11 设备。显式适配器使用 UNKNOWN，WARP 路径使用空适配器和 WARP。回查实际适配器、软件标记和特性级别，身份不符即失败。
- 检查 GPUI 所需能力，使用 BGRA8 离屏目标清屏、复制到可读纹理并按行距逐像素核对。单独记录组合交换链创建结果。离屏通过不代表窗口呈现、字形图集、跨屏及设备丢失恢复通过。
- 模拟设备缺失、子进程异常退出、超时及全部失败，检查候选顺序、有限尝试、无遗留进程和偏好保留。禁止通过重置驱动、禁用显卡或强制真实设备丢失进行测试。

参考 [Argus 适配器选择](https://github.com/Ray-lea/Argus/blob/main/vendor/gpui_renderer_d3d11/src/adapter_selection.rs)、[会话排除](https://github.com/Ray-lea/Argus/blob/main/vendor/gpui_renderer_d3d11/src/device_fallback.rs)、[启动保护](https://github.com/Ray-lea/Argus/blob/main/src-gpui/src/graphics_startup.rs)、[微软 D3D11CreateDevice](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-d3d11createdevice)。
