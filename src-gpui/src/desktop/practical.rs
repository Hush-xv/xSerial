use super::*;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};
pub(super) type History = Vec<(Entry, String, usize)>;
#[derive(Serialize, Deserialize)]
struct Profile {
    cfg: PortConfig,
    alias: String,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct TerminalPrefs {
    pub local_echo: bool,
    pub implicit_cr_on_lf: bool,
    pub enter_crlf: bool,
    pub backspace_del: bool,
    pub copy_on_select: bool,
    pub right_click_paste: bool,
    pub paste_line_delay_ms: u64,
    pub show_quick_bar: bool,
}
impl Default for TerminalPrefs {
    fn default() -> Self {
        let d = serial_core::terminal::Config::default();
        Self {
            local_echo: d.local_echo,
            implicit_cr_on_lf: d.implicit_cr_on_lf,
            enter_crlf: d.enter_crlf,
            backspace_del: d.backspace_del,
            copy_on_select: d.copy_on_select,
            right_click_paste: d.right_click_paste,
            paste_line_delay_ms: d.paste_line_delay_ms,
            show_quick_bar: false,
        }
    }
}
impl From<TerminalPrefs> for serial_core::terminal::Config {
    fn from(p: TerminalPrefs) -> Self {
        Self {
            local_echo: p.local_echo,
            implicit_cr_on_lf: p.implicit_cr_on_lf,
            enter_crlf: p.enter_crlf,
            backspace_del: p.backspace_del,
            copy_on_select: p.copy_on_select,
            right_click_paste: p.right_click_paste,
            paste_line_delay_ms: p.paste_line_delay_ms,
        }
    }
}
impl TerminalPrefs {
    fn with_config(self, c: serial_core::terminal::Config) -> Self {
        Self {
            local_echo: c.local_echo,
            implicit_cr_on_lf: c.implicit_cr_on_lf,
            enter_crlf: c.enter_crlf,
            backspace_del: c.backspace_del,
            copy_on_select: c.copy_on_select,
            right_click_paste: c.right_click_paste,
            paste_line_delay_ms: c.paste_line_delay_ms,
            show_quick_bar: self.show_quick_bar,
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Preferences {
    #[serde(default)]
    pub(super) known: BTreeMap<String, (u32, String)>,
    last: Option<(u32, String, String)>,
    devices: BTreeMap<String, Profile>,
    #[serde(default)]
    favorites: std::collections::BTreeSet<String>,
    #[serde(default)]
    recent: Vec<String>,
    pub history: BTreeMap<String, History>,
    #[serde(default)]
    pub(super) archive_rotate: usize,
    #[serde(default)]
    pub(super) archive_keep: usize,
    #[serde(default)]
    pub(super) terminal: TerminalPrefs,
    #[serde(skip)]
    original: Option<Vec<u8>>,
    #[serde(skip)]
    pub(super) locked: bool,
    #[serde(skip)]
    dirty: bool,
}
impl Preferences {
    pub(super) fn terminal_config(&self) -> serial_core::terminal::Config {
        self.terminal.into()
    }
    pub(super) fn set_terminal_prefs(&mut self, cfg: serial_core::terminal::Config) {
        if self.locked {
            return;
        }
        let cur: serial_core::terminal::Config = self.terminal.into();
        if cur != cfg {
            self.terminal = self.terminal.with_config(cfg);
            self.dirty = true;
        }
    }
    pub(super) fn terminal_quick_bar(&self) -> bool {
        self.terminal.show_quick_bar
    }
    pub(super) fn set_terminal_quick_bar(&mut self, show: bool) {
        if self.locked {
            return;
        }
        if self.terminal.show_quick_bar != show {
            self.terminal.show_quick_bar = show;
            self.dirty = true;
        }
    }
    pub(super) fn set_archive_policy(&mut self, rotate: usize, keep: usize) {
        if self.locked {
            return;
        }
        let rotate = rotate.min(archive::ROTATE_PRESETS.len().saturating_sub(1));
        let keep = keep.min(archive::KEEP_PRESETS.len().saturating_sub(1));
        if self.archive_rotate != rotate || self.archive_keep != keep {
            self.archive_rotate = rotate;
            self.archive_keep = keep;
            self.dirty = true;
        }
    }
    pub(super) fn starred(&self, d: &Device) -> bool {
        self.favorites.contains(&d.instance)
    }
    pub(super) fn toggle_star(&mut self, d: &Device) {
        if self.locked || d.instance.is_empty() {
            return;
        }
        self.known
            .insert(d.instance.clone(), (d.number, d.name.clone()));
        if !self.favorites.remove(&d.instance) {
            self.favorites.insert(d.instance.clone());
        }
        self.dirty = true;
    }
    pub(super) fn rank(&self, d: &Device) -> (bool, usize, u32) {
        (
            !self.starred(d),
            self.recent
                .iter()
                .position(|id| id == &d.instance)
                .unwrap_or(usize::MAX),
            d.number,
        )
    }
    pub(super) fn details(&self, d: &Device) -> (String, Option<PortConfig>) {
        self.devices
            .get(&d.instance)
            .map(|v| (v.alias.clone(), v.cfg.valid().then_some(v.cfg)))
            .unwrap_or_default()
    }
    pub(super) fn rename(&mut self, d: &Device, alias: String) {
        if !self.locked && !d.instance.is_empty() {
            self.known
                .insert(d.instance.clone(), (d.number, d.name.clone()));
            self.devices
                .entry(d.instance.clone())
                .or_insert_with(|| Profile {
                    cfg: PortConfig::default(),
                    alias: String::new(),
                })
                .alias = alias;
            self.dirty = true;
        }
    }
    fn path() -> io::Result<std::path::PathBuf> {
        Ok(commands::library_path()
            .map_err(io::Error::other)?
            .with_file_name("sessions.json"))
    }
    pub fn read() -> Self {
        let read = || -> io::Result<Self> {
            let path = Self::path()?;
            if !path.try_exists()? {
                return Ok(Self::default());
            }
            if path.metadata()?.len() > 32 * 1024 * 1024 {
                return Err(io::Error::other("配置过大"));
            }
            let data = std::fs::read(path)?;
            let mut state: Self = serde_json::from_slice(&data)?;
            state.original = Some(data);
            Ok(state)
        };
        read().unwrap_or_else(|_| Self {
            locked: true,
            ..Default::default()
        })
    }
    pub(super) fn clear_saved_history(&mut self)->bool {
        if self.locked {return false}
        let old=std::mem::take(&mut self.history);
        let dirty=self.dirty;
        self.dirty=true;
        if self.save().is_err() {self.history=old;self.dirty=dirty;return false}
        self.original=serde_json::to_vec(self).ok();
        self.dirty=false;
        true
    }
    pub fn save(&self) -> io::Result<()> {
        if !self.dirty || self.locked {
            return Ok(());
        }
        let base = self.original.as_deref().map(serde_json::from_slice::<Self>)
            .transpose()?.unwrap_or_default();
        persistence::save(&Self::path()?, &base, self, 32 * 1024 * 1024, |path| {
            if path.metadata()?.len() > 32 * 1024 * 1024 {
                return Err(io::Error::other("配置超限"));
            }
            Ok(serde_json::from_slice(&std::fs::read(path)?)?)
        }, |_| true, false)
    }
    pub fn recover(reset: bool) -> io::Result<String> {
        Self::repair(&Self::path()?, reset)
    }
    fn repair(path: &std::path::Path, reset: bool) -> io::Result<String> {
        use std::io::{Read, Write};
        let guard = std::fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;
        guard.try_lock().map_err(io::Error::other)?;
        let bounded = |p: &std::path::Path| -> io::Result<Vec<u8>> {
            let mut buf = Vec::new();
            std::fs::File::open(p)?
                .take(32 * 1024 * 1024 + 1)
                .read_to_end(&mut buf)?;
            if buf.len() > 32 * 1024 * 1024 {
                return Err(io::Error::other("文件超过 32 MiB，请手动检查"));
            }
            Ok(buf)
        };
        let old = bounded(path)?;
        if serde_json::from_slice::<Self>(&old).is_ok() {
            return Err(io::Error::other("配置已可读，请重启"));
        }
        let next = if reset {
            serde_json::to_vec(&Self::default())?
        } else {
            let b = bounded(&path.with_extension("json.bak"))?;
            serde_json::from_slice::<Self>(&b)?;
            b
        };
        let mut copy = tempfile::Builder::new()
            .prefix("sessions-damaged-")
            .suffix(".json")
            .tempfile_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        copy.write_all(&old)?;
        copy.as_file().sync_all()?;
        copy.keep().map_err(|e| e.error)?;
        atomic_save(path, &next)?;
        Ok("原件已保留 · 请重启应用加载配置".into())
    }
    pub fn remember(&mut self, t: &Tab, cx: &App) {
        if let Some(d) = &t.serial.selected {
            let cfg = PortConfig {
                dtr: 0,
                rts: 0,
                ..t.serial.options(cx)
            };
            if cfg.valid() && !d.instance.is_empty() {
                self.known
                    .insert(d.instance.clone(), (d.number, d.name.clone()));
                self.recent.retain(|id| id != &d.instance);
                self.recent.insert(0, d.instance.clone());
                self.recent.truncate(12);
                self.devices.insert(
                    d.instance.clone(),
                    Profile {
                        cfg,
                        alias: t
                            .opts
                            .alias
                            .read(cx)
                            .value()
                            .trim()
                            .chars()
                            .take(24)
                            .collect(),
                    },
                );
                self.last = Some((d.number, d.name.clone(), d.instance.clone()));
                self.dirty = true;
            }
        }
    }
}
impl Console {
    pub(super) fn unique_device(&self, d: &Device) -> bool {
        ports::unique(&self.devices, d)
    }
    pub(super) fn device_label(&self, d: &Device) -> String {
        let prefs = self.prefs.borrow();
        let name = prefs
            .devices
            .get(&d.instance)
            .map(|p| p.alias.as_str())
            .filter(|a| !a.is_empty())
            .unwrap_or(&d.name);
        let tag = if prefs.starred(d) {
            "★ "
        } else if prefs.rank(d).1 < 12 {
            "最近 · "
        } else {
            ""
        };
        format!("{tag}COM{} · {}", d.number, name)
    }
    pub(super) fn restore_device(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let last = self.prefs.borrow().last.clone();
        if let Some((number, name, instance)) = last {
            self.select_device(
                Device {
                    number,
                    name,
                    instance,
                },
                w,
                cx,
            );
            // Keep the profile, but wait for a successful scan before exposing a selection.
            let port = &mut self.tabs[self.active].serial;
            port.waiting = port.selected.take();
        }
    }
    pub(super) fn select_device(&mut self, d: Device, w: &mut Window, cx: &mut Context<Self>) {
        let t = &mut self.tabs[self.active];
        if t.serial.bound || t.serial.link.is_some() {
            return;
        }
        let mut prefs = self.prefs.borrow_mut();
        let profile = prefs.devices.get(&d.instance);
        let alias = profile.map_or("", |p| &p.alias).to_owned();
        let cfg = profile
            .map(|p| p.cfg)
            .filter(|c| c.valid())
            .unwrap_or_default();
        t.serial.cfg = PortConfig {
            rts: 0,
            dtr: 0,
            ..cfg
        };
        t.serial
            .baud
            .update(cx, |v, cx| v.set_value(cfg.baud.to_string(), w, cx));
        t.opts.alias.update(cx, |v, cx| v.set_value(alias, w, cx));
        t.log.update(cx, |l, cx| {
            l.sim_mut().codec = t.opts.display.unwrap_or(cfg.codec);
            cx.notify()
        });
        t.serial.notice.clear();
        let key = (d.number, d.name.clone(), d.instance.clone());
        if prefs.last.as_ref() != Some(&key) {
            prefs.last = Some(key);
            prefs.dirty = true;
        }
        t.serial.waiting = None;
        t.serial.selected = Some(d);
        t.restore_history(&prefs);
        cx.notify()
    }
}

pub(super) fn field(value: &str, w: &mut Window, cx: &mut Context<Console>) -> Entity<InputState> {
    let e = cx.new(|cx| InputState::new(w, cx).default_value(value.to_owned()));
    cx.subscribe(&e, |_, _, _: &InputEvent, cx| cx.notify())
        .detach();
    e
}
pub(super) struct Options {
    pub check: usize,
    pub big_endian: bool,
    pub file: transfer::Transfer,
    pub section: usize,
    pub alias: Entity<InputState>,
    pub display: Option<u8>,
    pub draft_frame: usize,
    pub rx_note: String,
    pub frame: usize,
    pub length: usize,
    pub gap: u64,
    pub head_field: Entity<InputState>,
    pub tail_field: Entity<InputState>,
    pub head: Vec<u8>,
    pub tail: Vec<u8>,
    pub last_rx: u64,
    pub length_field: Entity<InputState>,
    pub gap_field: Entity<InputState>,
    pub period: Entity<InputState>,
    pub times: Entity<InputState>,
    pub count: Option<usize>,
    pub suffix: Entity<InputState>,
    pub group: usize,
    pub history_changed: bool,
    pub keep: bool,
    pub confirm_clear_history: bool,
    pub note: String,
    pub export: archive::Settings,
    pub unread: bool,
    pub confirm_close: bool,
    pub discard_on_exit: bool,
    pub closing: bool,
}
impl Options {
    pub fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        Self {
            check: 0,
            big_endian: false,
            file: transfer::Transfer::new(w, cx),
            section: 0,
            alias: field("", w, cx),
            display: None,
            draft_frame: 0,
            rx_note: String::new(),
            frame: 0,
            length: 16,
            gap: 40,
            head_field: field("AA 55", w, cx),
            tail_field: field("0D 0A", w, cx),
            head: vec![0xaa, 0x55],
            tail: vec![13, 10],
            last_rx: 0,
            length_field: field("16", w, cx),
            gap_field: field("40", w, cx),
            period: field("1000", w, cx),
            times: field("0", w, cx),
            count: None,
            suffix: field("0D 0A", w, cx),
            group: 0,
            history_changed: false,
            keep: false,
            confirm_clear_history: false,
            note: String::new(),
            export: archive::Settings::new(w, cx),
            unread: false,
            confirm_close: false,
            discard_on_exit: false,
            closing: false,
        }
    }
}
pub(super) fn wire_entry(bytes: &[u8]) -> Result<Entry, String> {
    let value = ui::hexstr(bytes);
    if value.len() > serial_core::WIDE {
        return Err("转换后 HEX 草稿超过 8 KiB".into());
    }
    Ok((value, true, 3))
}
pub(super) fn touch_history(opts: &mut Options) {
    opts.history_changed = opts.keep;
}
impl Tab {
    pub(super) fn dirty_timer(&self, cx: &App) -> bool {
        self.opts.period.read(cx).value().trim().parse::<u64>() != Ok(self.period)
            || self.opts.times.read(cx).value().trim().parse::<usize>()
                != Ok(self.opts.count.unwrap_or(0))
    }
    fn history_id(&self) -> String {
        self.serial
            .selected
            .as_ref()
            .or(self.serial.waiting.as_ref())
            .map(|d| d.instance.clone())
            .unwrap_or_else(|| self.target())
    }
    pub(super) fn restore_history(&mut self, prefs: &Preferences) {
        let previous = prefs.history.get(&self.history_id());
        self.opts.keep = previous.is_some();
        self.history = previous
            .into_iter()
            .flatten()
            .filter(|((data, hex, end), _, _)| *end < 4 && payload(data, *hex, *end).is_ok())
            .take(32)
            .cloned()
            .collect();
        self.recall = None;
        self.opts.history_changed = false;
    }
    pub(super) fn store_history(&mut self, prefs: &mut Preferences) {
        if self.opts.keep {
            prefs
                .history
                .insert(self.history_id(), self.history.clone());
        } else {
            prefs.history.remove(&self.history_id());
        }
        prefs.dirty = true;
        self.opts.history_changed = false;
    }
    pub(super) fn apply_timer(&mut self, cx: &App) -> Result<(), String> {
        if self.timer.is_some() {
            return Err("请先停止定时任务".into());
        }
        let period = self
            .opts
            .period
            .read(cx)
            .value()
            .trim()
            .parse::<u64>()
            .unwrap_or_default();
        let times = self
            .opts
            .times
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .unwrap_or(usize::MAX);
        if !(10..=3600000).contains(&period) || times > 1000000 {
            return Err("周期 10～3600000 ms，次数 0～1000000".into());
        }
        self.period = period;
        self.opts.count = (times != 0).then_some(times);
        Ok(())
    }
    pub(super) fn apply_receive(&mut self, cx: &mut Context<Console>) -> Result<(), String> {
        let o = &self.opts;
        let mut length = o.length;
        let mut gap = o.gap;
        let mut head = o.head.clone();
        let mut tail = o.tail.clone();
        if o.draft_frame == 2 {
            length = o
                .length_field
                .read(cx)
                .value()
                .trim()
                .parse()
                .unwrap_or_default();
            if !(1..=8192).contains(&length) {
                return Err("帧长应为 1～8192 B".into());
            }
        } else {
            gap = o
                .gap_field
                .read(cx)
                .value()
                .trim()
                .parse()
                .unwrap_or_default();
            if !(1..=60000).contains(&gap) {
                return Err("空闲超时应为 1～60000 ms".into());
            }
        }
        if o.draft_frame >= 3 {
            if o.draft_frame == 4 {
                head = payload(&o.head_field.read(cx).value(), true, 3)
                    .map_err(|e| format!("帧头 · {e}"))?;
            }
            tail = payload(&o.tail_field.read(cx).value(), true, 3)
                .map_err(|e| format!("结束标记 · {e}"))?;
            if head.len() > 32 || tail.len() > 32 {
                return Err("每个标记最多 32 B".into());
            }
        }
        self.log.clone().update(cx, |l, cx| {
            self.flush_rx(l);
            l.publish();
            l.sim_mut().framed = self.opts.draft_frame != 0;
            cx.notify()
        });
        let o = &mut self.opts;
        o.length = length;
        o.gap = gap;
        o.head = head;
        o.tail = tail;
        o.frame = o.draft_frame;
        Ok(())
    }
    pub(super) fn dirty_receive(&self, cx: &App) -> bool {
        let o = &self.opts;
        o.frame != o.draft_frame
            || if o.frame == 2 {
                o.length_field.read(cx).value().trim().parse() != Ok(o.length)
            } else {
                o.gap_field.read(cx).value().trim().parse() != Ok(o.gap)
                    || (o.frame >= 3
                        && payload(&o.tail_field.read(cx).value(), true, 3).as_ref() != Ok(&o.tail))
                    || (o.frame == 4
                        && payload(&o.head_field.read(cx).value(), true, 3).as_ref() != Ok(&o.head))
            }
    }
}
impl Console {
    pub(super) fn sequence(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let t = &mut self.tabs[self.active];
        if !t.ready_for_task(cx) || t.timer.is_some() || t.pending.is_some() {
            return Err("会话不可发送或已有任务".into());
        }
        if t.dirty_timer(cx) {
            return Err("请先应用定时设置".into());
        }
        let mut steps = Vec::new();
        for c in self.library.iter().filter(|c| c.group == t.opts.group) {
            let step = c.resolved(t)?;
            let len = t.encode(&step.0, step.1, step.2)?.len();
            steps.push((step, c.delay, len))
        }
        let Some((entry, _, _)) = steps.first().cloned() else {
            return Err("分组内没有指令".into());
        };
        let left = t.opts.count.map(|n| n * steps.len());
        t.feedback[Source::Timer as usize] = None;
        t.timer = Some(RepeatTask {
            next: Instant::now() + Duration::from_millis(t.period),
            entry,
            summary: format!("{} · {} 条", GROUPS[t.opts.group], steps.len()),
            sequence: true,
            steps,
            left,
            sent: 0,
            cursor: 0,
        });
        Ok(())
    }
    pub(super) fn add_suffix(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let t = self.tab();
        if t.pending.is_some() || t.draft.read(cx).is_composing() {
            return Err("请先完成草稿编辑".into());
        }
        let mut bytes = t.encode(&t.draft.read(cx).value(), t.hex, 3)?;
        bytes.extend(payload(&t.opts.suffix.read(cx).value(), true, 3)?);
        let entry = wire_entry(&bytes)?;
        self.fill(entry, w, cx);
        Ok(())
    }
}
impl Console {
    pub(super) fn remove_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        let t = &mut self.tabs[i];
        if t.log.read(cx).sim().watch.cache.as_ref().is_some_and(|c| !c.last.done) {
            t.opts.closing = true;
            t.log.update(cx, |l,_| if let Some(c)=&mut l.sim_mut().watch.cache { c.stop(); c.poll(); });
            return;
        }
        // A final RX batch may have arrived after the disconnect request.
        if t.trice.protected_bytes() != 0 {
            t.opts.closing = false;
            t.opts.confirm_close = true;
            self.active = i;
            self.offline.visible = false;
            self.zen = false;
            self.pane = None;
            cx.notify();
            return;
        }
        if t.opts.history_changed {
            t.store_history(&mut self.prefs.borrow_mut())
        }
        t.opts.closing = false;
        if self.tabs.len() > 1 {
            if self.previous.as_ref() == Some(&self.tabs[i].log) {
                self.previous = None;
            }
            self.tabs.remove(i);
            if self.active > i {
                self.active -= 1
            }
            self.active = self.active.min(self.tabs.len() - 1);
            self.search = false
        }
        cx.notify()
    }
}

#[cfg(test)]
mod repair_tests {
    use super::Preferences;
    use std::fs;
    #[test]
    fn rescue_preserves_source_and_refuses_valid_file() {
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let p = d.path().join("sessions.json");
        fs::write(&p, b"{").unwrap();
        assert!(Preferences::repair(&p, false).is_err());
        let bytes = serde_json::to_vec(&Preferences::default()).unwrap();
        fs::write(p.with_extension("json.bak"), &bytes).unwrap();
        Preferences::repair(&p, false).unwrap();
        assert_eq!(fs::read(&p).unwrap(), bytes);
        assert!(fs::read_dir(d.path()).unwrap().flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("sessions-damaged")
                && fs::read(e.path()).unwrap() == b"{"
        }));
        assert!(Preferences::repair(&p, true).is_err());
    }
}
