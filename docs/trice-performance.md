# Trice 性能与边界 · Performance and limits

## MCU · STM32H750 / 480 MHz / 8N1

以下为此前开发板测试汇总，百分比沿用固件报告（显示精度有限）。每种负载 10,000 次。Historical board measurements. Percentages in the README follow the firmware's reported precision. Cycles are per call. Throughput below measures sustained transmission on our test port.

| Payload | Encoder | Mean cycles | P99 | Max |
|---|---|---:|---:|---: |
| tick | my_printf | 7270 | 7876 | 8124 |
| tick | Trice | 2923 | 3412 | 3906 |
| VI | my_printf | 9950 | 10586 | 10824 |
| VI | Trice | 3509 | 3942 | 4380 |
| TVI | my_printf | 13725 | 14316 | 14494 |
| TVI | Trice | 3949 | 4364 | 4800 |

| Baud | my_printf records / ms | Trice records / ms | Reported logs/s | Gain |
|---:|---:|---:|---:|---:|
| 115200 | 4325 / 10036 | 7662 / 10020 | 430 → 764 | 77.6% |
| 921600 | 34008 / 10004 | 59615 / 10002 | 3399 → 5960 | 75.3% |
| 3000000 | 106219 / 10001 | 180975 / 10001 | 10620 → 18095 | 70.3% |

周期节省按 `1 − Trice / my_printf` 估算，吞吐增益按 `Trice rate / text rate − 1` 估算。报告中的整数速率和百分比经过截断，重算会有尾差。All six sustained runs reported zero sender drops and DMA errors. This does not prove receiver integrity.

## 电脑端 · Rust Release

Windows x64 · Intel Core i9-14900HX · rustc 1.100.1 · xSerial 0.1.0-rc.4

内存模拟，预热一次，五轮中位数，每批最多 4096 B。One warm-up, median of five runs. P99 is per batch. No physical port, disk recording or screen rendering in these figures.

| Mode | MB/s | Records/s | P99 µs |
|---|---:|---:|---:|
| NONE | 34.870 | 1,823,082 | 140.6 |
| COBS | 33.657 | 1,593,090 | 216.1 |
| TCOBS | 17.861 | 1,364,375 | 297.3 |
| AUTO | 19.027 | 1,453,391 | 562.3 |

按[开发指南](development.md)准备环境后，在仓库根目录执行。Run from the repository root after setup. Keep the CPU, power mode and fixtures fixed for comparisons.

```powershell
python -B tools/trice-simulator/perf.py
```

保存输出目录中的 perf.json，再用 `--baseline` 传入该文件路径。Compare with a saved perf.json via `--baseline`. See the [simulator guide](../tools/trice-simulator/README.md) for protocol comparisons.

## 对照结果 · Compatibility

本次 42 条合成流全部经过自动识别和虚拟对连。官方 Go 与 Rust 各输出 19,790 条记录，未出现预期之外的差异。结果为 `KNOWN_DIFF`，并非逐字节一致。

The comparison covered 42 synthetic streams, including automatic detection and virtual transport. Both decoders produced 19,790 rows. Known differences cover percent signs (#1002), escaped quotes (#1005) and floating-point array formatting (#1048, #1049, #1113). No unexpected differences were found. See the [comparison rules](../tools/trice-simulator/compare.py).
