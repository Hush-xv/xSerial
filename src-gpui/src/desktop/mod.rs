//! xSerial desktop. Each tab has a fixed transport kind.
use practical::touch_history;
pub(super) mod archive;
mod session_cache;
mod graphics_startup;
mod host;
mod instance;
mod startup_notice;
mod subclass;
mod window_motion;
#[cfg(windows)]
mod desktop_visibility;
#[cfg(windows)]
mod shell_options;
mod window_state;
mod checksum;
mod automation;
mod workbench;
mod joint;
mod monitor;
mod watch;
mod trend;
#[cfg(feature = "motion-bench")]
pub(crate) mod motion_bench;
mod practical;
mod persistence;
pub(crate) mod scroll;
pub(crate) mod syntax;
pub(crate) mod ansi;
mod transfer;
mod update;
mod xmodem;
mod trp;
mod xlog;
mod scope;
pub(crate) mod waveform;
use practical::{History, Options, Preferences};
pub use xlog::trice_cli;
pub(crate) mod codec;
mod ports;
use serial_app::transport::{self, Config as PortConfig, Device, Link};
mod analysis;
mod commands;
use analysis::{Criteria, View};
use commands::{Command, Edit, GROUPS};
type Entry = (String, bool, usize);
pub(crate) mod simulation;
pub(crate) mod log_row;
mod ui;
use super::*;
use gpui_kit::component::{TitleBar, input::InputEvent};
pub(crate) use simulation::Simulation;
use std::time::Duration;
use ui::Palette;
pub(super) fn log_size() -> f32 {
    ui::settings::with_current(|a| a.log_size())
}
fn log_height() -> f32 {
    ui::settings::with_current(|a| a.log_height())
}
pub(super) fn log_font() -> Font {
    ui::settings::with_current(|a| a.face(true))
}

const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
const ENDINGS: [(&str, &[u8]); 4] = [
    ("CR + LF", b"\r\n"),
    ("LF", b"\n"),
    ("CR", b"\r"),
    ("不追加", b""),
];
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
enum Pane {
    Commands,
    History,
    Stats,
    Help,
    Ports,
    Filter,
    Tools,
    Export,
    Trice,
}
struct RepeatTask {
    steps: Vec<(Entry, u64, usize)>,
    cursor: usize,
    left: Option<usize>,
    sent: usize,
    next: Instant,
    entry: Entry,
    summary: String,
    sequence: bool,
}
#[derive(Clone, Copy)]
enum Source {
    Draft,
    History,
    Command,
    Timer,
}
type Receipt = (Instant, Result<usize, String>, Option<Entry>);
// Only coalesce display notifications. Indexing and transport never wait for this clock.
#[derive(Default)]
struct Refresh {
    chrome_pending: bool,
    decoded: bool,
    pending: usize,
    deadline: Option<Instant>,
    recent: std::collections::VecDeque<Instant>,
}
impl Refresh {
    fn due(&mut self, now: Instant, fps: u32) -> bool {
        if (self.pending == 0 && !self.decoded) || self.deadline.is_some_and(|t| now < t) {
            return false;
        }
        let period = Duration::from_secs_f64(1. / f64::from(fps));
        // Retain the phase across polling jitter, never catch up with a burst after idle.
        let target = self.deadline.unwrap_or(now) + period;
        self.deadline = Some(if target <= now { now + period } else { target });
        self.pending = 0;
        self.decoded = false;
        self.recent
            .retain(|t| now.duration_since(*t) < Duration::from_secs(1));
        self.recent.push_back(now);
        true
    }
}
struct Tab {
    relay: Option<joint::Buffer>,
    automation: automation::Session,
    tools_form: Option<ui::ToolsForm>,
    watch_form:watch::Form,
    refresh: Refresh,
    trice: xlog::Live,
    trice_query: Entity<InputState>,
    trice_trig_kw: Entity<InputState>,
    trice_trig_ids: Entity<InputState>,
    opts: Options,
    port: u8,
    serial: ports::Session,
    cleared: Option<(Entry, String)>,
    feedback: [Option<Receipt>; 4],
    alternate: Entity<TextareaState>,
    other_end: usize,
    naming: Option<(Entity<InputState>, Option<String>)>,
    terms: Vec<Entity<InputState>>,
    rules: Criteria,
    highlight: Entity<InputState>,
    color: usize,
    timer: Option<RepeatTask>,
    period: u64,

