use super::*;
use crate::desktop::{Console, Tab};
use anyhow::Context as _;
use gpui_kit::{AppContext, Context};
use gpui_kit::{ScrollStrategy, UniformListScrollHandle};
use std::fmt::Write as _;
use std::ops::Range;

/// Hard upper bound on live `DisplayRow` count. Raw RX blocks and decoded `lines`
/// remain intact when older display rows are evicted.
pub(in crate::desktop) const MAX_DISPLAY_ROWS: usize = 100_000;
const DISPLAY_EVICT_BATCH: usize = 10_000;
/// Independent display text byte budget (`32 MiB`) with `4 MiB` batch eviction slack.
const MAX_DISPLAY_BYTES: usize = 32 * MIB;
const DISPLAY_BYTES_EVICT_BATCH: usize = 4 * MIB;
/// Soft display-layer wrap limits for long no-`\n` continuing rows.
/// Raw `lines` boundaries, order, and IDs remain untouched.
pub(in crate::desktop) const MAX_CONT_ROW_BYTES: usize = 4096;
pub(in crate::desktop) const MAX_CONT_ROW_RECORDS: usize = 64;
const MAX_INLINE_IDS: usize = 8;

pub(in crate::desktop) struct Line {
    pub event: Arc<Event>,
    pub wire: Range<usize>,
    pub ms: u64,
}
// Display rows reference raw events without changing capture or wire offsets.
pub(in crate::desktop) struct DisplayRow {
    pub records: Range<usize>,
    pub text: String,
    level_hit: bool,
    file_hit: bool,
    query_hit: bool,
    scanned_text: usize,
    scanned_records: usize,
}

impl DisplayRow {
    fn new(record: usize, text: String) -> Self {
        Self {
            records: record..record + 1,
            text,
            level_hit: false,
            file_hit: false,
            query_hit: false,
            scanned_text: 0,
            scanned_records: record,
        }
    }

    fn reset_match(&mut self) {
        self.level_hit = false;
        self.file_hit = false;
        self.query_hit = false;
        self.scanned_text = 0;
        self.scanned_records = self.records.start;
    }

    fn format_ids(&self, lines: &[Line], limit: Option<usize>) -> String {
        let slice = &lines[self.records.clone()];
        let take = limit.map_or(slice.len(), |n| slice.len().min(n));
        let mut out = String::with_capacity(take.saturating_mul(6));
        for (idx, line) in slice.iter().take(take).enumerate() {
            if idx != 0 {
                out.push(' ');
            }
            if line.event.is_extension() {
                out.push_str("X0");
            } else {
                let _ = write!(out, "#{}", line.event.id);
            }
        }
        if slice.len() > take {
            let _ = write!(out, " … (+{})", slice.len() - take);
        }
        out
    }

    /// Compact inline ID summary for virtual list cells (caps at `MAX_INLINE_IDS`).
    pub fn ids(&self, lines: &[Line]) -> String {
        self.format_ids(lines, Some(MAX_INLINE_IDS))
    }

    /// Full ID list for clipboard copy without truncation.
    pub fn ids_full(&self, lines: &[Line]) -> String {
        self.format_ids(lines, None)
    }
}

pub(in crate::desktop) const LEVELS: [&str; 12] = [
    "全部等级",
    "LOG",
    "INFO",
    "WARNING",
    "ERROR",
    "DEBUG",
    "TRACE","VERBOSE","CRITICAL","FATAL",
    "BUILD",
    "RAW",
];

#[derive(Default)]
struct Stream {
    options:trice_protocol::Options,
    decoder: framing::Decoder,
    first: Vec<u8>,
    checked: bool,
    profile: Option<Arc<Profile>>,
    failed: bool,
    status: String,
    count: usize,
    builds: usize,
    raw: usize,
    unknown: usize,
    jumps: usize,
    available: bool,
    batch: Vec<Line>,
    base: usize,
    text: usize,
}
impl Stream {
    fn process(&mut self, blocks: &[Block], mut offset: usize, cuts: &[usize]) -> Result<()> {
        for block in blocks {
            if self.failed {
                break;
            }
            if cuts.binary_search(&offset).is_ok() {
                self.first.clear();
                self.base = offset;
                self.decoder.restart();
            }
            offset += block.data.len();
            let mut bytes = &*block.data;
            if !self.checked {
                let mut used = 0;
                for &b in bytes {
                    ensure!(
                        trex::could_announce(&self.first, b),
                        "未收到构建标识 · 请导入并指定字典"
                    );
                    self.first.push(b);
                    used += 1;
                    if b == 0 {
                        break;
                    }
                }
                if self.first.last() != Some(&0) {
                    continue;
                }
                self.first.pop();
                let id = trex::identity(&self.first).context("构建标识无效 · 仅保留 RX")?;
                let profile = Profile::lookup(id)
                    .with_context(|| format!("缺少或无法验证字典 {} · 请导入", &id[..12]))?;
                self.available = true;
                self.builds += 1;
                self.status = format!("已匹配 {}", &id[..12]);
                self.count += 1;
                let start = self.base;
                self.base += self.first.len() + 1;
                self.batch.push(Line {
                    event: Arc::new(Event::build(id)),
                    wire: start..self.base,
                    ms: 0,
                });
                self.profile = Some(Arc::new(profile));
                self.checked = true;
                bytes = &bytes[used..];
            }
            if let Some(profile) = &mut self.profile {
                Profile::configured(profile,self.options)?;
                self.decoder.feed(bytes, profile, |event, span| {
                    self.text += event.summary_len();
                    ensure!(
                        self.count < MAX_EVENTS && self.text <= 32 * MIB,
                        "解码超过 10 万条或 32 MiB，请保存紧凑版"
                    );
                    if event.id == 0 && event.level == "BUILD" {
                        self.builds += 1;
                    }
                    self.jumps += usize::from(event.extra.contains_key("cycle_jump"));
                    if event.level == "RAW" {
                        self.raw += 1;
                        // trex::issue keeps the original ID only for missing templates.
                        self.unknown += usize::from(event.id != 0);
                    }
                    self.count += 1;
                    self.batch.push(Line {
                        event: Arc::new(event),
                        wire: self.base + span.start..self.base + span.end,
                        ms: 0,
                    });
                    Ok(())
                })?;
            }
        }
        Ok(())
    }
}

