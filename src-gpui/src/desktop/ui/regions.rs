//! Adapted from Reasonix-Desktop frontend/regions.rs. Each region reads the
//! active session on render. Only layout arguments survive between draws.
use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Part {
    Title,
    Toolbar,
    Rail,
    Rates,
    RateRx,
    RateTx,
    Page,
    LogHeader,
    Details,
    Composer,
    Trend,
    Channels,
    Offline,
    Playback,
    Scope,
    DockedScope,
    Status,
}
#[derive(PartialEq)]
struct TriceToolbar {
    session: EntityId,
    interrupted: bool,
    failed: bool,
    choosing: bool,
    unknown: bool,
    waiting: bool,
    invalid: bool,
    frozen: bool,
    follow: bool,
    empty: bool,
    protected: bool,
    confirming: bool,
    recording: bool,
    sending: bool,
}

impl TriceToolbar {
    fn read(tab: &Tab) -> Self {
        let t = &tab.trice;
        Self {
            session: tab.log.entity_id(),
            interrupted: t.changed || t.lost || !t.stopped.is_empty(),
            failed: t.failed,
            choosing: t.needs_choice,
            unknown: t.unknown != 0,
            waiting: t.replacing() || t.decoded.is_none() || t.count == t.builds,
            invalid: t.raw != 0,
            frozen: t.frozen,
            follow: t.follow,
            empty: t.bytes == 0,
            protected: t.protected_bytes() != 0,
            confirming: t.confirm,
            recording: t.recording(),
            sending: tab.serial.pending.is_some(),
        }
    }
}

