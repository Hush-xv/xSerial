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
    Page,
    Details,
    Composer,
    Trend,
    Channels,
    Offline,
    Scope,
    Status,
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

    pub(super) fn waveforms(&self, cx: &mut Context<Console>) {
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
    // Rates is nested inside Rail. A cached Rail replay skips rail_panel(),
    // so the child does not get its own mounted flag set on every root pass.
    fn visible(&self, part: Part, cx: &App) -> bool {
        let owner = if part == Part::Rates { Part::Rail } else { part };
        self.views.get(&owner).is_some_and(|v| v.read(cx).mounted.get())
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
        &self,
        pane: Option<Pane>,
        trice: bool,
        log: EntityId,
        window: &Window,
        cx: &mut Context<Console>,
    ) {
        use Part::*;
        if self.views.is_empty() {
            cx.notify();
            return;
        }
        // Reasonix frontend/regions.rs redraw_region_alone. An isolated
        // redraw replays cached children unless they too are marked dirty.
        let redraw = |kind| {
            if let Some(view) = self.views.get(&kind)
                && view.read(cx).mounted.get()
            {
                window.request_isolated_view_redraw(view.entity_id());
                if kind == Page {
                    window.request_isolated_view_redraw(log);
                }
            }
        };
        for kind in [Page, Trend, Channels, Scope] {
            redraw(kind);
        }
        if matches!(
            pane,
            Some(Pane::Stats | Pane::Trice | Pane::Filter | Pane::Export)
        ) {
            redraw(Details)
        }
        if trice {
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
    pub(in crate::desktop) fn batch(&self, cx: &mut Context<Console>) {
        use Part::*;
        self.refresh(
            &[Page, Toolbar, Rail, Rates, Composer, Details, Trend, Channels, Scope, Status],
            cx,
        );
    }
    fn refresh(&self, parts: &[Part], cx: &mut Context<Console>) {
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
    pub(in crate::desktop) fn start_rate_frames(&mut self, w: &Window, cx: &mut Context<Self>) {
        if !self.regions.rate_queued {
            self.rate_tick(Instant::now(), w, cx);
        }
    }

    // Argus chart cadence: an unrelated invalidation may wake a vblank callback
    // early. Keep one outstanding callback and preserve the original deadline.
    fn rate_tick(&mut self, mut due: Instant, w: &Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() || self.zen || !self.visible || self.offline.visible {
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
        let rates_view = need_rates
            .then(|| self.regions.views.get(&Part::Rates).map(|v| v.entity_id()))
            .flatten();
        let details_view = need_details
            .then(|| self.regions.views.get(&Part::Details).map(|v| v.entity_id()))
            .flatten();
        let redraw = |w: &Window| {
            if let Some(id) = rates_view {
                w.request_isolated_view_redraw(id);
            }
            if let Some(id) = details_view {
                w.request_isolated_view_redraw(id);
            }
        };
        if !sim.connected || !sim.monitor.live_rates.moving(now) || !settings::motion_enabled() {
            redraw(w);
            return;
        }
        let refresh = w.refresh_interval(cx)
            .filter(|v| !v.is_zero())
            .unwrap_or(Duration::from_secs_f64(1. / 60.));
        let fps = settings::performance().rate_chart_fps(self.active_window);
        let period = Duration::from_secs_f64(1. / fps as f64).max(refresh);
        if now + refresh / 2 >= due {
            redraw(w);
            due += period;
            if due <= now {
                due = now + period;
            }
        }
        let blanks = (due.saturating_duration_since(now).as_secs_f64() / refresh.as_secs_f64())
            .round().clamp(1., 16.) as u8;
        self.regions.rate_queued = true;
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
