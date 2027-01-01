//! Trice decoded-stream anomaly trigger with pre-trigger + post-trigger
//! time-windowed `.xlog` capture (zero-copy over `Live`'s RX `Block` buffer).
use super::Event;
use anyhow::{Result, bail, ensure};
use regex::RegexBuilder;
use std::{
    collections::BTreeSet,
    path::PathBuf,
    time::{Duration, Instant},
};

pub(in crate::desktop) const PRE_PRESETS: [u64; 4] = [10, 30, 60, 120];
pub(in crate::desktop) const POST_PRESETS: [u64; 4] = [0, 3, 5, 10];
pub(in crate::desktop) const COOLDOWN_SECS: u64 = 15;

fn default_true() -> bool {
    true
}
fn default_pre_secs() -> u64 {
    30
}
fn default_post_secs() -> u64 {
    5
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::desktop) struct TriggerConfig {
    #[serde(default)]
    pub keyword: String,
    #[serde(default)]
    pub ids: String,
    #[serde(default = "default_true")]
    pub level_error: bool,
    #[serde(default)]
    pub level_raw: bool,
    #[serde(default = "default_pre_secs")]
    pub pre_secs: u64,
    #[serde(default = "default_post_secs")]
    pub post_secs: u64,
    #[serde(default)]
    pub pause_on_hit: bool,
    #[serde(default)]
    pub continuous: bool,
}

impl Default for TriggerConfig {
    fn default() -> Self {
        Self {
            keyword: String::new(),
            ids: String::new(),
            level_error: true,
            level_raw: false,
            pre_secs: 30,
            post_secs: 5,
            pause_on_hit: false,
            continuous: false,
        }
    }
}

enum KeywordMatcher {
    Plain(String),
    Regex(regex::Regex),
}

pub(in crate::desktop) struct CompiledRule {
    keyword: Option<KeywordMatcher>,
    ids: BTreeSet<u16>,
    level_error: bool,
    level_raw: bool,
    pub pre_secs: u64,
    pub post_secs: u64,
    pub pause_on_hit: bool,
    pub continuous: bool,
}

impl CompiledRule {
    pub(in crate::desktop) fn compile(cfg: &TriggerConfig) -> Result<Self> {
        let kw_raw = cfg.keyword.trim();
        let keyword = if kw_raw.is_empty() {
            None
        } else if let Some(pat) = kw_raw.strip_prefix("re:") {
            let pat = pat.trim();
            ensure!(!pat.is_empty(), "正则条件不能为空");
            let re = RegexBuilder::new(pat)
                .case_insensitive(true)
                .size_limit(256 * 1024)
                .build()
                .map_err(|e| anyhow::anyhow!("正则无效：{e}"))?;
            Some(KeywordMatcher::Regex(re))
        } else {
            Some(KeywordMatcher::Plain(kw_raw.to_lowercase()))
        };

        let mut ids = BTreeSet::new();
        for tok in cfg
            .ids
            .split(|c: char| c == ',' || c == '，' || c == ';' || c.is_whitespace())
            .filter(|s| !s.is_empty())
        {
            let clean = tok.strip_prefix('#').unwrap_or(tok);
            let id: u16 = clean
                .parse()
                .map_err(|_| anyhow::anyhow!("无效的 Trice ID：「{tok}」"))?;
            ensure!(
                id <= trice_protocol::MAX_ID,
                "Trice ID 超出 14 位范围（0..={}）：{id}",
                trice_protocol::MAX_ID
            );
            ids.insert(id);
        }

        if keyword.is_none() && ids.is_empty() && !cfg.level_error && !cfg.level_raw {
            bail!("请至少启用一种触发条件（异常等级、关键词或 Trice ID）");
        }

        Ok(Self {
            keyword,
            ids,
            level_error: cfg.level_error,
            level_raw: cfg.level_raw,
            pre_secs: cfg.pre_secs.clamp(1, 600),
            post_secs: cfg.post_secs.min(60),
            pause_on_hit: cfg.pause_on_hit,
            continuous: cfg.continuous,
        })
    }

    /// Returns a concise human-readable match reason if `event` triggers this rule.
    pub(in crate::desktop) fn matches(&self, event: &Event) -> Option<String> {
        if event.level == "BUILD" {
            return None;
        }
        if self.level_raw && event.level == "RAW" {
            return Some("解码异常 RAW".into());
        }
        if self.level_error && matches!(event.level.as_str(), "ERROR" | "CRITICAL" | "FATAL") {
            return Some(format!("等级 {}", event.level));
        }
        if !self.ids.is_empty() && !event.is_extension() && self.ids.contains(&event.id) {
            return Some(format!("ID #{}", event.id));
        }
        if let Some(kw) = &self.keyword {
            match kw {
                KeywordMatcher::Plain(needle) => {
                    if super::live::contains_icase(&event.message, needle) {
                        return Some(format!("关键词 {needle}"));
                    }
                }
                KeywordMatcher::Regex(re) => {
                    if re.is_match(&event.message) {
                        return Some("正则命中".into());
                    }
                }
            }
        }
        None
    }
}

