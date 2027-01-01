//! Dual XLOG offline comparison engine: compares a baseline `Trace` against a
//! target `Trace` by Trice ID, severity counts, first-error offset, and `li.json` source module.
use crate::desktop::trp::Trace;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct TraceSummary {
    pub name: String,
    pub total_rows: usize,
    pub duration_ms: u64,
    pub error_count: usize,
    pub raw_count: usize,
    pub first_error_offset_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum IdDiffKind {
    /// Only observed in target (new fault/event!).
    OnlyTarget,
    /// Only observed in baseline (missing expected milestone!).
    OnlyBase,
    /// Observed in both with changed occurrence count.
    CountChanged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct IdDiffRow {
    pub id: u16,
    pub is_extension: bool,
    pub kind: IdDiffKind,
    pub level: String,
    pub file: String,
    pub line: u32,
    pub sample: String,
    pub base_count: usize,
    pub target_count: usize,
}

impl IdDiffRow {
    pub(in crate::desktop) fn delta(&self) -> isize {
        self.target_count as isize - self.base_count as isize
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct FileErrorDelta {
    pub file: String,
    pub base_errors: usize,
    pub target_errors: usize,
}

#[derive(Clone, Debug)]
pub(in crate::desktop) struct XlogComparison {
    pub base: TraceSummary,
    pub target: TraceSummary,
    pub only_target_ids: usize,
    pub only_base_ids: usize,
    pub changed_ids: usize,
    pub rows: Vec<IdDiffRow>,
    pub file_errors: Vec<FileErrorDelta>,
}

impl XlogComparison {
    /// Formats a clean Markdown summary suitable for bug reports and reviews.
    pub(in crate::desktop) fn format_markdown(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let _ = writeln!(
            out,
            "## 双 XLOG 对比：{} vs {}",
            self.base.name, self.target.name
        );
        let _ = writeln!(
            out,
            "- 基准 `{}`：{} 条 · 异常 {} · RAW {} · 时长 {} ms",
            self.base.name,
            self.base.total_rows,
            self.base.error_count,
            self.base.raw_count,
            self.base.duration_ms
        );
        let first_err = self
            .target
            .first_error_offset_ms
            .map(|ms| format!(" · 首次异常 +{ms} ms"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "- 对比 `{}`：{} 条 · 异常 {} · RAW {} · 时长 {} ms{first_err}",
            self.target.name,
            self.target.total_rows,
            self.target.error_count,
            self.target.raw_count,
            self.target.duration_ms
        );
        let _ = writeln!(
            out,
            "- ID 差异：仅对比新增 {} · 对比缺失 {} · 频次变化 {}",
            self.only_target_ids, self.only_base_ids, self.changed_ids
        );
        if !self.file_errors.is_empty() {
            let _ = writeln!(out, "\n### 模块异常分布");
            for f in self.file_errors.iter().take(20) {
                let _ = writeln!(
                    out,
                    "- `{}`：{} → {} ({:+})",
                    f.file,
                    f.base_errors,
                    f.target_errors,
                    f.target_errors as isize - f.base_errors as isize
                );
            }
        }
        if !self.rows.is_empty() {
            let _ = writeln!(out, "\n### 差异 ID 明细（前 {} 项）", self.rows.len().min(100));
            let _ = writeln!(out, "| 类型 | ID | 等级 | 基准→对比 | 源码位置 | 摘要 |");
            let _ = writeln!(out, "|---|---|---|---|---|---|");
            for r in self.rows.iter().take(100) {
                let kind = match r.kind {
                    IdDiffKind::OnlyTarget => "新增",
                    IdDiffKind::OnlyBase => "缺失",
                    IdDiffKind::CountChanged => "变化",
                };
                let id = if r.is_extension {
                    "X0".to_owned()
                } else {
                    format!("#{}", r.id)
                };
                let loc = if r.file.is_empty() {
                    "—".to_owned()
                } else {
                    format!("{}:{}", r.file, r.line.max(1))
                };
                let sample = r.sample.replace('|', "\\|");
                let _ = writeln!(
                    out,
                    "| {kind} | {id} | {} | {}→{} ({:+}) | `{loc}` | {sample} |",
                    r.level,
                    r.base_count,
                    r.target_count,
                    r.delta()
                );
            }
        }
        out
    }
}

fn is_error_level(level: &str) -> bool {
    matches!(level, "ERROR" | "CRITICAL" | "FATAL")
}

#[derive(Default)]
struct IdBucket {
    count: usize,
    level: String,
    file: String,
    line: u32,
    sample: String,
}

type SummaryResult = (
    TraceSummary,
    BTreeMap<(bool, u16), IdBucket>,
    BTreeMap<String, usize>,
);

fn summarize(name: String, trace: &Trace) -> SummaryResult {
    let first_ms = trace.rows.first().map_or(0, |r| r.millis);
    let last_ms = trace.rows.last().map_or(first_ms, |r| r.millis);
    let duration_ms = last_ms.saturating_sub(first_ms) as u64;

    let mut error_count = 0usize;
    let mut raw_count = 0usize;
    let mut first_error_offset_ms = None;
    let mut ids: BTreeMap<(bool, u16), IdBucket> = BTreeMap::new();
    let mut file_errs: BTreeMap<String, usize> = BTreeMap::new();

    for row in &trace.rows {
        let Some(e) = &row.event else {
            continue;
        };
        if e.level == "BUILD" {
            continue;
        }
        if e.level == "RAW" {
            raw_count += 1;
        }
        if is_error_level(&e.level) {
            error_count += 1;
            if first_error_offset_ms.is_none() {
                first_error_offset_ms = Some(row.millis.saturating_sub(first_ms) as u64);
            }
            if !e.file.is_empty() {
                *file_errs.entry(e.file.clone()).or_insert(0) += 1;
            }
        }
        if e.level == "RAW" {
            continue;
        }
        let key = (e.is_extension(), e.id);
        let bucket = ids.entry(key).or_default();
        bucket.count += 1;
        if bucket.sample.is_empty() {
            bucket.level = e.level.clone();
            bucket.file = e.file.clone();
            bucket.line = e.line;
            bucket.sample = e.row_text().chars().take(80).collect();
        }
    }

    (
        TraceSummary {
            name,
            total_rows: trace.rows.len(),
            duration_ms,
            error_count,
            raw_count,
            first_error_offset_ms,
        },
        ids,
        file_errs,
    )
}

/// Compares `base` (currently open trace) against `target` (newly selected `.xlog`).
pub(in crate::desktop) fn compare_traces(
    base_name: String,
    base: &Trace,
    target_name: String,
    target: &Trace,
) -> XlogComparison {
    let (base_sum, base_ids, base_file_errs) = summarize(base_name, base);
    let (target_sum, target_ids, target_file_errs) = summarize(target_name, target);

    let all_keys: BTreeSet<(bool, u16)> = base_ids
        .keys()
        .chain(target_ids.keys())
        .copied()
        .collect();

    let mut only_target_ids = 0usize;
    let mut only_base_ids = 0usize;
    let mut changed_ids = 0usize;
    let mut rows = Vec::new();

    for key in all_keys {
        let b = base_ids.get(&key);
        let t = target_ids.get(&key);
        let bc = b.map_or(0, |x| x.count);
        let tc = t.map_or(0, |x| x.count);
        if bc == tc {
            continue;
        }
        let (kind, meta) = match (b, t) {
            (None, Some(tm)) => {
                only_target_ids += 1;
                (IdDiffKind::OnlyTarget, tm)
            }
            (Some(bm), None) => {
                only_base_ids += 1;
                (IdDiffKind::OnlyBase, bm)
            }
            (Some(_), Some(tm)) => {
                changed_ids += 1;
                (IdDiffKind::CountChanged, tm)
            }
            (None, None) => continue,
        };
        rows.push(IdDiffRow {
            id: key.1,
            is_extension: key.0,
            kind,
            level: meta.level.clone(),
            file: meta.file.clone(),
            line: meta.line,
            sample: meta.sample.clone(),
            base_count: bc,
            target_count: tc,
        });
    }

    // Prioritize: errors first, then OnlyTarget -> OnlyBase -> CountChanged, then largest abs delta.
    rows.sort_by(|a, b| {
        let rank = |r: &IdDiffRow| -> (u8, u8, usize, u16) {
            let err_prio = u8::from(!is_error_level(&r.level));
            let kind_prio = match r.kind {
                IdDiffKind::OnlyTarget => 0,
                IdDiffKind::OnlyBase => 1,
                IdDiffKind::CountChanged => 2,
            };
            (err_prio, kind_prio, usize::MAX - r.delta().unsigned_abs(), r.id)
        };
        rank(a).cmp(&rank(b))
    });

    let all_files: BTreeSet<String> = base_file_errs
        .keys()
        .chain(target_file_errs.keys())
        .cloned()
        .collect();
    let mut file_errors: Vec<FileErrorDelta> = all_files
        .into_iter()
        .filter_map(|file| {
            let be = base_file_errs.get(&file).copied().unwrap_or(0);
            let te = target_file_errs.get(&file).copied().unwrap_or(0);
            (be != te || te > 0).then_some(FileErrorDelta {
                file,
                base_errors: be,
                target_errors: te,
            })
        })
        .collect();
    file_errors.sort_by(|a, b| {
        let da = a.target_errors as isize - a.base_errors as isize;
        let db = b.target_errors as isize - b.base_errors as isize;
        db.cmp(&da).then_with(|| a.file.cmp(&b.file))
    });

    XlogComparison {
        base: base_sum,
        target: target_sum,
        only_target_ids,
        only_base_ids,
        changed_ids,
        rows,
        file_errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::trp::Record;
    use trice_protocol::Event;

    fn make_trace(entries: &[(i64, u16, &str, &str, u32, &str)]) -> Trace {
        let mut rows = Vec::new();
        for &(ms, id, level, file, line, msg) in entries {
            rows.push(Record {
                wave: None,
                time: format!("{ms}ms"),
                millis: ms,
                ticks: 0,
                id,
                message: msg.into(),
                payload: 0..0,
                event: Some(Box::new(Event {
                    id,
                    level: level.into(),
                    file: file.into(),
                    line,
                    message: msg.into(),
                    ..Default::default()
                })),
            });
        }
        Trace {
            text_encoding: None,
            serial_csv: false,
            colors: BTreeMap::new(),
            csv_crc: 0,
            csv_cuts: Vec::new(),
            csv_warning: String::new(),
            source_rows: Vec::new(),
            rows,
            ids: Vec::new(),
            capture: None,
            raw: serial_core::Document::default(),
        }
    }

    #[test]
    fn compare_traces_detects_new_faults_missing_milestones_and_module_errors() {
        let base = make_trace(&[
            (1000, 10, "INFO", "main.c", 20, "boot ok"),
            (1100, 11, "INFO", "motor.c", 50, "motor ready"),
            (1200, 12, "INFO", "can.c", 80, "can sync ok"),
        ]);
        let target = make_trace(&[
            (2000, 10, "INFO", "main.c", 20, "boot ok"),
            (2100, 11, "INFO", "motor.c", 50, "motor ready"),
            (2150, 11, "INFO", "motor.c", 50, "motor ready"),
            (2400, 99, "ERROR", "can.c", 142, "CAN bus off"),
        ]);

        let cmp = compare_traces("good.xlog".into(), &base, "fault.xlog".into(), &target);
        assert_eq!(cmp.base.error_count, 0);
        assert_eq!(cmp.target.error_count, 1);
        assert_eq!(cmp.target.first_error_offset_ms, Some(400));
        assert_eq!(cmp.only_target_ids, 1);
        assert_eq!(cmp.only_base_ids, 1);
        assert_eq!(cmp.changed_ids, 1);
        // Error ID #99 must sort first
        assert_eq!(cmp.rows[0].id, 99);
        assert_eq!(cmp.rows[0].kind, IdDiffKind::OnlyTarget);
        assert_eq!(cmp.file_errors.len(), 1);
        assert_eq!(cmp.file_errors[0].file, "can.c");
        assert_eq!(cmp.file_errors[0].target_errors, 1);

        let md = cmp.format_markdown();
        assert!(md.contains("good.xlog"));
        assert!(md.contains("fault.xlog"));
        assert!(md.contains("#99"));
        assert!(md.contains("can.c:142"));
    }
}
