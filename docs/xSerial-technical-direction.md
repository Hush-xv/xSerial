# xSerial 技术调研与架构决策

2026-12-20 · Windows 优先 · 方案稿 · 未进入开发

**建议从空的 Rust 2024 Workspace 起步，界面用 GPUI Kit 1.0.0 默认后端，串口生产路线选 Windows 官方 API 的小型适配层。** 先用现成组件验证日志，再决定要补多少选择、换行和绘制逻辑。若首版接受仅 CTS 门控和手动 RTS，可先用 serialport 做低成本基线。若要求完整 RTS/CTS、可靠取消和驱动错误观测，直接验证原生路线，避免维护两个生产后端。

本报告把“硬件流控”按双向自动 RTS/CTS 理解，优先 Windows 10/11 x64、允许未来闭源分发。它们是设计假设。只读检查了仓库、发布清单、文档和本机源码。下文版本、许可证和实现描述属于查证结果，选型与预算属于建议，吞吐、流畅度、兼容性和资源占用均待测。没有创建工程、编译、运行程序或打开设备。

## 1. 哪些现有工程值得用

### 1.1 三者的实际关系

- **GPUI** 提供窗口、文本整形、GPU 绘制、事件和实体。[独立 GPUI 0.3.0](https://docs.rs/crate/gpui/0.3.0) 于 12 月 9 日发布。**GPUI Kit** 原 gpui-component 仓库现指向 [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit)。[1.0.0](https://docs.rs/crate/gpui-kit/1.0.0) 于 12 月 14 日发布。[默认特性名仍叫 gpui-pre](https://github.com/longbridge/gpui-kit/blob/v1.0.0/crates/kit/Cargo.toml#L19-L25)，实际 [工作区锁定 gpui 与 gpui_platform 0.3.0](https://github.com/longbridge/gpui-kit/blob/v1.0.0/Cargo.toml#L62-L65)，还可看到预发布命名的宏包。不要从特性名推断依赖版本。应用只直接依赖 Kit，保留默认后端，暂不选可选 Fast。
- [安装文档](https://github.com/longbridge/gpui-kit/blob/v1.0.0/website/docs/installation.md) 列出 Windows 10+、VS 2022 C++ 工具与 SDK，该仓库锁定图建议 Rust 1.100+。建议以此做首轮基线，应用提交自己的 Cargo.lock，核对 feature 树、重复 GPUI 类型和 Windows 清单。[1.0 发布说明](https://github.com/longbridge/gpui-kit/releases) 区分 Kit 自有 API 与重新导出的 GPUI API。小版本升级也要复测文本、焦点、缩放和绘图。
- **Argus** 是上层应用。当前 [工作区](https://github.com/Ray-lea/Argus/blob/aa631b7c9ed7e951cb1be222b7ea8eaa3ec3a098/Cargo.toml) 标记 0.9.1，包含 core、service、app、view-logic、更新签名、窗口探针等。[宿主](https://github.com/Ray-lea/Argus/blob/aa631b7c9ed7e951cb1be222b7ea8eaa3ec3a098/src-gpui/Cargo.toml) 已用 Kit 1.0.0，仍替换 gpui、gpui_platform_windows、gpui_renderer_d3d11。[应用服务](https://github.com/Ray-lea/Argus/blob/main/crates/argus-app/src/lib.rs) 同时承载采样、安装和任务等职责。值得借鉴的是把窗口生命周期、应用服务、可独立测试的展示逻辑拆开。
- **参考派生实现（Argus 衍生桌面端）** 的目录仍叫 `argus-*`。调研阶段核对了其 `Cargo.toml`、`src-gpui/Cargo.toml` 与 `Cargo.lock`（Kit 0.12.0，`gpui-pre` 与 `gpui-pre-windows` 0.3.15 走本地 patch）。与标准注册表源码对比可见文本、平滑滚动、场景和列表差异，Windows 补丁说明（`ARGUS-PATCHES.md`）还涉及移动曲线和前景合成。不能直接把它的表现外推到标准 Kit。二者的工作区许可均为 AGPL-3.0-or-later。

| 参考链路 | 可借鉴的机制 | xSerial 的处理 |
|---|---|---|
| `crates/argus-app/src/meter.rs` (35–76) → `src-gpui/src/frontend/pages/live.rs` (980–1115) | 独立运行时、事件有序、合并唤醒、按会话核对、每帧限时消费 | 其命令与事件通道均无界。串口按字节封顶，UI 只消费版本、范围和状态，后台完成索引 |
| `crates/argus-view-logic/src/lib.rs` | 无 GPUI 的纯状态、格式和排序 | 提取选区、视口、检索定位规则，初期放模块 |
| `crates/argus-core/src/chart.rs` → `src-gpui/src/frontend/meter_chart/geometry.rs` (67 起) | 显式缺口、按物理像素列保留首尾及极值，按采样顺序绘制 | 独立实现算法，保留原始字节映射。只在实测需要时增加多级聚合 |

不带入系统采样、提权服务、更新器、KM003C、PD 解码、WDK 大集合、私有渲染补丁。未追溯两应用的完整派生提交史。

### 1.2 模板、串口和日志项目

日期为 GitHub 默认分支抽样提交的 UTC 日期，反映近期活动，不能证明维护承诺。版本取所链清单，应用的版本字段未必是正式发布号。

| 项目与活动 | 核验结果 | 对 xSerial 的价值 |
|---|---|---|
| [官方最小应用](https://github.com/longbridge/gpui-kit/blob/main/website/docs/getting-started.md) · [12-20](https://github.com/longbridge/gpui-kit/commit/98f977dd4f7e128c4037fa71658a9a2816fd0e07) | Apache-2.0，直接用 Kit | **推荐启动方式**。每窗口一个 Root，逐步加入工作区和会话 |
| [freeoxide/gpui-starter](https://github.com/freeoxide/gpui-starter/blob/cf58fd2e242784716efcc9635d0ba837ec6032a6/Cargo.toml) · 12-16 | MIT，0.2.1，Kit 1.0、GPUI 0.3，[说明支持 Windows MSVC](https://github.com/freeoxide/gpui-starter#readme)，standard 含 SQLite 等选项，还有 Git 依赖 | 比 Argus 更接近通用外壳。参考设置、命令与打包，不整套导入。[另一 starter](https://github.com/lassejlv/gpui-starter/blob/main/Cargo.toml) 直接追 Zed Git，排除 |
| [VCLogg2](https://github.com/zhaiyanqi/vclogg2/blob/7bc9f39eace6f47070a9cbd6fac83f6f94e264b0/Cargo.toml) · 12-08 | [Apache-2.0](https://github.com/zhaiyanqi/vclogg2/blob/main/LICENSE)，Kit 固定 0.7.1，0.0.0 是占位符，[Win10/11 x64](https://github.com/zhaiyanqi/vclogg2#readme) | **最适合的日志架构参考**。借鉴 core、data、app 分层和按需读取。其文件作为事实来源，串口需要先建立可靠的采集存储 |
| [Serial Monitor Rust](https://github.com/hacknus/serial-monitor-rust/blob/b766f410b26e4d7ea7a6c234c672d69dd73011da/Cargo.toml) · 06-29 | GPL-3.0，0.5.0，eframe 0.35、egui_plot 0.36、serialport 4.9 范围，另有 Git 分支依赖，跨平台含 Windows | [main.rs](https://github.com/hacknus/serial-monitor-rust/blob/b766f410b26e4d7ea7a6c234c672d69dd73011da/src/main.rs) 分设备发现、串口和数据处理，使用通道和共享锁。参考收发到出图路径，避免 UI 与写入端长时争用同一容器 |
| [Serial Studio](https://github.com/Serial-Studio/Serial-Studio/tree/be510d517e0b537a5d3b164295205bd7222a582b) · 12-19 | Windows 等平台，Qt 应用，[逐文件 GPL-3.0-or-later 或商业条款，另有受限文件](https://github.com/Serial-Studio/Serial-Studio/blob/master/LICENSE.md) | 参考串流、帧、字段和仪表视图的组织，排除其商业功能和 Qt 依赖 |
| [ComChan](https://github.com/Vaishnav-Sabari-Girish/ComChan/blob/b0249d66c4d125377eddbc7609bc7eae665844b8/Cargo.toml) · 12-20 | MIT，0.17.0，serialport 4.9 范围 | 参考终端式串口交互与可选脚本。[dhylands](https://github.com/dhylands/serial-monitor) 另有 Windows 测试声明及 USB 身份筛选示例 |
| [klogg](https://github.com/variar/klogg/tree/25c7de6d8f6da2ce6a00882e5af70b4f331af4c5) · 2024-11-26 | GPL-3.0，Qt，Windows 安装包，直接读盘 | 参考大文件查找与 tail，[发布记录](https://github.com/variar/klogg/releases) 有大剪贴板问题，维护间隔较长 |
| [LazyTail](https://github.com/raaymax/lazytail/tree/9bec5290b69c99a1552a8f7690062ec8f4386192) · 10-11 | MIT，0.10.0，Rust TUI | 参考按行偏移读取、列式元数据和视口渲染。未确认它及 ComChan 的 Windows 发布覆盖 |

**复用边界**　[Zed 编辑器](https://github.com/zed-industries/zed/blob/main/crates/editor/Cargo.toml) 为 GPL-3.0-or-later，独立 [GPUI](https://github.com/zed-industries/gpui#license) 为 Apache-2.0。建议只研究 GPL/AGPL 应用的行为与算法，自行设计实现。Apache/MIT 等依赖也要保留所需许可证、版权与适用 NOTICE，单查字体图标、样例和转接依赖。[Mozilla MPL FAQ](https://www.mozilla.org/en-US/MPL/2.0/FAQ/) 说明文件级义务，若分发 serialport，需安排所覆盖源码的获取及通知。正式发布按实际锁文件、启用特性、资源与分发方式复核，不把仓库首页标签当整包授权。

## 2. GUI 路线比较

发布快照取 docs.rs 和上游清单。以下为 Windows 的能力与成本判断，**没有同机实测排名**。高刷看每帧布局量和数据复制，海量文本看索引、选区和缓存。GPU 加速不能消除 CPU 上的解码、整形和搜索。

| 路线、发布和许可 | Windows、绘制与波形 | 日志、文本与工作区 | 性能、构建与维护判断 |
|---|---|---|---|
| [Kit 1.0.0](https://github.com/longbridge/gpui-kit/tree/v1.0.0) · Apache-2.0 | 原生窗口、GPU、自绘、Plot；中文输入与混合 DPI 待验 | 输入、装饰、虚拟列表、主题、[Dock](https://github.com/longbridge/gpui-kit/blob/v1.0.0/crates/component/src/dock/mod.rs)、标签可组合，跨窗拖出另验 | **首选**。控件覆盖面好，需管好实体失效、文本缓存及完整构建时间。1.0 刚发布，锁版本 |
| [GPUI 0.3.0](https://docs.rs/gpui/0.3.0/gpui/) · Apache-2.0 | 同底层，直接掌控布局、文字、路径和多窗 | 自建控件行为和停靠的工作量大 | Kit 内可局部下沉到 Element，单独改用 GPUI 无法自动解决同一渲染器的问题 |
| [egui 0.38.1](https://docs.rs/crate/egui/0.38.1) · 12-15 · [MIT 或 Apache-2.0](https://github.com/emilk/egui) | eframe 原生多视口，wgpu 或 glow，egui_plot 上手快 | [show_rows](https://docs.rs/egui/latest/egui/containers/scroll_area/struct.ScrollArea.html#method.show_rows) 适合等高行，TextEdit 适合发送，离屏选区仍需模型。[egui_tiles](https://docs.rs/egui_tiles/latest/egui_tiles/) 可评估 | **第二候选**。[官方模板](https://github.com/emilk/eframe_template) 便于对照。即时模式关注活跃帧重算，空闲按需重绘。需额外统一桌面交互与配套版本 |
| [Iced 0.14.0](https://docs.rs/crate/iced/0.14.0) · 2025-12-07 · MIT | [Windows、wgpu 和 tiny-skia](https://github.com/iced-rs/iced)，Canvas 自绘 | 消息驱动、TextEditor、[PaneGrid](https://docs.rs/iced/0.14.0/iced/widget/pane_grid/)、多窗；虚拟文本和搜索自行衔接 | 状态可预测，适合软件渲染回退要求较高的场景。消息需合批。[12-11 开发清单](https://github.com/iced-rs/iced/blob/1778a675d3183f40c2e7cc2ab3234fe03cdba734/Cargo.toml) 已是 0.15-dev，示例要对版本 |
| [Slint 1.19.1](https://docs.rs/crate/slint/1.19.1) · 11-24 | Windows，[多后端与渲染器](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backends_and_renderers/)，图形可定制 | 声明式控件与模型清晰，复杂文本选择、停靠、多窗焦点需验证 | 引入 DSL、构建生成和渲染器选项。[GPL、免版税或商业路径](https://www.slint.dev/pricing)，[免版税桌面条款含署名](https://www.slint.dev/legal/royalty-free/) |
| [Floem 0.2.0](https://docs.rs/crate/floem/0.2.0) · 2024-11-14 · MIT | [Windows、wgpu](https://github.com/lapce/floem)，响应式自绘 | 编辑器、虚拟列表方向贴合，停靠和跨窗交互需补齐 | 细粒度更新有吸引力。[12-19 主干](https://github.com/lapce/floem/blob/2d78cfa6ed202cfbfe8ad60dd007a08ca025d568/Cargo.toml) 仍在动，发布与主干差距增加固定依赖难度 |
| [Tauri 2.13.1](https://docs.rs/crate/tauri/2.13.1) · [MIT/Apache 系列](https://github.com/tauri-apps/tauri#license) | [Windows WebView2](https://v2.tauri.app/reference/webview-versions/)，Canvas/WebGL | 多窗、前端编辑器和面板生态丰富，虚拟 DOM 离屏选区仍需处理 | 可只发视口数据，逐包 IPC 风险高。前后端双工具链，计入 WebView 子进程和离线运行时，不能只比 exe |
| [Xilem](https://github.com/linebender/xilem) / [Vello](https://github.com/linebender/vello) | 实验性应用框架与 GPU 2D 渲染器 | 适合跟踪绘图技术，尚未核实同等桌面组件组合 | 观察项。未做锁版、许可链及 Windows 交付核验，不列入首轮依赖 |

**换框架条件**　先查标准 Kit 在目标显卡、远程桌面、输入法、混合 DPI 和剪贴板上的正确性。若必须长期修改平台层，或同一数据模型的最小视口在排除索引、整形和无效通知后仍达不到预算，再以 eframe 对照。两边都慢时先找共享瓶颈。若只有内置编辑器不合适，留在 Kit 内替换日志视图。

## 3. 日志控件的关键证据

以 **v1.0.0** 的实际源码为准。验证顺序从现有控件到局部补充，避免一开始实现编辑器。

| 候选 | 已核实能力与缺口 | 取舍 |
|---|---|---|
| [InputState](https://github.com/longbridge/gpui-kit/blob/v1.0.0/crates/base/src/input/base/state.rs#L1413-L1490) + [装饰层](https://github.com/longbridge/gpui-kit/blob/v1.0.0/crates/base/src/input/editor/decorations.rs) | 有选择、全选、软换行、搜索和区间装饰。set_value 重置选择与滚动，insert 从光标插入并移动光标。[update_matches](https://github.com/longbridge/gpui-kit/blob/v1.0.0/crates/base/src/input/editor/search.rs#L485-L510) 会把文本转为完整字符串并收集命中 | 发送编辑优先用。接收先验证只读增量更新、保选区、禁用历史及独立搜索。不能由这段搜索代码推出每帧都全量复制 |
| [uniform_list](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/elements/uniform_list.rs) + [文本选区](https://github.com/longbridge/gpui-kit/blob/v1.0.0/crates/base/src/text_selection.rs#L1692) | 等高可见项；Kit 有虚拟内容稳定键与自定义复制投影。公开扩展点不保证自动覆盖尚未渲染的行 | **最看好的接收方案**。文本默认不折行，HEX 每行固定字节数。保留原生文字整形和命中，验证跨屏拖选、滚动和复制 |
| [变高虚拟列表](https://github.com/longbridge/gpui-kit/blob/v1.0.0/crates/base/src/virtual_list.rs#L376-L453) | 可见范围二分，维护逐项尺寸和前缀位置。需测追加、缩放和改宽时重新测量范围 | 用于自动换行对照。若改宽会触发全表计算，改成分块估高、可见块精测，并用首个可见字节锚定 |
| 专用只读 LogView | 若上述组合无法保持离屏选区、解决超长行或满足时延，才补命中、视口与绘制 | 继续用 GPUI 字形布局、焦点、动作、剪贴板和滚动。禁止复制 Zed 编辑器或并行维护另一套通用编辑器 |

**VCLogg2 给出的可复用思路。** [document.rs](https://github.com/zhaiyanqi/vclogg2/blob/7bc9f39eace6f47070a9cbd6fac83f6f94e264b0/crates/vclogg-core/src/document.rs#L2175) 区分增量刷新与重新索引，提供长行文本窗口。[search.rs](https://github.com/zhaiyanqi/vclogg2/blob/7bc9f39eace6f47070a9cbd6fac83f6f94e264b0/crates/vclogg-core/src/search.rs#L111-L145) 有取消和进度，[result_set.rs](https://github.com/zhaiyanqi/vclogg2/blob/7bc9f39eace6f47070a9cbd6fac83f6f94e264b0/crates/vclogg-core/src/result_set.rs#L9-L20) 共享压缩行集合，[log_table.rs](https://github.com/zhaiyanqi/vclogg2/blob/7bc9f39eace6f47070a9cbd6fac83f6f94e264b0/crates/vclogg-app/src/log_table.rs#L640-L686) 分离行选择与文本选择缓存。[data](https://github.com/zhaiyanqi/vclogg2/blob/main/crates/vclogg-data/src/lib.rs) 独立管理缓存生命周期。可借鉴的重点是文档读取接口与可取消查询。文件追加与串口半个字符、半个帧、重连缺口有差异。未证实该应用满足 xSerial 的跨屏选择与并发持续接收目标。

### 3.1 让显示方式独立于采集

1. 每一会话实例和方向维护独立的 64 位字节偏移，块带事件序号和单调时间。文本位置、HEX 单元、协议帧、波形点都能返回原数据区间。跨 RX/TX 的选择用有序区间序列。行号随过滤改变，不能作为永久身份。
2. [encoding_rs](https://docs.rs/encoding_rs/latest/encoding_rs/) 增量处理 UTF-8 和 GBK，记录无效区间。ASCII 高位字节按可见转义显示，发送遇不可表示字符明确阻止或提示，HEX 奇数位、非法字符在入队前报位置。保留跨块 CRLF、拆分字符和末尾未结束行；遇缺口或重连结束旧状态，禁止跨缺口拼帧。GBK 与具体设备的扩展字表需样本对照。
3. 行索引按块保存起始绝对偏移和局部增量，活跃尾行可延展。对无换行二进制流，按窗口分片整形，保留同一逻辑行；横滚也按需取片。缓存键含数据代次、编码、字体、DPI、宽度及高亮版本。全局滚动用整数行和局部像素，验证百万行底部的单行定位精度。
4. 鼠标按下固定锚点，拖出视口自动滚动，Shift 扩选。选择或向上浏览时暂停跟随，继续记录。Ctrl+A 固定当时范围和过滤版本，Ctrl+C 从模型串流生成文本，另给复制 HEX、导出原始字节。剪贴板最终仍可能要求完整分配，大选择先估算，超额提供流式保存并明确告知，不能静默截断。选区被淘汰要明确标记失效。
5. 原始搜索用 [memmem](https://docs.rs/memchr/latest/memchr/memmem/) 等字节匹配，保留跨块重叠。文本搜索在解码后进行，保留到原字节的映射。多关键词评估 Aho-Corasick，正则先限定为单逻辑行，明确[语法限制](https://docs.rs/regex/latest/regex/)。超长行超过搜索预算时明确报告未覆盖范围。查询有版本、快照末端、取消和增量追尾，重搜未闭合末行。高命中率先存行集合，可见行再算匹配区间。多色高亮设重叠优先级，选区和当前命中始终可辨。

### 3.2 终端与波形

- 默认串口日志保留控制字节，禁止设备数据触发剪贴板、链接打开或自动回写。未来 ANSI/VT 终端作为独立投影。[alacritty_terminal 0.26.0](https://docs.rs/alacritty_terminal/0.26.0/alacritty_terminal/) 有终端状态和网格，[清单](https://github.com/alacritty/alacritty/blob/master/alacritty_terminal/Cargo.toml) 为 Apache-2.0，含 Windows 依赖。终端的光标覆盖、回滚缓冲与原始时间线语义不同。[enact/gpui-terminal](https://github.com/enact/gpui-terminal/blob/8c9f11acd65d001676408411d6e25fa9bfe82aea/Cargo.toml) 0.1.0，MIT 或 Apache，锁 gpui-pre 0.3.10，且[有 OSC 52](https://github.com/enact/gpui-terminal)，不直接接入。
- 普通趋势图先用 [Kit Plot](https://github.com/longbridge/gpui-kit/blob/v1.0.0/crates/base/src/plot/mod.rs) 的比例尺、轴和形状。示波器需验证大批点更新、断线、独立轴、光标命中和缩放。若不足，只替换曲线绘制。对照选 [egui_plot 0.39.0](https://github.com/emilk/egui_plot/blob/main/Cargo.toml)，上游匹配 egui 0.38，MIT 或 Apache。docs.rs 部分 latest 缓存仍返回 0.37，实际解析以锁文件为准。
- 降采样按物理像素保首、末、极小、极大并去重排序。1,920 物理像素、8 通道、连续片段最多约 61,440 个列内候选点，另计边界与断点。输出受限不代表扫描成本受限，长历史用分层桶保存时间范围、数量、和、极值与来源。均值用和与计数，游标及导出回查原样本。静态网格、曲线和游标分开失效。缺口不连线。

## 4. 串口决策

| 候选 | 源码事实 | 工程决策 |
|---|---|---|
| [serialport 4.10.1](https://docs.rs/crate/serialport/4.10.1) · 09-08 · [MPL-2.0](https://github.com/serialport/serialport-rs) | [com.rs 65–98](https://github.com/serialport/serialport-rs/blob/v4.10.1/src/windows/com.rs#L65-L98) 同步打开后设置 DCB，再尝试 DTR 并忽略该次设置错误。克隆用 DuplicateHandle，读写超时共用常量。[dcb.rs](https://github.com/serialport/serialport-rs/blob/v4.10.1/src/windows/dcb.rs#L264-L284) Hardware 启用 CTS 并设 RTS Enable | 易做 USB 元数据枚举、基础收发和跨平台对照。不能假定克隆能消除同步句柄串行等待。设置成功也不能证明 MCU 未复位 |
| [tokio-serial 5.5.0](https://docs.rs/crate/tokio-serial/5.5.0) · 06-15 · MIT | [Windows 实现](https://github.com/berkowski/tokio-serial/blob/master/src/lib.rs#L65-L95) 经 [mio-serial](https://github.com/berkowski/mio-serial/blob/master/src/lib.rs) 封装原生句柄，仍依赖 serialport 体系 | 已有异步协议栈时合适。取消 future、底层 I/O 完成、对端收到是三件事。四路本身不足以引入第二套事件循环，锁版后还要检查底层配置 |
| [serial2 0.2.41](https://docs.rs/crate/serial2/0.2.41) · [BSD-2-Clause 或 Apache-2.0](https://github.com/de-vri-es/serial2-rs/blob/v0.2.41/Cargo.toml) | [Windows 发布源码](https://github.com/de-vri-es/serial2-rs/blob/v0.2.41/src/sys/windows/mod.rs#L529-L560) 用 OVERLAPPED、独立超时，硬件模式设 RTS TOGGLE；[主干](https://github.com/de-vri-es/serial2-rs/blob/main/src/sys/windows/mod.rs) 本次已见 HANDSHAKE | 并发读写候选，关注后续正式版本。TOGGLE 按发送状态驱动 RTS，不能当接收缓冲握手。避免为此追 Git |
| [Win32 通信 API](https://learn.microsoft.com/en-us/windows/win32/devio/communications-resources) | 可明确控制 [DCB](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-dcb)、[重叠 I/O](https://learn.microsoft.com/en-us/windows/win32/devio/overlapped-operations)、[通信错误](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-clearcommerror) 及 [CancelIoEx](https://learn.microsoft.com/en-us/windows/win32/api/ioapiset/nf-ioapiset-cancelioex) | **完整需求首选**。采用微软 [windows-rs](https://github.com/microsoft/windows-rs)（MIT 或 Apache-2.0）按需启用 API，unsafe 限于平台模块。成本是句柄、缓冲寿命、竞态和 Windows 专属测试 |

### 4.1 生命周期与失败语义

- 发现和开口分离。注册 [设备通知](https://learn.microsoft.com/en-us/windows/win32/api/cfgmgr32/nf-cfgmgr32-cm_register_notification) 后做初始枚举，合并重复通知，重查 COM 映射。结合实例路径、序列号、VID/PID、接口号与位置。无序列号、同型设备或 COM 复用时要求重新选择。刷新列表不试开端口。
- 离线 → 打开中 → 在线 → 关闭中 → 离线，失败进入占用、配置失败、设备移除等有原因的状态。打开前展示线路策略和复位风险。记录请求参数、驱动回读与实测波特率三层。手动 RTS 与自动握手互斥，DTR 同理。自定义速率被拒绝或回读不同要明确显示，不静默改档。任何库都不能单凭软件保证打开瞬间没有脉冲。
- 每口一个所有者，首版一个工作线程等待读、写、控制与停止事件。每方向先限制一个在途操作，各自持有稳定的缓冲与 OVERLAPPED。读完成后尽快挂下一次读。发送命令冻结会话代次、编码、换行、字节、计划时刻和截止时间。按单调时钟排期，错过周期报告跳过，禁止追发积压。手动、定时、快捷指令和后续自动应答共用队列、校验和停止入口。
- 成功短写仅在同一会话、请求仍有效且边界明确时继续未写后缀。零进展、超时、拔出或状态未知要停止并报告请求量、确定完成量、未知量和系统错误码，禁止整包重试。驱动完成与协议应答分别展示。断开先撤销定时与排队发送，再取消在途 I/O，收齐成功、取消或失败的完成结果后才能释放资源。延迟回调按旧代次归档，不得更新新连接。重连默认待命，必须重新启动发送。
- 设备/驱动溢出、应用队列拒收、记录失败、正常历史淘汰、UI 合帧分别计数。指定单一所有者取通信错误，因为 ClearCommError 会清状态。驱动能告知溢出但数量未知时记录未知缺口，严禁伪造精确字节数。无源端序号时，零应用丢弃不能证明物理链路完整。

## 5. 最小工程与数据流

| 建议位置 | 职责与依赖 |
|---|---|
| crates/serial-core | 纯 Rust。原始块、缺口、时间、分段索引、增量解码、查询和回放数据模型。无设备和 GUI |
| crates/serial-app | 依赖 core。会话状态、调度、队列预算、文件落盘、设置、平台适配及模拟入口。Win32 封装先置于 transport/windows，跨平台或独立复用再抽 crate |
| src-gpui | 组合入口。窗口、主题、命令、日志、发送和状态实体。选区与视口先放无 GPUI 的 view_logic 模块，出现复用或明显编译负担再提取 serial-view-logic |
| 后续 | 第三阶段再设 serial-protocol，只依赖 core，输出帧、字段和样本，禁止解析器直接写设备。assets、docs、tools 按实际产物增加 |

**依赖方向**　宿主 → app → core。模拟、回放和硬件按相同块契约进入，离线失败不能回退到真机。无需全局事件总线、插件 ABI、数据库或独立服务。

**主路径**　每口 RX 完成和 TX 结果 → 带偏移、代次、方向、时间的不可变块 → 有界采集队列 → 分段存储和可读水位 → 索引、协议、搜索各自按游标读取 → 合并通知 → 活跃标签拉取视口。控制与终态另留容量，错误按事件序号定位。原始记录和可见内容分别维护已接收、已入档、已持久化、已索引的边界。长查询不得靠无限持有共享块来绕过内存限制。

| 压力点 | 预算与处理建议 |
|---|---|
| 输入 | 8N1 一字节 10 位，115200、921600、3M、6M 单向理论上限分别为 11,520、92,160、300,000、600,000 B/s。四路 6M 接收为 2.4 MB/s，60 Hz 平均每帧 40 kB。满速双向再乘二。USB 批量到达会放大瞬时压力 |
| 容量 | 每口先试 4 MiB 排队字节和 16 MiB 热历史，四口约 80 MiB，另算索引、文本、GPU、搜索及系统缓存。4 MiB 纯 RX 约 7 秒余量，不能当作阻塞许可。块可先试 16–64 KiB，收到短读即可发布，不等填满 |
| 长录制 | 四路 6M 连续 8 小时单 RX 约 69.12 GB，满双向约 138.24 GB，未含索引。100 万行仅用 u64 行首约 8 MB，但若平均 80 B/行，8 小时 RX 约 8.64 亿行，偏移就有约 6.91 GB。索引也必须分页或分段淘汰 |
| 记录模式 | 默认明确显示有限历史。完整录制由用户选择目录、空间与停止策略。追加分段含版本、长度、校验、时间和方向，索引可重建，恢复只承认完整记录。原始 .bin 导出按端口和方向分开，另存时间及缺口元数据。磁盘满则标明最后可靠位置，停录并保留现场，若继续监看须持续提示 |
| 过载 | 优先停预取和过期检索，波形可降低展示密度。索引落后可从已记录文件追赶。采集队列满且无可用流控时，记录丢弃范围和持续告警，下次可写时先插入缺口。保留独立计数与终态通路。完整录制一旦有洞即标为不完整 |
| UI | 活跃时按显示帧合并，初始每帧 UI 更新预算 2 ms，统计 4 Hz，非活跃标签只更新摘要。无数据无动画时停止循环刷新。只通知日志、状态、曲线中变化的实体；实体拆分效果由测量确认。耗时文件访问、解析、搜索和复制准备均在后台 |
| 多口 | 每口独立限额、队列和序号，共享工作池要公平调度。保存进程单调时间与墙钟关联，合并按单调时间、会话和序号稳定排序。显示块到达时间精度，不推断物理逐字节时间。严格时序分析需外部信号 |

### 5.1 操作路径

- **连接**　紧凑标签标出端口、设备别名、连接与发送状态。当前标签下方固定端口、波特率、参数摘要、连接按钮；展开数据位、校验、停止位、流控及 DTR/RTS。连接失败就地显示原因和可执行操作。切换标签不改变正在发送的目标。
- **观察**　日志占主区域。时间、方向、偏移为稳定列，正文独立横滚。工具条含视图、编码、查找、暂停跟随、清空视图、保存。暂停后显示“仍在接收”和累计量，恢复时跳到最新。清空视图只移动显示起点，历史删除和统计归零独立。单击协议帧或游标反查字节范围。
- **发送**　底部可调高编辑区，显示实际发送字节数、编码、结束符和目标。Ctrl+Enter 限发送区，Enter 换行，输入法组字时拦截发送。定时启动与停止位置固定，停止始终可达。右侧快捷指令可折叠，默认填入，明确的发送动作才写端口。历史持久化可关闭，避免自动保留敏感内容。
- **查找与布局**　Ctrl+F、F3、Shift+F3、Ctrl+A/C 按焦点分派，Esc 关闭查找并还焦，Ctrl+Tab 切标签。波形与协议按需打开到右侧或下方。小窗优先收起辅助面板和次级参数，保留端口、停止和告警。分割位置按 DPI 恢复并限制在工作区内，浮窗后置。
- **视觉**　沿 Kit 明暗主题语义色、系统中文字体和等宽数据字体，使用细分隔线、统一小尺寸控件、固定数字宽度和清晰焦点。RX/TX 用方向字样与两种色调，搜索用琥珀底，丢失用错误图标与文字。底栏固定收发量、速率、积压、缺口与记录状态。目标普通文字对比度至少 4.5∶1；须实测高对比模式、混合 DPI 和键盘顺序。

## 6. 开发顺序与验收

以下是后续工作的建议顺序和放行条件。本轮仅做静态调研。新测试代码、脚本、实际构建和硬件实验均未执行。

| 阶段 | 步骤 → 检查 | 失败判据与处理 |
|---|---|---|
| 0A 标准桌面 | 空 Workspace → 官方 Kit 最小窗口、中文输入、拖动、双屏、主题、焦点、远程桌面、打开第二窗口。检查锁文件、无路径补丁、干净机运行 | 依赖不一致、显示或输入错误先缩到官方示例，确认上游影响。必须私有补丁时启动 eframe 对照 |
| 0B 日志决策 | 同一数据源 → 编辑器 → 等高列表与稳定选区 → 变高列表。检查百万行、持续追加、跨屏拖选、折行、复制、HEX、搜索和跟随 | 选错一字节、选区漂移、每批全量复制或重算、长行卡死均不放行。记录瓶颈后只补缺失层 |
| 0C 采集与存储 | 无界面模拟 → 接入 UI → 四路同步压力 → 故障注入和 8 小时运行。核对输入、保存、导出与回放 | 任何未知静默丢失、越限增长、终态丢失或过期回调污染立即定位对应水位。未通过前不扩功能 |
| 0D 通信 | 校核 Win32 适配边界 → 虚拟串口双向与取消 → 获专项授权后实测设备、速率、线路和拔插 | 驱动不支持就标注设备限制。异常电平、未确认写入或重放立即停止相关试验，保留证据 |
| 1 基础助手 | 枚举、热插拔、参数、线路控制、四种收发格式、换行、定时、快捷指令、历史、时间戳、暂停、搜索、复制、保存、统计、配置 | 逐项核对实际字节与反馈。重启恢复配置，不恢复发送任务。单口产品路径先闭环，底层多口验证已前置 |
| 2 分析 | 多标签、合并时间线、分页索引、正则、高亮、过滤、书签、时间差、原始录制和回放 | 使用相同源数据比对在线和回放的范围、顺序、查询结果。跨缺口或设备身份错误时阻止关联 |
| 3 协议与自动化 | 流式分帧、CRC/SUM/XOR、Modbus RTU、序列、条件触发、限次应答、批量发送 | 分片、粘包、坏长度、坏校验、乱序、超时和循环触发均需验证。限频与总停止共用发送入口。USB 到达时间不足以认定 RTU 线间隔时标明不确定 |
| 4 示波器 | 字段到通道、独立轴、缩放平移、历史、双游标、统计、CSV 与日志联动 | 用已知脉冲、缺口和不等间隔样本核对峰值、均值、时间差和来源偏移。显示降采样不得改变导出或测量 |

### 6.1 建议的统一基准

**固定条件**　同机、同版本数据源、相同字体和可见面积、固定刷新率。记录 Windows 版本、CPU/GPU、驱动、内存、磁盘、电源模式、Rust、锁文件和优化参数。Release 分冷启动、热缓存和稳态，短测至少三轮报告中位与最差值。先测不带 UI 的采集，再逐项打开日志、搜索、高亮、波形，避免把采集或磁盘耗时归给渲染器。

| 证据 | 负载与操作 | 建议判据，均待确认与实测 |
|---|---|---|
| 模拟完整性 | 每路独立已知种子和序号，115200、921600、3M、6M 等效速率，单路与四路，均匀和突发。混入零字节、无效编码、跨块 CRLF、分割字符、长时间无换行 | 同时逐字节核对每路原始数据、方向、顺序与长度。正常条件零丢失、零重复。故意过载时区间或未知缺口与告警正确，不能用总数相等代替内容一致 |
| 软件交互 | 100 万行分别取短行、约 80 B 混合行、长尾分布，另测 1 MiB 单行和纯二进制。首尾跳转、鼠标越屏、换行改宽、Ctrl+A/C、暂停、恢复、搜索无命中与密集命中 | 与独立预期文本和字节切片一致，新增数据不改变已固定选区。大复制超预算明确引导保存。查询取消后迟到结果不得覆盖新结果 |
| 帧与响应 | 60 Hz 屏幕持续滚动并追加，同时搜索、选中、复制。分开记录呈现帧间隔、CPU 更新耗时、输入到可见反馈、读取到显示延迟 | 目标 60 FPS，建议动态场景帧间隔 P95 ≤18 ms、P99 ≤33.4 ms，输入反馈 P95 ≤50 ms，正常跟随可见延迟 P95 ≤100 ms。单列最长停顿与漏帧。静止窗口看空闲资源 |
| 资源与长稳 | 四口 8 小时，分别记录限长历史与持续落盘，周期采样 Private Bytes、工作集、GPU 内存、CPU、句柄、线程、缓存、写盘和索引滞后 | 预热且缓存填满后，各有界池不越限，句柄和线程不随重连增长。建议比较首尾稳态 30 分钟私有字节中位数，增长超过 5% 或持续正斜率需解释与复测。区分文件系统缓存和堆 |
| 故障恢复 | 慢盘、满盘、超额队列、取消查询、退出、占用、部分写入、拔出后旧回调、同型号替换、定时发送中断 | 任务能停止，未完成范围可追溯，无自动重发，其他端口持续工作。恢复文件只读到完整边界，缺口明确 |
| 工程成本 | 同配置测干净构建、只改视图与只改 core 的增量构建、锁文件依赖、冷启动、exe、完整安装包、离线运行时及空闲/高负载 CPU | 分列实测值，保留构建日志、退出码、产物与版本。不得用仓库体积、开发构建或他人演示替代 |

**视觉证据**　后续动态交互按 V2 录制受影响路径并完整逐帧检查，出现闪烁、跳动或完整桌面交付按 V3。至少覆盖 100/125/150/200% 缩放、跨屏、小窗、最大化、明暗、高对比、中文输入、遮挡恢复和多标签切换。检查状态栏宽度、焦点、拖动选区、滚动锚点和错误终态。录屏与性能采样另做同负载对照，避免录制开销污染结论。

**硬件证据**　虚拟串口只能证明软件路径。真机前另列设备与适配器型号、驱动、端口、引脚与电平、接线、允许发送字节和速率、DTR/RTS 初始值与变化、对复位和引导模式的影响、停止条件和恢复步骤，获得专项授权。优先使用隔离回环和可核对序列源。逻辑分析仪记录开口前后及关闭、重连的 DTR/RTS、CTS、TX/RX、必要时 RESET/BOOT，核对实际位宽、全双工及流控。每个型号分别报告不支持、未测和通过。四路模拟通过不能外推到四个物理适配器。

## 7. 决策记录

建议先放行 **0A–0C 的离线验证方向**。正式框架定版看无补丁窗口表现和日志选区正确性；通信定版看流控语义、全双工、错误可见性与取消行为。若新的稳定串口库同时满足这些条件，优先缩减自有平台代码。没有必要在首轮投入插件系统、完整多窗口停靠、独立数据库、示波器渲染引擎或多框架并行开发。

资料限制：本地 PD View 索引查询未成功，已按源码、清单与锁文件复核。部分网页直链或 raw 访问失败，已用 GitHub 文件接口和版本标签核查关键实现。活动日期为单次抽样，未做全量问题统计、所有传递依赖审计或实机兼容认证。
