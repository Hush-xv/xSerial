# Trice 2.0 与 MCAP 独立验证

**结论**　建议下一步只把离线读取接入 xSerial。开发期自动分配 ID 和本地按构建标识选字典可行。分享默认带事件缓存，接收方可直接看文本。实时连接前仍要解决固件如何可靠上报构建标识。当前实现没有改动 V5.7 主程序或 MCU 工程。

## 复现

使用 Windows x64、Rust 2024、Python 3.12 和现有 psutil 7.2.2。从仓库根目录执行。该目录自带独立 Cargo 工作区和锁文件。原生依赖 zstd 需要可用的 C 编译工具链。

从 [Trice v2.0.0 发布页](https://github.com/rokath/trice/releases/tag/v2.0.0) 获取 trice_tool_windows_amd64.zip，保留许可。压缩包 SHA-256 为 `56927faa598e6e166ce58c29b00a318286cc9e1f79e3e4e9e88ac9339bcbb242`，本机已核对。解压后的程序放在 `target/trice-lab/bin/trice_tool_windows_amd64/trice.exe`。验证入口另核对 exe 摘要。首轮若缺依赖，允许联网时可省去 Cargo 的 --offline。

```powershell
cargo fmt --manifest-path tools/trice-lab/Cargo.toml -- --check
cargo clippy --manifest-path tools/trice-lab/Cargo.toml --release --locked --offline -- -D warnings
cargo build --manifest-path tools/trice-lab/Cargo.toml --release --locked --offline
python -I -B -X utf8 tools/trice-lab/verify.py
```

运行时只启动本轮子进程，监听 IPv4 本机回环临时端口。每次创建独立时间目录，断言失败以非零状态退出，保留已生成的记录。完整通过需要 results.json 中含 F_compact。以下路径为本机最终一轮样本。

```powershell
target/release/xlog-lab.exe view evidence/trice-20261222-103207/sample.xlog
```

## 最终一轮结果

证据位于 `evidence/trice-20261222-103207/`。格式检查、Clippy 拒绝警告、Release 构建及验证入口均退出 0。Trice 版本为 v2.0.0，提交 e72ef07e93f3b8ef49865813a7b8251f3872c1af。相关依据为 [Bind 说明](https://github.com/rokath/trice/blob/v2.0.0/docs/rm/bind.md)、[官方解码测试](https://github.com/rokath/trice/blob/v2.0.0/internal/args/structured_test.go)、[结构化事件说明](https://github.com/rokath/trice/blob/v2.0.0/docs/rm/structured_logging.md) 和 [MCAP 规范](https://mcap.dev/spec)。

|阶段|方法和实测|约束|
|---|---|---|
|0A 自动 ID|生成隔离 C 样本，连续增、改、删调用并重复 Bind。Sample 保持 1000，Status 取 1001，改为 Reading 后取 1002。重复生成产物一致。|删除后当前头文件仅 1 个调用，TIL 和 LI 仍各有 3 项。不能直接用历史字典条数代表有效调用数。Bind 会写入 include。未编译目标固件。|
|0B 离线|复现官方 Go 测试中的经典格式和具名字段两个向量，FILEBUFFER 输出值均为 7，具名字段 x 为 7。未知 ID 16000 无事件，stderr 有警告。|退出码 0 不保证完整。记录诊断和原始流。|
|0C 实时|本机 TCP4 首帧分十次写，其余一次写。附加故障组含非法 COBS、删一字节的短 TREX 包、未知 ID。两组各 16 条有效事件顺序和内容正确，故障组有两条错误和一条警告。|写入边界不保证等于 TCP 接收边界。TCP4 在断流后可能等待，验证程序回收自己启动的解码器。|
|0D 匹配|本地索引重读后，同一条 ID 1000 的二进制按 A、B、A 分别得到 Sample 7、Other 7、Sample 7。缺失或未知标识、错误目录、冒用标识、篡改 TIL 或 LI 都拒绝匹配。|输入为模拟构建标识，依据样本源文件、字典和解码配置生成。校验摘要用于检错，不能证明来源。没有从设备获取标识。|
|0E 回放|MCAP 内嵌 manifest.json、til.json、li.json。原始块和事件各自计时和索引。故障样本 182 B 全量还原并复现三条诊断。每个块组每通道抽取中间索引跳转，核对时间和通道。完整样本另在仅有 sample.xlog 的目录直接查看 16 条。|主机写入和读到 NDJSON 的时间均为主机观测时间。事件不与物理读块强制一一对应。未在第二台机器验证。|
|0F 并发|每路 500 批，每批 100 条，间隔目标 10 ms，每条 10 B。四路各 50,000 条，逐条比对 ID、结构化字段、消息、文件和行号，无错序、缺失或重复。|约 5 秒短测。分路保存后对第 0 路做离线归档，归档未计入并发测量。|

|路|有效事件|P50 / P99 / 最大值 ms|解码进程 CPU 秒|峰值工作集 MiB|
|---|---:|---:|---:|---:|
|0|50,000|1.724 / 5.821 / 28.365|1.4219|16.92|
|1|50,000|1.706 / 5.486 / 18.254|1.5312|16.69|
|2|50,000|1.693 / 5.614 / 14.450|1.2812|16.93|
|3|50,000|1.707 / 6.148 / 22.288|1.3906|17.13|

延迟从调用 sendall 前到 Python 读到整条 NDJSON，含本机调度、TCP 和管道开销。逐条 JSON 校验随后执行。CPU 和工作集仅统计各 Trice 子进程，未计入 Python、Rust 归档或 UI。同负载前一轮各路 P99 为 2.511–2.720 ms，结果有波动。没有测试硬件吞吐、长稳、UI 帧率或极限负载。

## .xlog 策略

同一份 500,000 B 递增计数样本，原始数据每批索引一次。下表三种文件回读后原始 SHA-256 均为 `ead1517858850660595e78606a0488abc723869495d27cbae8afdffc3ee81210`。使用解出的内嵌字典离线重解，NDJSON 也与实时结果逐字节一致。

|文件|字节|说明|
|---|---:|---|
|stress-plain.xlog|8,454,406|未压缩，500 个原始块和 50,000 条事件|
|stress-pack.xlog|1,453,665|Zstd，保留相同事件与时间索引，适合分享|
|stress-compact.xlog|59,461|Zstd，仅原始块、字典和构建信息，查看需重新解码，无法恢复每条事件当时的解码完成时间|

样本重复度高，压缩率不能直接推广到实际日志。文件扩展名和内部通道约定均为实验方案。分享前须考虑历史字典中的未使用字符串、源文件名和路径可能外泄。建议仅携带本次所需词条，位置表可选，并保留原字典与裁剪后字典各自摘要。

## 排查记录和后续边界

- 初轮验证脚本曾选到旧的生成头文件，已改为保留 Bind 的 include 并以其中引用的文件为准。首次创建工程须显式初始化空字典。
- 故障注入最初预期两条 COBS 错误。实际删字节样本仍可通过 COBS，下一层拒绝 7 字节短包，已改为分别检查两类错误和未知 ID 警告。
- 早期无分帧探针中未知 ID 未输出诊断。本轮 COBS 样本有警告，不依赖单一提示判断完整性。PowerShell 捕获外部程序输出曾被本机管道权限拒绝，直接运行查看命令和 Python 内容核对均成功。
- 当前工具仅用于受信的本地小样本，采用批量内存回读。正式接入前需限制文件、解压和单条记录大小，采用有界流式读取。原始数据应先独立入库，缺少字典时保留原文并标记待解码。分离解码器故障和采集生命周期。
- 0G 需另行确认实际固件工程、构建钩子、设备标识传输方式和硬件对象。未执行真实串口、烧录或固件修改。
