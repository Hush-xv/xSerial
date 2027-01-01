# Argus-GPUI 母版同步

## 0.1.0-rc.3 · Argus-GPUI-Public 增量

母版 `f3735e3f0d1ad5033cbe4357068047833dc546f7`。按提交增量合并，保留本地补丁。

- `vendor` 取 `3723cb55..f3735e3f` 的差异，包括静止图表修复、前景区域缓存、翻转缓冲检查、深度缓冲、绘制内存回收、辅助功能和按页滚动。保留本地 IME 上下文、布局优先帧、光标绘制、纹理和子像素定位接口。
- 组件按 `18d31542`、`4857d85b`、`ac572075` 及后续滚轮与搜索修复适配。保留现有两包结构，直接调用本地 GPUI 接口。页面滚动先查 `ScrollEvent::page_delta()`，保留日志视口的 85% 步长。
- 窗口起始位置与最小尺寸继续使用 xSerial 的 `visible_bounds()`。未引入任务管理器、任务栏小组件或独立进程表。未改动 Prism 参数与帧时钟。
- 对照使用独立 `--virtual-pair` 窗口和 `ARGUS_GPUI_FRAME_TRACE=1`。阶段 4 仅统计成功提交，阶段 0 可能在一次绘制中出现多次。应用提交、WGC 源帧和回调各自统计。`tools/window-probe/roi_trace.py` 默认裁剪，`--full` 要求从原点给出完整捕获尺寸，最多预留 1536 MiB，仅作两秒诊断，不能替代全窗 V3 验收。

## 0.1.0-rc.1 历史基线

母版 HEAD `976e724689b40947c1037bc541cdcad137e94985`。组件库按随后已提交的 `a44f2bf53220c9551e80c6545595655be59fcd19` 快照复核，未引入之后变动的工作树。以下指纹按相对路径排序，拼接每个文件的路径、空格、LF 归一化后的 SHA-256 和换行，再取 SHA-256。仅包含 Rust、HLSL 和 Cargo.toml。

|目录|文件数|同步前已一致|母版指纹|
|---|---:|---:|---|
|vendor/gpui|134|129|`d0b52595625177a54f42f9ba1ee7789adf4b6ad32c204178b352d2d280ab3b76`|
|vendor/gpui_platform_windows|37|31|`b6734a509e744fe91340ec2c4534418c5bab1357613259e5f3ba7a1d73b0632e`|
|vendor/gpui_renderer_d3d11|43|40|`b6acdb27451370757f1c370996f596df7e1ac1e687edc5f6349bdee3b9745db1`|
|crates/argus-gpui-kit|18|0|`5bfea9fbf27ff124f805ca8c23151545824aeaf5f255e8f767803bfd0bccf841`|
|tools/window-probe|10|0|`e73bde60e3cd2d1594f670430711f587e8f5d425241edfe9c76330612738ccf9`|

## 合并边界

- GPUI 补入 app.rs 和 argus_home_window.rs。保留 assets/argus_coverage.rs 的原始图像构造、platform.rs 和 window.rs 的设备纹理接口。
- Windows 同步 frame_clock、单测、platform、window 和平台导出。events.rs 使用 accept_posted，保留本地 IME 计时。
- D3D11 同步 argus_renderer 和 compositor_clock，保留 directx_atlas.rs 设备贴图。
- 仅引入通用组件与窗口诊断。通信、Trice、日志引擎及 Argus 系统监控业务均不参与。

## 接入及验证边界

- 主窗口显式关联实体与窗口，Windows 会话和显示器通知只控制绘制。锁屏、息屏与远程桌面切换未实测。
- argus-gpui-kit 的 17 个 Rust 文件与 a44f2bf5 快照一致。保留原许可证，清单适配本地工作区。文本和 Trice 波形布局菜单的「通道与排序…」使用母版的浮窗、勾选、分组和拖动动画。应用前核对来源、轨道与通道。原来的图内合并操作保留。
- 独立 window-probe 仅移植帧时间、区域采集和延迟诊断。独立锁文件避免将母版 Windows 依赖带入应用。记录只针对指定 PID 与 HWND，每帧最多 262144 像素，达到 320 帧、裁剪越界或采集失败须舍弃。没有移植母版的进程栈采样与进程控制。
- 构建通过，退出码 0。主程序使用 `cargo build --offline --locked --release -p xserial-lab --bin xserial`。探针使用 `cargo build --offline --locked --release --manifest-path tools/window-probe/Cargo.toml`。主程序 SHA-256 为 `0E74880AC25E3BFE3C805B5CF7833FE16BD222D65F427BFEAF9825644FBEFCD5`，对照为 `86759804B0514810BFAC1EA69D24A711C10C0908377A2CE2DF5AE86035D529F3`。
- 定向测试通过（退出码 0），主应用库 118，组件库 11，Windows frame_clock 16，serial-app 20，serial-core 15，trice-protocol 2，prism-core 4，探针 1。沙箱内命名管道和 DLL 初始化受限，受影响项在获准环境中重跑。D3D11 整库单测依赖缺失的 image/test-support，未通过编译。另用 rustc --test 对 compositor_clock.rs 链接已构建的 windows 0.62.2，单独运行原有窗口测试 1 项通过，不代表整库通过。
- 使用独立 --virtual-pair 与 --trend-demo 窗口。检查轨道排序、最后一路保护、恢复与 Esc。截图见 target/argus-rc1/final-tracks。弹窗 WGC 返回 0x80070057，改用可见区域静态对照，未验收拖动动画的逐帧连续性。未对离线 Trice 浮窗做同等实窗测试。

