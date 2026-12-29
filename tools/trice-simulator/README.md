# xSerial Trice PC 模拟器

在 xSerial 根目录运行。日常只需要第一条命令。默认用本地文件和内存虚拟对连，程序不枚举、不打开 COM 设备，不调用烧录工具，不需要 STM32 工程。

| 操作 | 命令 |
|---|---|
| 固定样例、Go/Rust 对照、虚拟对连和协议测试 | `python -B tools/trice-simulator/run.py` |
| 另测 xSerial 应用层自动识别、重解析和 XLOG | `python -B tools/trice-simulator/run.py --app` |
| 从 C 样例重新生成全部输入并测试应用层 | `python -B tools/trice-simulator/run.py --generate --app` |
| 已知正文差异也判失败 | `python -B tools/trice-simulator/run.py --strict` |
| 记录当前性能 | `python -B tools/trice-simulator/perf.py` |
| 同条件复测 | `python -B tools/trice-simulator/perf.py --baseline target/trice-simulator/<基线目录>/perf.json` |
| 单测比较器和异常处理 | `python -B -m unittest discover -s tools/trice-simulator` |

## 本地依赖

Python 3.12、Rust 1.100 及工作区已缓存的依赖。Rust worker 独立锁定依赖，复用根目录 target。所有 Cargo 调用使用 --offline 和 --locked。重新生成 C 数据需要 Windows x64、Visual Studio 2022 C++ 构建工具和 Windows SDK。模拟器直接调用 MSVC 编译测试源，无需交叉编译器。

官方工具使用 [rokath/trice v2.0.0](https://github.com/rokath/trice/releases/tag/v2.0.0) 的 trice.exe。优先级为 `--trice 路径`、`TRICE_EXE`、本机既有 `target/trice-lab/bin/trice_tool_windows_amd64/trice.exe`。默认缓存文件校验 SHA-256。清理 target 或换机后可显式指定可信的本地可执行文件，例如：

```powershell
python -B tools/trice-simulator/run.py --trice "D:\Tools\Trice\trice.exe" --app
```

运行时记录官方版本及二进制摘要。不会自动下载工具，也不会在官方工具缺失时用 Rust 结果冒充参考。官方工具只接收 FILEBUFFER 或项目协议测试使用的离线输入。

## 模拟范围

- `emitter/` 来自 STM32H7X Matrix 的主机替身、trice_test.c 及匹配的 bind sidecar。Windows 临界区、逻辑时钟、有限波形和两条主机线程替代 MCU 环境。#1000 属于 app_init.c，本矩阵从 #1001 开始。修改测试源行号或格式时需同步重新生成匹配的 sidecar 和字典。
- `upstream/` 保留样例随附的 Trice C 编码源文件及 MIT 许可。仅构建副本将 trice.c 的 #warning 转为 MSVC 诊断。测试输出仅写入本次运行目录。
- `fixtures/` 保存匹配的 til.json、li.json 及 42 条二进制流。STATIC、STACK、DOUBLE、RING 分别组合 NONE、COBS、TCOBSv1，另含 BE 大端、FIXED 固定 Cycle、WAVE 182 组波形和 SEQ 一万条连续序号。
- 每组都测 capture 和 edges。前者覆盖无时间戳、重复 ID、16/32 位时间戳、回绕、52 种参数组合及突发发送。后者覆盖 127、128、255、256 字节边界，直接输出另含 TypeX0 文本。10 组直接输出各有一条 threads，逐条比较同一输入，另检查两线程各 256 条序号无重无漏。不同运行允许线程交错顺序不同。重新生成的 capture 和 edges 必须与固定文件逐字节相同。
- Rust 先按明确封帧生成对照行，再逐条核对 42 条流在指定封帧与 Auto 下的记录、原始范围、Cycle 和消费长度。每种模式使用 1、2、3、4、7、16、17、64、256、4096 字节、固定种子随机分块和整流输入。两种模式还核对内存虚拟对连实际收到的分块。自动识别仍依赖正确的字典及字节序。
- `--app` 逐条核对 42 条流的后绑定、切换模式重解析、Auto 快照、紧凑与完整 XLOG 回放、原始 BIN 导出。重生成时使用本轮新输入。原有 4 组 H7 虚拟串口测试继续执行。
- 协议测试另覆盖错误字典、重复 ID 异常、超长包、分段重连、字节增删和翻转后的下一帧恢复。无校验的报文发生合法载荷位翻转时无法保证检出。
- `vectors/` 下 5 组独立输入按 Go FILEBUFFER 和 Rust 虚拟对连逐字段比较。检查有符号文本与无符号命名字段、高位字符、64 位边界、长记录后的跳号、16/32 位时间戳回绕和 counted 的 %s、%x、%X、% X、%q。旧 Text 保持原始字符串，显式 counted 才应用官方显示转义。
- 实际 DMA 掉包、硬件中断及线路时序需要独立实测。此处的虚拟对连复用 xSerial 通信工作线程，不是系统虚拟 COM 驱动。

## 性能报告

`perf.py` 写入独立目录，保留 timing.csv、alloc.csv 和 perf.json。Release 进程在计时前读入样例并编译字典。每项预热一轮后测五轮，报告中位吞吐量、4096 B 分块（含尾块）的延迟分位数和首条事件延迟。SEQ 与 display 使用同一份输入，display 另计算摘要字节数并生成行文本。wave8 订阅 8 个 ID，实际命中取决于 WAVE 样例。计时不含 JSON、GPUI、磁盘读取和虚拟链路。

分配计数在独立构建中统计 alloc 和 realloc 调用。安装了 psutil 时记录计时进程工作集峰值，其他平台可能仅有采样值。基线比较要求输入字节数、记录数一致，每项至少 6 MB/s，低于基线 95% 时退出失败。比较前保持同一机器、相同样本与编译选项，避免同时编译。应用层回放统计单列于回归报告中。

## 结果判定

每次生成独立的 `target/trice-simulator/<UTC>/report.md` 与 `report.json`。各流目录包含 go.jsonl、rust.jsonl、双方 stderr 和 differences.json。行号从 1 开始。生成模式同时保留 generated 下的输入、构建日志及主机程序。程序退出码可直接用于自动化检查。

| 状态 | 退出码 | 含义 |
|---|---:|---|
| PASS | 0 | 比较后无差异，全部所选检查通过 |
| KNOWN_DIFF | 0 | 仅检测到下列可独立验证的正文差异，仍逐条记录 |
| FAIL | 1 | 非预期差异、丢记录、虚拟传输失败、工具或测试失败，或 --strict 检测到已知差异 |

比较顺序、记录数、ID、等级、标签、正文、时间戳位宽和数值、源码位置及整个 fields 对象。Go 的时间戳分隔和前补零、li.json 中路径与文件名的显示差异单列计数。H7 自身不含命名字段，额外运行协议库四组官方向量检查结构化 JSON。严格模式沿用相同时间戳和路径判定，只将已知正文差异提升为失败。

#1002 百分号与 #1005 引号转义只接受确切的双端输出。#1048、#1049、#1113 仅在 Go 输出对应浮点格式化诊断时，按位还原 IEEE 754 数值，并独立按模板精度验证 Rust 的每个元素。任何其他字段差异都会失败。不会跳过整个 ID。

C 发送端在 capture、edges、threads 间继续计数，Go 却对每条文件流从 0xC0 起算。对分段起点，只有预期配置、计数值、次数都匹配的一条 Cycle 提示才单列记录，其余 stderr 判失败。所有诊断保留原文。
