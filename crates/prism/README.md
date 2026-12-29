# prism-core

对照 [Codex Prism 0.4.6](https://github.com/XiGuaOhh/codex-prism/tree/efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1)。
上游运行时脚本注明 GPL-3.0-only。Rust 构建不需要 Node 或上游工作区。

|上游|本库|范围|
|---|---|---|
|scheduling.js|scheduling.rs|用显示周期分频，原版 12 个样本、92 ms、22%、2 次降档与 5 次恢复。宿主直接提供刷新周期。按请求的周期计算负载，避免将 30 FPS 背景误判为过载。|
|config/schema.mjs|config.rs|保留 xSerial 现有序列化字段与设置分组|
|optics/glass.js|glass.rs|圆角矩形法线、直边深度、折射幅度。按实际纹理尺寸采样，单编辑器单份缓存。|
|optics/ripple-core.js|field.rs|CPU 与 HLSL 共用 62 个 7 × 15 字格的覆盖率数据，Windows 按 1 至 2 倍缩放从系统字体生成，缓存间隔为 25%。字体不可用时使用 alphabet.rs。Windows 优先使用 ripple.hlsl，field.rs 保留 CPU 回退。未做 WebGL 逐像素等价校验。|
|mascot-companion.js|companion.rs|本地装饰绘制子集|

GPUI 适配层管理输入、窗口激活与回调代次、媒体、颜色合成及纹理。串口和日志不依赖本库。

## 回归

在仓库根运行 `cargo test --locked -p prism-core`。可另用 `node crates/prism/reference.mjs <可信上游仓库路径>` 核对固定提交的 JavaScript 输出。
测试快照每行依次是输入 Hz、采样序号、图层、上游检测的 Hz、档位、分频。Rust 对照仅验证最后一项，负载升降另有单测。更新上游时审查调度函数及依赖，更新版本、提交号和快照，复核差异后再做虚拟对连采集。

附加快照 optics.txt 包含 128 个字符索引和 100 个玻璃法线采样。测试按上游 8 位通道量化容差，核对 Rust 浮点坐标。完整 Node 对照请传入可信本地仓库目录，标准输入模式只校验 scheduling.js。
CPU 回退字符图集用五个色阶组和 32 档透明度，面积 434 × 1440。GPUI 复用同一张纹理并按字形裁剪。输入框折射缓存键包含目标纹理尺寸、逻辑尺寸、圆角和有效强度。静态背景只在时钟到期或相关交互失效时重建。

## D3D11 波场

Windows 本机构建通过 src-gpui/build.rs 和 SDK 的 fxc 编译 vertex、advance、glyph 三个入口。
ripple_gpu.rs 使用两个 R32G32B32A32_FLOAT 网格（高度、速度、传播速度、余辉）交替积分，网格间距 7 × 15，步长 1/600 秒，每次最多推进 50 ms。
CPU 和 GPU 共用 600 Hz 波源时钟、最多八个独立波源、6 Hz 激励、边缘阻尼、空间湍流和余辉。混合、HEX、二进制通过同一份字形表选择。构建时在 OUT_DIR 生成 HLSL 字形常量，避免两端分别维护。
空白区有字符时在同一 GPU 通道合成动态地平线。其他场景使用 CPU 背景场。发送框在自身背景上预合成壁纸与光场，分离双向模糊和折射，再按圆角路径合成边光和任务流光。光场不采集桌面或其他窗口。光谱颜色来自内置主题或壁纸派生的四种颜色。字体栅格、采样分辨率、噪声和颜色混合与 Chromium 存在差异。
绘制使用同设备的延迟上下文和一张 BGRA 表面。执行后恢复 GPUI 上下文，复制到已分配图块，标记内容发生变化。平时不从 GPU 回读。
设备或尺寸变更时重建资源，创建或更新失败时使用 CPU 图集。
工作区中的 GPUI 和 D3D11 补丁为可选图块更新接口，其他后端默认拒绝。升级时需一起检查图块新鲜度、颜色通道和图像释放路径。

启用进程级 ARGUS_GPUI_FRAME_TRACE 后，记录 81 表示提交了一次 GPU 图块复制，值为像素数。82、83 分别为切换 IME 关联的开始和结束，值为是否启用。不要将 81 或 Present 返回等同于实际屏幕显示。详细数据见 [实窗复测](../../docs/prism-gpu-timing.md)。