## 逐帧结果

120 Hz，窗口 1500 × 980，DPI 144。按悬停、编辑、发送 12345678、切到 VIRT2 的顺序执行。帧提交间隔以 ARGUS_GPUI_FRAME_TRACE 的阶段 4 成功事件计算，不等同于屏幕显示间隔。每种组合短测一次，不能据此推断长期性能。

全窗 V3 采集使用 WGC。默认 FFV1 出现编码队列溢出。另在采集进程内使用无损 libx264rgb，保留原 12 帧队列和 CRC 检查。new25、new26、new27 的 58、263、228 帧解码及 CRC 一致，但关键区间最大源间隔分别为 466.64、41.67、41.67 ms，且区域跟踪被截断。首组未获得前台焦点。new28 和部分复测有队列错误，不作为合格证据。采集报告位置由各目录 actions.json 的首项指向。120 Hz 的 12.5 ms 判据未放宽，均衡模式本身也可能因较低的目标帧率超限。整窗验收未通过。

局部复测使用母版探针 record，先收帧后写 PNG。可见但非前台，窗口消息定向投递，取日志区域 (528,164) 489 × 365，时长 2470 ms。测量值单位 ms。最长提交间隔计入切页后 460 ms。悬停只计进入编辑前的连续提交。

|样本目录|主题与节奏|帧数|悬停 P95|最长提交间隔|最长 WGC 间隔|TX → RX 帧号|
|---|---|---:|---:|---:|---:|---|
|oldROI26|原版黑曜深流畅|242|10.92|42.47|41.66|201 → 202|
|newROI26|黑曜深流畅|240|10.19|35.40|33.33|199 → 200|
|newROI28|暖白流畅|234|11.52|34.67|33.33|198 → 199|
|newROI25|黑曜深均衡|183|17.07|41.32|41.67|147 → 148|
|newROI27|暖白均衡|169|19.81|34.68|33.34|129 → 130|

四组新版本逐帧检查了 826 张 PNG 的尺寸、裁剪和日志首行像素，核看 TX 与 RX 交界帧，末尾连续 35 至 40 帧的方向和内容稳定。最长提交间隔内仍有 Windows 帧回调，间隔前后 25 ms 范围内所采日志区域图像一致。该结果不覆盖其他区域或未采集到的帧，无法判定整窗无卡顿。

### 前台聚焦的独立长间隔

newFront26 在悬停、编辑、发送和切页检查点均为前台，采集 211 帧，181 → 182 切换 TX/RX，悬停 P95 为 11.04 ms。进入编辑后最长提交间隔 157.63 ms，同时 WGC 源帧间隔 149.99 ms。vendor/gpui_platform_windows/src/events.rs 的 update_ime_enabled 从阶段 82 到 83（启用分支）用时 145.22 ms，区间内仍有阶段 0，直到调用返回才出现阶段 2。旧版 oldFocus26 切页前失焦，暖白 newFront28 未取得焦点，均不作全程前台对照。

禁用录像的独立虚拟窗口复测，统计成功配对的 82 → 83 启用分支，单位 ms。每次失焦即停止，未写出的跟踪尾部不纳入。imeOld26 首次 106.94，随后 11.04。imeNew26 首次 181.58，随后 7.70、10.77。imeNew28 首次 8.25，随后 3.96、3.66。说明原版也可能在首次启用输入法时停顿，去掉视频编码后仍可复现。样本不能归因于特定输入法、驱动或新框架。母版也在绘制回调末尾同步调用 ImmAssociateContextEx。保留原有中文输入路径，未绕开合成提交或添加等待。后续应对照首次关联、候选框定位、跨窗口合成提交和焦点恢复，另做前台复测。