    log: Entity<Lab>,
    term: ui::terminal::Session,
    draft: Entity<TextareaState>,
    history: History,
    history_filter: Entity<InputState>,
    history_fill: bool,
    recall: Option<Entry>,
    command_preview: Option<Command>,
    inspector: Option<bool>,
    hex: bool,
    ending: usize,
    wrap: bool,
    pending: Option<(String, bool, usize)>,
}
const INTERVALS: [u64; 5] = [100, 500, 1000, 2000, 5000];
// Only insert missing separators. Keep explicit whitespace, line breaks and byte order.
fn space_hex(input: &str, caret: usize) -> Option<(String, usize)> {
    if input.len() < 3
        || input.len() > serial_core::WIDE
        || !input
            .bytes()
            .all(|c| c.is_ascii_hexdigit() || c.is_ascii_whitespace())
    {
        return None;
    }
    let mut next = String::with_capacity(input.len());
    let mut pos = caret;
    let mut digits = 0;
    for (i, c) in input.bytes().enumerate() {
        if c.is_ascii_hexdigit() {
            if digits > 0 && digits % 2 == 0 && !input.as_bytes()[i - 1].is_ascii_whitespace() {
                next.push(' ');
                if i < caret {
                    pos += 1;
                }
            }
            digits += 1;
        }
        next.push(c as char);
    }
    (next.len() != input.len() && next.len() <= serial_core::WIDE).then_some((next, pos))
}
fn payload(input: &str, hex: bool, ending: usize) -> Result<Vec<u8>, String> {
    if input.is_empty() {
        return Err("请输入发送内容".into());
    }
    if input.len() > serial_core::WIDE {
        return Err("输入不能超过 8 KiB".into());
    }
    let mut data = if hex {
        let mut out = Vec::new();
        let mut first = None;
        for (i, ch) in input.chars().enumerate() {
            if ch.is_ascii_whitespace() {
                continue;
            }
            let v = ch
                .to_digit(16)
                .ok_or_else(|| format!("第 {} 位「{}」不是 HEX", i + 1, ch))?
                as u8;
            if let Some((hi, _)) = first.take() {
                out.push(hi * 16 + v)
            } else {
                first = Some((v, i))
            }
        }
        if let Some((_, i)) = first {
            return Err(format!("第 {} 位缺少半字节", i + 1));
        }
        if out.is_empty() {
            return Err("请输入 HEX 字节".into());
        }
        out
    } else {
        let lf = input.replace("\r\n", "\n").replace('\r', "\n");
        lf.replace('\n', ["\r\n", "\n", "\r", "\n"][ending])
            .into_bytes()
    };
    data.extend_from_slice(ENDINGS[ending].1);
    if data.len() > serial_core::WIDE {
        return Err("负载超过 8 KiB".into());
    }
    Ok(data)
}
pub(super) fn format_hex_draft(input: &str) -> Result<String, String> {
    let bytes = payload(input, true, 3)?;
    let mut out = String::with_capacity(bytes.len().saturating_mul(3));
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02X}");
    }
    Ok(out)
}
impl Tab {
    fn payload(&self, cx: &App) -> Result<Vec<u8>, String> {
        self.draft_bytes(&self.draft.read(cx).value(), self.hex, self.ending)
    }
    fn can_send(&self, cx: &App) -> bool {
        self.ready(cx)
            && self.pending.is_none()
            && !self.draft.read(cx).is_composing()
            && self.payload(cx).is_ok()
    }
    fn format(&mut self, hex: bool) {
        if self.hex != hex {
            std::mem::swap(&mut self.draft, &mut self.alternate);
            std::mem::swap(&mut self.ending, &mut self.other_end);
            self.feedback[Source::Draft as usize] = None;
            self.cleared = None;
            self.hex = hex;
            self.pending = None
        }
    }
    fn target(&self) -> String {
        self.serial.target(self.port)
    }
    fn submit(&mut self, entry: Entry, source: Source, cx: &mut Context<Console>) {
        self.submit_entry(entry, source, matches!(source, Source::Draft), cx);
    }
    fn submit_entry(
        &mut self,
        entry: Entry,
        source: Source,
        draft: bool,
        cx: &mut Context<Console>,
    ) {
        if self.opts.file.running || self.automation.active() || self.relay.is_some() {
            return;
        }
        let encoded = if draft {
            self.draft_bytes(&entry.0, entry.1, entry.2)
        } else {
            self.encode(&entry.0, entry.1, entry.2)
        };
        let checked = draft && self.opts.check != 0;
        let snapshot = (!matches!(source, Source::Timer)).then(|| entry.clone());
        if !matches!(source, Source::Timer)
            && encoded.is_ok()
            && self.log.read(cx).sim().connected
        {
            self.log
                .clone()
                .update(cx, |l, cx| l.release_hold(true, cx));
        }
        if self.serial.kind != ports::Kind::Demo {
            self.queue(entry, source, encoded, checked, cx);
            return;
        }
        let outcome = if !self.log.read(cx).sim().connected {
            Err("未发送 · 会话已断开".into())
        } else {
            encoded.and_then(|bytes| {
                let history = if checked {
                    practical::wire_entry(&bytes).ok()
                } else {
                    Some(entry)
                };
                let n = bytes.len();
                if self.log.clone().update(cx, |l, cx| {
                    let ms = 52_337_140 + l.sim().started.elapsed().as_millis() as u64;
                    self.flush_rx(l);
                    let ok = l.record(ms, true, bytes.clone());
                    if ok {
                        self.receive(l, ms, bytes.clone());
                        if self.opts.frame == 0 {
                            self.flush_rx(l);
                        }
                        l.publish();
                    }
                    cx.notify();
                    ok
                }) {
                    let codec = self.log.read(cx).sim().codec;
                    let active = self.term.active;
                    self.term.view.update(cx, |v, cx| {
                        let _ = v.feed_rx(&bytes, codec);
                        if active {
                            cx.notify();
                        }
                    });
                    let sim = self.log.read(cx).sim();
                    let time = sim.latest_time();
                    if let Some(entry) = history {
                        self.history.retain(|(h, _, _)| h != &entry);
                        self.history.insert(0, (entry, time, n));
                        self.history.truncate(32);
                        touch_history(&mut self.opts);
                    }
                    Ok(n)
                } else {
                    Err("未发送 · 模拟容量已满".into())
                }
            })
        };
        if (matches!(source, Source::Timer) && outcome.is_err())
            || !self.log.read(cx).sim().connected
        {
            self.timer = None;
        }
        self.feedback[source as usize] = if matches!(source, Source::Timer) && outcome.is_ok() {
            None
        } else {
            Some((Instant::now() + Duration::from_secs(3), outcome, snapshot))
        };
        cx.notify();
    }
    pub(super) fn can_pump_terminal(&self, cx: &App) -> bool {
        if !self.term.active || self.term.tx.is_empty()
            || !self.log.read(cx).sim().connected
            || self.opts.file.running
            || self.serial.stopping
        {
            return false;
        }
        self.serial.kind == ports::Kind::Demo || self.ready(cx)
    }
    pub(super) fn pump_terminal(&mut self, now: Instant, cx: &mut Context<Console>) {
        if !self.can_pump_terminal(cx) {
            return;
        }
        if self.serial.kind == ports::Kind::Demo {
            while let Some((chunk, bracket_open_after, label)) = self.term.tx.pop_due(now) {
                let codec = self.log.read(cx).sim().codec;
                let echo_bytes = chunk.clone();
                let ok = self.log.clone().update(cx, |l, cx| {
                    let ms = 52_337_140 + l.sim().started.elapsed().as_millis() as u64;
                    self.flush_rx(l);
                    let ok = l.record(ms, true, chunk.clone());
                    if ok {
                        self.receive(l, ms, chunk);
                        if self.opts.frame == 0 {
                            self.flush_rx(l);
                        }
                        l.publish();
                    }
                    cx.notify();
                    ok
                });
                if ok {
                    self.term.tx.submitted(bracket_open_after);
                    let replies = self.term.view.update(cx, |v, cx| {
                        let r = v.feed_rx(&echo_bytes, codec);
                        if let Some(label) = label {
                            v.set_status(format!("模拟写入 · {label}"));
                        }
                        cx.notify();
                        r
                    });
                    self.term.tx.accept_replies(replies, self.term.active, false);
                } else {
                    self.term.tx.clear();
                    self.term.status("模拟写入失败 · 已停止发送".into(), cx);
                    break;
                }
            }
            return;
        }
        if !self.ready(cx) {
            return;
        }
        let Some((chunk, bracket_open_after, label)) = self.term.tx.pop_due(now) else {
            return;
        };
        let codec = self.log.read(cx).sim().codec;
        if self.queue_terminal(chunk.clone(), label) {
            self.term.tx.submitted(bracket_open_after);
            self.term.view.update(cx, |v, cx| {
                v.feed_local_echo(&chunk, codec);
                cx.notify();
            });
        } else {
            self.term.tx.clear();
            self.term.status("终端写入提交失败 · 已停止后续发送".into(), cx);
        }
    }
    fn clear_draft(&mut self, w: &mut Window, cx: &mut Context<Console>) {
        let draft = self.draft.read(cx);
        if draft.is_composing() || draft.value().is_empty() || self.pending.is_some() {
            return;
        }
        self.cleared = Some((
            (draft.value().to_string(), self.hex, self.ending),
            String::new(),
        ));
        self.draft.update(cx, |e, cx| e.set_value("", w, cx));
        self.feedback[Source::Draft as usize] = None;
        cx.notify();
    }
    fn can_restore(&self, cx: &App) -> bool {
        self.cleared
            .as_ref()
            .is_some_and(|((_, hex, _), expected)| {
                *hex == self.hex && self.draft.read(cx).value().as_ref() == expected.as_str()
            })
            && !self.draft.read(cx).is_composing()
            && self.pending.is_none()
    }
    fn draft_rules(&self, cx: &App) -> Criteria {
        let mut c = self.rules.clone();
        c.patterns = self
            .terms
            .iter()
            .map(|e| e.read(cx).value().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        c
    }
}
enum Resize {
    Lane(u64,f32,f32),
    ScopeLane(bool,u64,u64,f32,f32,f32,f32),
    Trend(f32,f32),
    Column(ui::Grid, usize, f32, f32),
    Send(f32, f32),
    Ports(f32, f32),
    Sidebar(f32, f32),
    Inspector(f32, f32),
    Split(f32, f32, f32),
}
// Only geometry and UI preferences are persisted, never outgoing data or timers.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    // Tab types only. Do not persist live handles, transmit jobs or drafts.
    #[serde(default)]
    sessions: Option<([u8;4],usize)> ,
    #[serde(default)]
    auto_reconnect: bool,
    #[serde(default)]
    grids: [ui::Widths; 6],
    #[serde(default)]
    origin: Option<[f32; 2]>,
    #[serde(default)]
    maximized: bool,
    #[serde(default)]
    reading: Option<([bool; 4], bool, bool, usize)>,
    width: f32,
    height: f32,
    panel: f32,
    #[serde(default = "ui::default_rail")]
    rail: f32,
    #[serde(default)]
    collapsed: bool,
    split: f32,
    editor: f32,
    favorites: bool,
    #[serde(default)]
    quick_manual: bool,
    pinned: bool,
    pane: Option<Pane>,
    #[serde(default)]
    defaults: PortConfig,
}
impl Layout {
    fn path() -> std::io::Result<std::path::PathBuf> {
        Ok(std::env::current_exe()?.with_file_name("xserial.layout.json"))
    }
    fn read(path: &std::path::Path) -> std::io::Result<Self> {
        use std::io::Read;
        let file = std::fs::File::open(path)?;
        if file.metadata()?.len() > 4096 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut state: Self = serde_json::from_reader(file.take(4096))?;
        state.defaults.dtr = 0;
        state.defaults.rts = 0;
        if !state.defaults.valid() {
            state.defaults = PortConfig::default();
        }
        Ok(state)
    }
    fn save(self, base: &Self) -> std::io::Result<()> {
        persistence::save(&Self::path()?, base, &self, 4096, Self::read, |_| true, true)
    }
}
fn atomic_save(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // Keep interrupted writes identifiable without touching other applications' temp files.
    let mut tmp = tempfile::Builder::new()
        .prefix(".xserial-save-")
        .suffix(".tmp")
        .tempfile_in(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
#[derive(Default)]
struct WakeState {
    pending: bool,
    waker: Option<std::task::Waker>,
}
#[derive(Clone, Default)]
pub(super) struct WakeSignal(Arc<std::sync::Mutex<WakeState>>);
impl WakeSignal {
    pub(super) fn notify(&self) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.pending = true;
        if let Some(w) = g.waker.take() {
            w.wake();
        }
    }
    pub(super) fn callback(&self) -> Arc<dyn Fn() + Send + Sync> {
        let s = self.clone();
        Arc::new(move || s.notify())
    }
    fn wait_or<F: std::future::Future<Output = ()> + Unpin>(&self, timer: F) -> WaitOrTimer<F> {
        WaitOrTimer {
            timer,
            signal: self.clone(),
        }
    }
}
struct WaitOrTimer<F> {
    timer: F,
    signal: WakeSignal,
}
impl<F: std::future::Future<Output = ()> + Unpin> std::future::Future for WaitOrTimer<F> {
    type Output = ();
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        {
            let mut g = self.signal.0.lock().unwrap_or_else(|e| e.into_inner());
            if g.pending {
                g.pending = false;
                return std::task::Poll::Ready(());
            }
            g.waker = Some(cx.waker().clone());
        }
        if std::pin::Pin::new(&mut self.timer).poll(cx).is_ready() {
            let mut g = self.signal.0.lock().unwrap_or_else(|e| e.into_inner());
            g.waker = None;
            return std::task::Poll::Ready(());
        }
        std::task::Poll::Pending
    }
}
type SavedLayout = std::rc::Rc<std::cell::Cell<Layout>>;
struct Console {
    joint: joint::Hub,
    loop_wake: WakeSignal,
    toolbox: Option<AnyWindowHandle>,
    project_modal: Option<ui::ProjectModal>,
    project_watcher: ui::ProjectWatcher,
    trice_jump: Option<(Arc<xlog::Profile>, u16)>,
    offline: ui::Offline,
    prefs: std::rc::Rc<std::cell::RefCell<Preferences>>,
    layout: SavedLayout,
    favorites: bool,
    quick_manual: bool,
    tabs: Vec<Tab>,
    active: usize,
    filter: Entity<InputState>,
    pane: Option<Pane>,
    prior_focus: Option<FocusHandle>,
    fits: [std::rc::Rc<std::cell::Cell<ui::Fit>>; 6],
    clear_arm: Option<(Entity<Lab>, Instant, bool)>,
    columns_dialog: Option<ui::ColumnDraft>,
    column_start: Option<(ui::Grid, usize, Pixels, bool)>,
    context_column: std::rc::Rc<std::cell::Cell<Option<usize>>>,
    pinned: bool,
    topmost: bool,
    previous: Option<Entity<Lab>>,
    browser: Option<ui::DeviceBrowser>,
    devices: Vec<Device>,
    visible: bool,
    regions: ui::Regions,
    active_window: bool,
    cache_notice:String,
    cache_entries: Vec<session_cache::Entry>,
    cache_delete: Option<std::path::PathBuf>,
    exiting: bool,
    tray_failed: bool,
    exit_dialog: bool,
    exit_choice: usize,
    exit_return: Option<FocusHandle>,
    exit_focus: FocusHandle,
    save_on_exit: bool,
    graphics: Option<GpuSpecs>,
    discovery_scan: ports::Scan,
    discovery: ports::Discovery,
    recent_closed: ports::RecentClose,
    rate_focus: FocusHandle,
    table_focus: FocusHandle,
    groups: [bool; 5],
    library: Vec<Command>,
    import_preview: Option<(Vec<Command>, String)>,
    import_details: Vec<String>,
    inspector_width: Option<f32>,
    storage_error: Option<String>,
    library_note: String,
    recovery: Option<Vec<Command>>,
    command_scroll: ScrollHandle,
    editing: Option<Edit>,
    file_busy: bool,
    highlights: bool,
    fields_open: bool,
    table_only: bool,
    expanded: f32,
    drag: Option<Resize>,
    panel_width: f32,
    rail: f32,
    collapsed: bool,
    split_ratio: f32,
    theme_choice: usize,
    theme_error: bool,
    settings: Option<AnyWindowHandle>,
    search: bool,
    zen: bool,
    layout_preset: usize,
    preset_memory: [(bool, Option<Pane>, f32); 3],
    note: String,
}
impl Console {
    fn protected(t: &Tab) -> bool {
        t.trice.protected_bytes() != 0
    }

    fn request_exit(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.exiting || self.exit_dialog { return false; }
        if self.offline.busy || self.tabs.iter().any(|t| t.opts.export.busy) {
            self.offline.notice = "请等待日志操作完成后再退出".into();
            cx.notify();
            return false;
        }
        if self.tray_failed || self.joint.running() || self.tabs.iter().any(|t| Self::protected(t) || t.automation.active() || t.timer.is_some()
            || t.opts.file.running || t.log.read(cx).sim().recorder.is_some()) {
            self.exit_choice = 0;
            self.exit_return = w.focused(cx);
            self.exit_focus.focus(w,cx);
            self.exit_dialog = true;
            self.drag = None;
            cx.notify();
            return false;
        }
        self.begin_exit(false, false, w, cx)
    }

    fn cancel_exit(&mut self,w:&mut Window,cx:&mut Context<Self>){
        if !self.exit_dialog || self.exiting {return}
        self.exit_dialog=false;
        self.tray_failed=false;
        if let Some(h)=self.exit_return.take(){h.focus(w,cx)}else{self.focus_workspace(w,cx)}
        cx.notify()
    }
    fn begin_exit(&mut self, save: bool, discard: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.exit_dialog = false;
        self.stop_joint(cx);
        self.exiting = true;
        self.save_on_exit = save;
        for t in &mut self.tabs {
            if t.opts.history_changed { t.store_history(&mut self.prefs.borrow_mut()); }
            t.automation.stop("应用正在关闭");
            t.timer = None;
            t.serial.reconnect = None;
            if t.opts.file.running { t.opts.file.cancel(); }
            // Discard consent is scoped to captures present at confirmation. Keep their
            // bytes until shutdown succeeds, including on a final write error.
            t.opts.discard_on_exit = false;
            if discard && Self::protected(t) {
                t.trice.disable();
                t.opts.discard_on_exit = true;
            }
        }
        cx.notify();
        self.finish_exit(w, cx)
    }

