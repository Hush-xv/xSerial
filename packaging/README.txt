xSerial 完整版  •  Windows x64  •  0.1.0-rc.4  •  2027-01-01

快速开始

1. 把整个文件夹解压到可写的本地目录。请保留 assets 和 licenses，不要在压缩包内直接启动。
2. 双击 xserial.exe。首次使用的预设为暖碳深、默认背景与伙伴。查看串口数据时，伙伴会为日志让出空间。
3. 选择串口并检查波特率、数据位、校验位和停止位，核对目标后再连接。使用 USB 转串口设备时，请安装设备厂商提供的驱动。
4. 没有设备也可以在程序目录打开终端，运行 .\xserial.exe --virtual-pair，在两个虚拟端口之间收发。
   运行 .\xserial.exe --virtual-pair --trice-demo 可查看内置 Trice 样例。

主题和数据

Ctrl+, 打开设置。“Prism 光效”可选择壁纸，在“伙伴互动”展开舞台可依次预览 62 个动作。
极光视频随包提供，默认不启用。可在 Prism 光效中选择极光。如希望降低负载，可以关闭本机极光视频，或使用静态壁纸。视频播放需要 Windows 媒体组件。Windows N 版如缺少 mfplat.dll 或 mfreadwrite.dll，请通过系统可选功能安装媒体功能包并重启。
程序不要求安装 Codex 或 Rust。不要单独移动或重新压缩两条极光视频，程序会校验所有三份媒体文件。
更新前请备份自己的设置和字典。请勿用本包的 xserial.appearance.json 覆盖已有个性化设置。
转发时请使用原始压缩包。使用后的目录可能含串口信息、历史记录、字典和个人配置。

Trice

实时解码请导入与目标固件匹配的字典，可选 til.json 或同目录包含 til.json、li.json 的 manifest.json。
xserial-trice.exe 是工程集成工具。Trice 工具箱所需的 trice.exe 2.0.0 已放在主程序旁。
保留 xserial-trice.portable 可让字典库保存在同目录的 trice-dictionaries 下。部分其他应用数据仍使用系统用户目录。
生成工程字典前请使用受信任的源码，并指定与源码目录互不包含的独立输出目录。

来源和许可

界面基于 GPUI 和 Argus。Prism 的光学、壁纸和伙伴交互已适配到 xSerial 的 Rust 与 GPUI 界面。
Obsidian Prism © 2026 RMvdesi    https://github.com/RMvdesi/obsidian-prism
Codex Prism · XiGuaOhh          https://github.com/XiGuaOhh/codex-prism
本版保留上游署名和通知。2026-12-28 修改包括串口任务映射、光学效果、伙伴动画、日志保护和分发预设。极光的三份素材按原样收录。
本项目独立开发，与上游作者及 OpenAI 无隶属关系，未获其背书。
xSerial 尚未为自研部分另行授予许可。第三方代码、移植和修改部分及资源保留各自适用的许可、署名和声明。本说明不限制这些许可已授予的权利。
Codex Prism 的 GPL-3.0 许可及声明见 licenses/Codex-Prism，GPUI 和 Argus 的 AGPL-3.0 文本见 licenses/vendor 和 licenses/crates。
Trice 工具来自 https://github.com/rokath/trice/releases/tag/v2.0.0 ，许可见 licenses/Trice。
第三方组件信息见 licenses/Rust-dependencies.txt、Rust-licenses.zip 及 vendor 子目录。
分发方应同时提供与本版本对应的 xSerial-Source.zip。源码包内有构建说明。请保留相应声明并查阅各组件的许可和无担保条款。
