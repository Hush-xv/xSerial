# xSerial V9.1 架构加固报告

对应软件架构审核报告中的 1 项高风险（A01）与 2 项中风险（A02、A03）整改记录及验证结果。本次改造保持现有分层、Windows 原生 `OVERLAPPED` 异步串口、Rust 原生 Trice 解码器及 V9.0 波形引擎不变，零新增外部 crate，`Cargo.lock` 未修改。

## 1. 整改明细

### A02（中风险）：Trice 14 位 ID 边界校验与 `X0` 语义解耦
- **根因**：`xlog.rs` 反序列化缓存 `EVENTS` 通道时仅校验 `level`，未校验 14 位普通 ID 边界（`0..=16383`）；导出与离线列表以裸 `r.id == u16::MAX` 判定 `X0`，导致无字典缓存场景下 `id = 65535` 会静默转为 `X0`，`16384..=65534` 也会被接受。
- **改动**：
  - `crates/trice-protocol/src/lib.rs`：新增 `MAX_ID = 16_383` 与 `Event::has_valid_id()`（普通事件 `id <= 16383`；带 `typeX0` 标记事件强制 `id == 0`）。
  - `src-gpui/src/desktop/xlog.rs` & `save.rs`：在 MCAP `EVENTS` 读取、`row()` 投影构造及 XLOG 缓存落盘三处统一校验 `has_valid_id()`；使用显式 `EXTENSION_FILTER_ID` 常量作为离线筛选键。
  - `src-gpui/src/desktop/trp.rs`、`xlog.rs`、`ui/offline.rs`、`ui/offline/selection.rs`：新增 `Record::is_extension()`，导出与表格显示按显式 `is_extension()` 判定 `X0`，杜绝与普通 `u16` ID 冲突。

### A01（高风险）：Trice `DisplayRow` 独立资源预算与数据边界保护
- **根因**：`Stream::process` 仅约束事件条数（100,000）与解码文本总量（32 MiB），但多换行模板在 `Live::index` 中可放大出数百万条 `DisplayRow`。
- **改动**：
  - `src-gpui/src/desktop/xlog/live.rs`：新增独立的显示行上限 `MAX_DISPLAY_ROWS = 100_000`（摊还批量淘汰 `10_000` 行）与显示文本预算 `MAX_DISPLAY_BYTES = 32 MiB`（批量淘汰 `4 MiB`），在批量索引过程中与末尾强制执行 `enforce_display_budget()`，同步维护 `dropped_rows`、可见索引与选区偏移。
  - **数据边界**：`blocks`（原始 RX）、`lines`（原始 Trice 记录与 `wire` 区间）、`scope` 采样与 XLOG/BIN 导出 100% 不受显示淘汰影响；新增 `Live::export_indices()` 确保 TXT/CSV 导出（含筛选导出）同样覆盖已被显示层淘汰的早期原始记录。
  - `src-gpui/src/desktop/ui/trice.rs`：状态栏与工具栏明确提示已裁剪早期显示行数及原始记录完整保留，行号保持 `dropped_rows + i + 1` 连续编号。

### A03（中风险）：长无换行续行增量维护与按需 ID 展示
- **根因**：无换行续行每批到达时都会在 `match_rows` 中对累计 `row.text` 整行 `to_lowercase()` 并重扫全部 `row.records`，呈 $O(N^2)$ 退化；`DisplayRow::ids()` 每次渲染都全量拼接所有记录 ID。
- **改动**：
  - `src-gpui/src/desktop/xlog/live.rs`：为 `DisplayRow` 增加 `level_hit` / `query_hit` / `scanned_text` / `scanned_records` 增量匹配状态，`match_rows_incremental` 仅扫描本批新增文本切片（含跨边界 UTF-8 安全重叠）与新增记录；利用单调匹配性质，已命中行 O(1) 跳过。
  - 在显示层增加软折行上限（`MAX_CONT_ROW_BYTES = 4096`、`MAX_CONT_ROW_RECORDS = 64`），避免单行超长文本与详情面板卡顿，同时保持 `self.lines` 原始记录边界、顺序与 ID 零改动。
  - `DisplayRow::ids()` 改为单次 `String` 写入并按 `MAX_INLINE_IDS = 8` 折叠显示（`#1 #2 … (+N)`），复制路径使用 `DisplayRow::ids_full()` 保留完整 ID。

### 附加清理与文档同步
- 清理 `src-gpui/src/desktop/ui/charts/raster.rs` 中 1 处测试构建未使用字段 `threads_used` 告警。
- 更新 `README.md` 顶部版本说明至 `V9.1`。

## 2. 验证结果

| 验证项 | 命令 / 用例 | 结果 |
| --- | --- | --- |
| A02 ID 边界与 X0 导出回读 | `a02_id_boundaries_and_x0_export_roundtrip` | ✅ 通过（`0`/`16383`/真实 `X0` 正常往返；`16384`/`65535`/非法 `X0` 均拒绝；合成非扩展 `65535` 不误标 `X0`） |
| A01 多换行模板压力与数据边界 | `a01_display_row_budget_preserves_raw_and_export` | ✅ 通过（2,600 条 × 50 换行 = 130,000 行；`rows <= 100_000`，`dropped_rows > 0`，`lines == 2600` 且全量/筛选导出 100% 完整） |
| A03 万条无换行续行线性性能 | `a03_continuing_line_linear_scaling_and_incremental_filter` | ✅ 通过（10,000 条 / 1,000 增量批次总耗时 **4.31 ms**，前 2,000 条 1.15 ms，近似线性；跨记录子串筛选与全量重筛 100% 一致） |
| 工作区全量回归（含官方 `trice.exe` v2.0.0） | `cargo test --locked --offline --release --workspace` | ✅ 137/137 通过，0 失败，0 告警（`serial-app` 17、`serial-core` 8、`trice-protocol` 11、`xserial-lab` 101） |
| Release 可执行文件构建 | `cargo build --locked --offline --release -p xserial-lab --bin xserial` | ✅ 通过，0 告警 |
