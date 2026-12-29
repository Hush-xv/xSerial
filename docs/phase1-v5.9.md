# V5.9 · Trice 工具箱

## 体验

在工作区运行 `target\v59\release\xserial.exe --virtual-pair --trice-sample`。只有这两个参数一起使用才预填独立样例并打开工具箱。正常会话从日志工具栏「Trice → 工具箱…」进入。窗口绑定打开时的会话，切换目标时先关闭工具箱再从目标会话打开。原有「演示数据」使用 V5.8 内置字典，与工程生成的字典分开。

1. 工程页选择 C/C++ 源码根目录、独立输出目录和可信的官方 Trice 2.0.0 工具。样例在 [tools/trice-demo](../tools/trice-demo/main.c)，仅用来演示 ID-free 日志绑定，未附带 MCU 运行库。工程须已写入 Trice 调用，普通 printf 不会自动转换。
2. 「扫描并预览」会执行选中的程序，在临时副本上运行 bind。确认模板与变更后回工程页「生成 ID 和字典」。源码或映射变化会要求重新预览。可通过「打开已有工程…」选择以前的输出目录，恢复路径及最近字典，工具路径沿用本机设置。
3. 「字典与 ID」以当前版本为目标，选对比基准后可筛选新增、移除、变更及位置差异。Ctrl+F 检索 ID、等级、模板、文件名。条目数包括历史保留的 ID，位置来自 li.json，行号对应加入 sidecar 引用后的源码副本。Trice 会保留部分历史位置，不能据此判定调用仍存在。
4. Trice 面板「加载字典…」选择 manifest.json 自动匹配。选 til.json 或 li.json 时手动指定，同目录 til.json 必需，li.json 可选，有清单则同时校验。工具箱加载后可先浏览再手动应用。手动模式仅用于缺少标识的旧流，版本未经验证。收到冲突标识会停止解码。恢复自动匹配或改用正确字典时，保留的原始流会重新解析。
5. 选择 XLOG 作为字典来源可显式登记内嵌字典。常规打开 XLOG 不登记。分享前检查日志、历史字符串和源码路径。完整会话保存仍沿用 [V5.8](phase1-v5.8.md) 的格式与容量限制。手动解码的无标识日志重新打开后仍提示版本未经验证。

## 编译前集成

GUI 和命令行共用一个生成入口，命令行无需启动图形界面。以下 PowerShell 示例从发行目录执行。

```powershell
.\xserial-trice.exe preview --src .\TriceDemo --out .\TriceOutput --tool .\trice.exe
.\xserial-trice.exe bind --src .\TriceDemo --out .\TriceOutput --tool .\trice.exe
```

先手动生成一次，再在「编译集成」选择 Keil、IAR、GNU Make 或 CMake，复制命令到编译前步骤。路径按照当前机器生成，机器变化后重新配置。构建必须在返回非零时停止。Make 的 OBJECTS 和 CMake 的 app 必须替换为实际目标。检查增量构建依赖，首次生成、新增或移除源文件后重新核对工程文件列表。

- 使用输出目录下 `current/src` 的源文件编译，避免同时编译原文件。将 `current/generated` 放入头文件路径。保留 Trice 运行库、编译器配置及工程外部依赖。工具箱不改 IDE 项目文件、不烧录。仅复制常见 C/C++ 源码、头文件、inc、inl、ipp，其他资源需在构建工程中单独提供。输出目录与源码目录不可互相包含。
- `current/til.json` 保存模板映射，`current/li.json` 保存位置，`current/manifest.json` 保存源文件摘要、字典摘要和解码参数。自动 ID 从 1000 向上分配，最高 16383。首次可用源码根目录的 til.json 和可选 li.json 初始化，后续以上次生成结果为准。请备份并随工程保留映射，不要编辑生成副本。
- 在固件日志流最前发送 `current/generated/xserial_build.h` 定义的 `XSERIAL_BUILD_RECORD`，长度用 `sizeof(XSERIAL_BUILD_RECORD)`，包括结尾的零字节。该标识覆盖扫描源码和字典，不代表最终固件二进制哈希。它是 xSerial 的额外协议约定，需在固件侧另行接入。解码仍为小端、单记录 TREX / COBS 整数子集，不支持默认 TCOBS、浮点、动态字符串或加密。
- 生成过程使用输出目录锁。绑定、校验、入库任一步失败均不发布新副本。旧版本保留在 history 中，包括源码副本，历史目录会随版本增加占用磁盘。若发布中断，请检查 history 后再构建。相同输入且生成文件摘要未变时保留 current 时间戳。最多扫描 5 万项，单个源码最多 16 MiB、合计 256 MiB，每份字典最多 4 MiB，外部命令超时 120 秒。

## 本机运行与复现

`cargo build --locked --release --target-dir target/v59 --bin xserial --bin xserial-trice` 构建两个程序。另将可信的 trice.exe 与其许可证放到同目录，将示例源码目录复制为 TriceDemo。工具箱依赖官方工具生成，普通收发和已有数据解码无需运行它。

默认仓库位于用户本地 xSerial 字典目录。当前开发目录的程序继承 Windows 低完整性标签，无法在常规临时目录创建文件。此次体验版使用同目录空标记文件 `xserial-trice.portable`，预览和字典库 `trice-dictionaries` 使用程序所在的可写目录，不修改权限。编译命令行和 GUI 需使用同一仓库，两个目录模式不自动迁移。

## 本轮验证

- 用独立 main.c 执行预览、生成和重复生成。原文件摘要一致，ID 1000–1002 稳定。修改第二条模板后新增 1003，旧映射仍可查询。空工程、嵌套输出目录及重复 ID 均被拒绝。空工程失败前后旧 manifest.json 的 SHA-256 一致。
- 用 CMake + Visual Studio 2022 编译主机程序，程序包含生成的 xserial_build.h 并输出记录。首次和修改模板后的输出逐次与对应清单匹配。未链接 MCU Trice 运行库。Keil、IAR 和 GNU Make 的模板未在相应构建环境执行。
- 由 VIRT2 向 VIRT1 发送示例工程标识和三条 COBS 报文，109 B 解出构建信息、Sample 23、Queue depth 96、Timeout 470 ms。错误字典停止解码，重新加载清单后恢复 4 条。另用单独 til.json 解出 10 B 无标识数据，ID 100，count=7。
- 检查了字典搜索、版本差异、XLOG 提取、文件选择取消和既有工程打开，实窗覆盖浅色、深色及窄窗。未验证其他 DPI、屏幕阅读器、真实 MCU 工程或真实端口。实窗验证只使用本地虚拟对连。
