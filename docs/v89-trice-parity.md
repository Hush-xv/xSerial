# V8.9 · Trice Rust 解码器官方等价对标（对标 `rokath/trice` v2.0.0）

## 1. 目标与边界

本批次围绕 **“编译期 `til.json`/`li.json` 生成沿用官方 `trice`，运行时解码完全使用纯 Rust (`crates/trice-protocol`)”** 的路线，基于用户提供的官方可执行文件 `trice.exe`（`version=2.0.0, commit=e72ef07e93f3b8ef49865813a7b8251f3872c1af, built at 2026-11-06T11:00:21Z`）进行了逐项实测对照，补齐了 `crates/trice-protocol` 与官方解码器之间的最后几处功能差异，零新增 crate，`Cargo.lock` 保持未改，`#![forbid(unsafe_code)]`。

## 2. 实测确认并补齐的官方等价能力

| 能力 | 官方 `trice.exe` v2.0.0 实测行为 | Rust 实现 (`crates/trice-protocol`) |
| --- | --- | --- |
| **XTEA 密钥派生** (`-pw` / `-password`) | 对任意长度密码（含 16 字节与 `"0"`/`"none"`）统一取 `SHA-1(password)[..16]`（已与 `-showKey` 逐字节核对） | [xtea.rs](../crates/trice-protocol/src/xtea.rs) 内置纯 Rust FIPS 180-4 SHA-1，`XteaKey::from_password` / `from_bytes` / `from_words`，`Debug` 输出脱敏为 `XteaKey(***)` |
| **XTEA 加解密与字节序** | 密钥 4 个 `u32` 恒为大端（Go `xtea.NewCipher`），8 字节块 `(v0, v1)` 恒为小端（实测 `littleEndian` 与 `bigEndian` 目标均如此）；仅用于 `COBS`/`TCOBSv1` 封帧，解密后尾部允许最多 7 字节零填充；`Options.xtea` 标记 `#[serde(skip)]`，永不写入 XLOG | [xtea.rs](../crates/trice-protocol/src/xtea.rs)、[lib.rs](../crates/trice-protocol/src/lib.rs)、[framing.rs](../crates/trice-protocol/src/framing.rs)（含 `Framing::Auto` 加密流自动识别 `COBS`/`TCOBSv1`） |
| **有符号进制格式化** (`-unsigned=false`) | `%x`/`%X`/`%o`/`%O`/`%b` 按有符号值输出（标量与 `TRICE*_B` 数组均生效，如 `-1 -> -1`、`-0x1`、`-010`、`-0o10`、`-0x00001`），`%p` 仍保持无符号 | `Options.signed_radix`（默认 `false`，兼容旧 XLOG）与 [format.rs](../crates/trice-protocol/src/format.rs)；已同步接入高级解码面板“进制符号”开关 |
| **`TypeX0` 整包忽略** (`-typeX0 all:ignore`) | 遇到 selector-0 包时跳过长度校验直接丢弃整包 | `Extension::AllIgnore`（[lib.rs](../crates/trice-protocol/src/lib.rs)、[framing.rs](../crates/trice-protocol/src/framing.rs)），已同步接入高级解码面板 TypeX0 下拉项“整包忽略” |
| **自定义标签与别名覆盖** (`-utag` / `-alias` / `-salias`) | 权重 `0..=999` 分段映射 `VERBOSE(0..99)` / `TRACE(100..299)` / `DEBUG(300..499)` / `INFO(500..599)` / `WARNING(600..699)` / `ERROR(700..799)` / `CRITICAL(800..899)` / `FATAL(900..999)`；优先级：显式别名覆盖 > 别名启发式 > 静态前缀 > `untagged`；全小写前缀剥离，混合/大写或被不同别名覆盖时保留 | `TagRules` / `level_for_weight` / `Dictionary::configured_with_rules`（[dictionary.rs](../crates/trice-protocol/src/dictionary.rs)、[format.rs](../crates/trice-protocol/src/format.rs)） |
| **格式串严格一致性** | 官方 v2.0.0 明确拒绝 `%*d`、`%.*f`、`%1$u`、`%[1]d`、`%a`/`%A`、`%Ld`，允许 `%Lf` | [format.rs](../crates/trice-protocol/src/format.rs) 保持与官方完全一致的语法接收/拒绝边界 |

## 3. 验证结果

- 使用官方 `trice.exe` v2.0.0 作为 `TRICE_EXE` 运行完整对照测试：
  - 4 套官方 `FILEBUFFER` 历史夹具（`tests/fixtures` 380 B、`tests/v727` 36 B、`tools/trice-lab/fixtures/v722` 105 B、`tests/v726` 61 B）全部逐条 JSON 精确一致。
  - 新增 `xtea_encrypted_cobs_tcobs_and_auto_detection`：覆盖 `COBS`（小端/大端 + 4 字节/12 字节 + 4~7 字节 XTEA 零填充）、`TCOBSv1`、`Framing::Auto`、错误密钥与未对齐密文诊断，并与官方 `trice.exe -pw MySecret` 逐条比对通过。
  - 新增 `signed_radix_all_ignore_and_custom_tag_rules`：覆盖 `-unsigned=false`（标量 + `%p` + `%#06x` + `TRICE8_B` 数组）、`-typeX0 all:ignore`、`-utag` 权重映射与内置标签重定级、`-alias Name:Tag` 优先级，并与官方 `trice.exe` 逐条比对通过。
- 全工作区回归测试与发布构建（带 `TRICE_EXE` 官方 `trice.exe` v2.0.0 交叉比对）：
  - `cargo test --locked --offline --release --workspace`：**121 / 121 全部通过**（`serial-app` 17、`serial-core` 8、`trice-protocol` 11、`xserial-lab` 85），0 警告，退出码 0。
  - `cargo build -p xserial-lab --locked --offline --release --bin xserial`：编译通过，0 警告，退出码 0，`Cargo.lock` 未变动。
- 未覆盖范围：本批次聚焦运行时解码（编译期 `til.json`/`li.json` 生成沿用官方 `trice`），未修改系统环境或操作物理串口；GUI 高级解码面板已同步接入 `TypeX0 整包忽略` 与 `进制符号`，XTEA 密码暂通过 `trice_protocol::Options::xtea` API 暴露（如需要在 GUI 增加脱敏密码框可按需补接）。
