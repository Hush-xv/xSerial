//! Bounded session log and offline demonstration source. No device handles.
use super::*;

use std::collections::VecDeque;

pub(super) const LIMIT: usize = 16 * 1024 * 1024;
pub(super) const ROWS: usize = 100_000;
#[derive(Clone, Copy)]
struct Stamp {
    ms: u64,
    tx: bool,
}

struct LogLayout {
    widths: [f32; 5],
    height: f32,
    size: Pixels,
    family: SharedString,
    cursor_row: Option<usize>,
}

struct DecodedRow {
    bytes: Box<[u8]>,
    codec: u8,
    controls: bool,
    text: SharedString,
    map: Arc<codec::Map>,
}

fn compute_tx_latency(
    rows: &VecDeque<Stamp>,
    i: usize,
    timeout_ms: u64,
    now_ms: Option<u64>,
) -> Option<TxLatency> {
    let cur = rows.get(i)?;
    if !cur.tx {
        let prev = i.checked_sub(1).and_then(|j| rows.get(j))?;
        if !prev.tx {
            return None;
        }
        let dt = cur.ms.saturating_sub(prev.ms);
        return Some(if dt > timeout_ms {
            TxLatency::LateReplyMs(dt)
        } else {
            TxLatency::ReplyMs(dt)
        });
    }
    if let Some(next) = rows.get(i + 1) {
        // Only mark TX as NoReply when another TX follows without an RX reply.
        // If an RX arrives after timeout_ms, that RX carries LateReplyMs instead
        // of contradicting TX with both "无响应" and "+N ms".
        next.tx.then_some(TxLatency::NoReply)
    } else {
        // Last row is a live wall-clock TX that has exceeded timeout_ms without reply.
        const EPOCH_FLOOR_MS: u64 = 1_000_000_000_000;
        now_ms
            .filter(|_| cur.ms >= EPOCH_FLOOR_MS)
            .is_some_and(|now| now.saturating_sub(cur.ms) > timeout_ms)
            .then_some(TxLatency::NoReply)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TxLatency {
    ReplyMs(u64),
    LateReplyMs(u64),
    NoReply,
}

pub(crate) struct Simulation {
    pub(super) watch: watch::Session,
    pub(super) analysis: super::analysis::Analysis,
    rows: VecDeque<Stamp>,
    layout: std::cell::OnceCell<LogLayout>,
    decoded: std::cell::RefCell<Vec<Option<DecodedRow>>>,
    // During pause doc stays pinned; incoming shares all complete pages with it.
    pub(super) incoming: Option<Arc<Document>>,
    pub(super) recorder: Option<super::archive::Recorder>,
    /// User switch: automatic scroll / live display. Changed only by the manual toggle.
    pub(crate) follow: bool,
    /// Internal display hold for snapshot operations (search, locate, lock, interval).
    pub(crate) hold: bool,
    /// Transient hold while an open context menu needs a stable view.
    pub(crate) temporary: bool,
    pub(super) connected: bool,
    pub(crate) codec: u8,
    pub(crate) line_break: serial_core::LineBreak,
    pub(crate) controls: bool,
    pub(super) ansi_enabled: bool,
    pub(super) framed: bool,
    pub(super) evicted: usize,
    removed: usize,
    pending_rows: Option<VecDeque<Stamp>>,
    ansi: Arc<ansi::Index>,
    pending_ansi: Option<Arc<ansi::Index>>,
    pub(super) rx: usize,
    pub(super) tx: usize,
    pub(super) started: Instant,
    pub(super) stored: usize,
    pub(crate) compact: bool,
    // High-water marks are updated with the existing append pass.
    max_gap: u64,
    max_bytes: usize,
    max_number: usize,
    pub(super) connected_at: Option<Instant>,
    pub(super) rate: [usize; 2],
    pub(super) monitor: monitor::Monitor,
    pub(super) paused_bytes: usize,
    pub(super) sample_mode: bool,
    published: usize,
}
pub(crate) fn clock_text(ms: u64) -> String {
    let total_secs = ms / 1000;
    let millis = (ms % 1000) as usize;
    let secs = (total_secs % 60) as usize;
    let mins = ((total_secs / 60) % 60) as usize;
    let hours = ((total_secs / 3600) % 24) as usize;
    let buf = [
        b'0' + (hours / 10) as u8,
        b'0' + (hours % 10) as u8,
        b':',
        b'0' + (mins / 10) as u8,
        b'0' + (mins % 10) as u8,
        b':',
        b'0' + (secs / 10) as u8,
        b'0' + (secs % 10) as u8,
        b'.',
        b'0' + (millis / 100) as u8,
        b'0' + ((millis / 10) % 10) as u8,
        b'0' + (millis % 10) as u8,
    ];
    String::from_utf8(buf.to_vec()).expect("ASCII clock bytes")
}
impl Simulation {
    pub(crate) fn begin_log_frame(&mut self) {
        self.layout.take();
    }

    // The virtual list can ask for the same row while measuring, scrolling
    // and selecting. Cache only short, independent lines. ANSI state and
    // highlights can change even if the bytes of a line have not changed.
    pub(crate) fn decoded_row(
        &self, row: usize, bytes: &[u8], show: bool,
    ) -> (SharedString, Arc<codec::Map>) {
        const SLOTS: usize = 128;
        let mut cache = self.decoded.borrow_mut();
        if cache.is_empty() {
            cache.resize_with(SLOTS, || None);
        }
        let slot = &mut cache[row % SLOTS];
        if let Some(hit) = slot
            && hit.codec == self.codec && hit.controls == show && hit.bytes.as_ref() == bytes
        {
            return (hit.text.clone(), hit.map.clone());
        }
        let (text, map) = codec::Map::render(bytes, self.codec, show);
        let text = SharedString::from(text);
        let map = Arc::new(map);
        *slot = Some(DecodedRow {
            bytes: bytes.into(), codec: self.codec, controls: show,
            text: text.clone(), map: map.clone(),
        });
        (text, map)
    }

    /// The view is live (receiving into the visible document and auto-scrolling).
    pub(crate) fn live(&self) -> bool {
        self.follow && !self.hold && !self.temporary
    }
    pub(crate) fn row_height(&self) -> f32 {
        if self.compact {
            (log_size() + 4.).round()
        } else {
            log_height()
        }
    }
    pub(super) fn reset_counts(&mut self) {
        self.rx = 0;
        self.tx = 0;
        self.monitor.restart([0; 2], self.row_count());
        self.rate = [0; 2];
    }
    pub(crate) fn interval(&self, i: usize) -> String {
        if i == 0 || i >= self.rows.len() {
            return String::new();
        }
        format!("+{}.0", self.rows[i].ms.saturating_sub(self.rows[i - 1].ms))
    }
    pub(super) fn text_widths(&self) -> [f32; 5] {
        let [time, dir, line, len] = self.analysis.columns;
        ui::Grid::Text.widths(
            self.analysis.grids[0].measured([
                self.max_number.max(100).ilog10() as usize + 1, 12,
                (self.max_gap.max(1).ilog10() as usize + 4).max(8), 5,
                self.max_bytes.max(100).ilog10() as usize + 1,
            ], log_size().min(15.) * 0.63),
            self.analysis.width - 170.,
            [line, time, self.delta(), dir, len],
        )
    }
    pub(super) fn meta_width(&self) -> f32 {
        16. + self.text_widths().iter().sum::<f32>()
    }
    pub(super) fn ansi_active(&self) -> bool {
        self.ansi_enabled && !self.controls && self.codec != 3
    }
    pub(crate) fn text_index(&self) -> Option<&Arc<ansi::Index>> {
        (self.ansi_active() && !self.ansi.empty()).then_some(&self.ansi)
    }
    pub(super) fn reset_colors(&mut self) {
        Arc::make_mut(self.pending_ansi.as_mut().unwrap_or(&mut self.ansi)).reconnect(self.stored);
    }
    pub(crate) fn row_stamp(&self, i: usize) -> (u64, bool) {
        self.rows
            .get(i)
            .map_or((0, false), |r| (r.ms, r.tx))
    }
    pub(super) fn row_stamp_checked(&self, i: usize) -> Option<(u64, bool)> {
        self.rows.get(i).map(|r| (r.ms, r.tx))
    }
    /// O(1) TX -> first RX transaction latency / timeout inspection for row `i`.
    pub(crate) fn row_tx_latency(&self, i: usize, timeout_ms: u64) -> Option<TxLatency> {
        let now_ms = self.connected.then(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64)
        });
        compute_tx_latency(&self.rows, i, timeout_ms, now_ms)
    }
    pub(crate) fn hex_row_meta(&self, doc: &Document, start: usize, end: usize) -> (u64, &'static str) {
        let first = doc.row_at(start).unwrap_or(0);
        let last = doc.row_at(end.saturating_sub(1)).unwrap_or(first);
        let Some(first_row) = self.rows.get(first) else {
            return (0, "↓ RX");
        };
        let last = last.min(self.rows.len().saturating_sub(1));
        let dir = if self.rows.range(first..=last).all(|s| s.tx) {
            "↑ TX"
        } else if self.rows.range(first..=last).all(|s| !s.tx) {
            "↓ RX"
        } else {
            "混合"
        };
        (first_row.ms, dir)
    }
    pub(crate) fn hint(&self,row:Div, view:&Entity<Lab>, i:usize)->Div {
        let Some(stamp)=self.rows.get(i).copied() else {return row};
        let handle=view.downgrade();
        ui::tips::target(row,ui::tips::id((view.entity_id(),i,stamp.ms)),move |cx|{
            let entity=handle.upgrade()?;
            let lab=entity.read(cx);
            let sim=lab.simulation.as_ref()?;
            let actual=sim.rows.get(i)?;
            if actual.ms != stamp.ms || actual.tx != stamp.tx || lab.selection.dragging { return None; }
            let range=lab.doc.row_range(i);
            let raw=lab.doc.slice(range.start..range.end.min(range.start+512));
            let (text,_)=codec::Map::log(&raw,sim.codec,sim.controls || sim.codec==3,sim.text_index().map(Arc::as_ref),range.start,true);
            let gap=i.checked_sub(1).and_then(|j|sim.rows.get(j)).map_or(String::new(),|prev|format!(" · Δ {} ms",stamp.ms.saturating_sub(prev.ms)));
            Some(format!("{} · {} · {} B{}\n{}{}",clock_text(stamp.ms), if stamp.tx {"TX"}else{"RX"},range.len(),gap,text,if range.len()>512{"…"}else{""}))
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_log_row(
        &self,
        view: &Entity<Lab>,
        doc: &Document,
        i: usize,
        mode: Mode,
        start: usize,
        end: usize,
        range_selected: bool,
        text: SharedString,
        marks: crate::log_numbers::Marks,
        map: Arc<codec::Map>,
        cx: &App,
    ) -> AnyElement {
        let p = Palette::get(cx);
        let layout = self.layout.get_or_init(|| LogLayout {
            widths: self.text_widths(),
            height: self.row_height(),
            size: px(log_size()),
            family: log_font().family,
            cursor_row: self.watch.trend.cursor
                .filter(|_| self.live() && self.watch.trend.open)
                .and_then(|v| trend::source(doc, self.watch.committed.iter().sum(), v))
                .map(|(r, _)| r),
        });
        let first = start == doc.start(i);
        let stamp = self.rows.get(i).map(|r| (r.ms, r.tx));
        let delta = (i > 0 && first && layout.widths[2] > 0.)
            .then(|| {
                let cur = self.rows.get(i)?;
                let prev = self.rows.get(i - 1)?;
                Some(cur.ms.saturating_sub(prev.ms))
            })
            .flatten();
        let warning = self.analysis.colors
            && doc
                .slice(start..(start + 6).min(doc.row_range(i).end))
                .starts_with(b"[WARN]");
        let selected = layout.cursor_row == Some(i)
            || self.analysis.selected == Some(i)
            || self
                .analysis
                .hit()
                .is_some_and(|r| doc.row_at(r.start) == Some(i));
        let bookmark = self.analysis.bookmarks.contains(&i);
        let bookmark_compact = bookmark && self.analysis.width <= 850.;
        let tx_latency = (first && self.analysis.tx_latency)
            .then(|| self.row_tx_latency(i, self.analysis.tx_timeout_ms))
            .flatten();
        super::log_row::RowSpec {
            view: view.downgrade(),
            view_id: view.entity_id(),
            row_index: i,
            start,
            end,
            first,
            mode,
            widths: layout.widths,
            order: self.analysis.grids[0].order(),
            row_h: layout.height,
            meta_size: layout.size.min(px(15.)),
            dir_size: px(log_size().min(14.)),
            family: layout.family.clone(),
            pan_shift: if mode == Mode::B {
                self.analysis.pan.get()
            } else {
                0.
            },
            pan_width: self.analysis.width,
            warning,
            selected,
            range_selected,
            bookmark: bookmark && !bookmark_compact,
            bookmark_compact,
            tx_latency,
            colors: self.analysis.colors,
            stamp,
            delta,
            byte_len: doc.start(i + 1) - doc.start(i),
            palette: p,
            text,
            marks,
            map,
        }
        .into_element()
    }

    #[allow(dead_code)]
    pub(crate) fn decorate(
        &self,
        row: Div,
        doc: &Document,
        i: usize,
        mode: Mode,
        start: usize,
        range_selected: bool,
        cx: &App,
    ) -> Div {
        let p = Palette::get(cx);
        let mut time = String::new();
        let mut direction = "";
        let mut color = p.sub;

        if mode == Mode::Hex {
            // hex_row already includes the offset. A block can span RX and TX.
            return row.pl_4();
        }
        if let Some(stamp) = self.rows.get(i) {
            let tx = stamp.tx;
            if start == doc.start(i) {
                time = clock_text(stamp.ms);
                direction = if tx { "↑ TX" } else { "↓ RX" };
                color = if tx { p.tx } else { p.rx };
            }
        }
        // Resolve shared column geometry and the cursor's source once per
        // render, including when preferences or viewport width change.
        let layout = self.layout.get_or_init(|| LogLayout {
            widths: self.text_widths(),
            height: self.row_height(),
            size: px(log_size()),
            family: log_font().family,
            cursor_row: self.watch.trend.cursor
                .filter(|_| self.live() && self.watch.trend.open)
                .and_then(|v| trend::source(doc, self.watch.committed.iter().sum(), v))
                .map(|(r, _)| r),
        });
        let widths = layout.widths;
        let first = start == doc.start(i);
        let content = if mode == Mode::Flow {
            row.whitespace_normal()
                .min_h(px(layout.height))
                .flex_1()
                .min_w_0()
        } else {
            let shift = self.analysis.pan.get();
            div().flex_1().min_w_0().overflow_hidden().child(
                row.relative()
                    .left(px(-shift))
                    .w(px(self.analysis.width + shift)),
            )
        };
        let warning = self.analysis.colors
            && doc
                .slice(start..(start + 6).min(doc.row_range(i).end))
                .starts_with(b"[WARN]");
        let selected = layout.cursor_row == Some(i)
            || self.analysis.selected == Some(i)
            || self
                .analysis
                .hit()
                .is_some_and(|r| doc.row_at(r.start) == Some(i));
        let row_h = layout.height;
        let meta_size = layout.size.min(px(15.));
        let family = &layout.family;
        let pool = ui::cell_pool(row_h);
        use argus_gpui_kit::{
            cell_text::cell_text,
            plain::{PlainStyled as _, plain},
        };
        div()
            .group("log-record")
            .when(warning, |d| d.bg(p.tx.opacity(0.1)).text_color(p.tx))
            .when(selected, |d| {
                d.bg(p.log_selection()).border_l_2().border_color(p.blue)
            })
            .when(!selected && range_selected, |d| d.bg(p.log_selection()))
            .flex()
            .items_start()
            .w_full()
            .text_size(meta_size)
            .line_height(px(row_h))
            .pl(px(if selected { 14. } else { 16. }))
            .children(self.analysis.grids[0].arranged([
                (widths[0] > 0.).then(|| {
                    let mut cell = plain().w(px(widths[0])).h(px(row_h)).flex_shrink_0();
                    if first {
                        cell = cell.child(
                            cell_text((i + 1).to_string().into(), meta_size, px(10.), pool.clone())
                                .font_family(family.clone())
                                .color(p.sub)
                                .end(true),
                        );
                    }
                    cell
                }),
                (widths[1] > 0.).then(|| {
                    let mut cell = plain().w(px(widths[1])).h(px(row_h)).flex_shrink_0();
                    if !time.is_empty() {
                        cell = cell.child(
                            cell_text(time.into(), meta_size, px(0.), pool.clone())
                                .font_family(family.clone())
                                .color(if self.analysis.colors { p.rx } else { p.sub }),
                        );
                    }
                    cell
                }),
                (widths[2] > 0.).then(|| {
                    let mut cell = plain().w(px(widths[2])).h(px(row_h)).flex_shrink_0();
                    if i > 0 && first {
                        cell = cell.child(
                            cell_text(self.interval(i).into(), meta_size, px(10.), pool.clone())
                                .font_family(family.clone())
                                .color(p.sub)
                                .end(true),
                        );
                    }
                    cell
                }),
                (widths[3] > 0.).then(|| {
                    let mut cell = plain()
                        .w(px(widths[3]))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .pl(px(3.))
                        .flex_shrink_0()
                        .text_color(color);
                    if !direction.is_empty() {
                        cell = cell.child(p.direction(
                            direction.starts_with('↑'),
                            direction,
                            selected || range_selected,
                            row_h,
                        ));
                    }
                    cell
                }),
                (widths[4] > 0.).then(|| {
                    let mut cell = plain().w(px(widths[4])).h(px(row_h)).flex_shrink_0();
                    if first {
                        cell = cell.child(
                            cell_text(
                                (doc.start(i + 1) - doc.start(i)).to_string().into(),
                                meta_size,
                                px(10.),
                                pool.clone(),
                            )
                            .font_family(family.clone())
                            .color(p.sub)
                            .end(true),
                        );
                    }
                    cell
                }),
            ]))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .pl(px(16.))
                    .border_l_1()
                    .border_color(p.edge.opacity(0.6))
                    .text_size(layout.size)
                    .child(content),
            )
            .when(
                self.analysis.bookmarks.contains(&i) && self.analysis.width > 850.,
                |d| d.child(div().text_color(p.accent).pr_4().child("⚑  书签")),
            )
    }
}
impl Lab {
    pub(super) fn hex_anchor(&self, cx: &App) -> usize {
        let range = self.selection.range();
        if !range.is_empty() {
            self.analysis()
                .byte_origin
                .min(self.byte_count().saturating_sub(1))
        } else {
            probe::first_row(self, cx).unwrap_or(0) * self.hex_stride()
        }
    }
    pub(super) fn position_hex(&mut self, anchor: usize, cx: &mut Context<Self>) {
        if self.sim().live() {
            self.publish()
        } else if self.selection.range().is_empty() {
            self.seek(anchor, cx)
        } else {
            self.uniform
                .scroll_to_item_strict(anchor / self.hex_stride(), ScrollStrategy::Center);
        }
        cx.notify();
    }
    pub(crate) fn desktop_pan(&self) -> f32 {
        self.analysis().pan.get()
    }
    pub(crate) fn set_desktop_pan(&mut self, x: f32) {
        self.analysis().pan.set(x.min(self.pan_limit()))
    }
    pub(crate) fn pan_limit(&self) -> f32 {
        if self.mode != Mode::B || self.displayed() == 0 {
            return 0.;
        }
        let Some(i) = self.longest_visible() else {
            return 0.;
        };
        let width = self.doc.row_range(self.source(i)).len() as f32 * self.advance
            + self.sim().meta_width()
            + 26.;
        (width - self.analysis().width).max(0.)
    }
    pub(super) fn pan_by(&mut self, dx: f32, cx: &mut Context<Self>) {
        self.set_desktop_pan(self.desktop_pan() + dx);
        cx.notify();
    }
    pub(super) fn hold_display(&mut self, cx: &mut Context<Self>) {
        let sim = self.sim_mut();
        if sim.live() {
            sim.temporary = true;
            cx.notify();
        }
    }
    pub(super) fn release_display(&mut self, cx: &mut Context<Self>) {
        let publish = {
            let sim = self.sim_mut();
            std::mem::take(&mut sim.temporary)
                && sim.follow
                && !sim.hold
                && sim.monitor.locked.is_none()
        };
        if publish {
            self.publish();
            cx.notify();
        }
    }
    pub(super) fn pause_manual(&mut self) {
        self.cancel_log_glides();
        let sim = self.sim_mut();
        sim.follow = false;
        sim.hold = true;
    }
    /// Clears an internal display hold; never flips the user's auto-scroll switch.
    pub(crate) fn release_hold(&mut self, keep_search: bool, cx: &mut Context<Self>) {
        let searching = keep_search && (self.found.is_some() || !self.analysis().hits.is_empty());
        let sim = self.sim();
        if !should_release_hold(
            sim.hold,
            sim.monitor.locked.is_some(),
            sim.analysis.interval.is_some(),
            searching,
        ) {
            return;
        }
        self.sim_mut().hold = false;
        if self.sim().live() {
            self.publish();
        }
        cx.notify();
    }
    /// Flushes buffered data into the visible document without changing the switch.
    pub(super) fn absorb_pending(&mut self) {
        if self.sim().incoming.is_none() {
            return;
        }
        let (follow, hold, temporary) = {
            let s = self.sim();
            (s.follow, s.hold, s.temporary)
        };
        {
            let s = self.sim_mut();
            s.follow = true;
            s.hold = false;
            s.temporary = false;
        }
        self.publish();
        {
            let s = self.sim_mut();
            s.follow = follow;
            s.hold = hold;
            s.temporary = temporary;
        }
    }
    pub(super) fn resume(&mut self, cx: &mut Context<Self>) {
        self.cancel_log_glides();
        self.tail_pace.borrow_mut().reset();
        self.sim_mut().watch.trend.reset();
        self.analysis_mut().watch_marks.clear();
        self.sim_mut().watch.message.clear();
        self.clear_results();
        self.sim_mut().monitor.unlock();
        {
            let sim = self.sim_mut();
            sim.temporary = false;
            sim.hold = false;
            sim.follow = true;
        }
        self.publish();
        self.leave_interval(cx);
        cx.notify()
    }
    pub(crate) fn sim(&self) -> &Simulation {
        self.simulation.as_ref().expect("desktop source")
    }
    pub(super) fn sim_mut(&mut self) -> &mut Simulation {
        self.simulation.as_mut().expect("desktop source")
    }
    pub(super) fn simulated(window: &mut Window, cx: &mut Context<Self>, port: u8) -> Self {
        let mut log = Self::new(Mode::Flow, Arc::default(), window, cx);
        // Editing a query invalidates the previous snapshot even before Enter.
        cx.subscribe(&log.query, |l, query, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && query.read(cx).value().as_ref() != l.query_text
            {
                l.clear_results();
                cx.notify();
            }
        })
        .detach();
        let ts = window.text_system();
        if let Ok(advance) = ts.advance(ts.resolve_font(&log_font()), px(log_size()), '0') {
            log.advance = f32::from(advance.width);
        }
        log.simulation = Some(Simulation {
            watch: Default::default(),
            analysis: Default::default(),
            rows: VecDeque::new(),
            layout: Default::default(),
            decoded: Default::default(),
            recorder: None,
            incoming: None,
            connected: port >= 7,
            codec: 0,
            line_break: serial_core::LineBreak::Auto,
            controls: false,
            ansi_enabled: false,
            framed: false,
            evicted: 0,
            removed: 0,
            pending_rows: None,
            ansi: Arc::default(),
            pending_ansi: None,
            follow: true,
            hold: false,
            temporary: false,
            rx: 0,
            tx: 0,
            started: Instant::now(),
            stored: 0,
            compact: false,
            max_gap: 0, max_bytes: 0, max_number: 0,
            connected_at: (port >= 7).then(Instant::now),
            rate: [0; 2],
            monitor: Default::default(),
            paused_bytes: 0,
            published: 0,
            sample_mode: port >= 7 && std::env::args_os().any(|arg| arg == "--adc-demo"),
        });
        // Only seed the initial offline tab. Other sessions start with empty buffers.
        if port == 7 {
            if log.sim().sample_mode {
                for i in 0..32 {
                    log.record(
                        52_332_140 + i * 10,
                        false,
                        format!(
                            "[ADC] VBUS={} mV IBUS={} mA TEMP=32.5 C seq={i:03}\r\n",
                            5000 + i % 5,
                            120 + i % 7
                        )
                        .into_bytes(),
                    );
                }
            } else {
                for (i,line) in ["Hello, xSerial!", "0123456789", "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "中文串口收发测试", "The quick brown fox jumps over the lazy dog.", "Loopback test 001   0123456789 ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz", "Loopback test 002   0123456789 ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz", "Loopback test 003   0123456789 ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz", "Loopback test 004   0123456789 ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz", "Loopback test 005   0123456789 ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz", "Hello, world!"].iter().enumerate() {
                    let bytes=format!("{line}\r\n").into_bytes();
log.record(52_332_140+i as u64*105,true,bytes.clone());
log.record(52_332_142+i as u64*105,false,bytes);
                }
            }
        }
        log.publish();
        let s = log.sim_mut();
        s.monitor.restart([s.rx, s.tx], s.row_count());
        if s.connected {
            s.monitor.connected([s.rx, s.tx], s.row_count());
            s.watch.connection(true);
        }
        log
    }
    pub(super) fn set_line_break(&mut self, lb: serial_core::LineBreak, cx: &mut Context<Self>) {
        {
            let Some(sim) = self.simulation.as_mut() else {
                return;
            };
            if sim.line_break == lb {
                return;
            }
            sim.line_break = lb;
            if let Some(incoming) = sim.incoming.as_mut() {
                Arc::make_mut(incoming).set_line_break(lb);
            }
        }
        Arc::make_mut(&mut self.doc).set_line_break(lb);
        cx.notify();
    }
    pub(super) fn clear_log(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.stop_drag();
        self.clear_results();
        self.selection = Default::default();
        let mut doc = Document::default();
        if let Some(sim) = &self.simulation {
            doc.set_line_break(sim.line_break);
        }
        self.doc = Arc::new(doc);
        self.wrap = Default::default();
        self.cancel_log_glides();
        self.tail_pace.borrow_mut().reset();
        self.flow.reset(0);
        self.uniform = scroll::new_isolated_uniform();
        let s = self.sim_mut();
        if s.connected {
            s.monitor.sample([s.rx, s.tx], s.row_count());
        }
        s.monitor.clear_rows(s.row_count());
        s.watch.clear();
        s.analysis.watch_marks.clear();
        s.max_gap = 0;
        s.max_bytes = 0;
        s.max_number = 0;
        s.rows.clear();
        s.decoded.get_mut().clear();
        s.incoming = None;
        s.stored = 0;
        s.published = 0;
        s.paused_bytes = 0;
        s.evicted = 0;
        s.removed = 0;
        s.pending_rows = None;
        s.ansi = Arc::default();
        s.pending_ansi = None;
        s.analysis.reset_rows();
        self.status = "已清空日志 · 统计保留".into();
        cx.notify()
    }
    pub(super) fn record(&mut self, ms: u64, tx: bool, bytes: Vec<u8>) -> bool {
        self.record_part(ms, tx, bytes, tx)
    }
    pub(super) fn record_part(&mut self, ms: u64, tx: bool, bytes: Vec<u8>, complete: bool) -> bool {
        let s = self.simulation.as_mut().unwrap();
        if !s.connected || bytes.is_empty() {
            return false;
        }
        let n = bytes.len();
        let frame = !tx && s.framed;
        let live = s.live();
        s.watch.commit(ms, tx, &bytes, complete);
        let line_break = if live {
            self.doc.line_break()
        } else {
            s.incoming
                .as_ref()
                .map_or_else(|| self.doc.line_break(), |d| d.line_break())
        };
        let added = if frame {
            1
        } else {
            serial_core::record_row_count(&bytes, line_break)
        };
        if let Some(rec) = &mut s.recorder {
            rec.write(ms, tx, &bytes);
        }
        s.stored += n;
        if tx {
            s.tx += n
        } else {
            s.rx += n
        }
        let next = if live {
            &mut self.doc
        } else {
            s.paused_bytes += n;
            s.incoming.get_or_insert_with(|| self.doc.clone())
        };
        let index = if live && s.pending_ansi.is_none() {
            &mut s.ansi
        } else {
            s.pending_ansi.get_or_insert_with(|| s.ansi.clone())
        };
        let limit = ROWS;
        #[cfg(feature = "motion-bench")]
        let limit = motion_bench::row_limit(limit);
        if s.stored > LIMIT || next.lines() + added > limit {
            // Free a quarter of the constrained resource per rollover.
            let by_size = if s.stored > LIMIT {
                next.row_at(s.stored - LIMIT * 3 / 4 - 1)
                    .map_or(next.lines(), |i| i + 1)
            } else {
                0
            };
            let by_rows = if next.lines() + added > limit {
                next.lines() + added - limit * 3 / 4
            } else {
                0
            };
            let cut = by_size.max(by_rows);
            let dropped = Arc::make_mut(next).discard_rows(cut);
            let rows = if live {
                &mut s.rows
            } else {
                s.pending_rows.get_or_insert_with(|| s.rows.clone())
            };
            rows.drain(..cut);
            s.monitor.discard(cut);
            s.removed += cut;
            s.evicted += dropped;
            Arc::make_mut(index).discard(dropped);
            s.stored -= dropped;
            s.paused_bytes = s.paused_bytes.min(s.stored);
        }
        // Keep the sparse index independent of display mode. This preserves split
        // escapes and reconnect boundaries when toggling colours on existing rows.
        if index.needs_feed(tx, &bytes) {
            Arc::make_mut(index).feed(next.byte_len(), tx, &bytes);
        }
        if frame {
            Arc::make_mut(next).append_frame(&bytes)
        } else {
            Arc::make_mut(next).append_record(&bytes);
        }
        s.pending_rows
            .as_mut()
            .unwrap_or(&mut s.rows)
            .resize(next.lines(), Stamp { ms, tx });
        s.monitor.appended(next.lines(), tx);
        true
    }
    pub(super) fn publish(&mut self) {
        let s = self.simulation.as_mut().unwrap();
        // Submit the tail once per incoming batch, even while display is paused.
        if let Some(rec) = &mut s.recorder {
            rec.submit();
        }
        if !s.live() {
            return;
        }
        let had_incoming = s.incoming.is_some();
        let had_eviction = s.removed != 0;
        if let Some(next) = s.incoming.take() {
            self.doc = next;
        }
        if let Some(index) = s.pending_ansi.take() {
            s.ansi = index;
        }
        if let Some(rows) = s.pending_rows.take() {
            s.rows = rows;
        }
        if s.removed != 0 {
            s.watch.visible_start = s.watch.committed.iter().sum::<u64>().saturating_sub(self.doc.byte_len() as u64);
            let cut = std::mem::take(&mut s.removed);
            s.published = s.published.saturating_sub(cut);
            s.analysis.roll(cut, &self.doc);
            self.generation += 1;
            self.stop_drag();
            self.clear_results();
            self.selection = Default::default();
            self.wrap = Default::default();
            let existing = if self.filtered() {
                self.displayed()
            } else {
                self.sim().published
            };
            self.cancel_log_glides();
            self.tail_pace.borrow_mut().reset();
            self.flow.reset(existing);
            self.uniform = scroll::new_isolated_uniform();
        }
        let s = self.simulation.as_mut().unwrap();
        let first = if s.analysis.mapped() {
            s.analysis.index.len()
        } else {
            s.published
        };
        let index = (s.ansi_active() && !s.ansi.empty()).then_some(s.ansi.as_ref());
        for i in s.published..self.doc.lines() {
            s.max_number = s.max_number.max(i+1);
            s.max_bytes = s.max_bytes.max(self.doc.start(i+1)-self.doc.start(i));
            if i > 0 {
                s.max_gap = s.max_gap.max(s.rows[i].ms.saturating_sub(s.rows[i-1].ms));
            }
            s.analysis.extend(&self.doc, i, s.rows[i].tx, index);
            if s.sample_mode
                && !s.rows[i].tx
                && let Some(sample) = super::analysis::Sample::parse(i, &self.doc.row(i))
            {
                s.analysis.samples.push(sample)
            }
        }
        if s.analysis.linked {
            s.analysis.table.scroll_to_bottom()
        }
        let count = if s.analysis.mapped() {
            s.analysis.index.len()
        } else {
            self.doc.lines()
        };
        s.published = self.doc.lines();
        s.paused_bytes = 0;
        let added = count.saturating_sub(first);
        if added == 0 && !had_eviction && !had_incoming {
            // Continuation bytes on the existing tail row: preserve any running tail glide.
            if self.mode == Mode::Flow {
                if !self.flow_glide.borrow().active() {
                    self.flow.scroll_to_end();
                }
            } else if self.mode == Mode::B {
                let gliding = self.tail_pace.borrow().uniform_pending
                    || self.uniform.0.borrow().base_handle.gliding();
                if !gliding {
                    self.uniform.scroll_to_bottom();
                }
            } else {
                self.uniform.scroll_to_bottom();
            }
            return;
        }
        let smooth_tail = ui::settings::motion_enabled()
            && !had_eviction
            && !had_incoming
            && self
                .tail_pace
                .borrow_mut()
                .should_smooth(added, 0, Instant::now());
        if self.mode == Mode::Flow {
            let vh = f32::from(self.flow.viewport_bounds().size.height);
            let full = vh > 1.0 && count as f32 * self.line_px() > vh + 1.0;
            if smooth_tail && full && added > 0 {
                let prev_top = self.flow.logical_scroll_top();
                self.flow.scroll_to(prev_top);
                let ix = if self.filtered() {
                    first
                } else {
                    self.wrap.item(first)
                };
                self.flow.splice(ix..ix, added);
                self.flow_glide
                    .borrow_mut()
                    .add_tail_delta(added as f32 * self.line_px(), Instant::now());
            } else {
                self.flow_glide.borrow_mut().cancel();
                if first < count {
                    let ix = if self.filtered() {
                        first
                    } else {
                        self.wrap.item(first)
                    };
                    self.flow.splice(ix..ix, added);
                }
                self.flow.scroll_to_end();
            }
        } else if self.mode == Mode::B {
            let base_h = f32::from(self.uniform.0.borrow().base_handle.bounds().size.height);
            let full = base_h > 1.0 && count as f32 * self.line_px() > base_h + 1.0;
            if smooth_tail && full && added > 0 {
                self.tail_pace.borrow_mut().uniform_pending = true;
            } else {
                self.tail_pace.borrow_mut().uniform_pending = false;
                self.uniform.scroll_to_bottom();
            }
        } else {
            self.tail_pace.borrow_mut().uniform_pending = false;
            self.uniform.scroll_to_bottom();
        }
    }
    pub(super) fn simulate_second(&mut self, foreground: bool, cx: &mut Context<Self>) {
        let s = self.sim_mut();
        if !s.connected {
            return;
        }
        s.rate = s.monitor.sample([s.rx, s.tx], s.row_count());
        if foreground {
            cx.notify();
        }
    }
}
impl Simulation {
    pub(super) fn metadata(&self, range: std::ops::Range<usize>, latest: bool) -> Vec<(u64, bool)> {
        let rows = if latest {
            self.pending_rows.as_ref().unwrap_or(&self.rows)
        } else {
            &self.rows
        };
        rows.range(range).map(|r| (r.ms, r.tx)).collect()
    }
    pub(super) fn waiting_rows(&self) -> usize {
        self.row_count()
            .saturating_sub(self.published.saturating_sub(self.removed))
    }
    pub(super) fn row_count(&self) -> usize {
        self.pending_rows.as_ref().unwrap_or(&self.rows).len()
    }
    pub(super) fn directions(&self, range: std::ops::Range<usize>) -> Vec<bool> {
        self.rows.range(range).map(|r| r.tx).collect()
    }
    pub(super) fn matches_bucket(&self, doc: &Document, i: usize, tx: bool) -> bool {
        let rows = self.pending_rows.as_ref().unwrap_or(&self.rows);
        rows[i].tx == tx
            && if i + self.removed < self.published {
                self.analysis.visible(i + self.removed).is_some()
            } else {
                let index = self.pending_ansi.as_ref().unwrap_or(&self.ansi);
                let index = (self.ansi_active() && !index.empty()).then_some(index.as_ref());
                self.analysis.accepts_pending(doc, i, tx, self.removed, index)
            }
    }
    pub(super) fn tx_at(&self, i: usize) -> bool {
        self.rows[i].tx
    }
    pub(super) fn latest_tx(&self, i: usize) -> bool {
        self.pending_rows.as_ref().unwrap_or(&self.rows)[i].tx
    }
    pub(super) fn latest_time(&self) -> String {
        self.pending_rows
            .as_ref()
            .unwrap_or(&self.rows)
            .back()
            .map(|r| clock_text(r.ms))
            .unwrap_or_default()
    }
    pub(super) fn time(&self, i: usize) -> String {
        clock_text(self.rows[i].ms)
    }
    pub(crate) fn delta(&self) -> bool {
        self.analysis.delta && self.analysis.width >= 1040.
    }
    pub(crate) fn show_bytes(&self) -> bool {
        self.analysis.columns[3]
    }
}
impl Lab {
    pub(crate) fn hex_fragment(&self, v: &Entity<Lab>, start: usize, end: usize, cx: &App) -> Div {
        let a = self.analysis();
        let p = Palette::get(cx);
        let (_, w, ascii) = self.hex_geometry();
        let selected = !self.selection.range().is_empty() && (start..end).contains(&a.byte_origin);
        let mut line = div()
            .group("log-record")
            .flex()
            .h(px(self.sim().row_height()))
            .when(
                selected,
                |d| d.bg(p.log_selection()).border_l_2().border_color(p.blue),
            )
            .items_center()
            .pl(px(
                if selected {
                    14.
                } else {
                    16.
                },
            ))
            .whitespace_nowrap()
            .text_size(px(if w < 26. { 12. } else { log_size().min(15.) }));
        let widths = self.hex_widths();
        let mut cells = [None, None, None, None, None];
        if widths[0] + widths[1] > 0. {
            // A block may include both directions. Time is for its first byte.
            let first = self.doc.row_at(start).unwrap_or(0);
            let last = self.doc.row_at(end.saturating_sub(1)).unwrap_or(first);
            let sim_rows = &self.sim().rows;
            let (direction, ink) = if sim_rows.range(first..=last).all(|s| s.tx) {
                ("↑ TX", p.tx)
            } else if sim_rows.range(first..=last).all(|s| !s.tx) {
                ("↓ RX", p.rx)
            } else {
                ("混合", p.sub)
            };
            cells[0] = (widths[0] > 0.).then(|| {
                div()
                    .w(px(widths[0]))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .text_color(p.sub)
                    .child(clock_text(sim_rows[first].ms))
            });
            cells[1] = (widths[1] > 0.).then(|| {
                div()
                    .w(px(widths[1]))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .text_color(ink)
                    .child(if direction.ends_with("RX") || direction.ends_with("TX") {
                        p.direction(direction.ends_with("TX"), direction, selected, self.sim().row_height())
                    } else { div().child(direction) })
            });
        }
        cells[2] = (widths[2] > 0.).then(|| {
            div()
                .w(px(widths[2]))
                .flex_shrink_0()
                .overflow_hidden()
                .text_color(p.sub)
                .when(
                    !self.selection.range().is_empty() && (start..end).contains(&a.byte_origin),
                    |d| d.font_weight(FontWeight::BOLD).text_color(p.blue),
                )
                .child(format!("{start:08X}"))
        });
        line = line.children(a.grids[1].arranged(cells));
        let mut chars = div().flex().pl(px(10.)).text_color(p.sub);
        let raw = self.doc.slice(start..end);
        // Reuse glyph labels across rows. Selection, hit testing and tooltips
        // still use the absolute position of the byte in this document.
        static LABELS: std::sync::LazyLock<[(SharedString, SharedString); 256]> =
            std::sync::LazyLock::new(|| std::array::from_fn(|i| {
                let byte = i as u8;
                let ascii = if byte.is_ascii_graphic() {
                    SharedString::from((byte as char).to_string())
                } else {
                    SharedString::from("·")
                };
                (SharedString::from(format!("{byte:02X}")), ascii)
            }));
        let selection = self.selection.range();
        let size = log_size();
        let row_height = self.sim().row_height();
        for i in 0..self.hex_stride() {
            if i != 0 && i % 8 == 0 {
                line = line.child(div().w(px(12.)))
            }
            let pos = start + i;
            let Some(&byte) = raw.get(i) else {
                line = line.child(div().w(px(w)));
                continue;
            };
            let hit = !a.hits.is_empty() && a.matching(pos, pos + 1).next().is_some();
            let selected = selection.contains(&pos);
            let cell = |width: f32, label: SharedString| {
                let weak = v.downgrade();
                let drag = weak.clone();
                ui::tips::target(div(),ui::tips::id((v.entity_id(),pos,byte)),move |_| {
                    let ascii=if byte.is_ascii_graphic(){byte as char}else{'·'};
                    Some(format!("+0x{pos:X} · 0x{byte:02X} · {byte} · {byte:08b} · {ascii}"))
                })
                    .w(px(width))
                    .text_size(px(if width == w {
                        size.min(((width - 4.) / 1.25).max(11.))
                    } else {
                        size.min(15.)
                    }))
                    .h(px(row_height))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_text()
                    .child(
                        div()
                            .rounded_sm()
                            .px(px(2.))
                            .child(label)
                            .when(hit, |d| d.bg(p.search_match).text_color(p.ink))
                            .when(selected, |d| {
                                d.bg(p.search_current).text_color(p.search_ink)
                            }),
                    )
                    .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                        let _ = weak.update(cx, |l, cx| {
                            if pos >= l.doc.byte_len() {
                                return;
                            }
                            l.focus.focus(w, cx);
                            if !e.modifiers.shift {
                                l.analysis_mut().byte_origin = pos
                            }
                            l.select_byte(pos);
                            l.selection.dragging = true;
                            cx.notify()
                        });
                        cx.stop_propagation();
                    })
                    .on_mouse_move(move |e, _, cx| {
                        if e.pressed_button == Some(MouseButton::Left) {
                            let mut handled = false;
                            let _ = drag.update(cx, |l, cx| {
                                if l.selection.dragging && pos < l.doc.byte_len() {
                                    handled = true;
                                    l.select_byte(pos);
                                    l.drag_edge(e.position.y, cx);
                                    cx.notify()
                                }
                            });
                            if handled {
                                cx.stop_propagation();
                            }
                        }
                    })
            };
            let labels = &LABELS[byte as usize];
            line = line.child(cell(w, labels.0.clone()));
            if ascii {
                chars = chars.child(cell(11., labels.1.clone()));
            }
        }
        line.child(chars)
    }
    fn select_byte(&mut self, pos: usize) {
        let a = self.analysis().byte_origin;
        self.selection.origin = a.min(pos);
        self.selection.end = a.max(pos) + 1;
    }
    pub(super) fn hex_widths(&self) -> [f32; 5] {
        let a = self.analysis();
        let wide = a.width >= 880.;
        ui::Grid::Hex.widths(
            a.grids[1],
            a.width - self.hex_stride() as f32 * 19. - 60.,
            [wide, wide, true, false, false],
        )
    }
    pub(crate) fn hex_stride(&self) -> usize {
        let Some(s) = &self.simulation else {
            return 16;
        };
        match s.analysis.hex_columns {
            32 if s.analysis.width >= 1400. => 32,
            8 => 8,
            _ => 16,
        }
    }
    pub(crate) fn hex_geometry(&self) -> (f32, f32, bool) {
        let width = self.analysis().width;
        let n = self.hex_stride() as f32;
        let start = 16. + self.hex_widths().iter().sum::<f32>();
        let ascii =
            (width >= 720. || n == 8.) && width - start >= n * 29. + (n / 8. - 1.) * 12. + 26.;
        (
            start,
            ((width - start - (n / 8. - 1.) * 12. - if ascii { n * 11. + 26. } else { 8. }) / n)
                .clamp(18., 52.),
            ascii,
        )
    }
    pub(crate) fn desktop_marks(
        &self,
        start: usize,
        text: &str,
        map: &super::codec::Map,
        runs: ansi::Runs,
        cx: &App,
    ) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
        let a = self.analysis();
        if runs.is_empty() && a.hits.is_empty() && (!a.colors || self.mode == Mode::Hex) {
            return Vec::new();
        }
        let p = Palette::get(cx);
        let mut marks = Vec::new();
        for hit in a.matching(start, start + map.raw(text.len())) {
            let lo = map.shown(hit.start.saturating_sub(start));
            let hi = map.shown(hit.end - start).min(text.len());
            if lo >= hi || !text.is_char_boundary(lo) || !text.is_char_boundary(hi) {
                continue;
            }
            let on = Some(hit) == a.hits.get(a.current);
            marks.push((
                lo..hi,
                HighlightStyle {
                    color: Some(if on { p.search_ink } else { p.ink }),
                    background_color: Some(if on { p.search_current } else { p.search_match }),
                    ..Default::default()
                },
            ));
        }
        if (a.colors || !runs.is_empty()) && self.mode != Mode::Hex {
            let custom = if a.colors { a.custom.as_slice() } else { &[] };
            syntax::paint(text, p, custom, runs, a.colors, &mut marks);
        } else {
            marks.sort_by_key(|m| m.0.start);
        }
        marks
    }
}

