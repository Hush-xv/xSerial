# 开发入口 · Developer guide

Windows x64 · Rust 1.100+ MSVC · VS 2022 C++ Build Tools · Windows SDK · Python 3.11+.

从仓库根目录运行。首次联网取依赖，后续锁定离线构建。Run in PowerShell at the repository root. Only the initial fetch needs network access for Cargo packages.

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo test --locked --offline --release -p trice-protocol
cargo build --locked --offline --release -p xserial-lab --bin xserial
.\target\release\xserial.exe --virtual-pair --trice-demo
```

## 模块与排查路径 · Where to start

| Symptom | Entry point | Check |
|---|---|---|
| 字节缺失 / missing input | [serial-core](../crates/serial-core/) | Compare byte counts and retention before looking at rendering. |
| 会话状态 / session state | [serial-app](../crates/serial-app/) · [desktop](../src-gpui/src/desktop/) | Reproduce with VIRT1 and VIRT2 separately. |
| 解码差异 / wrong field | [trice-protocol](../crates/trice-protocol/) | Check framing, dictionary, ID and payload with the [simulator](../tools/trice-simulator/README.md). |
| 选区或波形 / selection or plot | [GPUI](../src-gpui/src/) | Replay the [same sample](demo.md) and compare cursor time to the source row. |

## 合并前 · Before review

```powershell
cargo test --locked --offline --release --workspace
python -B -m unittest discover -s tools/trice-simulator
python -B tools/trice-simulator/run.py --trice "$PWD/packaging/trice.exe" --app
```

最后一项需要官方 Trice v2.0.0。若本地没有该工具，请将路径指向已解压的发行包中的 trice.exe。The optional comparison requires the official tool. Point the command to the extracted release copy if needed. Inspect the generated report for known differences as well as failures.

PR 和 master 推送只运行测试。手动分支构建可检查打包产物。仅版本标签进入发布任务。PRs and master pushes test only. Manual branch runs also package. Publishing requires a version tag.