    fn finish_exit(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.offline.busy || self.tabs.iter().any(|t| t.opts.export.busy) {return false;}
        // Both endpoints stay alive until every pending write has a receipt.
        if self.tabs.iter().any(|t| t.serial.pending.is_some() || t.opts.file.pending.is_some()) {return false;}
        if self.tabs.iter().any(|t| t.serial.link.is_some()) {
            for t in &mut self.tabs {
                if t.serial.link.is_some() && !t.serial.stopping {
                    t.serial.stop();
                    t.serial.notice = "正在断开…".into();
                }
            }
            return false;
        }
        // End delivers the last RX batch before the recorder is committed.
        let mut recording = false;
        for t in &mut self.tabs {
            if t.log.read(cx).sim().watch.cache.as_ref().is_some_and(|c|!c.last.done){
                recording=true;
                t.log.update(cx,|l,_|if let Some(c)=&mut l.sim_mut().watch.cache{c.stop();c.poll()});
            }
            if let Some(r) = &t.log.read(cx).sim().recorder {
                recording = true;
                if !r.stopping() {
                    t.log.update(cx, |l, _| {
                        if let Some(r) = &mut l.sim_mut().recorder {r.stop();}
                    });
                }
            }
        }
        if recording {return false;}
        if let Some(i) = self.tabs.iter().position(|t| Self::protected(t) && !t.opts.discard_on_exit) {
            if self.save_on_exit {
                self.offline.visible = false;
                self.active = i;
                self.save_live(true,cx);
            } else {
                self.exiting = false;
                self.exit_choice = 0;
            self.exit_return = w.focused(cx);
            self.exit_focus.focus(w,cx);
            self.exit_dialog = true;
                cx.notify();
            }
            return false;
        }
        let placement = w.window_bounds();
        let b = placement.get_bounds();
        let mut state = self.layout.get();
        if b.size.width >= px(960.) && b.size.height >= px(600.) {
            state.origin = Some([b.origin.x.into(), b.origin.y.into()]);
            state.width = b.size.width.into();
            state.height = b.size.height.into();
            state.maximized = matches!(placement, WindowBounds::Maximized(_));
        }
        let l = self.log().read(cx);
        let a = l.analysis();
        if !self.tabs.iter().any(|t|matches!(t.serial.kind,ports::Kind::Pair|ports::Kind::Network)) {
            let ids=std::array::from_fn(|i|self.tabs.get(i).map_or(255,|t|t.port));
            state.sessions=Some((ids,self.active));
        }
        state.reading = Some((a.columns, a.delta, l.sim().compact, a.hex_columns));
        self.layout.set(state);
        window_state::flush();
        let settings = self.settings.take();
        let toolbox = self.toolbox.take();
        if settings.is_some() || toolbox.is_some() {
            cx.defer(move |cx| {
                if let Some(h) = settings {
                    let _ = h.update(cx, |_, w, _| w.remove_window());
                }
                if let Some(h) = toolbox {
                    let _ = h.update(cx, |_, w, _| w.remove_window());
                }
            });
        }
        true
    }