pub(crate) fn scroll_reaches_bottom(
    dy: f32,
    offset_y: f32,
    max_offset_y: f32,
    tolerance: f32,
) -> bool {
    dy < 0. && (max_offset_y <= 0. || (-offset_y - dy) >= max_offset_y - tolerance)
}

fn should_release_hold(hold: bool, locked: bool, interval: bool, searching: bool) -> bool {
    hold && !locked && !interval && !searching
}

#[cfg(test)]
mod pause_tests {
    use super::{scroll_reaches_bottom, should_release_hold};

    #[test]
    fn internal_hold_releases_only_when_no_view_constraint_remains() {
        assert!(should_release_hold(true, false, false, false));
        // No hold needs no release.
        assert!(!should_release_hold(false, false, false, false));
    }

    #[test]
    fn lock_interval_or_search_keeps_the_hold() {
        assert!(!should_release_hold(true, true, false, false));
        assert!(!should_release_hold(true, false, true, false));
        assert!(!should_release_hold(true, false, false, true));
    }

    #[test]
    fn downward_scroll_at_bottom_resumes_while_upward_does_not() {
        // Scrolling up never triggers bottom resume.
        assert!(!scroll_reaches_bottom(40., -500., 500., 30.));
        // Scrolling down mid-list does not resume yet.
        assert!(!scroll_reaches_bottom(-40., -200., 500., 30.));
        // Scrolling down reaching bottom resumes.
        assert!(scroll_reaches_bottom(-40., -440., 500., 30.));
        // Short list with no overflow resumes on downward wheel.
        assert!(scroll_reaches_bottom(-20., 0., 0., 30.));
    }