#[derive(PartialEq)]
struct WaveData {
    session: EntityId,
    tracks: Vec<(u16, u64, usize, usize)>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct LogSnap {
    session: EntityId,
    split: bool,
    hex: bool,
    trend_open: bool,
    trend_focus: bool,
    has_bytes: bool,
    empty: bool,
    live: bool,
    follow: bool,
    paused_bytes: usize,
    interval: bool,
    has_pan: bool,
    displayed: usize,
    lines: usize,
    hits: usize,
    current: usize,
    searching: bool,
    selected: Option<usize>,
    pan_bits: u32,
    bookmarks: usize,
    tx_latency: bool,
    tx_timeout_ms: u64,
    views_len: usize,
    active_view: usize,
    columns: [bool; 4],
    delta: bool,
    linked: bool,
    fields: [bool; 4],
    table_selected: Option<usize>,
    case: bool,
    regex: bool,
    controls: bool,
    codec: u8,
}
impl LogSnap {
    fn read(tab: &Tab, cx: &App) -> Self {
        let log = tab.log.read(cx);
        let sim = log.sim();
        let a = log.analysis();
        let hex = log.mode == Mode::Hex;
        let has_bytes = log.doc.byte_len() != 0;
        let displayed = log.displayed();
        let empty = if hex { !has_bytes } else { displayed == 0 };
        Self {
            session: tab.log.entity_id(),
            split: a.split,
            hex,
            trend_open: sim.watch.trend.open,
            trend_focus: sim.watch.trend.focus,
            has_bytes,
            empty,
            live: sim.live(),
            follow: sim.follow,
            paused_bytes: sim.paused_bytes,
            interval: a.interval.is_some(),
            has_pan: log.pan_limit() > 0.,
            displayed,
            lines: log.doc.lines(),
            hits: a.hits.len(),
            current: a.current,
            searching: a.progress.is_some(),
            selected: a.selected,
            pan_bits: a.pan.get().to_bits(),
            bookmarks: a.bookmarks.len(),
            tx_latency: a.tx_latency,
            tx_timeout_ms: a.tx_timeout_ms,
            views_len: a.views.len(),
            active_view: a.active,
            columns: a.columns,
            delta: a.delta,
            linked: a.linked,
            fields: a.fields,
            table_selected: a.table_selected,
            case: a.case,
            regex: a.regex,
            controls: sim.controls,
            codec: sim.codec,
        }
    }
}
type Draw = Box<dyn Fn(&mut Console, &mut Window, &mut Context<Console>) -> AnyElement>;
struct Region {
    desktop: WeakEntity<Console>,
    draw: RefCell<Draw>,
    mounted: std::cell::Cell<bool>,
}

impl Render for Region {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.desktop
            .update(cx, |desktop, cx| (self.draw.get_mut())(desktop, window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Regions {
    views: HashMap<Part, Entity<Region>>,
    pub(super) island: Option<WeakEntity<prism::feedback::Chip>>,
    rate_queued: bool,
    toolbar: Option<TriceToolbar>,
    wave: Option<WaveData>,
    log_snap: Option<LogSnap>,
    page_pan: Option<(EntityId, bool)>,
    pub(super) rate_time: Option<Instant>,
    pub(super) rate_sample: Option<Instant>,
    pub(super) rate_hover: bool,
    pub(super) strips: [rail_rates::RateStrip; 2],
}

impl Regions {
    pub(in crate::desktop) fn connection(&self, active: bool, cx: &mut Context<Console>) {
        use Part::*;
        // Physical ports skip periodic Rail updates. Invalidate on the edge itself.
        if active {
            // Page owns the empty-state label. A silent peer may never send a
            // first batch to invalidate it after connect or disconnect.
            self.refresh(&[Title, Rail, Rates, Toolbar, Page, Composer, Status, Details], cx);
        } else {
            self.refresh(&[Title], cx);
        }
    }

    pub(in crate::desktop) fn waveforms(&self, cx: &mut Context<Console>) {
        // A channel edit must invalidate both cached siblings even without incoming samples.
        self.refresh(&[Part::Trend,Part::Details],cx);
    }
    pub(super) fn scope_layout(&self,cx:&mut Context<Console>){
        // A docked plot belongs to its live/offline page; focus uses a standalone region.
        self.refresh(&[Part::Scope, Part::Channels, Part::Page, Part::Offline],cx);
    }
    pub(super) fn begin(&self, cx: &App) {
        for v in self.views.values() {
            v.read(cx).mounted.set(false);
        }
    }
    // Rates is nested inside Rail, LogHeader inside Page. A cached parent
    // replay skips mounting nested regions, so check the outer owner.
    fn visible(&self, part: Part, cx: &App) -> bool {
        let owner = match part {
            Part::Playback => Part::Offline,
            Part::Rates => Part::Rail,
            Part::LogHeader => Part::Page,
            _ => part,
        };
        self.views.get(&owner).is_some_and(|v| v.read(cx).mounted.get())
    }
    pub(super) fn sync_log(&mut self, tab: &Tab, cx: &App) {
        self.log_snap = Some(LogSnap::read(tab, cx));
    }
    pub(in crate::desktop) fn log_changed(
        &mut self,
        pane: Option<Pane>,
        tab: &Tab,
        cx: &mut Context<Console>,
    ) {
        use Part::*;
        let next = LogSnap::read(tab, cx);
        let Some(prev) = self.log_snap else {
            self.log_snap = Some(next);
            cx.notify();
            return;
        };
        self.log_snap = Some(next);
        if self.views.is_empty()
            || prev.session != next.session
            || prev.split != next.split
            || prev.hex != next.hex
            || prev.trend_open != next.trend_open
            || prev.trend_focus != next.trend_focus
            || prev.has_bytes != next.has_bytes
        {
            cx.notify();
            return;
        }
        let page_chrome = prev.empty != next.empty
            || prev.live != next.live
            || (prev.paused_bytes > 0) != (next.paused_bytes > 0)
            || (!next.live && prev.paused_bytes != next.paused_bytes)
            || prev.interval != next.interval
            || prev.has_pan != next.has_pan
            || prev.hits != next.hits
            || prev.current != next.current
            || prev.searching != next.searching
            || prev.views_len != next.views_len
            || prev.active_view != next.active_view
            || prev.linked != next.linked
            || prev.fields != next.fields
            || prev.table_selected != next.table_selected
            || prev.case != next.case
            || prev.regex != next.regex
            || (next.split && prev.selected != next.selected)
            || next.hex;
        let header_changed = prev.displayed != next.displayed
            || prev.lines != next.lines
            || prev.pan_bits != next.pan_bits
            || prev.has_pan != next.has_pan
            || prev.bookmarks != next.bookmarks
            || prev.tx_latency != next.tx_latency
            || prev.tx_timeout_ms != next.tx_timeout_ms
            || prev.columns != next.columns
            || prev.delta != next.delta;
        let toolbar_changed = prev.follow != next.follow
            || prev.live != next.live
            || (prev.paused_bytes > 0) != (next.paused_bytes > 0)
            || (!next.live && prev.paused_bytes != next.paused_bytes)
            || prev.columns != next.columns
            || prev.delta != next.delta
            || prev.controls != next.controls
            || prev.codec != next.codec;
        let rail_changed = tab.serial.kind != ports::Kind::Physical
            && (prev.paused_bytes != next.paused_bytes || prev.lines != next.lines);
        self.refresh(&[Status], cx);
        if page_chrome {
            self.refresh(&[Page], cx);
        } else if header_changed {
            self.refresh(&[LogHeader], cx);
        }
        if toolbar_changed {
            self.refresh(&[Toolbar], cx);
        }
        if rail_changed {
            self.refresh(&[Rail], cx);
        }
        if next.trend_open {
            self.refresh(&[Trend], cx);
        }
        if matches!(
            pane,
            Some(Pane::Stats | Pane::Filter | Pane::Export | Pane::Tools)
        ) {
            self.refresh(&[Details], cx);
        }
    }
    pub(in crate::desktop) fn rate_status(&self, cx: &mut Context<Console>) {
        self.refresh(&[Part::Status], cx);
    }
    pub(super) fn rates(&self, cx: &mut Context<Console>) {
        self.refresh(&[Part::Rates], cx);
    }
    pub(in crate::desktop) fn status(&self, cx: &mut Context<Console>) {
        self.refresh(&[Part::Status, Part::Details, Part::Rates], cx);
    }
    pub(in crate::desktop) fn progress(
        &self,
        timer: bool,
        searching: bool,
        cx: &mut Context<Console>,
    ) {
        if timer {
            self.refresh(&[Part::Composer], cx);
        }
        if searching {
            self.refresh(&[Part::Page, Part::Status], cx);
        }
    }
    // Equivalent of Reasonix notify_snapshot. Never defer data or decoder work.
    pub(in crate::desktop) fn sample(
        &mut self,
        pane: Option<Pane>,
        tab: &Tab,
        log: Option<EntityId>,
        snapshot: bool,
        window: &Window,
        cx: &mut Context<Console>,
    ) {
        use Part::*;
        if self.views.is_empty() {
            cx.notify();
            return;
        }
        // This path only handles incoming data. User actions and layout
        // changes still invalidate the parent and all its cached children.
        let decoded = tab.trice.enabled && !tab.term.active && tab.log.read(cx).mode != Mode::Hex;
        let next = (decoded && !tab.opts.confirm_close).then(|| TriceToolbar::read(tab));
        let toolbar_changed = next != self.toolbar || (tab.trice.enabled && next.is_none());
        self.toolbar = next;
        let wave_changed = if log.is_some() {
            let next = tab.trice.scope.as_ref().map(|q| WaveData {
                session: tab.log.entity_id(),
                tracks: q.tracks().map(|t| (t.id, t.revision, t.points.identity(), t.errors)).collect(),
            });
            let changed = self.wave != next;
            self.wave = next;
            changed
        } else {
            false
        };
        // Reasonix frontend/regions.rs redraw_region_alone. An isolated
        // redraw replays cached children unless they too are marked dirty.
        let redraw = |kind| {
            if let Some(view) = self.views.get(&kind)
                && view.read(cx).mounted.get()
            {
                window.request_isolated_view_redraw(view.entity_id());
            }
        };
        // Numeric plots are invalidated by the completed snapshot, not by
        // incoming bytes that have yet to pass through the extractor.
        if snapshot {
            redraw(Trend);
        }
        if let Some(log) = log {
            if self.visible(Page, cx) {
                let split = tab.log.read(cx).analysis().split;
                let has_pan = tab.log.read(cx).pan_limit() > 0.;
                let pan_changed = self.page_pan != Some((log, has_pan));
                if pan_changed {
                    self.page_pan = Some((log, has_pan));
                }
                if decoded || tab.term.active || split || pan_changed {
                    redraw(Page);
                }
                window.request_isolated_view_redraw(log);
            }
            if wave_changed {
                redraw(Channels);
                redraw(Scope);
                // The parent may have been replayed since the last mount.
                if self.visible(Page, cx) && let Some(view) = self.views.get(&DockedScope) {
                    window.request_isolated_view_redraw(view.entity_id());
                }
            }
        }
        if matches!(
            pane,
            Some(Pane::Stats | Pane::Trice | Pane::Filter | Pane::Export)
        ) || (snapshot && pane == Some(Pane::Tools)) {
            redraw(Details)
        }
        if toolbar_changed {
            redraw(Toolbar)
        }
    }
    pub(in crate::desktop) fn automation_changed(&self, active: bool, cx: &mut Context<Console>) {
        // A timeout need not produce another RX/TX batch to refresh the cached controls.
        use Part::*;
        if active {
            self.refresh(&[Title, Toolbar, Composer, Details, Status], cx);
        } else {
            self.refresh(&[Title], cx);
        }
    }
    pub(in crate::desktop) fn clear_state_changed(&self, cx: &mut Context<Console>) {
        self.refresh(&[Part::Composer], cx);
    }
    pub(in crate::desktop) fn recording_ended(&self, cx: &mut Context<Console>) {
        // The recording tick stops before the cached Stop button can repaint.
        self.refresh(&[Part::Toolbar], cx);
    }
    // Only the existing one-second tick refreshes a silent recorder's panel.
    pub(in crate::desktop) fn recording_tick(&self, trice: bool, cx: &mut Context<Console>) {
        self.counters(false, cx);
        if trice && self.island.is_some() {
            self.refresh(&[Part::Details], cx);
        }
    }
    pub(in crate::desktop) fn counters(&self, virtual_port: bool, cx: &mut Context<Console>) {
        use Part::*;
        self.refresh(&[Status, Toolbar], cx);
        if virtual_port {
            self.refresh(&[Rail], cx);
        }
    }
    pub(in crate::desktop) fn counters_isolated(
        &self,
        tab: &Tab,
        virtual_port: bool,
        window: &Window,
        cx: &App,
    ) {
        use Part::*;
        let draw = |part| {
            if let Some(view) = self.views.get(&part)
                && self.visible(part, cx)
            {
                window.request_isolated_view_redraw(view.entity_id());
            }
        };
        draw(Status);
        draw(Toolbar);
        let decoded = tab.trice.enabled && !tab.term.active && tab.log.read(cx).mode != Mode::Hex;
        if !tab.term.active && !decoded {
            draw(LogHeader);
        }
        if virtual_port {
            draw(Rail);
        }
    }
    pub(in crate::desktop) fn batch(&self, cx: &mut Context<Console>) {
        use Part::*;
        self.refresh(
            &[Page, Toolbar, Rail, Rates, Composer, Details, Trend, Channels, Scope, Status],
            cx,
        );
    }
    pub(super) fn refresh(&self, parts: &[Part], cx: &mut Context<Console>) {
        if self.views.is_empty() {
            cx.notify();
            return;
        }
        let app: &mut App = cx;
        for part in parts {
            if let Some(view) = self.views.get(part)
                && self.visible(*part, app)
            {
                app.notify(view.entity_id())
            }
        }
    }
}

pub(super) fn band_style(height: f32) -> StyleRefinement {
    StyleRefinement::default()
        .w_full()
        .h(px(height))
        .flex_shrink_0()
}
pub(super) fn fill_style() -> StyleRefinement {
    StyleRefinement::default().flex_1().min_w_0().min_h_0()
}
impl Console {
    pub(in crate::desktop) fn start_rate_frames(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.regions.rate_queued {
            self.rate_tick(Instant::now(), w, cx);
        }
    }

    // Argus chart cadence: an unrelated invalidation may wake a vblank callback
    // early. Keep one outstanding callback and preserve the original deadline.
    fn rate_tick(&mut self, mut due: Instant, w: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() || self.zen || !self.visible {
            return;
        }
        let now = Instant::now();
        let sim = self.tab().log.read(cx).sim();
        let need_rates = !self.collapsed && self.regions.visible(Part::Rates, cx);
        let need_details = self.pane == Some(Pane::Stats)
            && sim.monitor.page == 0
            && sim.monitor.span == 0
            && sim.monitor.until.is_none()
            && sim.monitor.locked.is_none()
            && self.regions.visible(Part::Details, cx);
        if !need_rates && !need_details {
            return;
        }
        let rates = &sim.monitor.live_rates;
        let moving = sim.connected && rates.moving(now) && settings::motion_enabled();
        let sample = rates.data.back().map(|v| v.end);
        let session = self.tab().log.entity_id();
        let redraw = |regions: &mut Regions, w: &mut Window| {
            let labels = !moving || regions.rate_hover || regions.rate_sample != sample;
            let translated = need_rates && !need_details && !labels
                && regions.strips.iter().all(|s| s.translate(session, now, w));
            let draw = |part| {
                if let Some(view) = regions.views.get(&part) {
                    w.request_isolated_view_redraw(view.entity_id());
                }
            };
            if need_rates {
                // Both traces share one clock. Between samples the controls and
                // labels stay unchanged unless the pointer is inspecting history.
                regions.rate_time = Some(now);
                if labels {
                    draw(Part::Rates);
                }
                if !translated {
                    draw(Part::RateRx);
                    draw(Part::RateTx);
                }
            }
            if need_details {
                draw(Part::Details);
            }
        };
        if !moving {
            redraw(&mut self.regions, w);
            return;
        }
        let refresh = w.refresh_interval(cx)
            .filter(|v| !v.is_zero())
            .unwrap_or(Duration::from_secs_f64(1. / 60.));
        let fps = settings::performance().rate_chart_fps(self.active_window);
        let period = Duration::from_secs_f64(1. / fps as f64).max(refresh);
        // An early callback can draw this tick, but must not consume a
        // future one. Counting the half-frame tolerance as elapsed time
        // makes tiny jitter around that boundary skip a whole refresh.
        if now + refresh / 2 >= due {
            redraw(&mut self.regions, w);
            due += period;
            if due <= now {
                let phase = (now - due).as_nanos() % period.as_nanos();
                due = now + period - Duration::from_nanos(phase as u64);
            }
        }
        // Only this callback advances the chart clock. A log deadline must
        // not pull a chart redraw into an already expensive table layout.
        self.regions.rate_queued = true;
        let blanks = (due.saturating_duration_since(now).as_secs_f64() / refresh.as_secs_f64())
            .round().clamp(1., 16.) as u8;
        let owner = cx.weak_entity();
        w.on_next_frame_after_vblanks(blanks, move |w, cx| {
            let _ = owner.update(cx, |s, cx| {
                s.regions.rate_queued = false;
                s.rate_tick(due, w, cx);
            });
        });
    }

    pub(super) fn region(
        &mut self,
        part: Part,
        style: StyleRefinement,
        cx: &mut Context<Self>,
        draw: impl Fn(&mut Console, &mut Window, &mut Context<Console>) -> AnyElement + 'static,
    ) -> AnyElement {
        use std::collections::hash_map::Entry;
        let desktop = cx.weak_entity();
        let view = match self.regions.views.entry(part) {
            Entry::Occupied(e) => {
                let v = e.into_mut();
                v.read(cx).mounted.set(true);
                drop(v.read(cx).draw.replace(Box::new(draw)));
                v
            }
            Entry::Vacant(e) => e.insert(cx.new(|_| Region {
                desktop,
                mounted: std::cell::Cell::new(true),
                draw: RefCell::new(Box::new(draw)),
            })),
        };
        view.clone().cached(style).into_any_element()
    }
}
