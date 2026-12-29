# xSerial V9.3 算法、协议与高频流式引擎全量加固报告

一次性完成算法与流式架构审核报告中的全部 13 项整改（P0 × 4、P1 × 5、P2 × 4），零新增外部 crate，`Cargo.lock` 未改动，所有修复均已补齐离线自动化回归与压测用例并通过官方 `trice.exe` v2.0.0 实测对照。

## 一、整改明细

### P0（4 项）
1. **P0-1 · Trice 4 字节零填充重同步与 AUTO 锁定**（`crates/trice-protocol/src/framing.rs`）
   - `Candidate::check` 新增 `padding` 计数并按 `Decoder::consume` 同口径吸收 NONE 零填充。
   - `Decoder::recover` 在命中首条候选记录后，分别验证 `skip = 0` 与 `skip = (4 - n % 4) % 4`（校验中间字节全零）处的第二条记录。
   - 经官方 `trice.exe` v2.0.0 实测确认：`TRICE8_1`（5B + 3 pad）、`TRICE16_1`（6B + 2 pad）及 `ts16 TRICE0`（6B + 0 pad）在 AUTO 与噪声重同步路径均完全一致。
2. **P0-2 · 趋势图缩放 `Instant` 下溢崩溃止血**（`trend.rs`, `trend_panel.rs`, `numeric.rs`）
   - `Session::browse` 将窗口跨度钳制至 `[10ms, end.saturating_duration_since(first).max(10ms)]`，确保 `view.1 <= end`。
   - `trend_panel.rs` 与 `numeric::History::draw` 全面改为 `checked_sub` / `saturating_duration_since`；`ratio()` 增加 `span <= 1e-9` 防 `0.0/0.0` 产 `NaN`。
3. **P0-3 · 二进制分帧尾字节 `0x0D`/`0x0A` 保真**（`crates/serial-core/src/lib.rs`）
   - `Document` 新增行级 `framed: Pages<u8, PAGE>` 标记；`row_range` 仅对文本换行行剥离末尾 CR/LF，分帧行原样保留末尾 `0x0D`/`0x0A`。
4. **P0-4 · 跨包字符边界 $O(1)$ 抗噪声与 GB18030 四字节截断**（`src-gpui/src/desktop/codec.rs`）
   - UTF-8 改为 $O(1)$ 仅回溯检查末尾至多 3 字节的合法 UTF-8 前导与续字节，彻底免疫前部线路噪声。
   - GBK/GB18030 补齐 1/2/3 字节未完备四字节序列前缀回退。

### P1（5 项）
5. **P1-1 · Trice 示波器同毫秒读数/跳转对齐与纹理缓存键**（`scope.rs`, `scope_panel.rs`, `waveform.rs`）
   - 统一 `Scope::nearest` 与 `waveform::nearest` 同毫秒取末次口径；面板读数与跳转共用 `t.points[k]`。
   - `raw_samples` 不再在 `gap` 点伪造同时间戳 `None`；为 `Scope` 引入单调 `revision: u64` 并与 `element` 一并哈希入 `scope_revision` / `overview_revision`。
6. **P1-2 · 光栅化面积填充去过曝与 R8 可交换混合**（`charts/raster.rs`）
   - 面积填充先单遍求每列最小 `col_top[0..pw]`（含垂直段），再按列单次垂直渐变填充。
   - R8 覆盖混合改用严格可交换的 `dst.max(src)`。
7. **P1-3 · 高频流式热路径去 $O(N)$**（`serial-core/src/lib.rs`, `simulation.rs`, `trend.rs`, `charts/cache.rs`, `analysis.rs`）
   - `Pages` 改 `VecDeque` + `Document::byte_base`，`discard_rows` 与 `Simulation.rows`（`VecDeque<Stamp>`）实现摊还 $O(1)$ 淘汰。
   - `trend::stats` 改为 `partition_point` 二分窗口切片。
   - `charts::prepare_cached` 将 `build_input()` 下沉至后台线程。
   - `analysis.rs` HEX 搜索改为 256 KiB 滑窗流式匹配，每块检查 `cancel` 并更新进度。
8. **P1-4 · 物理串口短包聚合与解码工作区复用**（`serial-app/src/transport.rs`, `trice-protocol/src/framing.rs`）
   - `Link::open` 启用 `coalesce = true`：空队列首包立即上送保低延迟，突发小包按 `4 KiB / 2 ms` 聚合提交；`run()` 结束（含断开/错误路径）必刷出尾包。
   - `Probe` 复用单一 `Workspace`。
9. **P1-5 · 文本数值跨包残行缓冲**（`crates/serial-core/src/numeric.rs`）
   - `Extractor` 新增 `8 KiB` 有界 `tail` 缓冲，在 `rx_boundary`/`connect`/`boundary`/`interrupt` 时清零。

### P2（4 项）
10. **P2-1 · `-unsigned=false` 曲线符号对齐与官方实测核对**（`crates/trice-protocol/src/format.rs`）
    - `sample()` 接入 `signed_radix`，使 `%x`/`%X`/`%o`/`%O`/`%b` 在 `-unsigned=false` 下示波器曲线与文本符号一致。
    - 经官方 `trice.exe` v2.0.0 `-triceEndianness bigEndian` 实测确认：`TRICE16_B`、`TRICE32_B`、`TRICE16_F` 载荷按小端解析且 `%+.0d|%#.0o|%#.0x` 对 `0` 输出 `"||"`，现有实现与官方完全一致，已固化进测试。
11. **P2-2 · `Run::freq` 除零保护与短启动时长口径**（`crates/serial-core/src/watch.rs`）
    - 新增 `span == 0` 保护，启动不足 `span` 秒时按实际运行时长 `elapsed.min(span)` 计算。
12. **P2-3 · 边界失步保留重叠后缀与协议语义注明**（`crates/trice-protocol/src/framing.rs`, `README.md`）
    - `Ok(Some(n)) if self.pending.len() > n` 分支改为保留 `&self.pending[1..]` 重叠后缀进入 `recovery`；在 README 中注明 `Cycle == 0xC0` 的协议固有重启语义。
13. **P2-4 · 校验与归档溢出防护**（`checksum.rs`, `archive.rs`）
    - `checksum.rs` 复用 `crc32fast::hash` 并改用 `checked_sub`；`archive.rs` 补 `13usize.checked_add(n)` 与 `u32::try_from(data.len())`。

## 二、验证结果

- **工作区全量测试**：`cargo test --locked --offline --release --workspace`（带官方 `trice.exe` v2.0.0）→ **151/151 通过**，0 失败，0 告警（`serial-app` 18、`serial-core` 11、`trice-protocol` 13、`xserial-lab` 109；新增 11 项离线回归/压测用例）。
- **Release 构建**：`cargo build --locked --offline --release -p xserial-lab --bin xserial` → 成功，产出 `target/release/xserial.exe`（`42,821,120 B`，0 告警）。