// Keep a bounded set of shared RX blocks for the explicit recording only.
// Preview may be cleared or restarted without extending a stopped recording.
#[derive(Default)]
struct Recording {
    capture: Capture,
    last_block: usize,
    started: Option<std::time::Instant>,
    elapsed: u64,
    bytes: usize,
    saved: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum ProjectReload {
    Applied,
    Conflict,
    Unchanged,
    Ignored,
}

#[derive(Default)]
pub(in crate::desktop) struct Live {
    pub scope: Option<crate::desktop::scope::Scope>,
    pub options:trice_protocol::Options,
    pub advanced:bool,
    pub framing: Framing,
    pub actual: Framing,
    pub lost: bool,
    pub needs_choice: bool,
    pub manual: Option<Arc<Profile>>,
    pub project: Option<projects::LoadedProject>,
    pub project_selection: projects::Selection,
    pub project_conflict: Option<projects::PendingConflict>,
    pub trigger: trigger::TriggerState,
    pub enabled: bool,
    interrupted: bool,
    pub confirm: bool,
    pub status: String,
    pub count: usize,
    pub builds: usize,
    pub raw: usize,
    pub unknown: usize,
    pub jumps: usize,
    pub failed: bool,
    pub available: bool,
    pub changed: bool,
    pub replay: bool,
    pub received: Option<String>,
    pub decoded: Option<Arc<Profile>>,
    cuts: Vec<usize>,
    replacing: bool,
    pub replay_bytes: usize,
    pub processed: usize,
    pub shown: Option<Arc<Profile>>,
    prefix: Vec<u8>,
    inspected: bool,
    pub bytes: usize,
    saved: usize,
    recording: Recording,
    pub lines: Vec<Line>,
    pub rows: Vec<DisplayRow>,
    pub dropped_rows: usize,
    display_bytes: usize,
    pub visible: Vec<usize>,
    pub join_lines: bool,
    continuing: bool,
    pub selection: Option<(usize, usize)>,
    pub dragging: bool,
    pub scroll: UniformListScrollHandle,
    pub follow: bool,
    query: String,
    pub file_filter: String,
    pub source_files: BTreeSet<String>,
    published: usize,
    ends: Vec<usize>,
    pub level_mask: usize,
    pub levels_open: bool,
    pub frozen: bool,
    blocks: Vec<Block>,
    next: usize,
    engine: Option<Stream>,
    pub generation: u64,
    pub stopped: String,
}
/// Zero-allocation case-insensitive substring match for ASCII needles,
/// falling back to Unicode lowercasing only when the query contains non-ASCII.
/// Caller guarantees `needle_lower` is already lowercased.
pub(super) fn contains_icase(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() {
        let nb = needle_lower.as_bytes();
        let hb = haystack.as_bytes();
        if nb.len() > hb.len() {
            return false;
        }
        let first = nb[0];
        let end = hb.len() - nb.len();
        let mut i = 0;
        while i <= end {
            if hb[i].to_ascii_lowercase() == first
                && hb[i..i + nb.len()].eq_ignore_ascii_case(nb)
            {
                return true;
            }
            i += 1;
        }
        false
    } else {
        haystack.to_lowercase().contains(needle_lower)
    }
}

fn u16_contains(id: u16, needle: &str) -> bool {
    let mut buf = [0u8; 5];
    let mut n = id;
    let mut pos = 5;
    loop {
        pos -= 1;
        buf[pos] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[pos..]).is_ok_and(|s| s.contains(needle))
}

impl Live {
    pub fn start(&mut self) {
        let manual = self.manual.take();
        let project = self.project.take();
        let project_conflict = self.project_conflict.take();
        let mut trigger = std::mem::take(&mut self.trigger);
        trigger.reset_cursor(0);
        *self = Self {
            recording: std::mem::take(&mut self.recording),
            query: std::mem::take(&mut self.query),
            file_filter: std::mem::take(&mut self.file_filter),
            level_mask: self.level_mask,
            levels_open: self.levels_open,
            join_lines: self.join_lines,
            generation: self.generation,
            manual,
            project,
            project_conflict,
            trigger,
            options:self.options,advanced:self.advanced,
            framing: self.framing,
            enabled: true,
            ..Default::default()
        };
        self.retry();
    }
    pub fn disconnect(&mut self) {
        self.interrupted = true;
        self.stop_recording();
    }
    pub fn clear_preview(&mut self) {
        let frozen = self.frozen;
        self.sync_recording();
        self.start();
        self.frozen = frozen;
    }
    pub fn reset(&mut self) {
        self.recording = Recording::default();
        let enabled = self.enabled;
        self.start();
        self.enabled = enabled;
    }
    // Check the wire identity even if the background decoder hasn't drained the RX queue.
    pub fn select(&mut self, choice: Option<Arc<Profile>>) -> Result<()> {
        ensure!(!self.changed, "流中途换版，请先保存，再清空并重新采集");
        ensure!(
            choice.is_none() || self.bytes == 0 || self.inspected,
            "正在接收首帧，请等待构建标识完整"
        );
        if let (Some(id), Some(p)) = (&self.received, &choice) {
            ensure!(*id == p.build, "与接收标识不符，未更换字典");
        }
        self.manual = choice;
        // A direct selection (including the toolbox) replaces the old project.
        // Project-specific callers attach the new snapshot after selection succeeds.
        self.project = None;
        self.project_conflict = None;
        self.retry();
        Ok(())
    }

    pub fn bind_project(&mut self, loaded: projects::LoadedProject) -> Result<()> {
        self.select(Some(loaded.profile.clone()))?;
        self.project = Some(loaded);
        self.project_conflict = None;
        Ok(())
    }

    pub fn clear_project(&mut self) -> Result<()> {
        self.select(None)
    }

    /// Evaluates a freshly loaded update for the currently bound project.
    /// Pure additions / location updates reload silently; modified or removed IDs
    /// keep the current dictionary intact and surface an inline conflict.
    pub fn apply_project_reload(&mut self, candidate: projects::LoadedProject) -> ProjectReload {
        if self.changed || self.received.is_some() {
            return ProjectReload::Ignored;
        }
        let Some(current) = self.project.as_mut() else {
            return ProjectReload::Ignored;
        };
        if !current.name.eq_ignore_ascii_case(&candidate.name) {
            return ProjectReload::Ignored;
        }
        if current.content_sha == candidate.content_sha {
            current.stamp = candidate.stamp;
            current.source = candidate.source;
            current.registration = candidate.registration;
            current.build_verified = candidate.build_verified;
            self.project_conflict = None;
            return ProjectReload::Unchanged;
        }
        let diff = projects::diff_profiles(&current.profile, &candidate.profile);
        if diff.has_conflicts() {
            self.project_conflict = Some(projects::PendingConflict {
                project_name: candidate.name.clone(),
                candidate,
                diff,
            });
            return ProjectReload::Conflict;
        }
        // Safe incremental update (pure new IDs or line-number shifts): hot-reload silently.
        if self.select(Some(candidate.profile.clone())).is_ok() {
            self.project = Some(candidate);
            self.project_conflict = None;
            ProjectReload::Applied
        } else {
            ProjectReload::Ignored
        }
    }

