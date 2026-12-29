# xSerial V8.0 源码移植记录

母版为 Reasonix-Desktop 的本地工作树，参考提交 5871b2dcd5d20ffe35b311cbebd167a0ddfd83db。xSerial 构建使用项目内副本，不依赖母版路径。

- Cargo.toml 通过 patch.crates-io 引用 vendor 下的 gpui、gpui_platform_windows、gpui_renderer_d3d11。保留 Reasonix-LICENSE 和 THIRD-PARTY-NOTICES.txt，分发前复核许可义务。
- frontend.rs 的窗口创建逻辑适配到 src-gpui/src/desktop/host.rs。保留 xSerial 的会话、关闭保护和刷新策略。
- frontend/shift.rs 适配到 ui/shift.rs，ui/motion.rs 为面板和通知应用绘制位移和透明度。逻辑布局及命中区保持原位。
- frontend/regions.rs 适配到 ui/regions.rs。前台已连接且无侧面板、非专注模式时，秒级状态更新单独通知状态栏。批量接收仍走原刷新路径。未移入系统采样服务或其他业务模块。

## 短测

正式版 cargo build --locked --offline --release --bin xserial。工作区 release 测试 70 项通过。诊断版启用 motion-bench 特性，分别运行 --virtual-pair --motion-bench --million 和 --virtual-pair --motion-bench --simulated-rate。

| 场景 | 起止行数 | 输入与接收字节数 | 输入耗时 | work_us P95 |
|---|---|---|---|---|
| 虚拟对连 | 1000000 → 1040000 | 3000000 / 3000000 | 4989 ms | 5216 µs |
| 模拟注入 | 50000 → 90000 | 3000000 / 3000000 | 5001 ms | 5408 µs |

两次诊断 ok 均为 true。work_us 仅反映诊断记录的工作耗时，无法代表显示器呈现间隔。未做旧版同条件测速、长稳或真实硬件验证。原始输出位于 target/v8-test 下，清理构建目录后需重新生成。
## 第二轮移植与版本对照

本轮沿用母版的弱引用视图、区域独立通知和固定边界缓存。主窗按标题、日志工具栏、左侧设置、实时日志、右侧详情、发送区、趋势、通道、离线页、专注波形及状态栏划分。仅刷新已挂载区域，连接/断开、会话和几何变化仍交由主窗统一处理。输入框菜单、设备选择标记、快捷键键帽和浮层阴影源自 frontend/widgets.rs。输入框沿用 xSerial 的中文文案。保留原有 GPUI Kit 按钮、下拉和多行编辑器，不引入母版业务服务。

### 对照方法

V7.27 使用 target/v8-base 的原始清单、锁文件和前端备份，补入未修改的 crates 和资源。V8.0 使用当前工作区。两个版本均离线构建 Release + motion-bench，探针源码 SHA-256 相同。各使用独立、初始无布局配置的目录。百万行虚拟对连按旧新新旧执行，5 万行模拟注入按新旧旧新执行。未计入准备阶段的预跑。

每次投递 400 × 7500 B，目标间隔 12.5 ms，约 5 秒。探针同时执行 18 次切换会话、开关监视器和折叠侧栏操作，逐包比较内容。CPU 为进程退出前每 75 ms 采样得到的最后一个累计 CPU 时间，包含启动、预填充和校验。峰值工作集为采样所得，含共享页。P95 为每次主窗 render 到末尾画布回调的 work_us 第 95 百分位近似值。区域缓存可跳过主窗回调，回调数不代表显示帧数。未测实际屏幕 FPS、极限吞吐或真实设备。

| 模式 | 版本 | 报告 PID | 接收 B | 校验 | 输入 ms | CPU ms | 峰值 MiB | 主窗回调 | P95 µs |
|---|---|---:|---:|---|---:|---:|---:|---:|---:|
| simulated-rate | v727 | 24008 | 3000000 | True | 5006 | 4406.25 | 113 | 674 | 6864 |
| simulated-rate | v727 | 28352 | 3000000 | True | 5005 | 4750 | 85 | 465 | 17520 |
| million | v727 | 34712 | 3000000 | True | 4989 | 4265.625 | 126 | 737 | 5726 |
| million | v727 | 54504 | 3000000 | True | 4989 | 3078.125 | 118 | 786 | 4080 |
| million | v800 | 3960 | 3000000 | True | 4989 | 1703.125 | 122 | 556 | 3544 |
| million | v800 | 46916 | 3000000 | True | 4989 | 1906.25 | 122 | 558 | 4453 |
| simulated-rate | v800 | 48372 | 3000000 | True | 5013 | 3187.5 | 92 | 538 | 6349 |
| simulated-rate | v800 | 8036 | 3000000 | True | 5005 | 2312.5 | 92 | 553 | 4819 |

每组两次算术平均。百万行虚拟组 CPU 3672 → 1805 ms，工作集 122 → 122 MiB，主窗 P95 均值 4.90 → 4.00 ms。模拟组 CPU 4578 → 2750 ms，工作集 99 → 92 MiB，主窗 P95 均值 12.19 → 5.58 ms。旧版模拟组两次分别为 17.52 和 6.86 ms，波动较大。两组样本有限，仅作本机短时比较。

复测原始数据位于 target/v8-test/v727 和 v800，文件为 result-<PID>.json 和 motion-<PID>.json。正式版链接时原窗口占用旧文件，改用 cargo rustc -p xserial-lab --locked --offline --release --bin xserial -- -C debuginfo=0，退出码 0。窗口启动参数为 --virtual-pair --trend-demo target/xSerial-V727.xlog。工作区 Release 测试 70 项通过。正式窗口实测离线标签切换、三通道趋势、日志更新和发送编辑区展开收起。未逐一验证所有右键菜单和缩放比例。
