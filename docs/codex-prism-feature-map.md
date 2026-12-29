# Codex Prism 0.4.6 功能地图与 xSerial 还原边界

本次核对 [上游源码快照](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/package.json)、[运行时装配清单](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/bundle-compiler.mjs#L11-L21)、[设置页](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/dock-views.js#L102-L104)、[配置约束](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/config/schema.mjs)、[示例配置](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/config.example.json) 和 [使用说明](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/README.zh-CN.md)。以下是静态源码分析，未在原客户端逐项操作。默认值指该快照的出厂配置，不代表某台电脑的偏好。帧率和时长是调度目标或配置值。

**如何读清单**　原项目有外观、壁纸、动效、伙伴、系统五个页签。24 个运行脚本和 6 份样式负责窗口内功能，另有宿主工具。75 个末级配置字段中含图库索引等数据，不能当作 75 种特效。还有独立存储的热力图、伙伴进度、Wallpaper Engine 偏好，以及由交互自动触发的效果。

## 1　外观、配色和材质

|原名与键|xSerial 对应|底色|侧栏|卡片|正文|默认强调色|
|---|---|---|---|---|---|---|
|黑曜 obsidian|黑曜深|#0E0E11|#09090B|#18191E|#F1F2F5|#76BDEA|
|暖炭 warm|暖碳深|#141413|#10100F|#201F1C|#F5F0E6|#EFB77B|
|冷晶 crystal|琉璃浅|#F4F7FB|#E8EEF6|#FFFFFF|#192237|#2C6AC6|
|暖白 alabaster|暖白|#F6F4EE|#EBE6DC|#FFFFFF|#28211C|#AE5529|

取自 [主样式](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/theme-styles.css) 和 [原生主题生成器](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/native-theme.js)。这些是基础色，合成后的窗口像素还受壁纸、透明度和光效影响。

|能力|实际行为|
|---|---|
|模式与预览|跟随 Codex 明暗，记住深浅各自的偏好，默认黑曜和冷晶。跨明暗点选预览时切到手动。也可用宿主原生配色并保留 Prism 效果。|
|强调色|随主题、钴蓝、鸢尾、琥珀、银灰，深浅色有各自的色值。|
|壁纸智能取色|本地缩图至 40 × 28，视频取一帧。派生强调色和光谱供光标、边光、气泡、面板使用。手选颜色关闭自动取色，恢复取色则回到随主题。无壁纸时用主题色。|
|表面造型|棱镜、柔雾、经典三种消息材质。利落、均衡、圆润三档圆角。气泡、面板、输入框和背景可有不同透明度。|
|标题栏|壁纸向上延伸。通透直接透出，磨砂柔化顶栏，沉浸保留菜单并在悬停、键盘聚焦时提亮。|
|Dot|Codex 小窗口可以共享壁纸。这个选项与字符波纹、点阵背景无关。|
|原生配色导出|按需生成 codex-theme-v1 主题码，可复制或手动选取。含配色和字体，不携带壁纸、动效、伙伴、消息或文件路径。另有[独立离线配色页](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/native-themes.html)。|

## 2　画面如何动起来

|图层|触发与实现|限制或退化|
|---|---|---|
|环境光|输入区上方出现多层柔光，随明暗、光谱、背景取色和时间变化。新对话强度系数 0.96，已有对话 0.69。聚焦加 0.12，流式输出加 0.16，速度系数从 0.85 到 1.45。完成时有约 1.25 秒衰减。|有独立开关，光效总强度默认 78%。静止后可定格。|
|字符波纹|独立背景字符场，包含数字和字母，网格 7 × 15，利用噪声、漂移、波传播、阻尼、鼠标邻域和点击扰动改变亮度与字符。WebGL2 字形图集，另有 Canvas 2D 路径。|关闭、新对话、全部，默认新对话。正常静置仍低频变化，滚动暂停。不会替换正文字符。|
|棱镜边光|输入框与附近的用户气泡有独立的边缘光谱，随指针位置、强度、主题更新，输入区边光也影响伙伴照明。|边光与环境光分开控制。长对话裁剪作用范围，轻量模式保留静态光晕。|
|液态玻璃|按输入框尺寸和圆角生成法线贴图，用红绿通道分别偏移背景的水平、垂直采样，再加模糊、明暗边缘和指针高光。默认折射强度 58%。|关闭动态时高光停止追随。减少透明度时关闭玻璃层。滚动中暂停折射，保留基础材质。无可用折射时只能得到磨砂观感。|
|边界渐隐|对话滚动区域在标题栏、底部编辑器等遮挡边界使用渐隐遮罩，跟随实际位置，避免突兀截断。|依赖背景、光效、动效条件，不应遮住需要逐字核对的串口数据。|
|平滑光标|按正文字高定位，连续输入与中文组词时跟随，换行直接就位。输入时滚入可见区，手动回看不抢滚动。|普通文本域、轻微动效和减少动效用原生光标，保留原生选区及输入法候选框。|
|控件过渡|菜单、滑块、选项、模型选择、发送按钮、浮层、快捷提示随强调色响应。模型列表先确定最终高度，再整体淡入。|简化宿主动效可独立开启，保留键盘和进度反馈。|
|任务流光|任务启动沿输入框走一圈，明确完成后回闪。|错误、手动停止不能显示成功回闪。独立于环境光的完成增强。|

[环境光与交互调度](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/conversation.js#L293-L365) · [波场和字形绘制](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/ripple-core.js) · [玻璃折射](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/glass.js) · [边光](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/rim.js) · [滚动遮罩](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/theme-styles.css#L551-L680)

**容易误判的组合**　环境光关闭时仍能单独显示字符。光效强度归零或启用轻量模式会停用字符场。正常动态字符需要顺滑或灵动，并允许系统动画。新对话有单独的低频时钟，常规约 100 ms，静置约 160 ms，2D 路径约 200 ms，已有对话约 240 ms。指针活跃时还有主动画驱动。这些间隔不代表整窗帧率。

## 3　壁纸和媒体

- **资源**　精选中有极光湾、晚霞、月海、雾岚、暖沙、碧湖六种本地绘制场景，另有 12 秒循环的极光流光视频。壁纸出厂关闭，关闭后保留选择。
- **图库**　精选、本地、收藏、最近四个视图。导入、缩略图预览、点选、收藏、取消收藏、最近 12 项、确认移除。最多 16 个本地文件。移除只处理导入副本与缩略图，保留源文件。
- **格式**　PNG、JPEG、WebP、GIF、AVIF 最大 25 MB，MP4、WebM 最大 50 MB。外部 Wallpaper Engine 是单独通路。
- **光学调节**　底色遮罩 0–90%、景深模糊 0–24 px、面板浓度和气泡浓度各 0–100%、对话遮罩 0–85%。默认依次为 28、3、56、54、18。铺满或完整，左、上、中、下、右五种对齐。
- **播放**　失焦可暂停。内置视频阅读时可切 1080p 30 帧，交互恢复 60 帧，同一播放器按分段衔接。导入的视频尝试限制显示帧率，不能保证降低解码成本。
- **Windows 可选集成**　按需检测 Steam Wallpaper Engine，找不到兼容壁纸时隐藏。支持兼容场景、本地项目和 H.264 MP4。省电模式缓存约 24 秒循环，纯实时模式持续运行独立场景。可切换音频，换壁纸默认静音，偏好单独保存，关闭后回到图库。涉及独立宿主和媒体采集。

[图库实现](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/dock-views.js#L250-L321) · [播放与独立集成说明](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/README.zh-CN.md#L82-L101)

## 4　动效、字体与渲染调度

|选项|原项目策略|
|---|---|
|动效等级|关闭、轻微、顺滑、灵动。尊重系统减少动画和减少透明度。|
|排版|本机界面字体、代码字体、样文预览、代码连字、平滑光标分别管理。|
|自适应帧率|持续掉帧时降低装饰绘制频率。滚动和快速扫过侧栏时减少常规伙伴动画，保留拖动和落地。|
|高刷新率|估算实际动画帧间隔，指针边光和玻璃高光优先，大面积背景低频绘制。|
|长对话|从第 24 轮起重点维护视口附近和最新气泡，降低远处阴影与模糊。保留搜索、选择及布局。|
|深度休眠|不可见或最小化时释放光效、伙伴画布和玻璃纹理，暂停视频。返回后恢复状态。|
|空闲暂停|约 5 秒后定格伙伴和光晕，新对话保留低频字符漂移。|
|阅读节能|内置视频切低帧率轨道，导入素材按条件限制呈现频率。|
|滚动暂停|滚动正文或侧栏暂停视频，输入框内部滚动单独处理。停稳恢复。|
|失焦节能|可见但失焦时暂停装饰和视频，任务状态和计时保留。壁纸另有失焦开关，两个暂停条件都解除才可继续。|
|输入优先|打字和中文选词时暂停视频，推迟新玻璃贴图，输入结束约 300 ms 后恢复。|
|Prism 轻量模式|保留配色、壁纸、光标和伙伴，使用静态光晕，停用动态边光、字符波纹和实时折射。|
|简化 Codex 动效|单独缩减侧栏、正文、编辑区与菜单过渡，不修改宿主偏好。|

[调度源码](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/scheduling.js) · [原项目的性能策略](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/README.zh-CN.md#L155-L201)

## 5　任务与输入区工具

|功能|细节|
|---|---|
|任务识别|根据界面控件、活动标签、辅助功能标记判断工作、编辑、执行命令、测试、待确认、完成、出错、停止，信息不足回到普通工作或待机。|
|顶部任务进度|当前步骤、已用时间、明确可得的文件数或测试结果。按会话和轮次独立计时，跨窗口续计，结束自动收起。|
|任务预览|写代码、测试、待确认三种本地预览，不发消息、不运行命令、不代替用户确认。桌宠工作台、伙伴任务联动与输入框流光各有开关。|
|编辑器增强|发送按钮、模型菜单、推理强度滑块联动配色。附件缩略图常规宽度一行最多六张，溢出横滚，自动滚到新增项，内置移除按钮。|
|上下文胶囊|优先使用宿主圆环，缺失时按可信的最近请求估算。悬停详情，80% 琥珀、92% 红色。窄窗会换位，可单独隐藏原生圆环。|
|缓存命中率|会话累计或本次请求。悬停或键盘聚焦可对照两项比率和用量，Esc 收起。|
|输出速度|TPS 取同轮两次输出累计增量除以耗时，包含等待。按主机和会话恢复最近有效值，内存最多 256 组，缺失显示横线。|
|首页用量热力图|默认关闭。按本地日统计输入、输出、活跃会话，缓存输入只计一次。近 7 天、30 天、全部，保留 365 天。跨窗口临时去重，悬停和方向键读数，可隐藏、暂停和确认清空。它对离线数据不作补算。|

[任务状态](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/task-signals.js) · [进度与流光](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/task-feedback.js) · [输入区增强](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/composer-controls.js) · [热力图和统计口径](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/README.zh-CN.md#L134-L153)

## 6　伙伴及互动

- 紫猫、Clawd、鲸、龙。默认紫猫与 Clawd 双宠。单只、双宠、全员三个预设，或自由编队 1–4 只。点头像增减，拖动名字或左右键排序，点名字选领队。关闭自由编队可回到预设。
- 小巧和标准尺寸，空闲打盹、迷你蟹、全员及逐只冬装、打字落雪。落雪与冬装独立。像素舞台处理拖动、抛接、落地、叠放、碰面和避让。
- 任务动作预览有敲键盘、庆祝、抱头。停止时点头。工作台还会出现终端、键盘、测试护目镜和待确认举牌。领队负责主要任务动作。
- 九个主动互动入口为摸摸、甜甜圈、咖啡、叠叠乐、抛高高、小剧场、做计划、换班、打个盹。另有点击、长按和拖动。
- 昼夜自动或 11 种摆件，分别是台灯、灯笼、蜡烛、篝火、水晶、星光瓶、仙人掌、沙漏、咖啡、书堆、黑胶。
- 亲密度分 5 级，经验门槛 0、30、90、200、360。18 项互动图鉴包括轻触、抚摸、甜甜圈、咖啡、唤醒、叠叠乐、抛接、彩虹猫、标点、敬礼、小剧场、交接、复制代码、水波、完成任务、导入壁纸、碰面、迷你蟹。各有经验与冷却，含物种限定隐藏项，本地保存进度。

[伙伴设置及交互](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/dock-views.js#L404-L551) · [等级和图鉴](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/bond.js#L14-L47)

## 7　面板、系统和宿主工具

- **操作**　标题栏棱镜图标或 Alt+Shift+P 开关。Esc 关闭，数字 1–5 切页，方向键导航，编辑时避让快捷键，关闭后恢复焦点。右键隐藏页签，可撤销或在系统页恢复，系统页始终保留。
- **尺寸**　左缘拖动 380–560 px，双击恢复 424 px，键盘可步进调宽。图钉固定，空间充足时正文让位，窄窗转覆盖。面板采用独立样式作用域，含确认框、提示条、滑块、分段选项、预览卡、键盘焦点反馈。弹簧曲线模块提供快速、弹跳、默认、柔和、微动、指示器六种预设。
- **系统**　总开关保留偏好，语言自动、中文、英文，恢复默认保留图库和收藏。另有快捷键说明、版本、来源、GitHub 和赞助入口。
- **安装维护**　通过本机调试接口连接 Codex 窗口，管理启动入口、自动挂载、守护、状态、健康检查、界面契约探针、停止、卸载及还原。Windows 有开始菜单图标修复和更新恢复。与原生主题导出分开。
- **界面更新**　手动检查，兼容时替换界面脚本和样式，确认窗口通过检查后保存，可离线回退一次或重置为安装包界面。后台、依赖、资源和入口变更需完整安装。

[面板宿主](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/prism-dock.js) · [系统页](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/dock-views.js#L705) · [命令行](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/bin/codex-prism.mjs) · [热更新与还原](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/README.zh-CN.md#L238-L260)

## 8　xSerial 对应实现与适配边界

下表按调用路径区分已接入的功能和适配差异。[本轮验收清单](prism-parity.md)记录了场景与证据。运行条件见 [xSerial 的 Prism 光效](prism-desktop.md)。原版专属的会话、安装和更新工具不计入桌面主题的缺项。

|区域|xSerial 已接入|适配与取舍|
|---|---|---|
|[主题与配色](../src-gpui/src/desktop/ui.rs#L125)|四套 Prism 主题，可单独设置跟随系统时的深浅预设。壁纸强调色传入主按钮、选中态、焦点环和光谱。|普通主题可选叠加光效，默认关闭。预览与光效使用宿主配色，保留控件与日志语义色。|
|[整窗](../src-gpui/src/desktop/ui/prism/optics.rs) 与 [标题栏](../src-gpui/src/desktop/ui/caption.rs)|主窗在后台分别采样壁纸与光场。面板、日志和发送框底色独立可调。标题栏支持实色、磨砂、通透和沉浸。|主窗背景按场景限制分辨率。侧栏与弹层使用背景模糊副本，弹层保留不透明底保护下方日志，测量图保留原有表面。|
|[日志区](../src-gpui/src/desktop/ui.rs#L3368)|空白文本区显示波纹和伙伴。收到数据或切到 HEX 后保留壁纸，为日志叠加专用底色。侧栏动画期间显式指定日志视口尺寸。|保留日志与选区的原始绘制，不在数据上叠加字符动画或渐隐。|
|[发送框](../src-gpui/src/desktop/ui/prism/optics.rs) 与 [光标](../src-gpui/src/desktop/ui/prism/caret.rs)|按窗口位置采样共享背景帧，应用模糊、折射、边光、高光、任务流光和光标跟随。|折射仅采样应用自己的壁纸与光场。需验证中文组词、滚动和任务异常分支。|
|[字符场](../crates/prism/src/field.rs) 与 [着色器](../crates/prism/src/ripple.hlsl)|CPU、GPU 共用字形与光谱混色公式。按全场波高判断静止，GPU 异步查询。余辉独立衰减，启动双波带短时光谱增强。|字符、星云、指针和波峰分别控制能量。缩放缓存上限为 2 倍。系统字体栅格化与浏览器可能有差异。|
|[壁纸与设置](../src-gpui/src/desktop/ui/settings/optics.rs)|六套分层风景与缩略图、流光、本地文件、填充或完整显示、五向定位、收藏、最近使用、遮罩、柔化、分组重置。动图和视频按需解码，静音循环。|支持读取本机 Prism Spectrum 双码流及缩略图，缺少资源时可用轻量流光。Wallpaper Engine 需要独立集成。|
|[控件动效](../src-gpui/src/desktop/ui/motion.rs)|标题栏任务状态与发送框流光可独立设置，设置页可以本地演示结果。常用按钮、工具图标、下拉菜单、抽屉和选中指示器使用弹簧响应。|保留原有命中范围、选中和发送时机。|
|[伙伴](../crates/prism/src/companion.rs) 与排版|1 至 4 只伙伴、自由编队、拖抛、工作台、摆件、打字落雪、9 种主动互动、5 级成长和 18 项图鉴。界面、日志、发送框分别选字体。|原生像素图与动作按 xSerial 工作流重绘。下表附录中的 `codeLigatures` 仅代表上游默认值。xSerial 全应用关闭可选连字，保留列宽、原始字符及语义色。|

### 回归验收顺序

|步骤|目标与检查|失败判据及处理|
|---|---|---|
|A 配色和表面|并排比较四主题的标题、侧栏、日志、发送区和浮层。优先黑曜深、暖白。检查默认、悬停、禁用、选中和焦点。|若标签融入选中底、正文对比不足、行高变化，回到局部颜色和容器修正。|
|B 光效与交互|从发送区向上绘制环境光，空日志显示字符场。比较静置、移动、点击、聚焦、输入、滚动和失焦。分开验证总强度、边光、字符与轻量开关。|出现正文变形、遮挡或选择失准则限制为背景层。字符使用独立缓冲，禁止修改原始日志。|
|C 玻璃可行性|先在可控条纹背景上对比关闭、低、高强度，确认轮廓附近条纹真实位移。再验证指针高光与减少透明度。|仅变色或模糊应标为模拟玻璃。检查折射是否仅作用于发送框背景。|
|D 运行状态|文件发送、导出、重解析等长任务可借用顶部进度与单次流光。用模拟成功、取消、失败对照，切换会话检查归属。|逐包闪烁、取消误报成功、计时串会话均需撤下对应映射。|
|E 性能与降级|原版、静态、动态同窗口对比空闲、虚拟对连、长日志滚动、IME、最小化恢复，记录帧间隔、CPU、GPU、内存和收发字节。|若装饰带来持续整窗重绘或影响收发，降低装饰频率或缩小范围。不得降低接收、存储和解析频率来补偿。|

**需单独决定的范围**　背景图库、视频、智能取色和像素伙伴属于独立模块。Codex 对话用量、模型选择、Dot、脚本挂载、更新和快捷方式管理属于原宿主功能。可借鉴信息组织，不应默认为 xSerial 增加这些宿主依赖。上游标明 GPL-3.0-only，本清单仅作行为与设计对照，未复制运行时代码或资源。

## 附录 A　示例配置字段全表

按原始顺序展平，保留上游默认值。空数组、文件标识等属于状态数据。热力图、伙伴经验与外部壁纸集成另有存储。

|字段|含义|默认值|
|---|---|---|
|`enabled`|总开关|`true`|
|`language`|界面语言|`"auto"`|
|`themeMode`|明暗模式|`"auto"`|
|`darkPalette`|深色偏好|`"obsidian"`|
|`accent`|强调色|`"follow"`|
|`autoTint`|智能取色|`true`|
|`liquidGlass`|液态玻璃|`true`|
|`glassStrength`|折射强度|`58`|
|`intensity`|光效强度|`78`|
|`ripple`|字符波纹范围|`"home"`|
|`dockWidth`|面板宽度|`424`|
|`hiddenTabs`|隐藏页签|`[]`|
|`keepOpen`|固定面板|`false`|
|`lightPreset`|浅色偏好|`"crystal"`|
|`motionLevel`|动效档位|`"smooth"`|
|`smoothCaret`|平滑光标|`true`|
|`performanceMode`|轻量模式|`false`|
|`adaptiveFps`|自适应帧率|`true`|
|`freezeOnScroll`|滚动暂停|`true`|
|`longChat`|长对话优化|`true`|
|`blurSaver`|失焦节能|`true`|
|`inputPriority`|输入优先|`true`|
|`onDemand`|空闲节能|`true`|
|`smartVideo`|视频降帧|`true`|
|`nativeExport`|原生主题复制入口|`true`|
|`dotBackground`|Dot背景|`true`|
|`contextCapsule`|上下文胶囊|`true`|
|`hideNativeRing`|隐藏原生圆环|`false`|
|`cacheHitRate`|显示缓存率|`true`|
|`cacheScope`|缓存统计范围|`"session"`|
|`outputTps`|显示TPS|`true`|
|`immersiveTitle`|沉浸式标题栏|`true`|
|`titleStyle`|标题栏材质|`"veil"`|
|`deepSleep`|深度休眠|`true`|
|`highRefresh`|高刷新率|`true`|
|`taskFlow`|任务流光|`true`|
|`taskIsland`|顶部进度|`true`|
|`petWorkbench`|伙伴工作台|`true`|
|`reduceCodexMotion`|简化宿主动效|`false`|
|`cornerStyle`|圆角|`"balanced"`|
|`bubbleStyle`|气泡材质|`"prism"`|
|`ambientGlow`|环境光|`true`|
|`uiFont`|界面字体|`"default"`|
|`codeFont`|代码字体|`"default"`|
|`codeLigatures`|代码连字|`true`|
|`wallpaper.enabled`|壁纸开关|`false`|
|`wallpaper.kind`|资源类型|`"none"`|
|`wallpaper.scene`|场景键|`""`|
|`wallpaper.library`|本地库|`[]`|
|`wallpaper.favorites`|收藏|`[]`|
|`wallpaper.recent`|最近使用|`[]`|
|`wallpaper.file`|文件键|`""`|
|`wallpaper.name`|名称|`""`|
|`wallpaper.mime`|媒体类型|`""`|
|`wallpaper.dim`|底色遮罩|`28`|
|`wallpaper.blur`|模糊半径|`3`|
|`wallpaper.panelAlpha`|面板浓度|`56`|
|`wallpaper.bubbleAlpha`|气泡浓度|`54`|
|`wallpaper.convOverlay`|对话蒙版|`18`|
|`wallpaper.fit`|填充方式|`"cover"`|
|`wallpaper.position`|对齐方式|`"center"`|
|`wallpaper.pauseOnBlur`|失焦暂停视频|`true`|
|`mascot.enabled`|伙伴开关|`true`|
|`mascot.species`|主伙伴|`"cat"`|
|`mascot.size`|尺寸|`"md"`|
|`mascot.sleepOnIdle`|打盹|`true`|
|`mascot.taskReactions`|任务联动|`true`|
|`mascot.group`|预设阵容|`"pair"`|
|`mascot.customTeam`|自由编队|`false`|
|`mascot.lineup`|出场顺序|`[]`|
|`mascot.minis`|迷你蟹|`false`|
|`mascot.winter`|冬装开关|`false`|
|`mascot.winterPets`|换装名单|`["cat","clawd","whale","dragon"]`|
|`mascot.snow`|打字落雪|`false`|
|`mascot.habitat`|摆件|`"auto"`|

## 附录 B　运行时文件索引

|文件|职责|
|---|---|
|[optics/spring.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/spring.js)|弹簧缓动预设|
|[optics/ripple-core.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/ripple-core.js)|字符波场与地平线光晕|
|[optics/rim.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/rim.js)|输入框与气泡边光|
|[optics/caret.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/caret.js)|光标运动|
|[optics/bond.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/bond.js)|伙伴经验和图鉴|
|[optics/winter.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/winter.js)|冬季效果|
|[optics/rig.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/rig.js)|像素姿态和碰撞|
|[optics/color.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/color.js)|色彩分析|
|[optics/glass.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/glass.js)|玻璃位移和高光|
|[scenes.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/scenes.js)|静态场景|
|[spectrum-loop.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/spectrum-loop.js)|极光视频分段播放|
|[reading-frame.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/reading-frame.js)|导入视频显示限帧|
|[wallpaper-engine.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/wallpaper-engine.js)|外部壁纸集成|
|[smooth-caret.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/smooth-caret.js)|编辑器光标绑定|
|[mascot-companion.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/mascot-companion.js)|伙伴舞台|
|[scheduling.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/scheduling.js)|帧调度与可视范围|
|[task-signals.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/task-signals.js)|任务状态提取|
|[task-feedback.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/task-feedback.js)|任务反馈|
|[composer-controls.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/composer-controls.js)|输入区控件和用量|
|[conversation.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/conversation.js)|对话区光效与交互|
|[native-theme.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/native-theme.js)|原生主题编码|
|[dock-views.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/dock-views.js)|五个设置页|
|[prism-dock.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/prism-dock.js)|面板宿主和导航|
|[runtime-entry.js](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/runtime-entry.js)|挂载与生命周期|
|[theme-styles.css](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/theme-styles.css)|主界面材质|
|[composer-controls.css](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/composer-controls.css)|编辑器控件样式|
|[task-feedback.css](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/task-feedback.css)|任务状态样式|
|[optics/dock-tokens.css](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/dock-tokens.css)|面板设计变量|
|[optics/dock-layout.css](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/optics/dock-layout.css)|面板布局|
|[dock.css](https://github.com/XiGuaOhh/codex-prism/blob/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1/src/runtime/dock.css)|面板控件样式|