    pub fn accept_project_conflict(&mut self) -> Result<()> {
        let Some(conflict) = self.project_conflict.take() else {
            return Ok(());
        };
        if let Err(e) = self.bind_project(conflict.candidate.clone()) {
            self.project_conflict = Some(conflict);
            return Err(e);
        }
        Ok(())
    }

    pub fn active_profile(&self) -> Option<&Arc<Profile>> {
        self.manual.as_ref().or(self.decoded.as_ref())
    }
    pub fn registered(&mut self, id: &str) {
        if self.received.as_deref() != Some(id) || self.changed {
            return;
        }
        self.available = true;
        if self.enabled && self.failed && self.manual.is_none() && !self.frozen {
            self.retry();
        }
    }
    pub fn configure(&mut self,options:trice_protocol::Options){
        if !self.changed && self.options!=options {
            self.options=options;
            self.retry();
        }
    }
    pub fn set_framing(&mut self, mode: Framing) {
        if self.changed || self.framing == mode {
            return;
        }
        self.framing = mode;
        self.retry();
    }
    fn binding_status(&self) -> String {
        if let Some(p) = &self.manual {
            format!("手动 {} · 版本未经验证", &p.build[..12])
        } else {
            "等待构建标识".into()
        }
    }
    fn retry(&mut self) {
        self.actual = self.framing;
        self.lost = false;
        self.needs_choice = false;
        // Consume the last registration. A later import during lookup may wake us once.
        self.available = false;
        self.generation = self.generation.wrapping_add(1);
        self.project_selection = projects::Selection::default();
        self.engine = Some(Stream {
            options:self.options,
            decoder: framing::Decoder::new(self.framing),
            checked: self.manual.is_some(),
            profile: self.manual.clone(),
            ..Default::default()
        });
        self.next = 0;
        self.status = self.binding_status();
        self.replacing = self.bytes != 0;
        self.failed = false;
        self.decoded = None;
        self.replay = self.bytes != 0;
        self.processed = 0;
        self.replay_bytes = self.bytes;

        self.raw = 0;
        self.unknown = 0;
        self.jumps = 0;
        self.builds = 0;
        self.count = 0;
    }
    #[cfg(test)]
    pub(super) fn test_clear_projection(&mut self) {
        self.clear_rows();
    }
    fn clear_rows(&mut self) {
        self.scope=None;
        self.lines.clear();
        self.source_files.clear();
        self.reset_projection();
    }

    pub fn set_join_lines(&mut self, join: bool) {
        if self.join_lines == join { return; }
        let end = self.published;
        let follow = self.follow;
        self.join_lines = join;
        self.reset_projection();
        self.index(end);
        self.follow = follow;
        if follow { self.tail(); }
    }