    #[test]
    fn clock_text_matches_fmt_reference() {
        for ms in [
            0u64,
            1,
            999,
            1_000,
            59_999,
            60_000,
            3_599_999,
            3_600_000,
            86_399_999,
            86_400_000,
            123_456_789,
            u64::MAX,
        ] {
            let expected = format!(
                "{:02}:{:02}:{:02}.{:03}",
                ms / 3_600_000 % 24,
                ms / 60_000 % 60,
                ms / 1_000 % 60,
                ms % 1_000
            );
            assert_eq!(super::clock_text(ms), expected, "ms={ms}");
        }
    }

    #[test]
    fn tx_latency_pairs_first_rx_and_marks_timeouts_in_o1() {
        use super::{Stamp, TxLatency, compute_tx_latency};
        let mut rows = std::collections::VecDeque::new();
        for (ms, tx) in [
            (1000, true),
            (1014, false),
            (1030, false),
            (2000, true),
            (2100, true),
            (2900, false),
            (1_700_000_000_000, true),
        ] {
            rows.push_back(Stamp { ms, tx });
        }
        assert_eq!(compute_tx_latency(&rows, 0, 500, None), None);
        assert_eq!(compute_tx_latency(&rows, 1, 500, None), Some(TxLatency::ReplyMs(14)));
        assert_eq!(compute_tx_latency(&rows, 2, 500, None), None);
        assert_eq!(compute_tx_latency(&rows, 3, 500, None), Some(TxLatency::NoReply));
        // TX followed by a late RX (800 ms > 500 ms): TX is NOT marked NoReply; RX shows LateReplyMs.
        assert_eq!(compute_tx_latency(&rows, 4, 500, None), None);
        assert_eq!(compute_tx_latency(&rows, 5, 500, None), Some(TxLatency::LateReplyMs(800)));
        // Trailing unanswered live TX marks NoReply once now_ms exceeds timeout_ms.
        assert_eq!(compute_tx_latency(&rows, 6, 500, Some(1_700_000_000_200)), None);
        assert_eq!(
            compute_tx_latency(&rows, 6, 500, Some(1_700_000_000_800)),
            Some(TxLatency::NoReply)
        );
    }
}
