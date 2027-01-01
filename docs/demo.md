# 无硬件演示 · No hardware required

从 [Releases](https://github.com/Hush-xv/xSerial/releases) 下载 Windows x64 ZIP，完整解压后在程序目录打开 PowerShell。Run one command at a time from the extracted folder. VIRT1 and VIRT2 are an in-memory pair.

| Command | 观察点 / What to check |
|---|---|
| `.\xserial.exe --virtual-pair --trice-demo` | 查看解码结果、ID 和原始包。Inspect decoded text, IDs and packet details. |
| `.\xserial.exe --virtual-pair --trend-demo` | 移动共享游标，双击定位日志。Move the shared cursor and double-click to locate the source. |
| `.\xserial.exe --virtual-pair` | 在 VIRT1 发送 hello，切到 VIRT2 查看接收。Send hello from VIRT1 and check RX on VIRT2. |

## 一次尖峰 · Find the spike

![Synthetic replay illustration](telemetry.svg)

这是依据样例绘制的动画示意，游标速度仅供演示。Animated illustration of the sample, with illustrative cursor timing.

1. 下载 [telemetry.csv](telemetry.csv) 的原始文件，在虚拟模式中用日志工具栏的文件夹打开。Download the raw CSV and open it using the folder button in virtual mode.
2. 选中 V 的数值，右键添加到曲线。对 I 重复一次。Select the numeric value of V and add it to the plot via the context menu. Repeat for I.
3. 以 1× 回放或拖到第 5 秒。21 条记录中，第 11 条应显示 `V=18.50 I=1.64 seq=10`。At +5 s, check the peak against row 11 of 21.

[Trice 文本预览 / Text preview](trice-samples/Trice-preview.txt) 是已格式化的示例。Use the Trice command above for actual binary decoding.