    fn reset_projection(&mut self) {
        self.rows.clear();
        self.dropped_rows = 0;
        self.display_bytes = 0;
        self.continuing = false;
        self.visible.clear();
        self.published = 0;
        self.selection = None;
        self.dragging = false;
        self.follow = true;
        self.scroll = UniformListScrollHandle::new();
    }
    pub fn recording(&self) -> bool {
        self.recording.started.is_some()
    }
    pub fn elapsed(&self) -> u64 {
        self.recording
            .started
            .map_or(self.recording.elapsed, |start| start.elapsed().as_secs())
    }
    pub fn recorded(&self) -> usize {
        self.recording.bytes
    }
    pub fn protected_bytes(&self) -> usize {
        self.recording.bytes.saturating_sub(self.recording.saved)
    }
    pub fn start_recording(&mut self) {
        if !self.enabled || self.recording() || self.protected_bytes() != 0 {
            return;
        }
        self.recording = Recording {
            started: Some(std::time::Instant::now()),
            ..Default::default()
        };
    }
    pub fn stop_recording(&mut self) {
        if let Some(start) = self.recording.started.take() {
            self.recording.elapsed = start.elapsed().as_secs();
        }
    }
    pub fn toggle_decoder(&mut self) {
        if self.enabled {
            self.enabled = false;
        } else if self.bytes == 0 {
            self.start();
        } else {
            self.enabled = true;
        }
    }
    pub fn disable(&mut self) {
        self.interrupted = true;
        self.stop_recording();
        self.enabled = false;
    }
    pub fn recording_snapshot(&self) -> Capture {
        self.recording.capture.clone()
    }
    fn sync_recording(&mut self) {
        // Clearing the preview resets its block indices but keeps recording. Anchor to
        // the newest shared block so late decode results cannot rebind an older capture.
        if self.recording.capture.blocks.last().is_some_and(|last| {
            self.blocks
                .get(self.recording.last_block)
                .is_some_and(|b| Arc::ptr_eq(&last.data, &b.data))
        }) {
            self.recording.capture.options = self.options;
            self.recording.capture.framing = self.capture_framing();
            // An explicit return to automatic matching must not keep a manual profile.
            self.recording.capture.profile = self.active_profile().cloned();
        }
    }
    pub fn receive(&mut self, ms: u64, data: &[u8]) {
        if !self.enabled || data.is_empty() {
            // A frame must never span a gap while the decoder was disabled.
            self.interrupted |= !data.is_empty();
            return;
        }
        if self.bytes + data.len() > MAX_RAW || self.blocks.len() >= MAX_EVENTS {
            self.disable();
            self.stopped = "采集已达上限 · 请保存后清空".into();
            return;
        }
        if self.interrupted {
            self.interrupted = false;
            if self.bytes > 0 {
                self.cuts.push(self.bytes);
                if self.recording() && self.recording.bytes > 0 {
                    self.recording.capture.cuts.push(self.recording.bytes);
                }
            }
            if !self.inspected {
                self.prefix.clear();
            }
        }
        // Only the first zero-terminated record can authorize replay of the whole capture.
        if !self.inspected {
            for &byte in data {
                if byte == 0 || !trex::could_announce(&self.prefix, byte) {
                    self.inspected = true;
                    if byte == 0 {
                        self.received = trex::identity(&self.prefix).map(str::to_owned);
                    }
                    break;
                }
                self.prefix.push(byte);
            }
        }
        let ns = if ms < 86_400_000 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64
        } else {
            ms.saturating_mul(1_000_000)
        };
        self.blocks.push(Block {
            ns,
            data: Arc::from(data),
        });
        self.bytes += data.len();
        self.ends.push(self.bytes);
        if self.recording() {
            if self.recording.bytes + data.len() > MAX_RAW
                || self.recording.capture.blocks.len() >= MAX_EVENTS
            {
                self.stop_recording();
                self.stopped = "录制已达 16 MiB / 10 万块上限 · 已自动停止录制，请保存".into();
            } else {
                self.recording.bytes += data.len();
                self.recording
                    .capture
                    .blocks
                    .push(self.blocks[self.blocks.len() - 1].clone());
                self.recording.last_block = self.blocks.len() - 1;
                self.sync_recording();
            }
        }
    }
    // Cloned snapshots share RX blocks. A fresh capture never reuses the first block,
    // even when the same port and number of bytes are seen after a reset.
    pub fn unsaved(&self) -> usize {
        self.bytes.saturating_sub(self.saved)
    }
    pub fn mark_saved(&mut self, first: &Arc<[u8]>, bytes: usize) {
        let rec = &mut self.recording;
        if rec
            .capture
            .blocks
            .first()
            .is_some_and(|b| Arc::ptr_eq(&b.data, first))
        {
            rec.saved = rec.saved.max(bytes.min(rec.bytes));
        }
        if self
            .blocks
            .first()
            .is_some_and(|b| Arc::ptr_eq(&b.data, first))
        {
            self.saved = self.saved.max(bytes.min(self.bytes));
        }
    }
    pub fn replacing(&self) -> bool {
        self.replacing
    }
    pub fn can_export_rows(&self) -> bool {
        !self.replacing
            && !self.failed
            && !self.needs_choice
            && (!self.visible.is_empty() || (self.dropped_rows > 0 && self.published > 0))
    }
    /// Export original published record indices matching the active filter, including
    /// earlier records whose display rows were evicted by the display budget.
    pub fn export_indices(&self) -> Vec<usize> {
        if self.dropped_rows == 0 {
            let mut indices: Vec<usize> = self
                .visible
                .iter()
                .flat_map(|&i| self.rows[i].records.clone())
                .collect();
            indices.dedup();
            return indices;
        }
        if self.level_mask == 0 && self.query.is_empty() && self.file_filter.is_empty() {
            return (0..self.published).collect();
        }
        // An evicted row can span several events or end in the middle of one.
        // Rebuild only the dropped prefix, retaining at most one unfinished row
        // between events. Apply the current filters even if they changed later.
        let mut indices = Vec::new();
        let mut rows = Vec::new();
        let mut continuing = false;
        let mut remaining = self.dropped_rows;
        let overlap = self.query.chars().count().saturating_mul(4);
        let profile = self.shown.as_deref().filter(|_| self.join_lines);
        for i in 0..self.published {
            Self::project_record(
                &self.lines, &self.cuts, profile, i, &mut rows, &mut continuing,
            );
            let complete = remaining.min(rows.len() - usize::from(continuing));
            for mut row in rows.drain(..complete) {
                if Self::match_row(
                    &mut row, &self.lines, self.level_mask, &self.file_filter, &self.query, overlap,
                ) {
                    // Multi-line events may occur in thousands of consecutive rows.
                    if indices.last() == Some(&row.records.start) {
                        row.records.start += 1;
                    }
                    indices.extend(row.records);
                }
            }
            remaining -= complete;
            if remaining == 0 {
                break;
            }
        }
        indices.extend(
            self.visible
                .iter()
                .flat_map(|&i| self.rows[i].records.clone()),
        );
        indices.dedup();
        indices
    }
    // Preserve original row numbers and the exact events shown, even while paused.
    pub fn displayed_capture(&self) -> Capture {
        Capture {
            events: self.lines[..self.published].iter()
                .map(|line| (line.ms * 1_000_000, line.event.clone()))
                .collect(),
            ..Default::default()
        }
    }
    #[cfg(test)]
    pub(super) fn replay_batch(&mut self) -> Result<Vec<Line>> {
        let engine = self.engine.as_mut().context("missing live decoder")?;
        engine.process(&self.blocks, 0, &self.cuts)?;
        Ok(std::mem::take(&mut engine.batch))
    }
    fn capture_framing(&self) -> Framing {
        if self.framing == Framing::Auto && !self.actual.doubled()
            && (self.processed < self.bytes || self.replacing) {
            Framing::Auto
        } else {
            self.actual
        }
    }

    pub fn snapshot(&self) -> Capture {
        Capture {
            blocks: self.blocks.clone(),
            cuts: self.cuts.clone(),
            options:self.options,
            framing: self.capture_framing(),
            profile: self.manual.clone(),
            ..Default::default()
        }
    }

    /// Retain the whole packet crossing the pre-trigger boundary. Only a
    /// partially retained first block needs copying, all later blocks are shared.
    pub fn window_snapshot(&self, pre_start_ns: u64) -> Capture {
        if self.blocks.is_empty() {
            return Capture {
                options: self.options,
                framing: self.capture_framing(),
                profile: self.active_profile().cloned(),
                ..Default::default()
            };
        }
        let first_idx = self
            .blocks
            .iter()
            .position(|b| b.ns >= pre_start_ns)
            .unwrap_or_else(|| self.blocks.len().saturating_sub(1));
        let block_start = self.ends[first_idx] - self.blocks[first_idx].data.len();
        // The window can begin inside a record or on NONE padding between
        // records. Replay from a known packet start in this connection only.
        let byte_origin = if self.lines.last().is_some_and(|l| l.wire.end > block_start) {
            let cut = self.cuts.partition_point(|&offset| offset <= block_start);
            let segment = self.cuts[..cut].last().copied().unwrap_or(0);
            let end = self.lines.partition_point(|line| line.wire.start <= block_start);
            self.lines[..end].last().map_or(segment, |line| line.wire.start.max(segment))
        } else {
            block_start
        };
        let first_idx = self.ends.partition_point(|&end| end <= byte_origin);
        let mut blocks = self.blocks[first_idx..].to_vec();
        let skip = byte_origin - (self.ends[first_idx] - blocks[0].data.len());
        if skip != 0 {
            blocks[0].data = Arc::from(&blocks[0].data[skip..]);
        }
        let cuts = self
            .cuts
            .iter()
            .filter_map(|&c| c.checked_sub(byte_origin).filter(|&rel| rel > 0))
            .collect();
        Capture {
            blocks,
            cuts,
            options: self.options,
            framing: self.capture_framing(),
            profile: self.active_profile().cloned(),
            ..Default::default()
        }
    }

