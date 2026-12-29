# xSerial V8.1 通用交互框架

母版为 Reasonix-Desktop 70ca50ac。沿用 V8.0 的 GPUI 宿主、局部刷新和许可说明。仅在 xSerial 中适配。未更新底层依赖、串口传输、Trice 协议和 B + C2 日志引擎。

## 适配与检查

- A　离线操作核对原数据和筛选投影，过期菜单不再操作新结果。设置保存失败时保留临时效果、提示重试，退出确认默认取消。
- B　从 frontend/widgets.rs 的 OpenSelect 适配参数列表，GPUI Popover 管理弹出位置与外部关闭。方向键、Home、End、前缀定位后按 Enter 提交。保留自定义波特率以及独立的命令菜单。
- C　section_rail、settings/cards、hotkey 对应 ui/settings/rail.rs 和 shortcuts.rs。Ctrl+, 打开设置，覆盖四页 14 项，可搜 FPS 或 GPU。按项恢复、字号步进、未应用计数。快捷键仅作用于应用实时工作区，支持 F6–F9 搭配 Ctrl、Shift 和 Ctrl+Alt+字母，保留旧编号。
- D　dialogs/frame、scrim、toasts 对应 ui/dialogs.rs。共享遮罩，短提示合并、悬停暂停，重要错误保留。保留原有录制保护。
- E　从 frontend/shift.rs 移植实时变换与动画调度，使用窗口局部动画帧推动设置页和右侧面板。沿用动画偏好。快速切换时从当前变换续接。
- F　正式编译 cargo build -p xserial-lab --locked --offline --release --bin xserial 与 cargo test --locked --offline --release --workspace 均退出 0，70 项测试通过。独立目录模拟保存目标是目录，移开阻挡后重试，重启核实缩放与快捷键。截图见 target/v81 下的 search、key-select、confirm、failed、retry、restart、dark-applied 等 PNG。首次自动化等待两秒没找到窗口，在同一进程重试成功。没有操作真实串口、修改系统 DPI 或做长稳测试。

## 短测

两版均启用 motion-bench，参数 --virtual-pair --motion-bench，逐组追加 --million、--simulated-rate 或 --settings-pages。每次 400 包 × 7500 B，约 5 秒，逐包比较内容。百万行和设置页使用应用内虚拟对连，模拟组直接注入。每次触发 18 次操作。前两组切换会话、监视器和折叠状态，第三组切换设置页。主窗组波动较大，追加两轮交叉测量。未剔除任何样本。

CPU 为进程累计毫秒，含启动，每 75 ms 采样至退出前。峰值工作集单位 MiB。P95 为各轮从 render 到绘制回调的工作耗时分位数，设置组只统计设置窗口。该数值不能代表屏幕帧率或输入到显示延迟。原始文件见 target/v81/{old,new}/{motion,result}-<PID>.json。

|场景|版本|轮次|平均 CPU ms|平均 P95 ms|平均峰值 MiB|
|---|---|---:|---:|---:|---:|
|million|8.0|4|2101.6|4.785|123.25|
|million|8.1|4|2382.8|5.098|122.50|
|simulated-rate|8.0|4|2195.3|4.973|92.75|
|simulated-rate|8.1|4|2363.3|8.993|92.25|
|settings-pages|8.0|2|2023.4|1.135|90.00|
|settings-pages|8.1|2|1835.9|1.109|90.50|

|场景|版本|PID|CPU ms|P95 μs|峰值 MiB|字节比对|
|---|---|---|---|---|---|---|
|simulated-rate|new|20732|1765.625|3721|93|true|
|million|new|2324|2765.625|5479|122|true|
|simulated-rate|new|24152|1968.75|4389|92|true|
|settings-pages|new|27728|1765.625|1115|90|true|
|simulated-rate|new|32080|2546.875|5275|92|true|
|million|new|3508|2468.75|5392|123|true|
|simulated-rate|new|44568|3171.875|22588|92|true|
|settings-pages|new|48172|1906.25|1103|91|true|
|million|new|54568|2046.875|3976|122|true|
|million|new|6380|2250|5544|123|true|
|million|old|24096|2625|6246|122|true|
|simulated-rate|old|28784|2671.875|6649|93|true|
|simulated-rate|old|31592|1890.625|3979|92|true|
|million|old|33424|1984.375|4409|124|true|
|settings-pages|old|42480|1937.5|1131|91|true|
|settings-pages|old|48440|2109.375|1139|89|true|
|simulated-rate|old|49692|2078.125|4674|94|true|
|million|old|55692|2171.875|4546|125|true|
|million|old|56020|1625|3939|122|true|
|simulated-rate|old|8188|2140.625|4592|92|true|

设置页 CPU 均值降约 9%，百万行组增加 13.4%，模拟组增加 7.7%。模拟组 PID 44568 在多个操作阶段出现耗时升高，P95 为 22.588 ms，其他三轮为 3.721–5.275 ms。未定位原因，不能认定达成主窗性能目标。建议在相同负载下分段采集布局、日志绘制、面板动画和系统调度耗时后再决定优化位置。