#[derive(Clone, Debug)]
pub(in crate::desktop) struct PendingCapture {
    pub pre_start_ns: u64,
    pub post_deadline: Instant,
    pub reason: String,
    pub continuous: bool,
}

#[derive(Default)]
pub(in crate::desktop) struct TriggerState {
    pub config: TriggerConfig,
    pub expanded: bool,
    rule: Option<CompiledRule>,
    pub pending: Option<PendingCapture>,
    pub cooldown_until: Option<Instant>,
    pub saving: bool,
    pub hits: usize,
    pub last_hit_line: Option<usize>,
    pub last_reason: String,
    pub last_path: Option<PathBuf>,
    pub status: String,
    pub error: String,
    checked_lines: usize,
    // Unlike display indexes, RX offsets survive a dictionary or framing change.
    checked_bytes: usize,
}

impl TriggerState {
    pub(in crate::desktop) fn armed(&self) -> bool {
        self.rule.is_some()
    }

    pub(in crate::desktop) fn arm(&mut self, current_lines: usize, received: usize) -> Result<()> {
        let compiled = CompiledRule::compile(&self.config)?;
        self.rule = Some(compiled);
        self.reset_cursor(current_lines);
        self.checked_bytes = received;
        self.cooldown_until = None;
        self.error.clear();
        self.status = format!(
            "守卫中 · 前 {}s + 后 {}s",
            self.config.pre_secs, self.config.post_secs
        );
        Ok(())
    }

    pub(in crate::desktop) fn disarm(&mut self) {
        self.rule = None;
        self.pending = None;
        self.last_hit_line = None;
        self.cooldown_until = None;
        self.error.clear();
        if self.last_path.is_none() {
            self.status.clear();
        }
    }

    pub(in crate::desktop) fn reset_cursor(&mut self, current_lines: usize) {
        self.checked_lines = current_lines;
        self.checked_bytes = 0;
        self.pending = None;
        self.last_hit_line = None;
    }

    pub(super) fn table_replaced(&mut self, replay_bytes: usize) {
        // Include buffered bytes that had not yet yielded any lines at retry.
        self.checked_bytes = self.checked_bytes.max(replay_bytes);
        self.checked_lines = 0;
        self.last_hit_line = None;
    }

    /// Scans newly appended decoded lines (`checked_lines..lines.len()`).
    /// Returns `true` if a new trigger fired (caller may pause/focus the hit line).
    pub(in crate::desktop) fn inspect_new_lines(
        &mut self,
        lines: &[super::live::Line],
        now: Instant,
    ) -> Option<(usize, bool, String)> {
        let start = self.checked_lines.min(lines.len());
        let boundary = self.checked_bytes;
        self.checked_lines = lines.len();
        if let Some(last) = lines.last() {
            self.checked_bytes = boundary.max(last.wire.end);
        }
        let rule = self.rule.as_ref()?;
        if self.pending.is_some() || self.saving
            || self.cooldown_until.is_some_and(|until| now < until)
        {
            return None;
        }
        // All rows in a multi-record packet share its end. Test the old boundary
        // once per batch, never advance it between sibling records.
        let start = start + lines[start..].partition_point(|l| l.wire.end <= boundary);
        for (offset, line) in lines[start..].iter().enumerate() {
            if let Some(reason) = rule.matches(&line.event) {
                let hit_line = start + offset;
                let hit_ns = line.ms.saturating_mul(1_000_000);
                let pre_ns = rule.pre_secs.saturating_mul(1_000_000_000);
                let pending = PendingCapture {
                    pre_start_ns: hit_ns.saturating_sub(pre_ns),
                    post_deadline: now + Duration::from_secs(rule.post_secs),
                    reason: reason.clone(),
                    continuous: rule.continuous,
                };
                let pause = rule.pause_on_hit;
                self.hits += 1;
                self.last_hit_line = Some(hit_line);
                self.last_reason = reason.clone();
                self.status = if rule.post_secs > 0 {
                    format!("命中（{reason}）· 收尾 {}s…", rule.post_secs)
                } else {
                    format!("命中（{reason}）· 正在保存抓拍…")
                };
                self.pending = Some(pending);
                return Some((hit_line, pause, reason));
            }
        }
        None
    }