    pub fn focus_line(&mut self, line_idx: usize) {
        if let Some(vis_pos) = self
            .visible
            .iter()
            .position(|&row_idx| self.rows[row_idx].records.contains(&line_idx))
        {
            self.selection = Some((vis_pos, vis_pos));
            self.follow = false;
            self.scroll.scroll_to_item(vis_pos, ScrollStrategy::Center);
        }
    }
}
impl Capture {
    pub fn save_marker(&self) -> Option<(Arc<[u8]>, usize)> {
        let first = self.blocks.first()?.data.clone();
        Some((first, self.blocks.iter().map(|b| b.data.len()).sum()))
    }
}
impl Console {
    pub(in crate::desktop) fn dictionary_registered(&mut self, id: &str, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            tab.trice.registered(id);
        }
        cx.notify();
    }
}
impl Tab {
    pub(in crate::desktop) fn poll_trice(&mut self, cx: &mut Context<Console>) {
        let live = &mut self.trice;
        if live.failed || live.next >= live.blocks.len() {
            return;
        }
        let Some(mut engine) = live.engine.take() else {
            return;
        };
        engine.decoder.watch.clear();
        if !live.frozen && !live.replacing && let Some(scope)=&live.scope{
            engine.decoder.watch.extend(std::iter::once(scope).chain(&scope.extra).map(|s|s.id));
        }
        let end = live.batch_end();
        let processed = live.ends[end - 1] - live.processed;
        let batch = live.blocks[live.next..end].to_vec();
        live.next = end;
        let offset = live.processed;
        let cuts = live.cuts[live.cuts.partition_point(|&n| n < offset)
            ..live.cuts.partition_point(|&n| n < offset + processed)].to_vec();
        let generation = live.generation;
        let first = live.received.clone();
        let tab = self.log.clone();
        cx.spawn(async move |weak, cx| {
            let mut stream = cx
                .background_spawn(async move {
                    if let Err(e) = engine.process(&batch, offset, &cuts) {
                        engine.status = e.to_string();
                        engine.failed = true;
                        if engine.decoder.changed
                            && engine.count == 0
                            && let Some(id) = first.as_deref()
                        {
                            engine.available = Profile::lookup(id).is_ok();
                        }
                    }
                    engine
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                let Some(t) = s.tabs.iter_mut().find(|t| t.log == tab) else {
                    return;
                };
                let l = &mut t.trice;
                if l.generation != generation {
                    return;
                }
                // Structural changes and diagnostics still require a whole-window update.
                let initial = l.shown.is_none() || l.replacing || l.lines.is_empty();
                let state = (l.lost, l.needs_choice, l.available, l.changed, l.failed);
                if !stream.status.is_empty() {
                    l.status.clone_from(&stream.status)
                }
                l.processed += processed;
                l.actual = stream.decoder.mode;
                l.lost = stream.decoder.lost();
                l.needs_choice = stream.decoder.needs_choice();
                l.count = stream.count;
                l.builds = stream.builds;
                l.raw = stream.raw;
                l.unknown = stream.unknown;
                l.jumps = stream.jumps;
                l.failed = stream.failed;
                l.available |= stream.available;
                l.changed = stream.decoder.changed && (stream.count != 0 || l.received.is_none());
                l.decoded = stream.profile.clone();
                // Registration can race with a lookup that was already in flight.
                if stream.failed
                    && !stream.available
                    && l.available
                    && !l.changed
                    && l.manual.is_none()
                    && !l.frozen
                    && l.enabled
                    && l.received.is_some()
                {
                    l.retry();
                    t.poll_trice(cx);
                    cx.notify();
                    return;
                }
                l.commit_batch(&mut stream);
                l.sync_recording();
                let mut trigger_fired = false;
                if !l.replacing
                    && let Some((hit_line, pause, reason)) =
                        l.trigger.inspect_new_lines(&l.lines, std::time::Instant::now())
                {
                    trigger_fired = true;
                    l.focus_line(hit_line);
                    if pause && !l.frozen {
                        l.frozen = true;
                    }
                    s.offline.notice = format!("Trice 异常抓拍已触发 · {reason}");
                }
                let failed = stream.failed;
                let layout = initial || !stream.status.is_empty()
                    || state != (l.lost, l.needs_choice, l.available, l.changed, l.failed);
                let more = !failed && !l.needs_choice && l.next < l.blocks.len();
                l.engine = Some(stream);
                if more {
                    t.poll_trice(cx);
                }
                if trigger_fired || failed {
                    cx.notify()
                } else if s.visible && !s.offline.visible && s.tab().log == tab {
                    if layout {
                        cx.notify();
                    } else {
                        // Decode can finish after the last RX frame. Coalesce the completed
                        // batch with the next display deadline, even if the wire goes quiet.
                        let refresh = &mut s.tabs[s.active].refresh;
                        refresh.decoded = true;
                        if refresh.deadline.is_none_or(|due| due <= std::time::Instant::now()) {
                            s.loop_wake.notify();
                        }
                    }
                }
            });
        })
        .detach();
    }
}
impl Live {
    // Only the historical prefix needs large batches. Live RX must return to
    // its normal latency budget even though the replay status stays visible.
    fn batch_end(&self) -> usize {
        let (blocks, limit) = if self.processed < self.replay_bytes {
            (16_384, self.replay_bytes.min(self.processed + 2 * MIB))
        } else {
            (512, self.processed + 256 * 1024)
        };
        let stop = (self.next + blocks).min(self.ends.len());
        self.next + self.ends[self.next..stop].partition_point(|&end| end <= limit).max(1)
    }

    fn commit_batch(&mut self, stream: &mut Stream) {
        if self.replacing {
            // Keep the last coherent table during replay, including while paused.
            if stream.failed || self.frozen || self.processed < self.replay_bytes
                || stream.batch.is_empty() || stream.decoder.needs_choice()
            {
                return;
            }
            if !self.rows.is_empty() && (stream.decoder.lost() || stream.raw + stream.builds == stream.count) {
                self.status = "重解析未获得有效日志，保留原显示".into();
                return;
            }
            // A later valid packet can complete a replay that initially yielded only RAW.
            self.status = if stream.status.is_empty() {
                self.binding_status()
            } else {
                stream.status.clone()
            };
            self.clear_rows();
            self.trigger.table_replaced(self.replay_bytes);
            self.replacing = false;
        }
        let begin=self.lines.len();
        self.append(std::mem::take(&mut stream.batch));
        if !self.frozen {
            self.shown = stream.profile.clone();
            self.publish();
        }
        for line in &mut self.lines[begin..] {
            if line.event.samples.is_some() && let Some(e)=Arc::get_mut(&mut line.event){e.samples=None;}
        }
    }
    pub fn toggle_freeze(&mut self) {
        self.frozen = !self.frozen;
        if !self.frozen
            && self.available
            && !self.changed
            && self.failed
            && self.enabled
            && self.manual.is_none()
        {
            self.retry();
            return;
        }
        if !self.frozen {
            if self.replacing {
                if let Some(mut stream) = self.engine.take() {
                    self.commit_batch(&mut stream);
                    self.sync_recording();
                    self.engine = Some(stream);
                }
                return;
            }
            self.shown = self.decoded.clone();
            self.follow = true;
            self.publish();
            self.tail();
        }
    }
}

