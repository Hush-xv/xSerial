# xSerial V8.2 桌面交互与分区绘制

参考只读的 Reasonix-Desktop 工作树（HEAD 4cb73145，工作树有既有改动）。xSerial 复用 V8.0 的 vendor 和许可说明，运行无需母版目录。保留三栏工作区、协议和传输。仅适配本轮四个桌面模块，不携带进程管理、系统采样或特权服务。

## 源码和取舍

- A　V8.1 诊断程序保存在 target/v82/old，源码在 target/v82/before。原有每批 Lab 通知会通过 Console 的 observe(&log) 再通知根视图，vendor/gpui/src/view.rs 对被通知视图的子树重新渲染。该路径说明重复工作的来源，无法单独解释上一版每次尾延迟。
- B　参考 frontend/regions.rs 的 redraw_region_alone。desktop/mod.rs 仅在到期的显示批次通知主窗分区，ui/regions.rs 对已挂载的日志页和缓存日志、趋势、通道、示波器及相关详情独立请求绘制。普通计数合并到原有 100 ms 界面节拍。交互、暂停和异常仍保留原有通知。无新增通信定时器。
- C　ui/menus.rs 适配 frontend/menus.rs 的分隔项整理、可用项导航、边界和子菜单方向处理、动态列表身份复核。主窗口和工具箱按窗口持有菜单，弹出时记录焦点，关闭释放日志临时冻结。列可连续勾选。原生文字编辑剪贴板菜单和参数选择器保留 GPUI Kit 路径。没有移植 Argus 专用菜单命令。
- D　ui/presence.rs、theme.rs 取自 dialogs/presence.rs、theme.rs。入场 96% 到原尺寸，缩放 250 ms、淡入 83 ms。退出时按 167 ms 缩放和 100 ms 淡出，完全透明后移除。设备、列管理、退出与设置放弃确认共享处理。退出期间临时持有显示草稿，遮挡鼠标，业务立即按原流程处理。关闭窗口本身不人为等待动画。
- E　ui/flip.rs 与 shift.rs 适配 frontend/flip.rs。使用实际布局坐标、稳定身份和排序位置，支持中途换位，时长 220 ms。会话、列头、列管理、波形通道按已有排序入口接入。只改变绘制，命中遵循新布局，滚动、缩放和改宽不单独启动排序。遵循现有减少动效偏好。

## F 短测方法

诊断构建 cargo build -p xserial-lab --locked --offline --release --features motion-bench --bin xserial。程序均带 --virtual-pair --motion-bench，按场景补 --million、--simulated-rate 或 --settings-pages。每次约 5 秒数据，400 × 7500 B，18 次操作。百万行预装和设置页走应用内虚拟对连，模拟组直接注入。核对接收长度及逐包内容。采样进程 CPU 含启动，约 75 ms 取一次，峰值工作集单位 MiB。P95 为 render 到绘制回调耗时分位数，各轮取算术均值，不能代替屏幕帧率。独立绘制未经过根回调的工作不一定在此指标中，以进程 CPU 辅助比较。

target/v82 下 old 为 V8.1，new 为第一轮普通分区通知的中间版，final 为独立绘制版。每轮原始文件 motion-<PID>.json、result-<PID>.json。最终对照使用同一批交叉运行的数据，初版和基线探索数据另列，未混入最终版。

|场景|版本|轮次|平均 CPU ms|平均 P95 ms|平均峰值 MiB|
|---|---|---:|---:|---:|---:|
|million|8.1|2|2117.2|5.152|122.50|
|million|8.2|2|2085.9|4.554|123.50|
|simulated-rate|8.1|4|2191.4|5.272|99.25|
|simulated-rate|8.2|4|2222.7|4.780|91.75|
|settings-pages|8.1|2|2429.7|1.204|90.50|
|settings-pages|8.2|2|2429.7|1.343|90.50|

|阶段|场景|版本|PID|CPU ms|P95 μs|峰值 MiB|回调数|字节比对|
|---|---|---|---|---|---|---|---|---|
|探索|million|old|54412|2250|4863|122|556|true|
|探索|simulated-rate|old|40800|1984.375|4628|92|553|true|
|探索|settings-pages|old|3872|2437.5|1634|90|685|true|
|探索|million|new|20536|2593.75|4868|123|593|true|
|探索|simulated-rate|new|43804|1765.625|7287|115|269|true|
|探索|settings-pages|new|54888|2593.75|1570|93|669|true|
|探索|settings-pages|new|34388|2250|1818|115|383|true|
|探索|settings-pages|old|28784|2671.875|1736|91|688|true|
|探索|simulated-rate|old|48700|3187.5|10788|92|466|true|
|探索|simulated-rate|new|52956|2250|4594|93|553|true|
|探索|million|new|26076|2734.375|6865|122|526|true|
|探索|million|old|48880|2843.75|6234|122|530|true|
|对照|million|final|33652|1890.625|3859|125|561|true|
|对照|million|old|41080|2125|5109|123|557|true|
|对照|simulated-rate|old|31188|2218.75|4851|93|553|true|
|对照|simulated-rate|final|52440|1781.25|3975|91|558|true|
|对照|settings-pages|final|29924|2687.5|1566|90|688|true|
|对照|settings-pages|old|56300|2468.75|1345|91|688|true|
|对照|million|old|54948|2109.375|5195|122|551|true|
|对照|million|final|6616|2281.25|5250|122|553|true|
|对照|simulated-rate|final|20272|2765.625|6273|93|519|true|
|对照|simulated-rate|old|11600|1765.625|6322|116|185|true|
|对照|settings-pages|old|32704|2390.625|1064|90|707|true|
|对照|settings-pages|final|52460|2171.875|1120|91|695|true|
|对照|simulated-rate|final|19520|2031.25|4459|91|547|true|
|对照|simulated-rate|old|52528|2703.125|5774|94|548|true|
|对照|simulated-rate|old|34552|2078.125|4143|94|554|true|
|对照|simulated-rate|final|55960|2312.5|4412|92|554|true|

V8.1 模拟组 PID 11600 只记录到 185 次主窗回调，未剔除，追加两对交叉复测。百万行、模拟主窗口 P95 均值分别下降约 11.6% 和 9.3%，CPU 分别变化 −1.5% 和 +1.4%。设置切页 P95 增加约 0.14 ms，CPU 基本不变。样本较少且有波动，不能证明 V8.1 的全部性能回退均已消除。

正式版 cargo build -p xserial-lab --locked --offline --release --bin xserial、cargo test --locked --offline --release --workspace 均退出 0，70 项通过。初次编译暴露 defer 回调签名不符，已改正。实窗自动化一次因前台窗口断言中止，后用独立窗口鼠标消息复核。第一轮 target/v82/sub.png、mouse.png、columns.png、flip-0-*.png、flip-1-*.png 验证子菜单、连续勾选、列排序和弹窗退场。最终版 trend1、busy-menu、trend2、sorted、devices-final、right3、right4、release2 对应收发、菜单、拖动标签、设备管理、日志右键与解除冻结。首次日志右键截图在临时冻结时尚未看到菜单，后续两次可见，未做全帧延迟验证。未逐个验证所有菜单项、波形通道重排、不同 DPI 或所有主题。未测试物理串口。 