    pub(in crate::desktop) fn flush_pending_now(&mut self, now: Instant) {
        if let Some(p) = &mut self.pending {
            p.post_deadline = now;
        }
    }

    /// Returns a completed `PendingCapture` once its post-trigger deadline elapses.
    pub(in crate::desktop) fn take_due_capture(&mut self, now: Instant) -> Option<PendingCapture> {
        let ready = self
            .pending
            .as_ref()
            .is_some_and(|p| now >= p.post_deadline);
        if !ready {
            return None;
        }
        let capture = self.pending.take()?;
        self.saving = true;
        if capture.continuous {
            self.cooldown_until = Some(now + Duration::from_secs(COOLDOWN_SECS));
        } else {
            self.rule = None;
        }
        self.status = format!("正在保存抓拍（{}）…", capture.reason);
        Some(capture)
    }

    pub(in crate::desktop) fn remaining_post_secs(&self, now: Instant) -> Option<u64> {
        let p = self.pending.as_ref()?;
        let rem = p.post_deadline.saturating_duration_since(now);
        Some(rem.as_secs() + u64::from(rem.subsec_millis() > 0))
    }

    pub(in crate::desktop) fn remaining_cooldown_secs(&self, now: Instant) -> Option<u64> {
        let until = self.cooldown_until?;
        if now >= until {
            return None;
        }
        let rem = until.saturating_duration_since(now);
        Some(rem.as_secs() + u64::from(rem.subsec_millis() > 0))
    }

    pub(in crate::desktop) fn clear_expired_cooldown(&mut self, now: Instant) -> bool {
        if self.cooldown_until.is_some_and(|until| now >= until) {
            self.cooldown_until = None;
            if self.armed() && self.pending.is_none() && !self.saving {
                self.status = format!(
                    "守卫中 · 前 {}s + 后 {}s",
                    self.config.pre_secs, self.config.post_secs
                );
            }
            return true;
        }
        false
    }

    pub(in crate::desktop) fn live_status(&self, now: Instant) -> String {
        if let Some(rem) = self.remaining_post_secs(now) {
            return format!("命中（{}）· 后录收尾 {}s…", self.last_reason, rem);
        }
        if let Some(rem) = self.remaining_cooldown_secs(now)
            && self.armed()
            && !self.saving
        {
            return format!("已抓拍（{}）· 冷却 {}s", self.last_reason, rem);
        }
        if self.armed() && !self.saving && self.cooldown_until.is_none() && self.error.is_empty() {
            return format!(
                "守卫中 · 前 {}s + 后 {}s",
                self.config.pre_secs, self.config.post_secs
            );
        }
        self.status.clone()
    }

    pub(in crate::desktop) fn finish_save(&mut self, result: Result<PathBuf, String>) {
        self.saving = false;
        match result {
            Ok(path) => {
                self.last_path = Some(path);
                self.error.clear();
                let suffix = if self.armed() {
                    " · 继续守卫（冷却中）"
                } else {
                    ""
                };
                self.status = format!("已抓拍（{}）{suffix}", self.last_reason);
            }
            Err(e) => {
                self.error = format!("抓拍保存失败 · {e}");
                self.status = if self.armed() {
                    "守卫中（上次保存失败）".into()
                } else {
                    "抓拍保存失败".into()
                };
            }
        }
    }
}