impl Live {
    fn append(&mut self, batch: Vec<Line>) {
        let mut batch = batch;
        let Some(first) = batch.first() else { return };
        // Auto can release older data. Seek once, then walk the ordered wire ends
        // (multiple events in a packet share the same end).
        let mut block = self.ends.partition_point(|&end| end < first.wire.end);
        for line in &mut batch {
            while self.ends[block] < line.wire.end {
                block += 1;
            }
            line.ms = self.blocks[block].ns / 1_000_000;
        }
        if self.lines.is_empty() {
            self.lines = batch;
        } else {
            self.lines.append(&mut batch);
        }
    }
    pub fn detail_hex(&self, span: Range<usize>) -> String {
        let stop = span.end.min(span.start + 128);
        let mut data=vec![];
        self.copy_wire(span.start..stop,&mut data);
        let mut hex = crate::desktop::ui::hexstr(&data);
        if span.end > stop {hex.push_str(" …")}
        hex
    }
    fn copy_wire(&self,span:Range<usize>,data:&mut Vec<u8>){
        data.clear();
        let stop=span.end;
        let first = self.ends.partition_point(|&end| end <= span.start);
        for i in first..self.blocks.len() {
            let start = self.ends[i] - self.blocks[i].data.len();
            if start >= stop {
                break;
            }
            data.extend_from_slice(
                &self.blocks[i].data
                    [span.start.saturating_sub(start)..stop.min(self.ends[i]) - start],
            );
        }
    }
    #[cfg(test)]
    pub(super) fn test_scope_batch(&mut self,lines:Vec<Line>,profile:Arc<Profile>){
        self.shown=Some(profile);
        self.append(lines);
        self.publish();
    }
    pub fn observe(&mut self,id:u16,stride:usize){
        self.scope=self.shown.as_ref().and_then(|p|crate::desktop::scope::Scope::new(p,id,stride));
        self.update_scope(self.published.saturating_sub(crate::desktop::scope::LIMIT),self.published);
    }
    fn update_scope(&mut self,mut start:usize,end:usize){
        let Some(profile)=self.shown.as_ref() else{return};
        let Some(mut scope)=self.scope.take() else{return};
        let mut wire=Vec::new();let mut missing=Vec::new();let mut scratch=Vec::new();
        while start>0 && start<end && self.lines[start-1].wire==self.lines[start].wire {start-=1;}
        while start<end{
            let line=&self.lines[start];
            let mut next=start+1;
            while next<end && self.lines[next].wire==line.wire {next+=1;}
            let group=&self.lines[start..next];
            if (start>0 && self.cuts.partition_point(|c|*c<=line.wire.start)!=self.cuts.partition_point(|c|*c<=self.lines[start-1].wire.start))
                || group.iter().any(|l|l.event.extra.contains_key("cycle_jump")||l.event.extra.contains_key("cycle_boundary")||l.event.level=="RAW"){scope.interrupt();for t in &mut scope.extra{t.interrupt()}}
            let ms=line.ms as i64-self.lines[0].ms as i64;
            missing.clear();
            for track in std::iter::once(&scope).chain(&scope.extra){
                if group.iter().any(|l|l.event.id==track.id && l.event.samples.is_none() && l.event.level!="RAW" && l.event.level!="BUILD" && !l.event.extra.contains_key("typeX0")){
                    missing.push(track.id);
                }
            }
            let mut push=|id,ordinal:usize,values:&[f64]|{
                {let track=&mut scope;
                    let target=if track.id==id{Some(track)}else{track.extra.iter_mut().find(|t|t.id==id)};
                    if let Some(t)=target{t.accept(start+ordinal,ms,values,group.get(ordinal).is_some_and(|l|l.event.id==id && l.event.level!="RAW"));}
                }
            };
            for (i,l) in group.iter().enumerate(){
                if !missing.contains(&l.event.id) && let Some(values)=&l.event.samples{push(l.event.id,i,values);}
            }
            if !missing.is_empty(){
                self.copy_wire(line.wire.clone(),&mut wire);
                if framing::numeric_batch(self.actual,&wire,profile,&missing,&mut scratch,&mut push).is_err(){
                    scope.interrupt();for x in &mut scope.extra{x.interrupt();}
                }
            }
            start=next;
        }
        scope.setup();self.scope=Some(scope);
    }
    pub fn tail(&self) {
        if let Some(last) = self.visible.len().checked_sub(1) {
            self.scroll
                .scroll_to_item_strict(last, ScrollStrategy::Bottom);
        }
    }
    fn publish(&mut self) {
        let before = self.visible.len();
        if self.scope.is_some(){self.update_scope(self.published,self.lines.len());}
        self.index(self.lines.len());
        if self.follow && self.visible.len() != before {
            self.tail()
        }
    }
    fn event_matches_query(e: &Event, query: &str) -> bool {
        contains_icase(&e.level, query)
            || (!e.is_extension() && u16_contains(e.id, query))
            || contains_icase(&e.detail(), query)
    }

    fn project_record(
        lines: &[Line],
        cuts: &[usize],
        join_profile: Option<&Profile>,
        i: usize,
        rows: &mut Vec<DisplayRow>,
        continuing: &mut bool,
    ) -> usize {
        let e = &lines[i].event;
        if matches!(e.level.as_str(), "RAW" | "BUILD") || e.is_extension()
            || !join_profile.is_some_and(|p| p.templates.contains_key(&e.id))
        {
            *continuing = false;
            let text = e.row_text();
            let added = text.len();
            rows.push(DisplayRow::new(i, text));
            return added;
        }
        if i > 0 && *continuing {
            let next = cuts.partition_point(|&cut| cut < lines[i - 1].wire.end);
            if cuts.get(next).is_some_and(|&cut| cut <= lines[i].wire.start) {
                *continuing = false;
            }
        }
        let mut added = 0;
        let text = &e.message;
        for part in text.split_inclusive('\n').chain(text.is_empty().then_some("")) {
            let piece = part.trim_end_matches('\n').trim_end_matches('\r');
            if *continuing && let Some(row) = rows.last()
                && (row.text.len() >= MAX_CONT_ROW_BYTES
                    || (!row.text.is_empty() && row.text.len() + piece.len() > MAX_CONT_ROW_BYTES)
                    || row.records.len() >= MAX_CONT_ROW_RECORDS)
            {
                *continuing = false;
            }
            if !*continuing {
                rows.push(DisplayRow::new(i, String::new()));
            }
            let row = rows.last_mut().unwrap();
            row.records.end = i + 1;
            row.text.push_str(piece);
            added += piece.len();
            *continuing = !part.ends_with('\n');
        }
        added
    }