    fn new(
        w: &mut Window,
        theme_choice: usize,
        prefs: std::rc::Rc<std::cell::RefCell<Preferences>>,
        layout: SavedLayout,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            #[cfg(windows)]
            let failed = {
                if let Some(summary) = owner.upgrade().map(|e| e.read(cx).tray_summary(cx)) {
                    shell_options::update_status(w, &summary);
                }
                match shell_options::hide(w) {
                    Ok(true) => return false,
                    Ok(false) => false,
                    Err(()) => true,
                }
            };
            owner
                .update(cx, |s, cx| {
                    #[cfg(windows)]
                    { s.tray_failed = failed; }
                    s.request_exit(w,cx)
                })
                .unwrap_or(true)
        });
        cx.observe_window_activation(w, |s, w, _cx| {
            s.active_window = w.is_window_active();
            if !s.active_window {
                s.column_start = None;
                s.drag = None;
            }
            s.graphics = w.gpu_specs();
        })
        .detach();
        cx.observe_window_visibility(w, |s, state, w, cx| {
            s.visible = state.is_visible();
            if s.visible {
                cx.notify();
            } else {
                w.text_system().release_parked_layouts();
            }
        })
        .detach();
        cx.observe_window_appearance(w, |s, w, cx| {
            if matches!(s.theme_choice,0|7) {
                Palette::apply(s.theme_choice, w.appearance().into(), Some(w), cx);
            }
        })
        .detach();
        let filter = cx.new(|cx| InputState::new(w, cx).placeholder("搜索名称或内容"));
        cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let saved = layout.get();
        let mut this = Self {
            offline: ui::Offline::new(w, cx),
            prefs,
            layout,
            favorites: saved.favorites,
            quick_manual: saved.quick_manual,
            tabs: vec![],
            active: 0,
            filter,
            pane: saved.pane.filter(|p| *p != Pane::Ports),
            rail: saved.rail.clamp(ui::MIN_RAIL, ui::MAX_RAIL),
            collapsed: saved.collapsed,
            prior_focus: None,
            fits: Default::default(),
            clear_arm: None,
            columns_dialog: None,
            column_start: None,
            context_column: Default::default(),
            pinned: saved.pinned,
            topmost: false,
            previous: None,
            browser: None,
            devices: vec![],
            visible: true,
            regions: Default::default(),
            active_window: w.is_window_active(),
            cache_notice:String::new(),
            cache_entries: vec![],
            cache_delete: None,
            exiting: false,
            tray_failed: false,
            exit_dialog: false,
            exit_choice: 0,
            exit_return: None,
            exit_focus: cx.focus_handle(),
            save_on_exit: false,
            graphics: w.gpu_specs(),
            discovery_scan: Default::default(),
            discovery: ports::Discovery::Pending,
            rate_focus: cx.focus_handle(),
            table_focus: cx.focus_handle(),
            groups: [true, true, false, false, true],
            library: vec![],
            import_preview: None,
            import_details: vec![],
            inspector_width: None,
            storage_error: None,
            library_note: String::new(),
            recovery: None,
            command_scroll: ScrollHandle::new(),
            editing: None,
            file_busy: false,
            highlights: false,
            fields_open: false,
            table_only: false,
            expanded: saved.editor.clamp(0., 325.),
            drag: None,
            panel_width: saved.panel.clamp(360., 460.),
            split_ratio: saved.split.clamp(0., 1.),
            theme_choice,
            theme_error: false,
            settings: None,
            toolbox: None,
            project_modal: None,
            project_watcher: Default::default(),
            trice_jump: None,
            loop_wake: WakeSignal::default(),
            recent_closed: Default::default(),
            joint: Default::default(),
            search: false,
            zen: false,
            layout_preset: 0,
            preset_memory: [
                (saved.collapsed, saved.pane, saved.editor.clamp(0., 325.)),
                (true, None, 0.),
                (true, Some(Pane::Filter), 0.),
            ],
            note: String::new(),
        };
        this.restore_prism(cx);
        ui::settings::startup_check(cx);
        if std::env::args_os().any(|a| a == "--virtual-pair") {
            this.add_pair(0, w, cx);
            if std::env::args_os().any(|a|a=="--trend-demo") && this.tabs.len()==2 {
                this.start_trend_demo(cx);
            }
            if std::env::args_os().any(|a| a == "--monitor") {
                this.pane = Some(Pane::Stats);
            }
            if std::env::args_os().any(|a| a == "--trice-demo")
                && this.tabs.len() == 2
                && this.tabs.iter().all(|t| t.serial.kind == ports::Kind::Pair)
            {
                this.pane = Some(Pane::Trice);
                let live = &mut this.tabs[0].trice;
                live.start();
                if let Err(e) = xlog::demo_profile().and_then(|p| live.select(Some(p))) {
                    this.offline.notice = e.to_string();
                } else if !this.tabs[1].serial.link.as_ref().is_some_and(|link|
                    link.send(include_bytes!("xlog/demo-data/STATIC-TCOBS.bin").to_vec()))
                {
                    this.offline.notice = "虚拟样例发送失败".into();
                }
            } else if std::env::args_os().any(|a| a == "--trice-sample") {
                this.pane = Some(Pane::Trice);
                this.tabs[0].trice.start();
                let weak = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |s, cx| s.open_toolbox(cx));
                });
            }
        } else {
            let options = ui::settings::desktop_prefs();
            let (ids,index) = saved.sessions.filter(|_| options.workspace)
                .unwrap_or(([0,7,255,255],0));
            for id in ids.into_iter().filter(|id| matches!(id,0|7|12|15|18|21)) {
                if id==0 || !this.tabs.iter().any(|t|t.port==id) { this.add(id,w,cx); }
            }
            if this.tabs.is_empty() { this.add(0,w,cx); }
            this.active=index.min(this.tabs.len()-1);
            match options.start {
                1 | 2 => {
                    let physical=options.start==1;
                    if let Some(i)=this.tabs.iter().position(|t|(t.port==0)==physical) {
                        this.active=i;
                    } else if this.tabs.len()<4 {
                        this.add(if physical {0}else{7},w,cx);
                    }
                    this.pane=None;
                },
                3 => this.pane=Some(Pane::Stats),
                4 => this.pane=Some(Pane::Trice),
                _ => {}
            }
        }
        this.previous = this.tabs.iter().enumerate().find(|(i,_)|*i!=this.active).map(|(_,t)|t.log.clone());
        this.focus_workspace(w, cx);
        #[cfg(windows)]
        {
            // Only changes to the workspace layout get an early paint. RX/TX,
            // cursor movement and animation ticks never request one on their own.
            let layout = |s: &Self| {
                (s.tabs.get(s.active).map(|t| t.log.entity_id()), s.pane, s.collapsed, s.zen, s.offline.visible)
            };
            let mut last = layout(&this);
            let mut tabs = this.tabs.len();
            cx.observe_in(&cx.entity(), w, move |s, _, w, _| {
                let next = layout(s);
                // Retain recently shaped lines across workspace transitions only.
                // GPUI bounds this by glyph count and invalidates on font changes.
                if s.tabs.len() < tabs || next.4 != last.4 {
                    w.text_system().release_parked_layouts();
                } else if next != last && !next.4 && w.is_visible() {
                    w.text_system().park_dropped_layouts();
                }
                tabs = s.tabs.len();
                if next != last {
                    last = next;
                    window_motion::request_layout_paint(w);
                }
            }).detach();
        }
        #[cfg(feature = "motion-bench")]
        if std::env::args_os().any(|a| a == "--motion-bench") {
            motion_bench::start(&mut this, cx);
        }
        this.load_library(cx);
        cx.spawn(async move |weak,cx|{
            let entries=cx.background_spawn(async{session_cache::list(false,&Default::default())}).await;
            let _=weak.update(cx,|s,cx|{s.cache_entries=entries.0;s.cache_notice=entries.1;cx.notify()});
        }).detach();
        let launch_args: Vec<String> = std::env::args().skip(1).collect();
        let initial_traces = instance::traces_from_args("", &launch_args);
        if !initial_traces.is_empty() {
            this.enqueue_traces(initial_traces, w, cx);
        }
        let main_window = w.window_handle();
        let loop_wake = this.loop_wake.clone();
        cx.spawn(async move |weak, cx| {
            let mut port_watcher = transport::PortWatcher::new().ok();
            let mut next = Instant::now() + Duration::from_secs(1);
            let mut next_scan = Instant::now()
                + Duration::from_secs(if port_watcher.is_some() { 5 } else { 1 });
            let mut next_status = Instant::now();
            let mut next_rate_sample = next_status;
            let mut slice_start = None;
            loop {
                let delay = weak
                    .read_with(cx, |s, cx| {
                        // Drain another bounded batch promptly. Rendering still follows the FPS setting.
                        let now = Instant::now();
                        let cadence = s.tabs.iter().map(|tab| {
                            if let Some(link) = &tab.serial.link {
                                let water = link.water();
                                if water.events >= 512 || water.bytes >= 65536 {
                                    return 1;
                                }
                            }
                            if tab.opts.file.due_soon(now)
                                || tab.serial.stopping
                                || (tab.serial.link.is_some() && tab.serial.kind != ports::Kind::Network && !tab.log.read(cx).sim().connected)
                            {
                                2
                            } else if tab.serial.link.is_some() || tab.opts.file.running {
                                16
                            } else {
                                100
                            }
                        }).min().unwrap_or(100);
                        // Keep the next display deadline independent of the I/O poll phase.
                        // Once a quiet period has elapsed, resume the normal idle cadence.
                        let paint = s.tabs.get(s.active)
                            .filter(|_| s.visible && !s.offline.visible)
                            .and_then(|t| t.refresh.deadline)
                            .filter(|&at| at > now)
                            .unwrap_or(next);
                        s.tabs
                            .iter()
                            .filter(|t| t.serial.pending.is_none())
                            .filter_map(|t| {
                                let a = t.automation.deadline();
                                let b = t.timer.as_ref().map(|task| task.next);
                                let c = t.can_pump_terminal(cx).then(|| t.term.tx.next_due()).flatten();
                                [a, b, c].into_iter().flatten().min()
                            })
                            .min()
                            .unwrap_or(next)
                            .min(next)
                            .min(paint)
                            .min(s.offline.playback_deadline().unwrap_or(next))
                            .min(Instant::now() + Duration::from_millis(cadence))
                    })
                    .unwrap_or(next);
                // A continuous stream can make every wait ready on its first
                // poll. Yield between complete batches after a 2 ms UI slice,
                // without splitting a receipt or inserting a timer into I/O.
                let mut wait = loop_wake.wait_or(cx.background_executor().timer(
                    delay.saturating_duration_since(Instant::now()).min(Duration::from_millis(100)),
                ));
                std::future::poll_fn(|task| {
                    if slice_start.is_some_and(|start: Instant| start.elapsed() >= Duration::from_millis(2)) {
                        slice_start = None;
                        task.waker().wake_by_ref();
                        return std::task::Poll::Pending;
                    }
                    let polled = std::future::Future::poll(std::pin::Pin::new(&mut wait), task);
                    if polled.is_pending() {
                        slice_start = None;
                    }
                    polled
                }).await;
                slice_start.get_or_insert_with(Instant::now);
                let mut sample = false;
                let mut snapshot = false;
                let mut rate_frame = false;
                let mut counters_chrome = None;
                let mut sync_tray = false;
                let mut sync_trig = false;
                let Ok((continue_exit, refocus, drain_traces)) = weak
                    .update(cx, |this, cx| {
                        let now = Instant::now();
                        this.advance_playback(now, cx);
                        let take_rate = now >= next_rate_sample;
                        if take_rate {
                            next_rate_sample += monitor::rates::PERIOD;
                            if next_rate_sample <= now { next_rate_sample = now + monitor::rates::PERIOD; }
                        }
                        let tick = now >= next;
                        if tick {
                            next = now + Duration::from_secs(1)
                        }
                        let hotplug = port_watcher
                            .as_mut()
                            .is_some_and(transport::PortWatcher::changed);
                        let scan_due = hotplug || now >= next_scan;
                        if scan_due {
                            next_scan = now
                                + Duration::from_secs(if port_watcher.is_some() { 5 } else { 1 });
                        }
                        if scan_due
                            && this
                                .tabs
                                .iter()
                                .any(|t| t.serial.kind == ports::Kind::Physical)
                        {
                            this.scan(cx)
                        }
                        // Throttle cosmetic updates only. I/O, timers and receipts keep their deadlines.
                        let refresh_status = now >= next_status;
                        if refresh_status {
                            next_status = now + Duration::from_millis(100);
                            if this.offline.expire_feedback(now) { cx.notify(); }
                        }
                        let active = this.active;
                        let prefs = ui::settings::performance();
                        for (i, tab) in this.tabs.iter_mut().enumerate() {
                            let recording = tab.log.read(cx).sim().recorder.is_some();
                            tab.check_archive(cx);
                            if refresh_status && tab.log.read(cx).sim().watch.cache.as_ref().is_some_and(|c|!c.last.done){
                                tab.log.update(cx,|l,_|if let Some(c)=&mut l.sim_mut().watch.cache{c.poll()});cx.notify();
                            }
                            let recording_ended = recording && tab.log.read(cx).sim().recorder.is_none();
                            if recording_ended && i == active {
                                this.regions.recording_ended(cx);
                            }
                            if this.exiting && recording_ended
                                && tab.log.read(cx).sim().monitor.failure.is_some() {
                                this.exiting = false;
                                this.active = i;
                                this.offline.visible = false;
                                this.pane = Some(Pane::Export);
                                this.offline.notice = tab.opts.export.note.clone();
                                cx.notify();
                            }
                            let received = tab.log.read(cx).sim().rx;
                            let workspace_visible = this.visible && i == active;
                            let foreground = workspace_visible && !this.offline.visible;
                            let was_empty = foreground && tab.log.read(cx).sim().stored == 0;
                            let trace_empty = foreground && tab.trice.bytes == 0;
                            let linked = tab.serial.link.is_some();
                            // Closing the first virtual endpoint can wake its peer with
                            // BrokenPipe. Only expect this after both writes have drained.
                            let closing_pair = tab.serial.kind == ports::Kind::Pair
                                && tab.serial.stopping && tab.serial.pending.is_none()
                                && tab.opts.file.pending.is_none();
                            let connected = tab.log.read(cx).sim().connected;
                            let running = tab.automation.active();
                            tab.poll_port(&this.layout, &mut this.recent_closed, cx);
                            if running {
                                tab.pump_rules(cx);
                                if !tab.automation.active() {
                                    this.regions.automation_changed(i == active, cx);
                                    cx.notify();
                                }
                            }
                            // End can also follow a failed open without ever becoming connected.
                            let listening = !tab.serial.bound && tab.serial.network.as_ref()
                                .is_some_and(|(_, a)| a.local.get().is_some());
                            if listening {
                                tab.serial.bound = true;
                            }
                            if listening || linked != tab.serial.link.is_some()
                                || connected != tab.log.read(cx).sim().connected
                            {
                                if linked && tab.serial.link.is_none() && tab.serial.reconnect.is_some() {
                                    next_scan = Instant::now();
                                }
                                this.regions.connection(i == active, cx);
                            }
                            if this.exiting && linked && tab.serial.link.is_none()
                                && tab.serial.notice != "已断开"
                                && !(closing_pair && tab.serial.notice.starts_with("已断开 · "))
                            {
                                // Keep an unexpected final write failure visible.
                                this.exiting = false;
                                this.active = i;
                                this.offline.visible = false;
                                cx.notify();
                            }
                            if tick && foreground && this.pane == Some(Pane::Tools) && tab.opts.section == 6 {
                                this.regions.status(cx);
                            }
                            if refresh_status && tab.poll_trigger(cx) && i == active {
                                this.regions.batch(cx);
                                cx.notify();
                            }
                            let sim = tab.log.read(cx).sim();
                            if sim.connected && take_rate {
                                let counts = [sim.rx, sim.tx];
                                let moving = sim.monitor.live_rates.moving(now);
                                tab.log.update(cx, |l, _| l.sim_mut().monitor.live_rates.sample(now, counts));
                                let active = tab.log.read(cx).sim().monitor.live_rates.moving(now);
                                if workspace_visible && !this.zen && (active || moving) {
                                    if this.collapsed {
                                        this.regions.rate_status(cx);
                                    }
                                    if !this.collapsed
                                        || (this.pane == Some(Pane::Stats)
                                            && tab.log.read(cx).sim().monitor.page == 0)
                                    {
                                        rate_frame = true;
                                    }
                                }
                            }
                            let sim = tab.log.read(cx).sim();
                            if !foreground {
                                tab.refresh.pending = 0;
                                tab.refresh.decoded = false;
                                tab.refresh.deadline = None;
                            } else if !sim.live() && !tab.refresh.decoded {
                                if refresh_status && tab.refresh.pending > 0 {
                                    tab.refresh.pending = 0;
                                    this.regions.batch(cx);
                                }
                            } else {
                                let fps = prefs.fps(this.active_window, tab.refresh.pending);
                                if tab.refresh.due(now, fps) {
                                    // Invalidate the region and cached Lab together, without
                                    // waking Console's observer for an ordinary data batch.
                                    tab.refresh.chrome_pending = true;
                                    sample = true;
                                }
                            }
                            let sim = tab.log.read(cx).sim();
                            let plotting = sim.watch.trend.open && !this.zen
                                && (!tab.trice.enabled || tab.term.active || tab.log.read(cx).mode == Mode::Hex);
                            let watching = (this.pane == Some(Pane::Stats) && sim.monitor.page == 2)
                                || (this.pane == Some(Pane::Tools) && tab.opts.section == 4);
                            let live_plot = plotting && sim.watch.trend.frozen.is_none();
                            if foreground && sim.watch.worker.is_some()
                                && ((live_plot && sample) || ((plotting || watching) && refresh_status))
                            {
                                // Consume the previous report and request the next one on the
                                // same frame as the log. A quiet port still drains the final reply.
                                snapshot = tab.log.update(cx, |l, _| {
                                    l.sim_mut().watch.poll_display(now, live_plot && sample)
                                });
                            }
                            tab.poll_trice(cx);
                            // The first packet enables Clear in the cached composer.
                            if (was_empty && tab.log.read(cx).sim().stored != 0)
                                || (trace_empty && tab.trice.bytes != 0)
                            {
                                this.regions.batch(cx);
                            }
                            if tick && foreground && (tab.trice.recording() || tab.log.read(cx).sim().recorder.is_some()) {
                                this.regions.recording_tick(tab.trice.recording(), cx);
                            }
                            tab.pump_file(cx);
                            tab.pump_terminal(now, cx);
                            let file_error = tab.opts.file.failure.take();
                            let trice_failed = tab.trice.failed;
                            if file_error.is_some()
                                || tab.log.read(cx).sim().monitor.trice_failed != trice_failed
                            {
                                tab.log.update(cx, |l, _| {
                                    let m = &mut l.sim_mut().monitor;
                                    if let Some(reason) = file_error {
                                        m.alert("文件发送", reason);
                                    }
                                    if trice_failed && !m.trice_failed {
                                        m.alert("Trice", "解码异常 · 请检查字典和数据格式".into());
                                    }
                                    m.trice_failed = trice_failed;
                                });
                                cx.notify();
                            }
                            if tab.serial.remember {
                                tab.serial.remember = false;
                                this.prefs.borrow_mut().remember(tab, cx);
                            }
                            if i == active {
                                tab.opts.unread = false
                            } else if !tab.opts.unread && tab.log.read(cx).sim().rx > received {
                                tab.opts.unread = true;
                                cx.notify();
                            }
                            if tab.opts.history_changed {
                                tab.store_history(&mut this.prefs.borrow_mut());
                            }
                            if foreground && refresh_status {
                                if std::mem::take(&mut tab.refresh.chrome_pending) {
                                    counters_chrome = Some(tab.serial.kind != ports::Kind::Physical);
                                }
                                this.regions.progress(tab.timer.is_some(),
                                    tab.log.read(cx).analysis().progress.is_some(), cx);
                            }
                            for receipt in &mut tab.feedback {
                                if receipt
                                    .as_ref()
                                    .is_some_and(|(at, result, _)| result.is_ok() && now >= *at)
                                {
                                    *receipt = None;
                                    cx.notify();
                                }
                            }
                            if !tab.log.read(cx).sim().connected || tab.serial.stopping {
                                if tab.timer.take().is_some() {
                                    cx.notify();
                                }
                                continue;
                            }
                            if let Some(task) = &mut tab.timer
                                && now >= task.next
                                && tab.serial.pending.is_none()
                            {
                                let draft = !task.sequence;
                                let (send, delay, _) = task.steps[task.cursor].clone();
                                task.sent += 1;
                                task.next = now + Duration::from_millis(delay);
                                task.cursor = (task.cursor + 1) % task.steps.len();
                                if let Some(left) = &mut task.left {
                                    *left -= 1;
                                    if *left == 0 {
                                        tab.timer = None;
                                    }
                                }
                                tab.submit_entry(send, Source::Timer, draft, cx);
                                cx.notify()
                            }
                            if tick {
                                let status_only = foreground && !this.zen && tab.log.read(cx).sim().connected;
                                if status_only { this.regions.status(cx); }
                                tab.log
                                    .update(cx, |l, cx| l.simulate_second(foreground && !status_only, cx));
                            }
                        }
                        if this.joint.running() {
                            this.pump_joint(refresh_status, cx);
                        }
                        this.poll_trice_projects(now, cx);
                        this.poll_trice_triggers(now, cx);
                        if this.project_watcher.trigger_sync_pending {
                            this.project_watcher.trigger_sync_pending = false;
                            sync_trig = true;
                        }
                        #[cfg(windows)]
                        if tick && !this.visible {
                            sync_tray = true;
                        }
                        let mut refocus = false;
                        if let Some(i) = this
                            .tabs
                            .iter()
                            .position(|t| t.opts.closing && t.serial.link.is_none())
                        {
                            let active = this.log();
                            this.remove_tab(i, cx);
                            refocus = active != this.log() && !this.offline.visible && this.browser.is_none();
                        }
                        let drain_traces =
                            !this.exiting && !this.offline.busy && this.offline.has_pending_traces();
                        if this.exiting {
                            this.offline.clear_pending_traces();
                        }
                        (this.exiting && !this.offline.busy && this.tabs.iter().all(|t| {
                            t.serial.link.is_none() || (!t.serial.stopping
                                && t.serial.pending.is_none() && t.opts.file.pending.is_none())
                        }), refocus, drain_traces)
                    })
                else {
                    break;
                };
                let pending_traces = instance::take_pending_traces();
                if continue_exit || refocus || rate_frame || counters_chrome.is_some() || sample || snapshot || !pending_traces.is_empty() || drain_traces || sync_tray || sync_trig {
                    let _ = main_window.update(cx, |_, w, cx| {
                        let _ = weak.update(cx, |s, cx| {
                            #[cfg(windows)]
                            if sync_tray {
                                let summary = s.tray_summary(cx);
                                shell_options::update_status(w, &summary);
                            }
                            if sync_trig {
                                for tab in &mut s.tabs {
                                    if !tab.trice.trigger.armed() {
                                        let kw = tab.trice.trigger.config.keyword.clone();
                                        let ids = tab.trice.trigger.config.ids.clone();
                                        tab.trice_trig_kw.update(cx, |i, cx| i.set_value(kw, w, cx));
                                        tab.trice_trig_ids.update(cx, |i, cx| i.set_value(ids, w, cx));
                                    }
                                }
                                cx.notify();
                            }
                            if !pending_traces.is_empty() {
                                s.enqueue_traces(pending_traces, w, cx);
                            } else if drain_traces {
                                s.drain_trace_queue(w, cx);
                            }
                            if rate_frame { s.start_rate_frames(w, cx); }
                            if let Some(virtual_port) = counters_chrome
                                && !s.offline.visible
                                && !s.tabs.is_empty()
                            {
                                let tab = &s.tabs[s.active];
                                s.regions.counters_isolated(tab, virtual_port, w, cx);
                            }
                            if (sample || snapshot) && !s.offline.visible && !s.tabs.is_empty() {
                                let log = sample.then(|| s.log().entity_id());
                                let tab = &s.tabs[s.active];
                                s.regions.sample(s.pane, tab, log, snapshot, w, cx);
                            }
                            if refocus && !s.exiting { s.focus_workspace(w, cx); }
                            if continue_exit && s.exiting && s.finish_exit(w, cx) {
                                w.remove_window();
                            }
                        });
                    });
                }
            }
        })
        .detach();
        this
    }
    #[cfg(windows)]
    fn tray_summary(&self, cx: &App) -> String {
        let mut connected = 0usize;
        let mut first_port = String::new();
        let mut recording = 0usize;
        let mut armed = 0usize;
        for t in &self.tabs {
            let sim = t.log.read(cx).sim();
            if sim.connected {
                connected += 1;
                if first_port.is_empty() {
                    first_port = t.target();
                }
            }
            if sim.recorder.is_some() || t.trice.recording() {
                recording += 1;
            }
            if t.trice.trigger.armed() {
                armed += 1;
            }
        }
        let mut parts = Vec::new();
        if connected == 1 {
            parts.push(format!("{first_port} 已连接"));
        } else if connected > 1 {
            parts.push(format!("{connected} 端口已连接"));
        } else {
            parts.push("未连接".into());
        }
        if recording > 0 {
            parts.push("后台录制中".into());
        }
        if armed > 0 {
            parts.push("异常抓拍守卫中".into());
        }
        parts.join(" · ")
    }

    #[cfg(windows)]
    fn hide_to_tray(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let summary = self.tray_summary(cx);
        shell_options::update_status(w, &summary);
        if shell_options::hide_now(w).is_err() {
            self.offline.notice = "无法创建系统托盘图标 · 窗口保持打开".into();
            cx.notify();
        }
    }

    pub(super) fn apply_layout_preset(&mut self, preset: usize, cx: &mut Context<Self>) {
        if preset >= 3 {
            return;
        }
        // Save current preset geometry before switching.
        self.preset_memory[self.layout_preset] = (self.collapsed, self.pane, self.expanded);
        self.layout_preset = preset;
        self.zen = false;
        let (collapsed, pane, expanded) = self.preset_memory[preset];
        self.collapsed = collapsed;
        self.pane = pane;
        self.expanded = expanded;
        match preset {
            0 => {
                // 收发调试：保持主日志与发送区，退出波形独占态
                self.log().update(cx, |l, _| {
                    l.sim_mut().watch.trend.focus = false;
                });
            }
            1 => {
                // 波形监控：适配普通数值趋势与 Trice 波形，无波形时给明确引导
                if self.decoded_text(cx) {
                    if let Some(q) = self.tabs[self.active].trice.scope.as_mut() {
                        q.view.focus = false;
                    } else {
                        self.log().update(cx, |l, _| {
                            l.status = "当前未打开 Trice 波形 · 选中含数值行点「添加到波形」".into();
                        });
                    }
                } else {
                    self.log().update(cx, |l, _| {
                        let t = &mut l.sim_mut().watch.trend;
                        t.focus = false;
                        if !t.channels.is_empty() {
                            t.open = true;
                        } else {
                            l.status = "当前无数值波形通道 · 可在右侧「日志观察」添加".into();
                        }
                    });
                }
            }
            2 => {
                // 协议排查：确保右侧面板打开以便过滤/高亮或协议检查
                if self.pane.is_none() {
                    self.pane = Some(Pane::Filter);
                }
            }
            _ => {}
        }
        self.regions.batch(cx);
        cx.notify();
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    fn log(&self) -> Entity<Lab> {
        self.tab().log.clone()
    }
    fn add(&mut self, port: u8, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.trice.confirm = false;
            t.opts.confirm_close = false;
        }
        let log = cx.new(|cx| {
            let mut l = Lab::simulated(w, cx, port);
            if let Some((columns, delta, compact, stride)) = self.layout.get().reading {
                let a = l.analysis_mut();
                a.columns = columns;
                a.delta = delta;
                if matches!(stride, 8 | 16 | 32) {
                    a.hex_columns = stride;
                }
                l.sim_mut().compact = compact;
            }
            if let Some(gap) = ui::settings::current().spacing {
                l.sim_mut().compact = gap == 1;
            }
            l
        });
        let mut serial = ports::Session::new(port, self.layout.get().defaults, w, cx);
        serial.auto_reconnect = self.layout.get().auto_reconnect;
        log.update(cx, |l,_| l.sim_mut().codec = serial.cfg.codec);
        let draft = cx.new(|cx| TextareaState::new(w, cx).placeholder(ui::settings::tr("输入发送内容…")));
        cx.observe(&log, |this, log, cx| {
            if this.tabs.get(this.active).is_some_and(|t| t.log == log)
                && this.visible
                && !this.offline.visible
            {
                let pane = this.pane;
                let active = this.active;
                let tab = &this.tabs[active];
                let regions = &mut this.regions;
                regions.log_changed(pane, tab, cx);
            }
        })
        .detach();
        let alternate =
            cx.new(|cx| TextareaState::new(w, cx).placeholder("输入 HEX 字节，例如 41 42 43"));
        for field in [&draft, &alternate] {
            let mut previous = 0;
            cx.subscribe_in(field, w, move |s, field, event: &InputEvent, w, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(t) = s.tabs.iter_mut().find(|t| t.draft == *field)
                {
                    let editor = field.read(cx);
                    let len = editor.value().len();
                    let grew = len > previous;
                    previous = len;
                    if t.hex
                        && grew
                        && t.pending.is_none()
                        && t.cleared.is_none()
                        && !editor.is_composing()
                        && editor.selected_range().is_empty()
                        && editor.focus_handle(cx).is_focused(w)
                        && let Some((next, pos)) =
                            space_hex(&editor.value(), editor.selected_range().end)
                    {
                        previous = next.len();
                        field.update(cx, |e, cx| {
                            e.replace_all(next, w, cx);
                            e.set_selected_range(pos..pos, cx)
                        });
                    }
                    t.feedback[Source::Draft as usize] = None;
                    if t.cleared.as_ref().is_some_and(|(_, expected)| {
                        expected.as_str() != field.read(cx).value().as_ref()
                    }) {
                        t.cleared = None;
                    }
                }
                cx.notify();
            })
            .detach();
        }
        let terms = vec![Self::term("", w, cx)];
        let highlight = cx.new(|cx| InputState::new(w, cx).placeholder("自定义关键词"));
        let history_filter = cx.new(|cx| InputState::new(w, cx).placeholder("搜索发送历史"));
        cx.subscribe(&history_filter, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let saved_trig = self.project_watcher.registry.trigger.clone();
        let trice_trig_kw = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("关键词或 re:HardFault|ASSERT")
                .default_value(saved_trig.keyword.clone())
        });
        let trice_trig_ids = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("可选 · 如 100, 1024")
                .default_value(saved_trig.ids.clone())
        });
        let mut trice = xlog::Live::default();
        trice.trigger.config = saved_trig;
        let mut opts = Options::new(w, cx);
        let term_cfg = {
            let prefs = self.prefs.borrow();
            opts.export.rotate = prefs
                .archive_rotate
                .min(archive::ROTATE_PRESETS.len().saturating_sub(1));
            opts.export.keep = prefs
                .archive_keep
                .min(archive::KEEP_PRESETS.len().saturating_sub(1));
            prefs.terminal_config()
        };
        let term = ui::terminal::Session::new(term_cfg, serial.cfg.codec, w, cx);
        let term_log = log.clone();
        cx.subscribe(&term.view, move |s, _, ev: &ui::terminal::TerminalEvent, cx| {
            match ev {
                ui::terminal::TerminalEvent::ExportText => {
                    s.export_terminal_log(cx);
                    return;
                }
                ui::terminal::TerminalEvent::StatusChanged => {
                    s.regions.batch(cx);
                    cx.notify();
                    return;
                }
                _ => {}
            }
            let Some(tab) = s.tabs.iter_mut().find(|t| t.log == term_log) else {
                return;
            };
            if !tab.term.active {
                return;
            }
            let connected = tab.log.read(cx).sim().connected;
            if !connected || tab.opts.file.running || tab.serial.stopping
                || tab.automation.active() || tab.relay.is_some()
            {
                let msg = if !connected {
                    "串口未连接 · 请先打开串口"
                } else if tab.opts.file.running {
                    "文件发送中 · 暂停终端输入"
                } else if tab.serial.stopping {
                    "正在断开串口…"
                } else {
                    "端口忙 · 请先停止自动化或桥接"
                };
                tab.term.view.update(cx, |v, cx| {
                    v.set_status(msg.into());
                    cx.notify();
                });
                s.regions.batch(cx);
                cx.notify();
                return;
            }
            let queued = match ev {
                ui::terminal::TerminalEvent::SendImmediate(bytes) => tab.term.tx.push_immediate(bytes.clone()),
                ui::terminal::TerminalEvent::SendPaste { lines, bracketed } => {
                    let delay = tab.term.view.read(cx).cfg.paste_line_delay_ms;
                    tab.term.tx.push_paste(lines.clone(), delay, *bracketed)
                }
                ui::terminal::TerminalEvent::UrgentCtrlC => {
                    tab.term.tx.cancel_paste(true);
                    Ok(())
                }
                ui::terminal::TerminalEvent::ExportText
                | ui::terminal::TerminalEvent::StatusChanged => return,
            };
            if let Err(msg) = queued {
                tab.term.status(msg.into(), cx);
                s.regions.batch(cx);
                return;
            }
            tab.pump_terminal(Instant::now(), cx);
            s.loop_wake.notify();
            cx.notify();
        })
        .detach();
        self.tabs.push(Tab {
            relay: None,
            automation: Default::default(),
            tools_form: None,
            watch_form:watch::Form::new(w,cx),
            refresh: Refresh::default(),
            trice,
            trice_query: cx.new(|cx| InputState::new(w,cx).placeholder("内容、ID、文件 · Enter 筛选")),
            trice_trig_kw,
            trice_trig_ids,
            serial,
            opts,
            history_filter,
            alternate,
            other_end: 3,
            terms,
            naming: None,
            rules: Criteria::all(),
            highlight,
            color: 0,
            timer: None,
            period: 1000,
            feedback: Default::default(),
            cleared: None,
            port,
            log,
            term,
            draft,
            history: vec![],
            history_fill: false,
            recall: None,
            command_preview: None,
            inspector: None,
            hex: false,
            ending: 0,
            wrap: true,
            pending: None,
        });
        self.activate_tab(self.tabs.len() - 1);
        if self.tabs[self.active].serial.kind != ports::Kind::Network {
            self.tabs[self.active].restore_history(&self.prefs.borrow());
        }
        if port == 0 {
            if self.tabs.len() == 1 {
                self.restore_device(w, cx);
            }
            self.scan(cx);
        }
        self.search = false;
        self.note.clear();
    }
    fn focus_workspace(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self.terminal_active() {
            self.tab().term.view.read(cx).focus.clone().focus(w, cx);
        } else if self.decoded_text(cx) {
            self.table_focus.focus(w, cx);
        } else {
            self.log().read(cx).focus.clone().focus(w, cx);
        }
    }
    fn restore_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.prior_focus.take().filter(|h| {
            (!self.zen && *h == self.tab().draft.read(cx).focus_handle(cx))
            || (self.search && *h == self.log().read(cx).query.read(cx).focus_handle(cx))
            || (*h == self.table_focus && self.log().read(cx).analysis().split)
        }) {
            handle.focus(w, cx)
        } else {
            self.focus_workspace(w, cx)
        }
    }
    fn pane(&mut self, p: Pane, cx: &mut Context<Self>) {
        self.zen = false;
        self.pane = if self.pane == Some(p) { None } else { Some(p) };
        self.note.clear();
        cx.notify()
    }
    fn decoded_text(&self, cx: &App) -> bool {
        !self.tab().term.active && self.tab().trice.enabled && self.log().read(cx).mode != Mode::Hex
    }
    fn clear_armed(&self, cx: &App) -> bool {
        self.clear_arm
            .as_ref()
            .is_some_and(|(log, until, trace)| log == &self.log() && *trace == self.decoded_text(cx) && Instant::now() < *until)
    }
    fn clear_recording_protected(&self, cx: &App) -> bool {
        let t = self.tab();
        t.log.read(cx).sim().recorder.is_some()
            || t.trice.recording()
            || t.trice.protected_bytes() != 0
    }
    fn clear_needs_confirm(&self, cx: &App) -> bool {
        let t = self.tab();
        let has_data = if self.decoded_text(cx) {
            t.trice.bytes != 0
        } else {
            t.log.read(cx).sim().stored != 0
        };
        has_data || self.clear_recording_protected(cx)
    }
    fn quick_clear(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.offline.visible || self.tab().trice.confirm {
            return;
        }
        let has_data = if self.decoded_text(cx) {
            self.tab().trice.bytes != 0
        } else {
            self.log().read(cx).sim().stored != 0
        };
        if !has_data {
            self.clear_arm = None;
            return;
        }
        if self.clear_needs_confirm(cx) && !self.clear_armed(cx) {
            let log = self.log();
            let until = Instant::now() + Duration::from_secs(3);
            self.clear_arm = Some((log.clone(), until, self.decoded_text(cx)));
            self.regions.clear_state_changed(cx);
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(3))
                    .await;
                let _ = weak.update(cx, |s, cx| {
                    if s.clear_arm
                        .as_ref()
                        .is_some_and(|(l, t, _)| l == &log && *t == until)
                    {
                        s.clear_arm = None;
                        s.regions.clear_state_changed(cx);
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
            return;
        }
        self.clear_arm = None;
        w.text_system().release_parked_layouts();
        if self.decoded_text(cx) {
            let live = &mut self.tabs[self.active].trice;
            if live.bytes != 0 {
                live.clear_preview();
            }
        } else if self.log().read(cx).sim().stored != 0 {
            self.log().update(cx, |l, cx| l.clear_log(cx));
        }
        self.regions.batch(cx);
        cx.notify();
    }
    fn set_mode(&mut self, m: Mode, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab().term.active {
            self.set_terminal_mode(false, w, cx);
            if self.tab().term.active {
                return;
            }
        }
        if m == Mode::Hex && self.log().read(cx).analysis().interval.is_some() {
            self.log().update(cx, |l,cx| l.leave_interval(cx));
        }
        let a = self.tab().log.read(cx).analysis();
        if (a.split || a.active == 1) && (m == Mode::Hex) != (a.active == 1) {
            self.change_view(usize::from(m == Mode::Hex), w, cx);
            return;
        }
        self.log().update(cx, |l, cx| {
            l.clear_results();
            l.switch_mode(m, w, cx);
            if self.search && !l.query.read(cx).value().is_empty() {
                l.lookup(false, true, cx)
            } else if l.sim().live() {
                l.publish()
            }
        });
        self.focus_workspace(w, cx);
        self.note.clear();
        cx.notify()
    }
    fn fill(&mut self, entry: (String, bool, usize), w: &mut Window, cx: &mut Context<Self>) {
        self.fill_from(entry, false, w, cx)
    }
    fn fill_from(&mut self, entry: Entry, history: bool, w: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[self.active];
        if tab.pending.is_some() || tab.draft.read(cx).is_composing() {
            return;
        }
        let existing = if tab.hex == entry.1 {
            tab.draft.read(cx).value()
        } else {
            tab.alternate.read(cx).value()
        };
        tab.history_fill = history;
        if history && tab.opts.check != 0
            || !existing.is_empty()
                && (existing.as_ref() != entry.0
                    || (if tab.hex == entry.1 {
                        tab.ending
                    } else {
                        tab.other_end
                    }) != entry.2)
        {
            tab.pending = Some(entry);
            cx.notify();
        } else {
            self.apply(entry, w, cx)
        }
    }
    fn apply(
        &mut self,
        (value, hex, ending): (String, bool, usize),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = &mut self.tabs[self.active];
        tab.format(hex);
        tab.feedback[Source::Draft as usize] = None;
        tab.cleared = None;
        tab.ending = ending;
        tab.pending = None;
        tab.draft.update(cx, |s, cx| {
            s.set_value(value, w, cx);
            s.focus(w, cx)
        });
        self.note.clear();
        cx.notify()
    }
    fn send(&mut self, _w: &Window, cx: &mut Context<Self>) {
        if self.zen || self.offline.visible {
            return;
        }
        let tab = &mut self.tabs[self.active];
        if !tab.can_send(cx) {
            return;
        }
        let entry = (tab.draft.read(cx).value().to_string(), tab.hex, tab.ending);
        tab.submit(entry, Source::Draft, cx);
        ui::icon_motion::trigger("send-submit-icon", "SendIcon", cx);
        self.note.clear();
        cx.notify()
    }
    fn find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.search = true;
        self.table_only = false;
        self.log().update(cx, |l, cx| {
            l.freeze();
            let r = l.selection.range();
            if !r.is_empty() && r.len() <= 128 && l.focus.is_focused(w) {
                let bytes = l.doc.slice(r.clone());
                let q = if l.mode == Mode::Hex {
                    ui::hexstr(&bytes)
                } else {
                    let index = l.sim().text_index().map(Arc::as_ref);
                    codec::decode(&codec::strip(&bytes, index, r.start), l.sim().codec)
                };
                l.query.update(cx, |s, cx| s.set_value(q, w, cx));
            }
            l.query.update(cx, |s, cx| s.focus(w, cx));
            if !l.query.read(cx).value().is_empty() {
                l.lookup(false, true, cx)
            }
            cx.notify()
        });
        cx.notify()
    }
    fn activate_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.active != i {
            self.previous = Some(self.log());
            if let Some(prev) = self.tabs.get_mut(self.active) {
                prev.opts.confirm_close = false;
                prev.trice.confirm = false;
            }
            self.prior_focus = None;
            self.active = i;
            self.tabs[i].opts.unread = false;
            self.table_only = false;
            self.search = false;
            self.note.clear();
        }
    }
    fn toggle_top(&mut self, w: &Window, cx: &mut Context<Self>) {
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
            if let Ok(handle) = HasWindowHandle::window_handle(w)
                && let RawWindowHandle::Win32(raw) = handle.as_raw()
            {
                let order = if self.topmost {
                    HWND_NOTOPMOST
                } else {
                    HWND_TOPMOST
                };
                // The borrowed handle belongs to this live GPUI window; no focus or geometry change.
                if unsafe {
                    SetWindowPos(
                        HWND(raw.hwnd.get() as *mut _),
                        Some(order),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    )
                }
                .is_ok()
                {
                    self.topmost = !self.topmost;
                    cx.notify();
                    return;
                }
            }
        }
        self.log().update(cx, |l, _| {
            l.sim_mut().monitor.alert("窗口", "无法切换窗口置顶".into())
        });
        cx.notify();
    }
    fn keys(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if crate::desktop::ui::menus::active(w,cx){return}
        let key = e.keystroke.key.as_str();
        if key == "escape" && cx.stop_active_drag(w) { cx.stop_propagation(); return; }
        if self.exit_dialog || self.exiting {
            if self.exit_dialog && !self.exiting && !e.is_held {
                let save=self.tabs.iter().any(Self::protected);
                let n=if save {3} else {2};
                match key {
                    "escape" => self.cancel_exit(w,cx),
                    "tab"|"left"|"right" => {
                        let back=key=="left" || (key=="tab" && e.keystroke.modifiers.shift);
                        self.exit_choice=(self.exit_choice+if back {n-1}else{1})%n;
                        cx.notify()
                    }
                    "enter"|"space" if e.keystroke.modifiers==Modifiers::default()=>{
                        match self.exit_choice {
                            1=>{if self.begin_exit(save,false,w,cx){w.remove_window()}},
                            2 if save=>{if self.begin_exit(false,true,w,cx){w.remove_window()}},
                            _=>self.cancel_exit(w,cx),
                        }
                    }
                    _=>{}
                }
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if w.context_stack().iter().any(|c|c.contains("PopupMenu") || c.contains("ParameterSelect")) {return}
        if self.project_modal.is_some() {
            if self.project_modal_key(key, w, cx) {
                cx.stop_propagation();
                w.prevent_default();
            }
            return;
        }
        if self.columns_dialog.is_some() {
            if key == "escape" {
                self.close_columns(w, cx);
            } else {
                self.column_keys(key, e.keystroke.modifiers.shift, w, cx);
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if key == "escape" && self.column_start.take().is_some() {cx.notify();cx.stop_propagation();return}
        if self.browser.is_some() {
            if e.keystroke.modifiers == Modifiers::default() && self.browser_key(key, w, cx) {
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            if key == "escape" {
                self.close_browser(w, cx);
                cx.stop_propagation();
                w.prevent_default()
            }
            return;
        }
        // Exclusive keyboard pass-through when the interactive VT100/xterm terminal is focused:
        // never let Ctrl+W / Ctrl+T / Ctrl+L / Tab / Escape hijack POSIX/vim/FinSH control keys.
        if self.terminal_focused(w, cx) {
            let mods = e.keystroke.modifiers;
            if mods.control && !mods.alt && !mods.shift && key == "," {
                self.open_settings(cx);
                cx.stop_propagation();
                w.prevent_default();
            }
            return;
        }
        let mods = e.keystroke.modifiers;
        let wave_mods = mods == Modifiers::default()
            || (matches!(key, "left" | "right")
                && mods == Modifiers {
                    shift: true,
                    ..Default::default()
                });
        if wave_mods && self.wave_key(key, mods.shift, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        if key == "l" && mods == (Modifiers { control: true, ..Default::default() })
            && !self.offline.visible && !self.tab().opts.confirm_close
            && (self.log().read(cx).focus.is_focused(w) || self.table_focus.is_focused(w))
            && !e.is_held
            && self.tab().pending.is_none() && !self.tab().draft.read(cx).is_composing()
        {
            self.quick_clear(w, cx);
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if mods.control
            && mods.shift
            && !mods.alt
            && (key == "l" || key == "d" && !self.offline.visible)
        {
            if key == "l" {
                self.keyboard_columns(w, cx)
            } else {
                self.open_browser(w, cx)
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        let file_trend = self.offline.visible && self.offline.view.as_ref().is_some_and(|v|
            v.scope.is_none() && v.trend_log.read(cx).sim().watch.trend.open);
        if file_trend || (!self.offline.visible && !self.zen) {
            let plain = e.keystroke.modifiers == Modifiers::default();
            if plain && matches!(key, "escape" | "enter") && (file_trend || !self.decoded_text(cx)) {
                let (open, has_inline, in_trig, in_derived) = {
                    let t = &self.trend_log().read(cx).sim().watch.trend;
                    let has_inline = t.edit_scale.is_some()
                        || t.edit_limit.is_some()
                        || t.trigger_open
                        || t.derived_open;
                    let in_trig = t.trigger_open
                        && t.trigger_inputs.as_ref().is_some_and(|inp| {
                            inp.iter().any(|f| {
                                let s = f.read(cx);
                                !s.is_composing() && s.focus_handle(cx).is_focused(w)
                            })
                        });
                    let in_derived = t.derived_open
                        && t.derived_inputs.as_ref().is_some_and(|inp| {
                            inp.iter().any(|f| {
                                let s = f.read(cx);
                                !s.is_composing() && s.focus_handle(cx).is_focused(w)
                            })
                        });
                    (t.open, has_inline, in_trig, in_derived)
                };
                if open && key == "escape" && has_inline {
                    self.trend_log().update(cx, |l, cx| {
                        l.sim_mut().watch.trend.dismiss_inline_bars();
                        cx.notify();
                    });
                    self.rate_focus.focus(w, cx);
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify();
                    return;
                }
                if open && key == "enter" && in_trig {
                    self.submit_numeric_trigger(cx);
                    cx.stop_propagation();
                    w.prevent_default();
                    return;
                }
                if open && key == "enter" && in_derived {
                    self.submit_derived_channel(cx);
                    cx.stop_propagation();
                    w.prevent_default();
                    return;
                }
            }
            let t = &self.trend_log().read(cx).sim().watch.trend;
            let fast = matches!(key, "left" | "right")
                && e.keystroke.modifiers == (Modifiers { shift: true, ..Default::default() });
            let action = matches!(key, "left" | "right" | "enter" | "escape" | "end" | "home")
                || (t.pair.is_some() && matches!(key, "a" | "b" | "tab"));
            if t.open && (file_trend || !self.decoded_text(cx)) && (file_trend || self.pane != Some(Pane::Stats) || self.trend_log().read(cx).sim().monitor.page == 2) && (plain || fast) && ((key == "escape" && t.focus)
                || (self.rate_focus.is_focused(w) && action))
            {
                match key {
                    "enter" => self.trend_jump(cx),
                    "end" => self.trend_resume(cx),
                    _ => {
                        let refresh_fft = self.trend_log().update(cx, |l, cx| {
                            let a = &mut l.sim_mut().watch;
                            let mut stepped_ab = false;
                            match key {
                                "escape" if a.trend.dismiss_inline_bars() => {}
                                "escape" if a.trend.focus => a.trend.focus = false,
                                "escape" => a.trend.reset(),
                                "home" => a.trend.view = a.replay.as_ref().map(|r|r.bounds),
                                "tab" => {
                                    if let Some(pair) = a.trend.pair {
                                        a.trend.select_marker(1 - pair.active);
                                    }
                                }
                                "a" | "b" => a.trend.select_marker(usize::from(key == "b")),
                                _ => {
                                    if !a.trend.locked {
                                        a.hold();
                                    }
                                    a.step_sample(key == "right", if fast { 10 } else { 1 });
                                    stepped_ab = a.trend.fft_open
                                        && a.trend.pair.and_then(trend::Pair::span).is_some();
                                }
                            }
                            cx.notify();
                            stepped_ab
                        });
                        self.regions.waveforms(cx);
                        if refresh_fft {
                            self.compute_fft_async(cx);
                        }
                    }
                }
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
        }
        if self.pane == Some(Pane::Stats)
            && self.log().read(cx).sim().monitor.page == 0
            && self.rate_focus.is_focused(w)
            && self.log().read(cx).sim().monitor.locked.is_some()
            && e.keystroke.modifiers == Modifiers::default()
            && matches!(key, "left" | "right" | "enter" | "escape" | "end")
        {
            self.log().update(cx, |l, cx| l.rate_key(key, cx));
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if e.is_held {
            return;
        }
        if e.keystroke.modifiers.control && key == "," {
            self.open_settings(cx);
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if mods == (Modifiers { control: true, ..Default::default() })
            && matches!(key, "t" | "w")
        {
            cx.stop_propagation();
            w.prevent_default();
            if !self.tab().draft.read(cx).is_composing()
                && !(self.offline.visible && self.offline.composing(cx))
                && !self.tab().trice_query.read(cx).is_composing()
                && !self.tab().trice_trig_kw.read(cx).is_composing()
                && !self.tab().trice_trig_ids.read(cx).is_composing()
                && !self.log().read(cx).query.read(cx).is_composing()
            {
                if key == "t" {
                    self.new_serial(w, cx);
                } else if self.offline.visible {
                    self.close_offline(w, cx);
                } else {
                    self.close_sessions(self.active, 0, w, cx);
                }
            }
            return;
        }
        if self.offline.visible {
            self.offline_key(e, w, cx);
            return;
        }
        let editor = self.tab().draft.read(cx);
        if self
            .editing
            .as_ref()
            .is_some_and(|e| e.name.read(cx).is_composing() || e.data.read(cx).is_composing())
            || self
                .tab()
                .naming
                .as_ref()
                .is_some_and(|(e, _)| e.read(cx).is_composing())
            || self.tab().terms.iter().any(|e| e.read(cx).is_composing())
            || self.tab().highlight.read(cx).is_composing()
            || editor.is_composing()
            || self.tab().history_filter.read(cx).is_composing()
            || self.filter.read(cx).is_composing()
            || self.log().read(cx).query.read(cx).is_composing()
        {
            return;
        }
        if !e.is_held && let Some(binding)=ui::settings::binding(e)
            && let Some(action)=ui::settings::current().keys.iter().position(|&i| i==binding)
        {
            match action {
                0 => {
                        if self.pane != Some(Pane::Stats) {
                            self.log().update(cx, |l, _| l.sim_mut().monitor.page = 1);
                        }
                        self.pane(Pane::Stats, cx);
                    },
                1 => self.toggle_top(w, cx),
                2 => {
                    if let Some(i) = self
                        .tabs
                        .iter()
                        .position(|t| Some(&t.log) == self.previous.as_ref())
                    {
                        self.activate_tab(i);
                        self.focus_workspace(w, cx);
                    }
                }
                _ => self.filter_panel(true, cx),
            }
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        if self.decoded_text(cx) && self.trice_key(e,w,cx) {
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        let editor = self.tab().draft.read(cx);
        // Reserve selection chords for editors. Resize only from the data workspace.
        let resize = e.keystroke.modifiers.shift
            && !self.zen
            && (self.table_focus.is_focused(w) || self.log().read(cx).focus.is_focused(w));
        match (e.keystroke.modifiers.control, key) {
            (false, "f2")
                if !e.keystroke.modifiers.alt
                    && !self.decoded_text(cx)
                    && !self.terminal_active() =>
            {
                self.jump_bookmark(e.keystroke.modifiers.shift, cx);
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            (false, "end")
                if e.keystroke.modifiers == Modifiers::default()
                    && self.log().read(cx).focus.is_focused(w) =>
            {
                self.log().update(cx, |l, cx| {
                    l.stop_drag();
                    l.resume(cx);
                });
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            (true, "o") => self.pick_trace(w, cx),
            (true, "b")
                if !self.zen && !e.keystroke.modifiers.shift && !e.keystroke.modifiers.alt =>
            {
                self.toggle_rail(w, cx)
            }
            (true, "up" | "down") if resize => {
                let max = (f32::from(w.viewport_size().height) - 530.).clamp(0., 325.);
                self.expanded =
                    (self.expanded.min(max) + if key == "up" { 48. } else { -48. }).clamp(0., max);
            }
            (true, "left" | "right") if resize => {
                let step = if key == "left" { 1. } else { -1. };
                let total = f32::from(w.viewport_size().width);
                let width = total - self.rail_width(total);
                if self.pane.is_some() {
                    let max = Self::side_limit(total, width);
                    self.panel_width = (self.panel_width.min(max) + step * 24.).clamp(360., max);
                } else if self.log().read(cx).analysis().split && width >= ui::SPLIT_WIDTH {
                    let max = width - ui::MIN_ADC;
                    self.split_ratio = ((width * self.split_ratio).clamp(ui::MIN_LOG, max)
                        - step * 24.)
                        .clamp(ui::MIN_LOG, max)
                        / width;
                } else if !self.collapsed {
                    self.rail = (self.rail_width(total) - step * 20.)
                        .clamp(ui::MIN_RAIL, Self::rail_limit(total))
                } else {
                    return;
                }
            }
            (false, "up" | "down" | "enter")
                if self.table_focus.is_focused(w) && self.log().read(cx).analysis().split =>
            {
                self.log().update(cx, |l, cx| {
                    let a = l.analysis();
                    let demo = l.sim().sample_mode;
                    let count = if demo { a.samples.len() } else { l.doc.lines() };
                    if count == 0 {
                        return;
                    }
                    let current = a.table_selected.and_then(|row| {
                        if demo {
                            a.samples.binary_search_by_key(&row, |v| v.row).ok()
                        } else {
                            Some(row)
                        }
                    });
                    let i = match (key, current) {
                        ("up", Some(i)) => i.saturating_sub(1),
                        ("down", Some(i)) => i + 1,
                        (_, v) => v.unwrap_or(0),
                    }
                    .min(count - 1);
                    let row = if demo { a.samples[i].row } else { i };
                    a.table.scroll_to_item(i, ScrollStrategy::Center);
                    l.link(row, true, cx);
                });
            }
            (true, "enter")
                if !e.keystroke.modifiers.shift
                    && !e.keystroke.modifiers.alt
                    && !self.zen
                    && !self.tab().opts.confirm_close
                    && !self.tab().trice.confirm && self.tab().pending.is_none()
                    && editor.focus_handle(cx).is_focused(w) =>
            {
                self.send(w, cx)
            }
            (true, "/") => self.pane(Pane::Help, cx),
            (false, "escape") if self.tab().naming.is_some() && self.pane == Some(Pane::Filter) => {
                self.tabs[self.active].naming = None;
                self.note.clear();
            }
            (true, "k") => {
                self.zen = false;
                if self.pane.is_none() {
                    self.prior_focus = w.focused(cx);
                }
                self.pane = Some(Pane::Commands);
                if self.editing.is_none() {
                    self.filter.update(cx, |s, cx| s.focus(w, cx))
                }
            }
            (true, "f") if e.keystroke.modifiers.shift => {
                self.zen = false;
                self.highlights = false;
                self.pane = Some(Pane::Filter)
            }
            (true, "f") => self.find(w, cx),
            (true, "tab") => {
                self.tabs[self.active].opts.confirm_close = false;
                self.tabs[self.active].trice.confirm = false;
                self.activate_tab((self.active + 1) % self.tabs.len());
                self.table_only = false;
                self.focus_workspace(w, cx);
                self.search = false;
                self.note.clear()
            }
            (false, "enter" | "f3")
                if self.search
                    && (key == "f3"
                        || self
                            .log()
                            .read(cx)
                            .query
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(w)) =>
            {
                self.log()
                    .update(cx, |l, cx| l.lookup(e.keystroke.modifiers.shift, false, cx))
            }
            (false, "escape") if self.tab().opts.confirm_close => {
                self.tabs[self.active].opts.confirm_close = false
            }
            (false, "escape") if self.tab().trice.confirm => {
                self.tabs[self.active].trice.confirm = false
            }
            (false, "escape") if self.zen && !self.search => self.zen = false,
            (false, "escape") if self.tab().pending.is_some() => {
                self.tabs[self.active].pending = None
            }
            (false, "escape") if self.pane == Some(Pane::Commands) && self.file_busy => {}
            (false, "escape") if self.pane == Some(Pane::Commands) && self.recovery.is_some() => {
                self.recovery = None;
                self.library_note.clear();
            }
            (false, "escape")
                if self.pane == Some(Pane::Commands) && self.import_preview.is_some() =>
            {
                self.import_preview = None;
                self.library_note.clear();
            }
            (false, "escape") if self.editing.is_some() && self.pane == Some(Pane::Commands) => {
                self.editing = None;
                self.library_note.clear()
            }
            (false, "escape") if self.search => {
                self.search = false;
                self.log().update(cx, |l, cx| {
                    l.clear_results();
                    l.query_text.clear();
                    l.found = None;
                    l.release_hold(false, cx);
                    l.focus.focus(w, cx);
                    cx.notify()
                });
            }
            (false, "escape") if self.pane.is_some() && !self.pinned => {
                self.pane = None;
                self.restore_focus(w, cx)
            }
            (false, "f11") => self.zen = !self.zen,
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
    }
}

pub fn run() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let instance_id = instance::identifier();
    let _instance_owner = if instance::should_bypass(&raw_args) {
        None
    } else {
        match instance::acquire(&instance_id, &raw_args) {
            Ok(Some(owner)) => Some(owner),
            Ok(None) => return,
            Err(err) => {
                eprintln!("单实例互斥检查失败，继续独立启动: {err}");
                None
            }
        }
    };
    let register_instance = _instance_owner.is_some();
    #[cfg(windows)]
    ui::settings::graphics_request();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        && graphics_startup::begin(&dir)
    {
        #[cfg(windows)]
        gpui_kit::gpui::set_windows_graphics_request(
            gpui_kit::gpui::WindowsGraphicsRequest::Software,
        );
    }
    let open_error: Arc<std::sync::Mutex<Option<String>>> =
        Arc::new(std::sync::Mutex::new(None));
    let run_open_error = open_error.clone();
    if startup_notice::should_arm(&raw_args) {
        startup_notice::arm(
            "xSerial",
            "无法创建主窗口，请检查显卡驱动或系统环境后重试。",
        );
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            prev_hook(info);
            startup_notice::report_once(None);
        }));
    }
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            ui::terminal::bind_keys(cx);
            let (theme_choice, invalid_appearance) = ui::settings::init();
            Palette::apply(
                theme_choice,
                ui::appearance(theme_choice, cx.window_appearance()),
                None,
                cx,
            );
            let mut warning = "";
            let mut saved = Layout::path()
                .and_then(|p| {
                    Layout::read(&p).or_else(|e| {
                        if e.kind() == std::io::ErrorKind::NotFound
                            && !p.with_extension("json.bak").exists()
                        {
                            return Err(e);
                        }
                        let backup = Layout::read(&p.with_extension("json.bak"));
                        warning = if backup.is_ok() {
                            "布局读取失败，已使用上次备份，原文件保留"
                        } else {
                            "布局读取失败，已使用默认布局，原文件保留"
                        };
                        backup
                    })
                })
                .unwrap_or(Layout {
                    sessions: None,
                    auto_reconnect: false,
                    grids: Default::default(),
                    origin: None,
                    maximized: false,
                    reading: None,
                    width: 1440.,
                    height: 900.,
                    panel: 360.,
                    rail: ui::default_rail(),
                    collapsed: false,
                    split: 0.62,
                    editor: 0.,
                    favorites: true,
                    quick_manual: false,
                    pinned: false,
                    defaults: PortConfig::default(),
                    pane: None,
                });
            let initial_layout = saved;
            let options=ui::settings::desktop_prefs();
            if !options.position {saved.width=1440.;saved.height=900.;saved.origin=None;saved.maximized=false;}
            if !options.workspace { saved.pane=None;saved.collapsed=false;saved.split=0.62;saved.panel=360.;saved.rail=ui::default_rail();saved.editor=0.;saved.pinned=false;saved.grids=Default::default();saved.reading=None;saved.favorites=true;saved.quick_manual=false; }
            let prefs = std::rc::Rc::new(std::cell::RefCell::new(Preferences::read()));
            let final_prefs = prefs.clone();
            let layout = std::rc::Rc::new(std::cell::Cell::new(saved));
            let closing = layout.clone();
            cx.on_window_closed(move |cx, _| {
                if cx.windows().is_empty() {
                    instance::shutdown();
                    window_state::flush();
                    graphics_startup::finish();
                    let mut warnings = Vec::new();
                    if let Err(e) = final_prefs.borrow().save() {
                        warnings.push(format!("会话配置保存异常 · {e}"));
                    }
                    if let Err(err) = closing.get().save(&initial_layout) {
                        warnings.push(format!("布局保存异常 · {err}"));
                    }
                    if !warnings.is_empty() {
                        startup_notice::save_warning(&warnings.join("\n"));
                    }
                    cx.quit()
                }
            })
            .detach();
            let opened = gpui_kit::open_window(
                host::options(saved,cx),
                cx,
                move |w, cx| {
                    if let Ok(path) = window_state::path() {
                        window_state::install_from_window(w, path);
                    }
                    window_motion::install_from_window(w, ui::settings::windows_motion());
                    if register_instance {
                        instance::install(&instance_id, w);
                    }
                    let view = cx.new(|cx| {
                        let mut view = Console::new(w, theme_choice, prefs, layout, cx);
                        if !warning.is_empty() {
                            view.offline.notice = warning.into();
                        }
                        view.theme_error = invalid_appearance;
                        w.set_window_title(&format!("xSerial {VERSION}"));
                        cx.activate(true);
                        view
                    });
                    cx.keep_in_window(view.entity_id(), w.window_handle().window_id());
                    graphics_startup::first_frame(w);
                    view
                },
            );
            cx.spawn(async move |cx| {
                if let Err(err) = opened.await {
                    let detail = format!("{err:#}");
                    eprintln!("主窗口创建失败: {detail}");
                    startup_notice::report_once(Some(&detail));
                    *run_open_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(detail);
                    cx.update(|cx| cx.quit());
                } else {
                    startup_notice::clear();
                }
            })
            .detach();
        });
    startup_notice::clear();
    if open_error.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod hex_draft_tests {
    use super::{WakeSignal, format_hex_draft};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::task::{Context, Poll, Wake, Waker};

    struct CountWake(AtomicUsize);
    impl Wake for CountWake {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    struct NeverReady;
    impl Future for NeverReady {
        type Output = ();
        fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
            Poll::Pending
        }
    }

    #[test]
    fn hex_draft_normalizes_uppercase_and_two_digit_spacing() {
        assert_eq!(format_hex_draft("aa55010d0a").unwrap(), "AA 55 01 0D 0A");
        assert_eq!(format_hex_draft("  0f\t a0\nff ").unwrap(), "0F A0 FF");
        assert!(format_hex_draft("AA5").is_err());
        assert!(format_hex_draft("ZZ").is_err());
    }

    #[test]
    fn wake_signal_interrupts_sleeping_timer_immediately() {
        let signal = WakeSignal::default();
        let counter = Arc::new(CountWake(AtomicUsize::new(0)));
        let waker = Waker::from(counter.clone());
        let mut cx = Context::from_waker(&waker);
        let mut fut = signal.wait_or(NeverReady);
        assert!(matches!(Pin::new(&mut fut).poll(&mut cx), Poll::Pending));
        assert_eq!(counter.0.load(Ordering::Relaxed), 0);
        signal.notify();
        assert_eq!(counter.0.load(Ordering::Relaxed), 1);
        assert!(matches!(Pin::new(&mut fut).poll(&mut cx), Poll::Ready(())));
    }
}