pub(in crate::desktop) fn capture_output_path(target: &str) -> Result<PathBuf> {
    let dir = super::projects::root_dir()?.join("captures");
    std::fs::create_dir_all(&dir)?;
    let safe_target: String = target
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect();
    let safe_target = if safe_target.is_empty() {
        "session".to_owned()
    } else {
        safe_target
    };
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    Ok(dir.join(format!("trigger-{safe_target}-{ms}.xlog")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::xlog::{self, Framing, Live, Profile};
    use std::sync::Arc;

    #[test]
    fn compiled_rule_matches_levels_ids_keywords_and_regex() {
        let cfg = TriggerConfig {
            keyword: "re:hard\\s*fault|assert".into(),
            ids: "#100, 1024".into(),
            level_error: true,
            level_raw: true,
            ..Default::default()
        };
        let rule = CompiledRule::compile(&cfg).unwrap();

        let mut e = Event {
            id: 50,
            level: "INFO".into(),
            message: "normal heartbeat".into(),
            ..Default::default()
        };
        assert!(rule.matches(&e).is_none());

        e.level = "ERROR".into();
        assert!(rule.matches(&e).unwrap().contains("ERROR"));

        e.level = "INFO".into();
        e.id = 1024;
        assert!(rule.matches(&e).unwrap().contains("#1024"));

        e.id = 50;
        e.message = "CPU Hard Fault at PC=0x08001234".into();
        assert!(rule.matches(&e).is_some());

        e.level = "BUILD".into();
        assert!(rule.matches(&e).is_none());

        // Reject empty rule
        let empty = TriggerConfig {
            level_error: false,
            ..Default::default()
        };
        assert!(CompiledRule::compile(&empty).is_err());
    }

    #[test]
    fn trigger_window_preserves_packet_crossing_pre_roll_and_rebases_cuts() {
        let profile = Arc::new(Profile::from_parts(
            br#"{"1":{"Type":"TRICE16_1","Strg":"%u"},"2":{"Type":"TRICE0","Strg":"error:boom"}}"#.to_vec(),
            b"{}".to_vec(),
            &xlog::dictionary::hash(b"trigger-window"),
        ).unwrap());
        let mut live = Live::default();
        live.start();
        live.set_framing(Framing::None);
        live.select(Some(profile.clone())).unwrap();
        live.trigger.config.pre_secs = 10;
        live.trigger.config.post_secs = 0;
        live.trigger.arm(0, 0).unwrap();
        let ms = 1_700_000_000_000;
        // The first block ends halfway through a record. Do not include its earlier record.
        live.receive(ms, &[1, 0x40, 0xc0, 2, 42, 0, 1, 0x40, 0xc0, 2]);
        live.receive(ms + 2, &[0, 0]);
        live.receive(ms + 10_001, &[2, 0x40, 0xc0, 0]);
        let lines = live.replay_batch().unwrap();
        live.test_scope_batch(lines, profile);
        let now = Instant::now();
        assert_eq!(live.trigger.inspect_new_lines(&live.lines, now).unwrap().0, 2);
        let pending = live.trigger.take_due_capture(now).unwrap();
        assert_eq!(pending.pre_start_ns, (ms + 1) * 1_000_000);
        live.disconnect();
        live.receive(ms + 10_002, &[1, 0x40, 0xc0, 2, 7, 0]);
        let cap = live.window_snapshot(pending.pre_start_ns);
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        for compact in [false, true] {
            let path = dir.path().join(format!("trigger-{compact}.xlog"));
            cap.clone().save(path.clone(), compact).unwrap();
            let trace = xlog::open(&path).unwrap();
            assert_eq!(trace.capture.as_ref().unwrap().cuts, [10]);
            assert_eq!(trace.rows.len(), 3);
            let hit = &trace.rows[1];
            assert_eq!(hit.payload, 6..10);
            assert_eq!(hit.millis, (ms + 10_001) as i64);
            let event = hit.event.as_ref().unwrap();
            assert_eq!((event.id, event.message.as_str(), event.level.as_str()), (2, "boom", "ERROR"));
        }
    }

    #[test]
    fn trigger_window_on_none_padding_does_not_lose_the_next_record() {
        let profile = Arc::new(Profile::from_parts(
            br#"{"1":{"Type":"TRICE16_1","Strg":"%u"},"2":{"Type":"TRICE0","Strg":"error:boom"}}"#.to_vec(),
            b"{}".to_vec(),
            &xlog::dictionary::hash(b"trigger-padding"),
        ).unwrap());
        let mut live = Live::default();
        live.start();
        live.set_framing(Framing::None);
        live.select(Some(profile.clone())).unwrap();
        let ms = 1_700_000_000_000;
        live.receive(ms, &[1, 0x40, 0xc0, 2, 7, 0]);
        live.receive(ms + 2, &[0, 0, 2, 0x40, 0xc0, 0]);
        let lines = live.replay_batch().unwrap();
        live.test_scope_batch(lines, profile);
        let trace = live.window_snapshot((ms + 1) * 1_000_000).trace().unwrap();
        let hit = trace.rows.last().unwrap().event.as_ref().unwrap();
        assert_eq!((hit.id, hit.message.as_str()), (2, "boom"));
    }

    #[test]
    fn window_snapshot_slices_pre_and_post_blocks_and_replays_cleanly_from_xlog() {
        let profile = Arc::new(Profile::demo().unwrap());
        let demo_bytes = xlog::demo(Framing::Cobs).unwrap();

        let mut live = Live::default();
        live.set_framing(Framing::Cobs);
        live.select(Some(profile)).unwrap();
        live.start();

        // Feed 3 timestamped chunks: t=100s, t=125s, t=132s (unix epoch ms > 86_400_000)
        let base_ms: u64 = 1_700_000_000_000;
        live.receive(base_ms, &demo_bytes);
        live.receive(base_ms + 25_000, &demo_bytes);
        live.receive(base_ms + 32_000, &demo_bytes);

        // Request pre-window starting at base_ms + 20s -> should exclude block 0 (base_ms)
        // and include blocks 1 & 2, and write a valid self-contained .xlog!
        let cap = live.window_snapshot((base_ms + 20_000) * 1_000_000);
        assert_eq!(cap.block_count(), 2);

        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let out = dir.path().join("trigger-test.xlog");
        cap.save(out.clone(), false).unwrap();
        assert!(out.is_file());

        let reloaded = xlog::read_capture(&out).unwrap();
        let trace = reloaded.trace().unwrap();
        assert!(
            trace.rows.iter().any(|r| r.event.is_some()),
            "saved trigger .xlog must decode cleanly offline"
        );
    }

    #[test]
    fn replay_cannot_trigger_on_old_bytes_or_skip_new_packet_siblings() {
        let line = |start, end, level: &str| xlog::live::Line {
            event: Arc::new(Event {
                level: level.into(),
                ..Default::default()
            }),
            wire: start..end,
            ms: 123,
        };
        let now = Instant::now();
        let mut state = TriggerState::default();
        state.arm(1, 4).unwrap();
        state.table_replaced(12);
        let mut rows = vec![
            line(0, 4, "INFO"),
            line(4, 12, "ERROR"),
            line(4, 12, "ERROR"),
        ];
        assert!(state.inspect_new_lines(&rows, now).is_none());
        rows.push(line(12, 16, "INFO"));
        assert!(state.inspect_new_lines(&rows, now).is_none());
        state.table_replaced(16);
        let compact = [
            line(0, 16, "ERROR"),
            line(16, 24, "INFO"),
            line(16, 24, "ERROR"),
        ];
        assert_eq!(state.inspect_new_lines(&compact, now).unwrap().0, 2);
        assert_eq!(state.hits, 1);
        state.table_replaced(24);
        assert!(state.pending.is_some());
        assert!(state.last_hit_line.is_none());
    }

    #[test]
    fn rearming_invalidates_the_previous_hit_location() {
        let mut state = TriggerState::default();
        state.last_hit_line = Some(3);
        state.arm(6, 24).unwrap();
        assert_eq!(state.last_hit_line, None);
        assert_eq!(state.checked_lines, 6);
        state.last_hit_line = Some(8);
        state.disarm();
        assert_eq!(state.last_hit_line, None);
    }

    #[test]
    fn trigger_single_shot_and_continuous_cooldown_lifecycle() {
        let mut st = TriggerState::default();
        st.config.post_secs = 5;
        st.config.continuous = true;
        st.arm(0, 0).unwrap();

        let t0 = Instant::now();
        let lines = vec![crate::desktop::xlog::live::Line {
            event: Arc::new(Event {
                id: 10,
                level: "ERROR".into(),
                message: "bus off".into(),
                ..Default::default()
            }),
            wire: 0..4,
            ms: 1_700_000_050_000,
        }];
        let hit = st.inspect_new_lines(&lines, t0);
        assert!(hit.is_some());
        assert_eq!(st.hits, 1);
        assert!(st.take_due_capture(t0 + Duration::from_secs(2)).is_none());
        let due = st.take_due_capture(t0 + Duration::from_secs(5)).unwrap();
        assert_eq!(due.reason, "等级 ERROR");
        // Continuous stays armed and enters cooldown
        assert!(st.armed());
        assert_eq!(st.last_hit_line, Some(0));
        st.finish_save(Ok(PathBuf::from("demo.xlog")));
        assert!(st.inspect_new_lines(&lines, t0 + Duration::from_secs(6)).is_none());
        assert!(st.live_status(t0 + Duration::from_secs(6)).contains("冷却"));

        // Cooldown expires cleanly and returns to active guard status
        assert!(st.clear_expired_cooldown(t0 + Duration::from_secs(21)));
        assert!(st.live_status(t0 + Duration::from_secs(21)).starts_with("守卫中"));
    }

    #[test]
    fn trigger_config_serde_and_empty_window_snapshot() {
        let cfg = TriggerConfig {
            keyword: "re:HardFault".into(),
            ids: "100, 200".into(),
            level_error: true,
            level_raw: true,
            pre_secs: 60,
            post_secs: 10,
            pause_on_hit: true,
            continuous: true,
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let back: TriggerConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cfg);

        let empty_live = Live::default();
        assert_eq!(empty_live.window_snapshot(0).block_count(), 0);
    }
}