    fn index(&mut self, end: usize) {
        if self.published == end {
            return;
        }
        let profile = self.shown.clone().filter(|_| self.join_lines);
        let mut match_from = self.rows.len().saturating_sub(usize::from(self.continuing));
        let added = end - self.published;
        self.rows.reserve(added);
        if self.query.is_empty() && self.level_mask == 0 && self.file_filter.is_empty() {
            self.visible.reserve(added);
        }
        for i in self.published..end {
            let file_ref = &self.lines[i].event.file;
            if !file_ref.is_empty()
                && self.source_files.len() < 256
                && !self.source_files.contains(file_ref)
            {
                self.source_files.insert(file_ref.clone());
            }
            self.display_bytes += Self::project_record(
                &self.lines, &self.cuts, profile.as_deref(), i, &mut self.rows, &mut self.continuing,
            );
            if self.rows.len() >= MAX_DISPLAY_ROWS + DISPLAY_EVICT_BATCH
                || self.display_bytes >= MAX_DISPLAY_BYTES + DISPLAY_BYTES_EVICT_BATCH
            {
                self.match_rows_incremental(match_from);
                self.enforce_display_budget();
                match_from = self.rows.len().saturating_sub(usize::from(self.continuing));
            }
        }
        self.published = end;
        self.match_rows_incremental(match_from);
        self.enforce_display_budget();
    }

    fn match_row(
        row: &mut DisplayRow,
        lines: &[Line],
        mask: usize,
        file: &str,
        query: &str,
        overlap: usize,
    ) -> bool {
        let matched = row.level_hit && row.file_hit && row.query_hit;
        let added = &lines[row.scanned_records..row.records.end];
        if !row.level_hit {
            row.level_hit = mask == 0 || added.iter().any(|l| Self::matches_level(mask, &l.event.level));
        }
        if !row.file_hit {
            row.file_hit = file.is_empty() || added.iter().any(|l| l.event.file.eq_ignore_ascii_case(file));
        }
        if !row.query_hit {
            let start = row.text.floor_char_boundary(row.scanned_text.saturating_sub(overlap));
            row.query_hit = query.is_empty() || contains_icase(&row.text[start..], query)
                || added.iter().any(|l| Self::event_matches_query(&l.event, query));
        }
        row.scanned_records = row.records.end;
        row.scanned_text = row.text.len();
        !matched && row.level_hit && row.file_hit && row.query_hit
    }

    fn match_rows_incremental(&mut self, start: usize) {
        let overlap = self.query.chars().count().saturating_mul(4);
        for i in start..self.rows.len() {
            if Self::match_row(
                &mut self.rows[i], &self.lines, self.level_mask, &self.file_filter, &self.query, overlap,
            ) {
                self.visible.push(i);
            }
        }
    }

    fn enforce_display_budget(&mut self) {
        let mut drop = if self.rows.len() > MAX_DISPLAY_ROWS {
            let floor = MAX_DISPLAY_ROWS.saturating_sub(DISPLAY_EVICT_BATCH).max(1);
            self.rows.len().saturating_sub(floor)
        } else {
            0
        };
        if self.display_bytes > MAX_DISPLAY_BYTES && self.rows.len() > 1 {
            let target = MAX_DISPLAY_BYTES.saturating_sub(DISPLAY_BYTES_EVICT_BATCH);
            let mut bytes = self.display_bytes;
            let mut by_bytes = 0;
            while by_bytes + 1 < self.rows.len() && bytes > target {
                bytes = bytes.saturating_sub(self.rows[by_bytes].text.len());
                by_bytes += 1;
            }
            drop = drop.max(by_bytes);
        }
        if drop == 0 {
            return;
        }
        let evicted_bytes: usize = self.rows[..drop].iter().map(|r| r.text.len()).sum();
        self.rows.drain(..drop);
        self.dropped_rows += drop;
        self.display_bytes = self.display_bytes.saturating_sub(evicted_bytes);
        let dropped_visible = self.visible.partition_point(|&idx| idx < drop);
        self.visible.drain(..dropped_visible);
        for idx in &mut self.visible {
            *idx -= drop;
        }
        if let Some((a, b)) = self.selection {
            if self.visible.is_empty() || (a < dropped_visible && b < dropped_visible) {
                self.selection = None;
            } else {
                let last = self.visible.len() - 1;
                self.selection = Some((
                    a.saturating_sub(dropped_visible).min(last),
                    b.saturating_sub(dropped_visible).min(last),
                ));
            }
        }
    }

    pub fn filter(&mut self, level: usize, query: Option<String>) {
        if level == 0 && query.as_deref() == Some("") {
            self.file_filter.clear();
        }
        self.filter_mask(if level==0 {0}else{1<<level}, query)
    }
    pub fn set_file_filter(&mut self, file: String) {
        self.file_filter = file;
        self.filter_mask(self.level_mask, None);
    }
    fn matches_level(mask:usize,level:&str)->bool {
        mask==0 || LEVELS.iter().enumerate().skip(1).any(|(i,&name)|mask&(1<<i)!=0 && name==level)
    }
    pub fn filter_mask(&mut self, mask:usize, query:Option<String>) {
        self.level_mask=mask;
        if let Some(q) = query {
            self.query = q.trim().to_lowercase()
        }
        self.selection = None;
        self.visible.clear();
        for row in &mut self.rows {
            row.reset_match();
        }
        self.match_rows_incremental(0);
        self.follow = self.query.is_empty();
        self.scroll = UniformListScrollHandle::new();
        if self.follow {
            self.tail()
        }
    }
    pub fn select_row(&mut self, j: usize, extend: bool) {
        if j >= self.visible.len() {
            return;
        }
        let start = self.selection.filter(|_| extend).map_or(j, |s| s.0);
        self.selection = Some((start, j));
        if let Some(q)=&mut self.scope { q.highlight(self.rows[self.visible[j]].records.clone()); }
        self.follow = false;
    }
    pub fn selected(&self) -> Range<usize> {
        self.selection
            .and_then(|(_, j)| self.visible.get(j))
            .map(|&i| self.rows[i].records.clone())
            .unwrap_or_default()
    }
    /// Formats selected Trice display rows for clipboard copy.
    /// `full = false` copies decoded text only; `full = true` includes row number,
    /// timestamp, direction, level, full IDs, and decoded text (tab-separated).
    pub fn format_copy(&self, full: bool) -> Option<(String, usize)> {
        let (a, b) = self.selection?;
        if self.visible.is_empty() {
            return None;
        }
        let lo = a.min(b).min(self.visible.len() - 1);
        let hi = a.max(b).min(self.visible.len() - 1);
        let mut text = String::new();
        let mut count = 0usize;
        for &i in &self.visible[lo..=hi] {
            let display = &self.rows[i];
            if count != 0 {
                text.push_str("\r\n");
            }
            if full {
                let line = &self.lines[display.records.start];
                let e = &line.event;
                let _ = write!(
                    text,
                    "{}\t{}\t↓ RX\t{}\t{}\t{}",
                    self.dropped_rows + i + 1,
                    crate::desktop::simulation::clock_text(line.ms),
                    e.level,
                    display.ids_full(&self.lines),
                    display.text
                );
                if display.records.len() == 1 {
                    let detail = e.detail();
                    if !detail.is_empty() { let _ = write!(text, "\t{detail}"); }
                }
            } else {
                text.push_str(&display.text);
            }
            count += 1;
        }
        (count > 0).then_some((text, count))
    }
}

