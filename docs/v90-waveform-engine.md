# V9.0 · 高性能波形渲染引擎（对标 `Reasonix-Desktop a70b709b` + `charts/`）

## 1. 架构与目标

本批次以 `Reasonix-Desktop` 为母版，源码级移植**高密度波形极值保留**、**原始采样测量**、**多线程分带光栅化（`BandPool`）**与**两阶段 GPU 纹理缓存**到 `xSerial`，全面替换 `scope_panel`（实时/离线 Trice 示波器与全局概览条）与 `trend_panel`（实时多通道数值趋势与 44 px 缩略曲线）中的 UI 线程同步 `PathBuilder` 矢量化路径。

严格守住边界：零新增外部 crate，`Cargo.lock` 保持未改，保留现有界面布局、通信架构、Rust 原生 Trice 解码器及 B + C2 日志引擎，未操作物理串口或系统环境。

## 2. 核心改动

| 模块 | 实现内容 | 文件 |
| --- | --- | --- |
| **原生原始像素纹理构造** | 在本地 `vendor/gpui` 已有 Argus 覆盖图补丁上补充 `RenderImage::from_raw_coverage`（Windows 单色 1 B/px R8 覆盖率图，显存减至 1/4）与 `RenderImage::from_raw_bgra`（多色叠加模式零 PNG 编解码直出） | [argus_coverage.rs](../vendor/gpui/src/assets/argus_coverage.rs) |
| **高密度极值保留与原始采样测量** | 完整移植母版 `waveform::nearest`（同时间戳取末次观测含缺失、等距取较早）、`waveform::measure`（含缺失区间仍按原始有效样本精确输出 `min/max/mean/valid/missing`）、`waveform::reduce_run`（保留视口外两侧相邻端点，按像素列输出 `[first, min/max 按时序, last]`，将顶点数硬上限在 `<= 4 × pixel_width + 8`） | [waveform.rs](../src-gpui/src/desktop/waveform.rs) |
| **多线程分带光栅化与常驻线程池** | 移植母版 `BandPool`（常驻温热线程池、`MAX_THREADS = 8`、`BANDS_PER_THREAD = 2`、5 s 空闲回收、零帧内线程创建），实现无额外 crate 抗锯齿圆帽线段 + 垂直渐变填充 + 孤立采样点分带光栅化与 `AtomicBool` 协作取消 | [raster.rs](../src-gpui/src/desktop/ui/charts/raster.rs) |
| **两阶段 GPU 纹理缓存** | `prepare_cached`（`canvas` prepaint 阶段 O(1) 哈希查表，命中零遍历/零光栅化，未命中异步后台光栅化）+ `paint_prepared`（paint 阶段 `window.paint_image` 单次精灵绘制，首帧 80 ms 有界等待防闪烁，旧纹理立即 `window.drop_image` 释放，LRU 上限 64） | [cache.rs](../src-gpui/src/desktop/ui/charts/cache.rs)、[mod.rs](../src-gpui/src/desktop/ui/charts/mod.rs) |
| **示波器与趋势图接入** | `Scope::LIMIT` 提升至 `65536`；`scope_panel` 主波形与全局概览条、`trend_panel` 实时轨道/缩略图/总览条全部切至两阶段缓存光栅化；`scope_panel` 测量与统计面板切至 `waveform::nearest` / `waveform::measure` | [scope.rs](../src-gpui/src/desktop/scope.rs)、[scope_panel.rs](../src-gpui/src/desktop/ui/scope_panel.rs)、[trend_panel.rs](../src-gpui/src/desktop/ui/trend_panel.rs) |

## 3. 性能实测对比（Release，1024×256 画布，3 次中位数）

| 样本点数 | 直接逐点单线程 (`direct_1t`) | 极值归约 + 多线程光栅化 (`reduced`) | 加速比 | 极值/尖峰保真 |
| --- | --- | --- | --- | --- |
| **4,096** | 2,439 µs | 2,431 µs | 1.0×（全量原样绘制） | 100% 保留 |
| **65,536** | 13,299 µs (13.30 ms) | 1,583 µs (1.58 ms) | **8.4×** | 100% 保留 |
| **262,144** | 42,829 µs (42.83 ms) | 2,281 µs (2.28 ms) | **18.7×**（冷启动峰值达 **20.0×**） | 100% 保留（含相邻正负尖峰与缺失空白） |
| **缓存命中帧（游标拖动 / 悬停 / 静态重绘）** | 全量路径重建 | **O(1) 哈希命中 + `paint_image` 精灵绘制** | 零光栅化 / 零路径三角化 | 与源纹理一致 |

## 4. 验证记录

- `TRICE_EXE=<官方 trice.exe v2.0.0> cargo test --locked --offline --release --workspace`：**134 / 134 全部通过**（`serial-app` 17、`serial-core` 8、`trice-protocol` 11、`xserial-lab` 98），退出码 `0`。
- `cargo build -p xserial-lab --locked --offline --release --bin xserial`：退出码 `0`，0 警告，`Cargo.lock` 未变动。
- 隔离实窗 V2 视觉验证：使用 `--virtual-pair --trend-demo --new-window` 验证实时多通道虚拟串口曲线渲染与抗锯齿效果。