#[cfg(test)]
mod file_filter_tests {
    use super::*;

    fn mk_line(id: u16, level: &str, file: &str, msg: &str) -> Line {
        Line {
            event: Arc::new(Event {
                id,
                level: level.to_owned(),
                message: msg.to_owned(),
                file: file.to_owned(),
                line: 42,
                ..Default::default()
            }),
            wire: 0..4,
            ms: 1000,
        }
    }

    #[test]
    fn live_file_filter_filters_visible_export_and_resets() {
        let mut live = Live::default();
        live.lines.push(mk_line(1, "INFO", "src/motor.c", "start\n"));
        live.lines.push(mk_line(2, "ERROR", "src/can.c", "bus off\n"));
        live.lines.push(mk_line(3, "INFO", "src/CAN.C", "recovered\n"));
        live.lines.push(mk_line(4, "WARNING", "", "unknown source\n"));
        live.index(4);

        assert_eq!(live.visible.len(), 4);
        assert_eq!(live.export_indices(), vec![0, 1, 2, 3]);
        assert!(live.source_files.contains("src/motor.c"));
        assert!(live.source_files.contains("src/can.c"));

        live.set_file_filter("src/can.c".into());
        assert_eq!(live.visible, vec![1, 2]);
        assert_eq!(live.export_indices(), vec![1, 2]);

        // Combined with level filter (ERROR is index 3 in LEVELS).
        let err_idx = LEVELS.iter().position(|&l| l == "ERROR").unwrap();
        live.filter(err_idx, None);
        assert_eq!(live.visible, vec![1]);
        assert_eq!(live.export_indices(), vec![1]);

        // Reset via filter(0, Some("")) clears file_filter as well.
        live.filter(0, Some(String::new()));
        assert!(live.file_filter.is_empty());
        assert_eq!(live.visible, vec![0, 1, 2, 3]);
        assert_eq!(live.export_indices(), vec![0, 1, 2, 3]);

        // Clearing rows (e.g. on dictionary switch / re-decode) must also clear
        // discovered source files so stale modules never linger in the dropdown.
        live.test_clear_projection();
        assert!(live.source_files.is_empty());
        assert!(live.lines.is_empty());
    }

    #[test]
    fn contains_icase_and_u16_match_expected_cases() {
        assert!(contains_icase("Motor ERROR code=42", "error"));
        assert!(contains_icase("电机超时Warning!", "warning"));
        assert!(!contains_icase("short", "longer_needle"));
        assert!(contains_icase("电机过温告警", "过温"));
        assert!(contains_icase("anything", ""));
        assert!(u16_contains(0, "0"));
        assert!(u16_contains(65535, "553"));
        assert!(!u16_contains(1234, "5"));
    }

    #[test]
    fn recording_cap_stops_capture_and_save_rejects_oversized_payload() {
        let mut live = Live::default();
        live.start();
        live.start_recording();
        assert!(live.recording());
        // Feed 16 x 1 MiB = MAX_RAW bytes; next block must stop capture cleanly.
        let chunk = vec![0x11u8; 1024 * 1024];
        for i in 0..16u64 {
            live.receive(1000 + i, &chunk);
        }
        assert_eq!(live.recorded(), MAX_RAW);
        live.receive(2000, &[0x22]);
        assert!(!live.recording(), "recording must stop when exceeding MAX_RAW");
        assert!(!live.stopped.is_empty());

        // Capture::save also enforces MAX_RAW / MAX_EVENTS directly.
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let big_block = Block {
            ns: 1_000_000,
            data: Arc::from(vec![0u8; 1024 * 1024]),
        };
        let cap = Capture {
            blocks: vec![big_block; 17],
            ..Default::default()
        };
        let err = cap.save(dir.path().join("too-big.xlog"), true).unwrap_err();
        assert!(err.to_string().contains("16 MiB"));
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::{Arc, Event, Framing, Line, Live, Stream};

    #[test]
    fn raw_and_build_only_replay_preserves_table_until_valid_log_arrives() {
        let mut live = Live::default();
        live.start();
        live.receive(90_000_000, &[1, 2, 3]);
        let line = |level: &str, id, pos| Line {
            event: Arc::new(Event { level: level.into(), id, message: "sample".into(), ..Default::default() }),
            wire: pos..pos + 1,
            ms: 0,
        };
        live.append(vec![line("INFO", 1, 0)]);
        live.publish();
        assert!(live.can_export_rows());
        live.set_framing(Framing::Cobs);
        live.processed = live.bytes;
        let mut stream = Stream {
            batch: vec![line("RAW", 0, 0), line("BUILD", 0, 1)],
            raw: 1, builds: 1, count: 2, ..Default::default()
        };
        live.commit_batch(&mut stream);
        assert!(live.replacing() && !live.can_export_rows());
        assert_eq!(live.lines[0].event.id, 1);
        stream.batch.push(line("INFO", 2, 2));
        stream.count += 1;
        live.commit_batch(&mut stream);
        assert!(!live.replacing() && live.can_export_rows());
        assert!(!live.status.contains("保留原显示"));
        assert_eq!(live.lines.len(), 3);
        assert_eq!(live.lines[2].event.id, 2);
    }
}
