//! Optical layers have their own invalidation clock. No subscriptions to RX/TX.
#[cfg(windows)]
#[path = "ripple_gpu.rs"]
mod ripple_gpu;
use super::super::{Palette, settings};
use super::{companion, field, media};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub use prism_core::config::Optics;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::desktop::ui) enum Zone {
    Workspace,
    Home,
    Log,
    Editor,
    Preview,
    Settings,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
/// Each slot holds the operation generation, active flag and confirmed success.
/// Slots: 0 File send, 1 Export log, 2 Trice parse, 3 Log recording, 4 Periodic send.
pub(in crate::desktop::ui) struct Task(pub [(u64, bool, bool); 5], pub [bool; 5]);
impl Task {
    fn busy(self) -> bool {
        self.0.iter().any(|v| v.1)
    }
}
#[derive(Clone, Copy, PartialEq)]
struct Params {
    zone: Zone,
    theme: &'static str,
    opts: Optics,
    owner: EntityId,
    reading: bool,
    task: Task,
    focus: bool,
    revision: u64,
}

struct FrameClock {
    queued: bool,
    last: Instant,
    due: Instant,
    last_input: Instant,
    rest_until: Instant,
    lens_until: Instant,
    scroll_until: Instant,
    reduced_until: Instant,
    generation: u64,
    pacer: prism_core::scheduling::Pacer,
    blanks: u8,
    interval: Duration,
}
impl FrameClock {
    fn new(now: Instant) -> Self {
        Self {
            queued: false,
            last: now,
            due: now,
            last_input: now,
            rest_until: now,
            lens_until: now,
            scroll_until: now,
            reduced_until: now,
            generation: 0,
            pacer: Default::default(),
            blanks: 0,
            interval: Duration::ZERO,
        }
    }
    fn wake(&mut self, now: Instant) {
        // Previously queued GPUI callbacks cannot be removed. Retire their tickets.
        self.generation = self.generation.wrapping_add(1);
        self.queued = false;
        self.due = now;
        self.blanks = 0;
        self.interval = Duration::ZERO;
        self.last_input = now;
    }
    fn plan(
        &mut self,
        now: Instant,
        w: &Window,
        cx: &App,
        fps: u32,
        adaptive: bool,
        sky: bool,
    ) -> u8 {
        let native = w
            .refresh_interval(cx)
            .filter(|v| !v.is_zero())
            .map_or(0., |v| 1. / v.as_secs_f64());
        let elapsed = now.duration_since(self.last);
        self.pacer
            .observe(elapsed.as_secs_f64() * 1000., self.blanks, native);
        let hz = self.pacer.hz(native);
        let refresh = Duration::from_secs_f64(1. / hz);
        let blanks = self.pacer.blanks(hz, fps, sky, adaptive) as u32;
        let next = refresh * blanks;
        // Keep a stable phase for small scheduling jitter. Never replay missed frames.
        let lag = now.saturating_duration_since(self.due);
        self.due = if self.interval == next && lag < refresh && self.due <= now + refresh / 2 {
            self.due + next
        } else {
            now + next
        };
        self.interval = next;
        self.blanks = blanks as u8;
        self.last = now;
        blanks as u8
    }
}
/// Owned by one window. Only the editor reads this frame, never the log surface.
#[derive(Clone)]
pub(in crate::desktop::ui) struct Scene(Entity<Layer>);

thread_local! {
static SCENES:std::cell::RefCell<std::collections::HashMap<WindowId, WeakEntity<Layer>>>=Default::default();
}
// Reuse only the application's filtered wallpaper. This pass cannot sample log text.
pub(in crate::desktop::ui) fn frost(popup: Option<f32>) -> impl IntoElement {
    let opt = super::effective(settings::optics());
    let enabled = super::super::theme::prism_enabled()
        && opt.mode > 0
        && opt.material != 2
        && opt.wallpaper != 0;
    div()
        .absolute()
        .inset_0()
        .opacity(if popup.is_none() {
            (1. - opt.panel as f32 / 100.) * if opt.material == 1 { 0.52 } else { 1. }
        } else {
            if opt.material == 1 {
                0.06
            } else {
                0.10 + 0.08 * (1. - opt.panel as f32 / 100.)
            }
        })
        .when(enabled, |d| {
            d.child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        let Some(scene) = SCENES.with_borrow(|map| {
                            map.get(&w.window_handle().window_id())
                                .and_then(|s| s.upgrade())
                        }) else {
                            return;
                        };
                        let scene = scene.read(cx);
                        if let Some(tex) = &scene.frosted {
                            let _ = w.paint_image(
                                b,
                                scene.bounds,
                                super::popup_radius(popup.unwrap_or(0.)).into(),
                                tex.clone(),
                                0,
                                false,
                            );
                        }
                    },
                )
                .size_full(),
            )
        })
}
type StillKey = (Optics, bool, &'static str, u64, u32, u32);
type EditorBaseKey = (
    Optics,
    &'static str,
    bool,
    u32,
    u32,
    u32,
    u32,
    u32,
    u64,
    bool,
    [u32; 3],
    [u32; 3],
);

// Only cache layers independent of the changing workspace pixels.
#[derive(PartialEq)]
enum OverlayKey {
    Home(u32, u32, Color, bool, bool),
    Opaque {
        opts: Optics,
        theme: &'static str,
        focus: bool,
        size: [f32; 2],
        colors: [Color; 3],
        spectrum: [u32; 4],
        tinted: bool,
        dither: bool,
        pointer: Option<(f32, f32, f32)>,
        beam: Option<(f32, f32, bool)>,
    },
}

#[derive(Default)]
struct WorkspaceScratch {
    light: Backdrop,
    light_cols: Vec<(usize, f32)>,
    frame: Backdrop,
    blur_tmp: Vec<Color>,
    frost_buf: Backdrop,
    title_strip: Backdrop,
    still_title: Option<(StillKey, usize, Vec<Color>)>,
}

enum FrostUpdate {
    None,
    Reuse,
    Replace(image::RgbaImage, Option<StillKey>),
}

struct EditorBase {
    key: EditorBaseKey,
    cells: Vec<(Color, f32, f32)>,
}

struct Layer {
    frosted: Option<Arc<RenderImage>>,
    frosted_key: Option<StillKey>,
    still: Option<(StillKey, Backdrop)>,
    scratch: Option<WorkspaceScratch>,
    editor_base: Option<EditorBase>,
    backdrop_rev: u64,
    scene: Option<Scene>,
    home: Option<WeakEntity<Layer>>,
    editor: Option<WeakEntity<Layer>>,
    params: Params,
    clock: FrameClock,
    start: Instant,
    pointer: Option<(f32, f32)>,
    sweep: Option<(Instant, bool)>,
    finished: Option<Instant>,
    flow_time: f32,
    sampled: Instant,
    pointer_out: Option<(Instant, f32, f32)>,
    entered: Instant,
    texture: Option<Arc<RenderImage>>,
    overlay_key: Option<OverlayKey>,
    bounds: Bounds<Pixels>,
    outline: Option<Rgba>,
    dirty: bool,
    active: bool,
    field: field::Waves,
    #[cfg(windows)]
    gpu: ripple_gpu::Ripple,
    gpu_active: bool,
    backdrop: Backdrop,
    // The editor can animate its rim without sampling and blurring the same frame again.
    lens_source_valid: bool,
    lens_map: prism_core::glass::LensMap,
    resize_until: Option<Instant>,
    sheet: Option<Arc<RenderImage>>,
    background_at: Option<Instant>,
    wallpaper: media::Player,
    pending: bool,
    launch: bool,
    dpi: f32,
    pet: companion::Pet,
    actors: Option<Arc<RenderImage>>,
    actor_frame: u64,
    covered: bool,
    focus_from: f32,
    focus_at: Instant,
    draft: Option<(Entity<super::super::TextareaState>, Subscription)>,
    last_edit: Option<Instant>,
    settle: Option<Instant>,
    rail_width: f32,
    rail_sample: Option<(Instant, f32)>,
    costly_frames: u8,
    budget_until: Option<Instant>,
}
impl Layer {
    fn new(params: Params) -> Self {
        let now = Instant::now();
        Self {
            params,
            frosted: None,
            still: None,
            scratch: None,
            frosted_key: None,
            editor_base: None,
            backdrop_rev: 0,
            scene: None,
            home: None,
            editor: None,
            clock: FrameClock::new(now),
            start: now,
            pointer: None,
            sweep: None,
            finished: None,
            flow_time: 0.,
            sampled: now,
            pointer_out: None,
            entered: now,
            texture: None,
            overlay_key: None,
            bounds: Default::default(),
            outline: None,
            dirty: true,
            active: false,
            draft: None,
            last_edit: None,
            settle: None,
            rail_width: 0.,
            rail_sample: None,
            costly_frames: 0,
            budget_until: None,
            field: Default::default(),
            #[cfg(windows)]
            gpu: Default::default(),
            gpu_active: false,
            backdrop: Default::default(),
            lens_source_valid: false,
            resize_until: None,
            lens_map: Default::default(),
            sheet: None,
            background_at: None,
            wallpaper: Default::default(),
            pending: false,
            launch: false,
            dpi: 1.,
            pet: Default::default(),
            actors: None,
            actor_frame: u64::MAX,
            covered: false,
            focus_from: f32::from(params.focus),
            focus_at: now,
        }
    }
    fn can_animate(&self, w: &Window) -> bool {
        w.is_visible() && (w.is_window_active() || !self.params.opts.blur_saver)
    }
    fn hide(&mut self, w: &mut Window) {
        self.wallpaper.pause();
        self.clock.wake(Instant::now());
        self.dirty = true;
        if !self.params.opts.deep_sleep {
            return;
        }
        self.wallpaper = Default::default();
        self.still = None;
        self.scratch = None;
        self.editor_base = None;
        self.field = Default::default();
        self.lens_map = Default::default();
        self.backdrop = Default::default();
        self.lens_source_valid = false;
        self.background_at = None;
        self.resize_until = None;
        #[cfg(windows)]
        {
            self.gpu.clear(w);
            self.gpu_active = false;
        }
        self.frosted_key = None;
        for image in [
            self.texture.take(),
            self.frosted.take(),
            self.sheet.take(),
            self.actors.take(),
        ]
        .into_iter()
        .flatten()
        {
            let _ = w.drop_image(image);
        }
    }
    fn schedule(&mut self, now: Instant, w: &mut Window, cx: &mut Context<Self>, fps: u32) {
        if self.clock.queued || !self.can_animate(w) {
            return;
        }
        let fps = if self.params.opts.high_refresh {
            fps
        } else {
            fps.min(if self.params.opts.pace == 2 { 60 } else { 30 })
        };
        let delay = self.clock.plan(
            now,
            w,
            cx,
            fps,
            self.params.opts.adaptive,
            self.params.zone != Zone::Editor && !self.gpu_active,
        );
        let period = self.clock.interval / u32::from(delay);
        let remaining = self.clock.due.saturating_duration_since(Instant::now());
        let blanks = (remaining.as_secs_f64() / period.as_secs_f64())
            .round()
            .clamp(1., 60.) as u8;
        self.wait_frame(blanks, w, cx);
    }
    fn wait_frame(&mut self, delay: u8, w: &Window, cx: &Context<Self>) {
        self.clock.queued = true;
        let ticket = self.clock.generation;
        let weak = cx.weak_entity();
        w.on_next_frame_after_vblanks(delay, move |w, cx| {
            let _ = weak.update(cx, |s, cx| {
                if ticket != s.clock.generation {
                    return;
                }
                s.clock.queued = false;
                if !s.can_animate(w) {
                    s.wallpaper.pause();
                    return;
                }
                // GPUI shares the earliest callback across all cached views.
                // Another animation can wake us before our own deadline.
                let left = s.clock.due.saturating_duration_since(Instant::now());
                let refresh = w.refresh_interval(cx).unwrap_or(Duration::from_millis(16));
                // Use the nearest display tick, as in schedule(). A fixed 2 ms
                // cutoff could postpone a due frame by another whole refresh.
                if left > refresh / 2 {
                    let n = (left.as_secs_f32() / refresh.as_secs_f32().max(0.001))
                        .round()
                        .clamp(1., 60.) as u8;
                    s.wait_frame(n, w, cx);
                } else {
                    s.dirty = true;
                    w.request_isolated_view_redraw(cx.entity_id());
                }
            });
        });
    }
    fn focus_level(&self, now: Instant) -> f32 {
        let target = f32::from(self.params.focus);
        if !self.active || !self.params.opts.moving() {
            return target;
        }
        let t = (now.saturating_duration_since(self.focus_at).as_secs_f32() / 0.215).min(1.);
        self.focus_from
            + (target - self.focus_from) * prism_core::motion::bezier(t, [0.25, 0.1, 0.25, 1.])
    }
    fn sync(&mut self, params: Params) {
        if self.params.focus != params.focus {
            let now = Instant::now();
            self.focus_from = self.focus_level(now);
            self.focus_at = now;
            if !params.focus {
                self.clock.lens_until = now;
                self.clock.reduced_until = now;
                if self.clock.scroll_until <= now {
                    self.clock.rest_until = now;
                }
            }
        }
        if self.params.owner != params.owner {
            self.sweep = None;
            self.finished = None;
            self.pointer_out = None;
            self.last_edit = None;
            self.field = Default::default();
            self.pet = Default::default();
            self.launch = false;
            self.pointer = None;
        } else if params.task != self.params.task {
            let now = Instant::now();
            let prev = self.params.task;
            let next = params.task;
            use super::feedback::End;
            let started = prev
                .0
                .iter()
                .zip(next.0.iter())
                .any(|(&(a, on, _), &(b, active, _))| active && (!on || a != b));
            let ending = next.ending(prev).map(|(_, end)| end);
            if started {
                self.sweep = Some((now, false));
                self.launch = params.zone == Zone::Home;
                self.finished = None;
                self.pet.react(0);
            }
            if ending == Some(End::Failed) {
                self.finished = None;
                self.pet.react(3);
                if !next.busy() {
                    self.sweep = None;
                }
            } else if ending == Some(End::Success) {
                self.finished = Some(now);
                self.sweep = Some((now, true));
                self.pet.react(2);
            } else if ending == Some(End::Stopped) && !next.busy() {
                self.pet.react(4);
                self.sweep = None;
                self.finished = None;
            }
        }
        if self.params.revision != params.revision
            || self.params.opts.wallpaper != params.opts.wallpaper
            || self.params.opts.spectrum_video != params.opts.spectrum_video
        {
            self.wallpaper = Default::default();
        }
        let last_input = self.clock.last_input;
        let preserve_idle = params.owner == self.params.owner
            && params.opts == self.params.opts
            && params.focus == self.params.focus
            && params.task.busy() == self.params.task.busy();
        if params.opts != self.params.opts {
            self.lens_source_valid = false;
            let now = Instant::now();
            self.clock.rest_until = now;
            self.clock.lens_until = now;
            self.clock.reduced_until = now;
            self.clock.scroll_until = now;
            self.settle = None;
        }
        self.dirty = true;
        self.background_at = None;
        self.params = params;
        self.clock.wake(Instant::now());
        if preserve_idle {
            self.clock.last_input = last_input;
        }
    }
}

impl Render for Layer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                let _ = weak.update(cx, |s, cx| s.paint(bounds, w, cx));
            },
        )
        .size_full()
    }
}

impl Scene {
    // Miniatures share the wallpaper poster and lens code, never a playback clock.
    pub(in crate::desktop::ui) fn swatch(
        theme: &'static str,
        opts: Optics,
        owner: EntityId,
        w: &mut Window,
        cx: &mut App,
    ) -> Arc<RenderImage> {
        type Preview = Option<(Params, Arc<RenderImage>)>;
        let state = w.use_keyed_state((ElementId::from("prism-swatch"), theme), cx, |_, cx| {
            cx.on_release(|s: &mut Preview, cx| {
                if let Some((_, img)) = s.take() {
                    cx.drop_image(img, None);
                }
            })
            .detach();
            Preview::None
        });
        let p = Params {
            zone: Zone::Preview,
            theme,
            opts,
            owner,
            reading: false,
            task: Task::default(),
            focus: false,
            revision: media::revision(),
        };
        if let Some((key, img)) = state.read(cx)
            && *key == p
        {
            return img.clone();
        }
        let img = Arc::new(RenderImage::new(vec![image::Frame::new(Self::miniature(
            p,
        ))]));
        state.update(cx, |s, _| {
            if let Some((_, old)) = s.replace((p, img.clone())) {
                let _ = w.drop_image(old);
            }
        });
        img
    }

    fn miniature(p: Params) -> image::RgbaImage {
        let o = p.opts;
        let sky = Sky::new(p, 0., 0., [852., 468.], false);
        let poster = if o.wallpaper == 7 && !o.spectrum_video {
            None
        } else {
            media::thumbnail(o.wallpaper, o.media_key)
        };
        let pad = if o.wallpaper == 0 {
            0.
        } else {
            (o.blur as f32 / 3.).ceil()
        };
        let sampler = media::Sampler::poster(
            poster.as_deref(),
            (142. + 2. * pad) / (78. + 2. * pad),
            o.fit,
            o.position,
        );
        let mut frame = Backdrop::default();
        // Use the workspace order: blur only the plate, then add ambient light.
        let unlit = Sky { light: 0., ..sky };
        frame.raster_par(142. + 2. * pad, 78. + 2. * pad, |x, y| {
            unlit.sample_with(x, y, o, sampler)
        });
        if pad > 0. {
            frame.soften(frame.height, o.blur as f32 / 6., 1.);
            frame.crop(pad, pad);
        }
        if sky.light > 0. {
            let mut light = Backdrop::default();
            sky.raster_light(&mut light, 142., 78., Optics { wallpaper: 0, ..o });
            for (dst, lit) in frame.pixels.iter_mut().zip(light.pixels) {
                if o.wallpaper == 0 {
                    *dst = lit;
                } else {
                    for i in 0..3 {
                        dst[i] = (dst[i] + (lit[i] - sky.base[i]) * 0.46).clamp(0., 255.);
                    }
                }
            }
        }
        let mut pixels = image::RgbaImage::from_fn(142, 78, |x, y| {
            let [r, g, b] = frame.pixels[y as usize * 142 + x as usize];
            image::Rgba([b as u8, g as u8, r as u8, 255])
        });
        // Render the inset field at one third scale. Its corners expose the scene.
        let mut crop = Backdrop::default();
        crop.raster_par(189., 24., |u, v| {
            frame.sample((8. + 126. * u) / 142., (54. + 16. * v) / 78.)
        });
        let glass = if o.material == 0 {
            o.glass as f32 / 100.
        } else {
            0.
        };
        if glass > 0. {
            crop.lens_blur();
        } else if o.material != 2 && o.wallpaper != 0 && o.mode == 2 {
            crop.soften(crop.height, 8.5, 1.16);
        }
        let lens = prism_core::glass::Lens {
            width: 378.,
            height: 48.,
            radius: o.radius(),
            strength: 1.,
        };
        let mut cache = prism_core::glass::LensMap::default();
        let base = build_editor_base(
            &crop,
            cache.prepare(lens, 126, 16),
            126,
            16,
            126,
            16,
            378.,
            48.,
            glass,
            glass,
            0.,
            sky.dark,
            o,
            &sky,
        );
        let mut field = image::RgbaImage::new(126, 16);
        let rim = Rim::new(&sky, o, matches!(p.theme, "warm" | "alabaster"));
        render_editor_frame(
            &base,
            field.as_mut(),
            126,
            16,
            378.,
            48.,
            1. / 3.,
            o.radius(),
            glass,
            0.,
            o.intensity as f32 / 100.,
            sky.dark,
            o,
            &sky,
            &rim,
            None,
            0.,
            None,
        );
        for ((x, y, pixel), (_, edge, _)) in field.enumerate_pixels().zip(base) {
            if edge >= 0. {
                pixels.put_pixel(x + 8, y + 54, *pixel);
            }
        }
        pixels
    }

    pub(in crate::desktop::ui) fn settings(
        mut opts: Optics,
        theme: &'static str,
        owner: EntityId,
        w: &mut Window,
        cx: &mut App,
    ) -> Self {
        opts.pace = 0;
        opts.companion = 0;
        opts.minis = false;
        opts.ripple = 0;
        let scene = layer(
            Params {
                zone: Zone::Settings,
                opts,
                theme,
                owner,
                reading: true,
                task: Task::default(),
                focus: false,
                revision: media::revision(),
            },
            w,
            cx,
        );
        SCENES.with_borrow_mut(|m| {
            m.insert(w.window_handle().window_id(), scene.downgrade());
        });
        Self(scene)
    }
    pub(in crate::desktop::ui) fn stage(
        mut opts: Optics,
        theme: &'static str,
        owner: EntityId,
        task: Task,
        w: &mut Window,
        cx: &mut App,
    ) -> Self {
        opts.ripple = 0;
        opts.wallpaper = 0;
        opts.on_demand = true;
        opts.ambient = false;
        Self(layer(
            Params {
                zone: Zone::Home,
                theme,
                opts,
                owner,
                reading: false,
                task,
                focus: false,
                revision: 0,
            },
            w,
            cx,
        ))
    }
    pub(in crate::desktop::ui) fn preview_pose(&self, pose: usize, w: &mut Window, cx: &mut App) {
        self.0.update(cx, |s, cx| {
            s.pet.react(pose);
            s.activity(0, w, cx);
            s.dirty = true;
            cx.notify();
        });
    }
    pub(in crate::desktop::ui) fn preview_act(
        &self,
        act: companion::Act,
        inspect: companion::Inspector,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.0.update(cx, |s, cx| {
            s.pet.inspect(act, inspect);
            s.activity(0, w, cx);
            s.background_at = None;
            s.dirty = true;
            cx.notify();
        })
    }
    pub(in crate::desktop::ui) fn perform(
        &self,
        event: companion::Event,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.0.update(cx, |s, cx| {
            let o = s.params.opts;
            if s.pet.perform(o.companion, event) {
                if event == companion::Event::Handoff {
                    super::bond::handoff(s.pet.worker());
                }
                let credit = match event {
                    companion::Event::Plan => companion::Event::Theater,
                    companion::Event::Tap
                        if super::bond::rainbow_ready() && s.pet.rainbow(o.companion) =>
                    {
                        companion::Event::Rainbow
                    }
                    _ => event,
                };
                super::bond::reward(s.pet.participants(o.companion, credit), credit, cx);
            }
            s.background_at = None;
            s.activity(0, w, cx);
            s.dirty = true;
            cx.notify();
        });
    }
    pub(in crate::desktop::ui) fn preview(
        opts: Optics,
        theme: &'static str,
        owner: EntityId,
        w: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self(layer(
            Params {
                zone: Zone::Preview,
                opts,
                theme,
                owner,
                reading: false,
                task: Task::default(),
                focus: false,
                revision: media::revision(),
            },
            w,
            cx,
        ))
    }
    pub(in crate::desktop::ui) fn last_edit(&self, cx: &App) -> Option<Instant> {
        self.0.read(cx).last_edit
    }
    pub(in crate::desktop::ui) fn key_input(
        &self,
        _ev: &KeyDownEvent,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.0.update(cx, |s, cx| {
            // InputEditsEvent and IME composition own the optical holds.
            s.activity(0, w, cx);
        });
    }
    pub(in crate::desktop::ui) fn new(
        opts: Optics,
        theme: &'static str,
        owner: EntityId,
        reading: bool,
        rail_width: f32,
        task: Task,
        editor: &Entity<super::super::TextareaState>,
        w: &mut Window,
        cx: &mut App,
    ) -> Self {
        let scene = layer(
            Params {
                zone: Zone::Workspace,
                opts,
                theme,
                owner,
                reading,
                task,
                focus: editor.read(cx).focus_handle(cx).is_focused(w),
                revision: media::revision(),
            },
            w,
            cx,
        );
        if scene.read(cx).rail_width != rail_width {
            scene.update(cx, |s, _| s.rail_width = rail_width);
        }
        if scene
            .read(cx)
            .draft
            .as_ref()
            .is_none_or(|(prev, _)| prev != editor)
        {
            scene.update(cx, |s, cx| {
                s.last_edit = None;
                let sub = cx.subscribe_in(
                    editor,
                    w,
                    |s, field, ev: &gpui_kit::component::input::InputEditsEvent, w, cx| {
                        if field.read(cx).focus_handle(cx).is_focused(w) {
                            s.last_edit = Some(Instant::now());
                            if !s.params.reading
                                && s.params.opts.companion != 0
                                && s.params.opts.moving()
                                && !cx.reduce_motion()
                                && !field.read(cx).is_composing()
                                && let Some(home) = s.home.clone()
                                && let Some((edit, after)) = ev.edits().last()
                                && edit.new_end_byte > edit.start_byte
                            {
                                // IME may replace the whole rope. Inspect only the last
                                // committed character before the caret, never the log.
                                let end =
                                    if edit.start_byte == 0 && edit.new_end_byte == after.len() {
                                        field.read(cx).selected_range().end.min(after.len())
                                    } else {
                                        edit.new_end_byte
                                    };
                                let mark = after
                                    .chars_at(end)
                                    .prev()
                                    .filter(|c| matches!(c, '?' | '？' | '!' | '！'));
                                let owner = s.params.owner;
                                let snow = s.params.opts.snow;
                                let field = field.downgrade();
                                // Read the editor's published caret after layout, without moving the native IME anchor.
                                w.on_next_frame(move |w, cx| {
                                    let Some(field) = field.upgrade() else { return };
                                    let x = if snow {
                                        field
                                            .read(cx)
                                            .prepaint_caret_geometry()
                                            .map(|g| g.cursor_bounds().origin.x)
                                    } else {
                                        None
                                    };
                                    let _ = home.update(cx, |h, cx| {
                                        if !h.active || h.params.owner != owner {
                                            return;
                                        }
                                        h.activity(0, w, cx);
                                        let opts = h.params.opts;
                                        if !h.pet.on_input(mark, opts.input_priority) {
                                            return;
                                        }
                                        if mark.is_some() {
                                            super::bond::reward(
                                                [opts.companion, 0, 0, 0],
                                                companion::Event::Punct,
                                                cx,
                                            );
                                        }
                                        h.dirty = true;
                                        w.request_isolated_view_redraw(cx.entity_id());
                                        if h.params.opts.snow
                                            && let Some(x) = x
                                        {
                                            h.pet.snow(
                                                f32::from(x - h.bounds.origin.x),
                                                f32::from(h.bounds.size.width),
                                            );
                                        }
                                    });
                                });
                            }
                            s.typing(w, cx);
                        }
                    },
                );
                s.draft = Some((editor.clone(), sub));
            });
        }
        SCENES.with_borrow_mut(|map| {
            map.insert(w.window_handle().window_id(), scene.downgrade());
        });
        Self(scene)
    }
    pub(in crate::desktop::ui) fn view(&self) -> AnyElement {
        mount(self.0.clone())
    }
}

pub(in crate::desktop::ui) fn surface(
    zone: Zone,
    opts: Optics,
    preset: &'static str,
    owner: EntityId,
    task: Task,
    editor: Option<&Entity<super::super::TextareaState>>,
    scene: Option<&Scene>,
    w: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let focus = editor.is_some_and(|e| e.read(cx).focus_handle(cx).is_focused(w));
    let params = Params {
        zone,
        theme: preset,
        opts,
        owner,
        reading: zone == Zone::Editor,
        task,
        focus,
        revision: media::revision(),
    };
    let view = layer(params, w, cx);
    if zone == Zone::Home
        && opts.has_companions()
        && let Some(root) = SCENES.with_borrow(|m| {
            m.get(&w.window_handle().window_id())
                .and_then(|v| v.upgrade())
        })
    {
        root.update(cx, |s, _| s.home = Some(view.downgrade()));
    }
    if let Some(scene) = scene {
        if view.read(cx).scene.as_ref().map(|s| s.0.entity_id()) != Some(scene.0.entity_id()) {
            view.update(cx, |s, _| {
                s.scene = Some(scene.clone());
                s.lens_source_valid = false;
                s.dirty = true;
                s.background_at = None;
            });
            scene.0.update(cx, |s, _| s.editor = Some(view.downgrade()));
        }
    }
    mount(view)
}

fn layer(params: Params, w: &mut Window, cx: &mut App) -> Entity<Layer> {
    let id = match params.zone {
        Zone::Workspace => "prism-workspace",
        Zone::Home => "prism-home",
        Zone::Log => "prism-log-glyphs",
        Zone::Editor => "prism-editor",
        Zone::Preview => "prism-preview",
        Zone::Settings => "prism-settings",
    };
    let layer = w.use_keyed_state(id, cx, |w, cx| {
        cx.observe_window_visibility(w, |s: &mut Layer, _, w, cx| {
            if !w.is_visible() {
                s.hide(w);
            } else {
                s.clock.wake(Instant::now());
                s.dirty = true;
                w.request_isolated_view_redraw(cx.entity_id());
            }
        })
        .detach();
        cx.observe_window_activation(w, |s: &mut Layer, w, cx| {
            s.clock.wake(Instant::now());
            s.dirty = true;
            s.pointer = None;
            s.pet.cancel_drag();
            s.wallpaper.pause();
            w.request_isolated_view_redraw(cx.entity_id());
        })
        .detach();
        let window_id = w.window_handle().window_id();
        cx.on_release(move |s: &mut Layer, cx| {
            if matches!(s.params.zone, Zone::Workspace | Zone::Settings) {
                SCENES.with_borrow_mut(|map| {
                    if map.get(&window_id).is_some_and(|x| x.upgrade().is_none()) {
                        map.remove(&window_id);
                    }
                });
            }
            if let Some(tex) = s.frosted.take() {
                cx.drop_image(tex, None);
            }
            #[cfg(windows)]
            if let Some(tex) = s.gpu.image.take() {
                cx.drop_image(tex, None);
            }
            if let Some(t) = s.actors.take() {
                cx.drop_image(t, None);
            }
            if let Some(t) = s.sheet.take() {
                cx.drop_image(t, None);
            }
            if let Some(t) = s.texture.take() {
                cx.drop_image(t, None);
            }
        })
        .detach();
        Layer::new(params)
    });
    if layer.read(cx).params != params {
        layer.update(cx, |s, _| {
            #[cfg(windows)]
            if s.params.owner != params.owner {
                s.gpu.clear(w);
            }
            s.sync(params)
        });
        let id = layer.entity_id();
        w.on_next_frame(move |w, _| w.request_isolated_view_redraw(id));
    }
    layer
}

fn mount(layer: Entity<Layer>) -> AnyElement {
    layer
        .cached(StyleRefinement::default().absolute().inset_0().size_full())
        .into_any_element()
}

type Color = [f32; 3];
fn rgb3(c: u32) -> Color {
    [(c >> 16) as f32, ((c >> 8) & 255) as f32, (c & 255) as f32]
}
pub(super) fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0., 1.);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
fn dark_preset(preset: &str) -> bool {
    matches!(preset, "obsidian" | "warm" | "host-dark")
}
pub(in crate::desktop::ui) fn preview_colors(preset: &str, o: Optics) -> (Hsla, Hsla, Hsla, Hsla) {
    let mut palette = Palette::build(preset, dark_preset(preset));
    if !preset.starts_with("host-") {
        accent(&mut palette, preset, o);
    }
    (palette.bg, palette.panel, palette.ink, palette.accent)
}
fn tones(preset: &str, o: Optics) -> [u32; 4] {
    let dark = dark_preset(preset);
    if preset.starts_with("host-") {
        let p = Palette::build(preset, dark);
        return [p.bg, p.panel, p.accent, p.primary_hover].map(|color| {
            let c: Rgba = color.into();
            let byte = |v: f32| (v * 255.).round() as u32;
            (byte(c.r) << 16) | (byte(c.g) << 8) | byte(c.b)
        });
    }
    let (base, paper, default, second) = match preset {
        "obsidian" => (0x0e0e11, 0x18191e, 0x76bdea, 0xb39ffc),
        "warm" => (0x141413, 0x201f1c, 0xefb77b, 0xe4896a),
        "alabaster" => (0xf6f4ee, 0xffffff, 0xae5529, 0xef9d54),
        _ => (0xf4f7fb, 0xffffff, 0x2c6ac6, 0x76b2ff),
    };
    let (a, b) = match o.tone {
        1 => (if dark { 0x81baff } else { 0x215fd0 }, 0x62d6f2),
        2 => (if dark { 0xb398fa } else { 0x7543bd }, 0xe18bc5),
        3 => (if dark { 0xf5bc67 } else { 0x955813 }, 0xffcf80),
        4 => (if dark { 0xd8dce4 } else { 0x404755 }, 0x8798ae),
        _ if o.tint && o.wallpaper != 0 => {
            media::tones(o.wallpaper, o.media_key, dark, o.spectrum_video)
                .map(|c| (c[1], c[2]))
                .unwrap_or((default, second))
        }
        _ => (default, second),
    };
    [base, paper, a, b]
}
pub(in crate::desktop::ui) fn accent(p: &mut Palette, preset: &str, o: Optics) {
    if o.mode == 0 {
        return;
    }
    let [base, paper, a, _] = tones(preset, o);
    p.bg = rgb(base).into();
    p.panel = rgb(paper).into();
    p.accent = rgb(a).into();
    p.primary = p.accent;
    p.primary_hover = p.primary.blend(p.ink.opacity(0.09));
    p.hover = p.panel.blend(p.ink.opacity(0.065));
    p.hover_strong = p.panel.blend(p.accent.opacity(0.14));
    p.pressed = p.panel.blend(p.accent.opacity(0.23));
    p.selected = p
        .panel
        .blend(p.accent.opacity(if p.dark { 0.21 } else { 0.14 }));
    p.row_selected =
        p.bg.blend(p.accent.opacity(if p.dark { 0.16 } else { 0.11 }));
}

#[derive(Clone, Copy)]
struct Sky {
    base: Color,
    paper: Color,
    a: Color,
    spectrum: [u32; 4],
    tinted: bool,
    stretch: f32,
    reach: f32,
    prism: f32,
    blue_base: bool,
    warm_base: bool,
    light: f32,
    drift: f32,
    surge: f32,
    reading: bool,
    extent: [f32; 2],
    breath: f32,
    dark: bool,
}
impl Sky {
    fn new(params: Params, t: f32, surge: f32, extent: [f32; 2], active: bool) -> Self {
        let o = params.opts;
        let [base, paper, a, _] = tones(params.theme, o).map(rgb3);
        let warm = matches!(params.theme, "warm" | "alabaster");
        let strength = if o.ambient {
            o.intensity as f32 / 100.
        } else {
            0.
        };
        let lift = if params.task.busy() {
            0.16
        } else if params.focus {
            0.12
        } else {
            0.
        };
        let home = !params.reading;
        let dark = dark_preset(params.theme);
        let picked = if o.tone == 0 && o.tint {
            media::tones(o.wallpaper, o.media_key, dark, o.spectrum_video)
        } else {
            None
        };
        Self {
            tinted: picked.is_some(),
            stretch: 0.6 * (1. + 0.08 * (if params.task.busy() { 0.45 } else { -0.15 })),
            base,
            paper,
            a,
            spectrum: picked.unwrap_or(match o.tone {
                1 if !dark => [0x0ea5e9, 0x0284c7, 0x2563eb, 0x4f46e5],
                2 if !dark => [0x8b5cf6, 0x7c3aed, 0x9333ea, 0xdb2777],
                3 if !dark => [0xf59e0b, 0xd97706, 0xea580c, 0xb45309],
                4 if !dark => [0x334155, 0x475569, 0x64748b, 0x94a3b8],
                0 if !dark && warm => [0xf59e0b, 0xd97706, 0xea580c, 0xc25934],
                0 if !dark => [0x0ea5e9, 0x2563eb, 0x7c3aed, 0xe11d48],
                1 => [0x7ce2ff, 0x4285f4, 0x1b49b2, 0x4f46e5],
                2 => [0xddd6fe, 0xa58af8, 0x6d28d9, 0xdb2777],
                3 => [0xfde68a, 0xf2b84b, 0xd97706, 0xb45309],
                4 => [0xe2e8f0, 0x94a3b8, 0x64748b, 0x334155],
                _ if warm => [0xf6bd60, 0xf0a37e, 0xd97757, 0xc25934],
                _ => [0x4285f4, 0x9b72cb, 0xea4335, 0xfbbc04],
            }),
            reach: if home { 0.8 } else { 0.64 } + lift,
            prism: (0.42 + lift) * if o.tone == 4 { 0.28 } else { 1. },
            blue_base: dark && !warm && o.tone == 0 && picked.is_none(),
            warm_base: warm && o.tone == 0,
            light: strength * (if home { 0.96 } else { 0.69 } + lift),
            drift: t + 12.,
            extent,
            dark,
            breath: if active {
                0.46 + 0.24 * (t * 1.15).sin() + 0.06 * (t * 2.05 + 0.9).sin()
            } else {
                0.58
            },
            surge,
            reading: params.reading,
        }
    }
    fn sample(&self, x: f32, y: f32, o: Optics, media: &media::Player) -> Color {
        self.sample_with(x, y, o, media.sampler())
    }
    fn sample_with(&self, x: f32, y: f32, o: Optics, media: media::Sampler<'_>) -> Color {
        let mut c = self.base;
        if o.wallpaper != 0 {
            c = mix(
                media.sample(x, y, self.drift - 12., o.wallpaper, self.base),
                self.base,
                o.shade as f32 / 100.,
            );
        }
        if self.light > 0. {
            let t = self.drift;
            // Coordinates are measured upwards from the bottom of the pane, in logical px.
            let [width, height] = self.extent;
            let band = height.min(if self.reading { 340. } else { 540. });
            let up = (1. - y) * height / band;
            if up >= 1. {
                return c;
            }
            let smooth = |x: f32| {
                let x = x.clamp(0., 1.);
                x * x * (3. - 2. * x)
            };
            let edge = x.min(1. - x);
            let conversation = self.reading && self.dark;
            let y = up / self.reach - self.stretch * 0.25;
            let surge = 0.58 * self.surge;
            let (lo, hi) = if conversation {
                (1.08, 1.72)
            } else {
                (1.15, 1.58)
            };
            let top = (1. - smooth((y - lo - 0.14 * surge) / (hi - lo + 0.08 * surge)))
                * if conversation {
                    1. - smooth((up - 0.68) / 0.31)
                } else {
                    1.
                };
            let mask =
                top * (2. * (1. - up)).min(1.) * (edge * width / (width * 0.14).min(190.)).min(1.);
            let wa = (x * 5.2 - t * 0.68).sin();
            let wb = (x * 8.6 + t * 0.46 + 1.4).sin();
            let wave = 0.5 + 0.32 * wa + 0.18 * wb;
            let warp = (field::fbm(x * width / 220. + t * 0.18, t * 0.11) - 0.5) * 0.68
                + (wa * 0.65 + wb * 0.35) * 0.24;
            let detail = field::fbm(x * width / 90. - t * 0.21, 3. + t * 0.14) - 0.5;
            let h = (up / self.reach + 0.36 * warp + 0.11 * detail).max(0.);
            let n = field::fbm(5.4 * x + warp + t * 0.16, 3.6 * up + detail + t * 0.16);
            let wing = (-((x - 0.5).abs() - 0.33).powi(2) / 0.0196).exp();

            let focus = smooth((self.light - 0.06) / 0.46);
            let density = if conversation {
                let diffuse = 0.76 * (-(2.75 + 0.7 * focus) * h * h).exp()
                    + 0.24 * (-(2.25 - 0.1 * focus) * h).exp();
                let floor = (-4.5 * up).exp()
                    * 0.18
                    * (0.15 + 0.85 * focus)
                    * (1. - smooth((up / self.reach - 0.6) / 0.7));
                (diffuse * (0.78 + 0.4 * wave) + floor)
                    * (0.56 + 0.44 * smooth(edge / 0.16))
                    * (1. + 0.16 * wing)
            } else {
                (-4. * h * h).exp() * (0.76 + 0.42 * wave) * (0.35 + 0.65 * smooth(edge / 0.3))
            };
            let halo = (1. - (-1.8 * density).exp()) / 0.835;
            let phase = if conversation {
                ((x + 0.055 * (x * std::f32::consts::TAU).sin()) * 0.85 + t * 0.11 + 0.18 * n)
                    .fract()
                    * 4.
            } else {
                (x * 0.9 + t * 0.15 + 0.22 * n).fract() * 4.
            };
            let base_phase = phase * 0.25;
            let prism_phase = if conversation {
                (x + 0.055 * (x * std::f32::consts::TAU).sin())
                    * if self.blue_base { 0.78 } else { 1.05 }
                    - t * 0.11
                    + if self.blue_base { 0.06 } else { 0. }
                    + 0.31 * n
                    + 0.24 * y
                    + 0.1 * warp
            } else {
                x * 1.18 - t * 0.18 + 0.28 * n + 0.14 * y
            };
            let cycle = |ramp: &[u32], phase: f32| {
                let p = phase.rem_euclid(1.) * ramp.len() as f32;
                let k = p as usize % ramp.len();
                let a = rgb3(ramp[k]);
                let b = rgb3(ramp[(k + 1) % ramp.len()]);
                let f = smooth(p.fract());
                if self.dark {
                    linear_mix(a, b, f)
                } else {
                    mix(a, b, f)
                }
            };
            let [a, b, c0, d] = self.spectrum.map(rgb3);
            let pulse = |ph: f32| 0.5 + 0.5 * (ph * std::f32::consts::TAU).sin();
            let sw = 0.5 + 0.5 * (x * 3.1 + t * 0.48 + 1.3 * n).sin();
            let ink = |ph: f32| {
                let w = pulse(ph);
                if self.tinted {
                    let gain = if 0.2126 * a[0] + 0.7152 * a[1] + 0.0722 * a[2] > 193.8 {
                        0.76
                    } else {
                        1.
                    };
                    return mix(a, b, (w + sw) * 0.5).map(|v| v * gain);
                }
                match o.tone {
                    0 if self.warm_base => mix(
                        rgb3(0xc25934),
                        mix(rgb3(0xd97706), rgb3(0xa23f24), sw),
                        0.45 + 0.45 * w,
                    ),
                    0 => cycle(&[0x2563eb, 0x7c3aed, 0xea4335, 0xd97706, 0x0284c7], ph),
                    1 => mix(rgb3(0x2563eb), rgb3(0x0284c7), sw),
                    2 => mix(rgb3(0x7c3aed), rgb3(0x4f46e5), w),
                    3 => mix(rgb3(0xd97706), rgb3(0xb45309), w),
                    _ => mix(rgb3(0x445166), rgb3(0x6a7991), (w + sw) * 0.5),
                }
            };
            let prism_color = |ph: f32| {
                if !self.dark {
                    return ink(ph);
                }
                let pair =
                    |l, r| linear_mix(l, r, 0.5 + 0.5 * (ph * std::f32::consts::TAU + 1.1).sin());
                if self.tinted {
                    return pair(c0, d);
                }
                match o.tone {
                    0 if self.warm_base => cycle(&[0xdb6940, 0xf29e40, 0xf5c263, 0xb5543d], ph),
                    0 => cycle(
                        &[0x3f7de0, 0x8764c8, 0xce586c, 0x7e68d4, 0x4aa4d8, 0x2d9a82],
                        ph,
                    ),
                    1 => pair(rgb3(0x4285f4), rgb3(0x5cc6fc)),
                    2 => pair(rgb3(0x9b72cb), rgb3(0xb58ff5)),
                    3 => pair(rgb3(0xf2b84b), rgb3(0xeeae5d)),
                    _ => pair(rgb3(0x9ea8b9), rgb3(0xd8e0ed)),
                }
            };
            let tint = prism_color(prism_phase);
            let jut = smooth((warp + 0.24) / 0.5);
            let light = if !self.dark {
                let wash = if !self.tinted && !self.warm_base && o.tone == 0 {
                    mix(rgb3(0x2563eb), rgb3(0x0284c7), sw)
                } else {
                    ink(base_phase)
                };
                mix(
                    wash,
                    tint,
                    ((0.48 + 0.46 * self.prism) * (0.58 + 0.42 * (0.48 + 0.52 * jut))).min(0.94),
                )
            } else {
                let f = pulse(base_phase);
                let base = if self.tinted {
                    linear_mix(a.map(|v| v * 0.86), b.map(|v| v * 0.92), f)
                } else {
                    match o.tone {
                        0 if self.warm_base => linear_mix(rgb3(0x8a4530), rgb3(0xbd7042), f),
                        0 | 1 => cycle(&[0x3186ff, 0x2d7be6, 0x5cc6fc, 0x89d0fd], base_phase),
                        2 => linear_mix(rgb3(0x705cd1), rgb3(0x9b72cb), f),
                        3 => linear_mix(rgb3(0xd18b33), rgb3(0xf2b84b), f),
                        _ => linear_mix(rgb3(0x9ea8b9), rgb3(0xd8e0ed), f),
                    }
                };
                if conversation {
                    base
                } else {
                    let wing =
                        smooth((halo - 0.04) / 0.30) * (1. - 0.18 * smooth((halo - 0.76) / 0.23));
                    mix(base, tint, (self.prism * 1.45).min(1.))
                        .map(|v| v * (0.86 + 0.28 * wing * (0.62 + 0.38 * jut)))
                }
            };
            let lum = |v: Color| 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
            let light = if conversation {
                let lin = |col: Color| col.map(|v| (v / 255.).powi(2));
                let base = lin(light);
                let secondary = lin(tint);
                let pm = smooth(self.prism);
                let warm = ((secondary[0]
                    - secondary[2].max(if self.blue_base {
                        secondary[1] * 0.82
                    } else {
                        0.
                    }))
                    * 1.65)
                    .clamp(0., 1.);
                let b = mix(
                    base,
                    [1.14, 0.94, 0.66].map(|v| v * lum(base)),
                    warm * smooth((pm - 0.04) / 0.48),
                );
                let purity =
                    0.82 + 0.14 * smooth((self.light * 0.55 + self.prism * 0.45 - 0.25) / 0.67);
                mix(b, mix([lum(secondary); 3], secondary, purity), pm).map(|v| 255. * v.sqrt())
            } else {
                light
            };
            let opacity = if o.wallpaper != 0 { 0.52 * 0.46 } else { 0.52 };
            let breath = if self.dark {
                0.68 + 0.56 * self.breath
            } else {
                1.02 + 0.6 * self.breath
            };
            let intensity = self.light * opacity * mask * breath;
            c = mix(c, light, halo * intensity);
            if self.surge > 0. {
                let sp = 0.58 * self.surge;
                let dx = 2. * x - 1.;
                let crest = 1.15 * (1. - (1. - sp).powf(1.45)) - 0.15 * dx * dx + 0.06 * warp;
                let dy = up / self.reach - crest;
                let envelope = (sp * std::f32::consts::PI).sin() * (1. - 0.32 * sp);
                let arc = (-dy * dy * if dy >= 0. { 24. } else { 5.2 }).exp()
                    * envelope
                    * smooth(edge / 0.22);
                let color = prism_color(prism_phase + (dy - sp * 0.35) * 1.3);
                let lead = if self.tinted {
                    mix(rgb3(self.spectrum[0]), [255.; 3], 0.35)
                } else if self.warm_base {
                    rgb3(0xeeae5d)
                } else if o.tone == 4 {
                    rgb3(0xd8e0ed)
                } else {
                    rgb3(0x5cc6fc)
                };
                let crest = mix(lead, color, 0.62);
                let color = if conversation {
                    crest.map(|v| (v * 1.12).min(255.))
                } else {
                    crest
                };
                c = mix(
                    c,
                    color,
                    intensity * arc * if conversation { 0.68 } else { 0.78 },
                );
            }
        }
        c
    }
    // Return the length of the solid prefix, in source rows.
    fn raster_light(&self, out: &mut Backdrop, w: f32, h: f32, o: Optics) -> usize {
        out.width = (w.ceil() as usize).clamp(8, 1920);
        out.height = (h.ceil() as usize).clamp(4, 1080);
        let total = out.width * out.height;
        out.pixels.resize(total, self.base);
        if self.light <= 0. {
            out.pixels.fill(self.base);
            return out.height;
        }
        let t = self.drift;
        let [width, height] = self.extent;
        let band = height.min(if self.reading { 340. } else { 540. });
        let smooth = |x: f32| {
            let x = x.clamp(0., 1.);
            x * x * (3. - 2. * x)
        };
        let conversation = self.reading && self.dark;
        let surge = 0.58 * self.surge;
        let (lo, hi) = if conversation {
            (1.08, 1.72)
        } else {
            (1.15, 1.58)
        };
        let focus = smooth((self.light - 0.06) / 0.46);
        let opacity = if o.wallpaper != 0 { 0.52 * 0.46 } else { 0.52 };
        let breath = if self.dark {
            0.68 + 0.56 * self.breath
        } else {
            1.02 + 0.6 * self.breath
        };
        let [a, b, c0, d] = self.spectrum.map(rgb3);
        let tint_gain = if 0.2126 * a[0] + 0.7152 * a[1] + 0.0722 * a[2] > 193.8 {
            0.76
        } else {
            1.
        };
        let edge_span = (width * 0.14).min(190.);
        let sp = surge;
        let envelope = if self.surge > 0. {
            (sp * std::f32::consts::PI).sin() * (1. - 0.32 * sp)
        } else {
            0.
        };
        let lead = if self.tinted {
            mix(rgb3(self.spectrum[0]), [255.; 3], 0.35)
        } else if self.warm_base {
            rgb3(0xeeae5d)
        } else if o.tone == 4 {
            rgb3(0xd8e0ed)
        } else {
            rgb3(0x5cc6fc)
        };

        #[derive(Clone, Copy)]
        struct SkyCol {
            x: f32,
            edge_mask: f32,
            edge_smooth: f32,
            wave: f32,
            warp: f32,
            detail: f32,
            wing: f32,
            x_sin: f32,
            jut: f32,
            crest: f32,
            surge_edge: f32,
        }
        let cols: Vec<SkyCol> = (0..out.width)
            .map(|col| {
                let x = col as f32 / (out.width - 1) as f32;
                let edge = x.min(1. - x);
                let wa = (x * 5.2 - t * 0.68).sin();
                let wb = (x * 8.6 + t * 0.46 + 1.4).sin();
                let wave = 0.5 + 0.32 * wa + 0.18 * wb;
                let warp = (field::fbm(x * width / 220. + t * 0.18, t * 0.11) - 0.5) * 0.68
                    + (wa * 0.65 + wb * 0.35) * 0.24;
                let detail = field::fbm(x * width / 90. - t * 0.21, 3. + t * 0.14) - 0.5;
                let wing = (-((x - 0.5).abs() - 0.33).powi(2) / 0.0196).exp();
                let dx = 2. * x - 1.;
                SkyCol {
                    x,
                    edge_mask: (edge * width / edge_span).min(1.),
                    edge_smooth: if conversation {
                        0.56 + 0.44 * smooth(edge / 0.16)
                    } else {
                        0.35 + 0.65 * smooth(edge / 0.3)
                    },
                    wave,
                    warp,
                    detail,
                    wing,
                    x_sin: x + 0.055 * (x * std::f32::consts::TAU).sin(),
                    jut: smooth((warp + 0.24) / 0.5),
                    crest: if self.surge > 0. {
                        1.15 * (1. - (1. - sp).powf(1.45)) - 0.15 * dx * dx + 0.06 * warp
                    } else {
                        0.
                    },
                    surge_edge: if self.surge > 0. {
                        smooth(edge / 0.22)
                    } else {
                        0.
                    },
                }
            })
            .collect();

        let cycle = |ramp: &[u32], phase: f32| {
            let p = phase.rem_euclid(1.) * ramp.len() as f32;
            let k = p as usize % ramp.len();
            let ca = rgb3(ramp[k]);
            let cb = rgb3(ramp[(k + 1) % ramp.len()]);
            let f = smooth(p.fract());
            if self.dark {
                linear_mix(ca, cb, f)
            } else {
                mix(ca, cb, f)
            }
        };
        let pulse = |ph: f32| 0.5 + 0.5 * (ph * std::f32::consts::TAU).sin();
        let lum = |v: Color| 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
        let pm = smooth(self.prism);
        let purity = 0.82 + 0.14 * smooth((self.light * 0.55 + self.prism * 0.45 - 0.25) / 0.67);
        let warm_gate = smooth((pm - 0.04) / 0.48);

        let mut solid_rows = 0;
        for row in 0..out.height {
            let y_norm = row as f32 / (out.height - 1) as f32;
            let up = (1. - y_norm) * height / band;
            let row_out = &mut out.pixels[row * out.width..(row + 1) * out.width];
            if up >= 1. {
                row_out.fill(self.base);
                solid_rows += 1;
                continue;
            }
            let up_reach = up / self.reach;
            let y_scaled = up_reach - self.stretch * 0.25;
            let top = (1. - smooth((y_scaled - lo - 0.14 * surge) / (hi - lo + 0.08 * surge)))
                * if conversation {
                    1. - smooth((up - 0.68) / 0.31)
                } else {
                    1.
                };
            let row_mask = top * (2. * (1. - up)).min(1.);
            let floor = if conversation {
                (-4.5 * up).exp()
                    * 0.18
                    * (0.15 + 0.85 * focus)
                    * (1. - smooth((up_reach - 0.6) / 0.7))
            } else {
                0.
            };
            let row_intensity = self.light * opacity * row_mask * breath;
            for (dst, col) in row_out.iter_mut().zip(&cols) {
                let x = col.x;
                let warp = col.warp;
                let detail = col.detail;
                let h = (up_reach + 0.36 * warp + 0.11 * detail).max(0.);
                let n = field::fbm(5.4 * x + warp + t * 0.16, 3.6 * up + detail + t * 0.16);
                let density = if conversation {
                    let diffuse = 0.76 * (-(2.75 + 0.7 * focus) * h * h).exp()
                        + 0.24 * (-(2.25 - 0.1 * focus) * h).exp();
                    (diffuse * (0.78 + 0.4 * col.wave) + floor)
                        * col.edge_smooth
                        * (1. + 0.16 * col.wing)
                } else {
                    (-4. * h * h).exp() * (0.76 + 0.42 * col.wave) * col.edge_smooth
                };
                let halo = (1. - (-1.8 * density).exp()) / 0.835;
                let phase = if conversation {
                    (col.x_sin * 0.85 + t * 0.11 + 0.18 * n).fract() * 4.
                } else {
                    (x * 0.9 + t * 0.15 + 0.22 * n).fract() * 4.
                };
                let base_phase = phase * 0.25;
                let prism_phase = if conversation {
                    col.x_sin * if self.blue_base { 0.78 } else { 1.05 }
                        - t * 0.11
                        + if self.blue_base { 0.06 } else { 0. }
                        + 0.31 * n
                        + 0.24 * y_scaled
                        + 0.1 * warp
                } else {
                    x * 1.18 - t * 0.18 + 0.28 * n + 0.14 * y_scaled
                };
                let sw = 0.5 + 0.5 * (x * 3.1 + t * 0.48 + 1.3 * n).sin();
                let ink = |ph: f32| {
                    let w = pulse(ph);
                    if self.tinted {
                        return mix(a, b, (w + sw) * 0.5).map(|v| v * tint_gain);
                    }
                    match o.tone {
                        0 if self.warm_base => mix(
                            rgb3(0xc25934),
                            mix(rgb3(0xd97706), rgb3(0xa23f24), sw),
                            0.45 + 0.45 * w,
                        ),
                        0 => cycle(&[0x2563eb, 0x7c3aed, 0xea4335, 0xd97706, 0x0284c7], ph),
                        1 => mix(rgb3(0x2563eb), rgb3(0x0284c7), sw),
                        2 => mix(rgb3(0x7c3aed), rgb3(0x4f46e5), w),
                        3 => mix(rgb3(0xd97706), rgb3(0xb45309), w),
                        _ => mix(rgb3(0x445166), rgb3(0x6a7991), (w + sw) * 0.5),
                    }
                };
                let prism_color = |ph: f32| {
                    if !self.dark {
                        return ink(ph);
                    }
                    let pair = |l, r| {
                        linear_mix(l, r, 0.5 + 0.5 * (ph * std::f32::consts::TAU + 1.1).sin())
                    };
                    if self.tinted {
                        return pair(c0, d);
                    }
                    match o.tone {
                        0 if self.warm_base => cycle(&[0xdb6940, 0xf29e40, 0xf5c263, 0xb5543d], ph),
                        0 => cycle(
                            &[0x3f7de0, 0x8764c8, 0xce586c, 0x7e68d4, 0x4aa4d8, 0x2d9a82],
                            ph,
                        ),
                        1 => pair(rgb3(0x4285f4), rgb3(0x5cc6fc)),
                        2 => pair(rgb3(0x9b72cb), rgb3(0xb58ff5)),
                        3 => pair(rgb3(0xf2b84b), rgb3(0xeeae5d)),
                        _ => pair(rgb3(0x9ea8b9), rgb3(0xd8e0ed)),
                    }
                };
                let tint = prism_color(prism_phase);
                let light = if !self.dark {
                    let wash = if !self.tinted && !self.warm_base && o.tone == 0 {
                        mix(rgb3(0x2563eb), rgb3(0x0284c7), sw)
                    } else {
                        ink(base_phase)
                    };
                    mix(
                        wash,
                        tint,
                        ((0.48 + 0.46 * self.prism) * (0.58 + 0.42 * (0.48 + 0.52 * col.jut)))
                            .min(0.94),
                    )
                } else {
                    let f = pulse(base_phase);
                    let base = if self.tinted {
                        linear_mix(a.map(|v| v * 0.86), b.map(|v| v * 0.92), f)
                    } else {
                        match o.tone {
                            0 if self.warm_base => linear_mix(rgb3(0x8a4530), rgb3(0xbd7042), f),
                            0 | 1 => cycle(&[0x3186ff, 0x2d7be6, 0x5cc6fc, 0x89d0fd], base_phase),
                            2 => linear_mix(rgb3(0x705cd1), rgb3(0x9b72cb), f),
                            3 => linear_mix(rgb3(0xd18b33), rgb3(0xf2b84b), f),
                            _ => linear_mix(rgb3(0x9ea8b9), rgb3(0xd8e0ed), f),
                        }
                    };
                    if conversation {
                        base
                    } else {
                        let wing = smooth((halo - 0.04) / 0.30)
                            * (1. - 0.18 * smooth((halo - 0.76) / 0.23));
                        mix(base, tint, (self.prism * 1.45).min(1.))
                            .map(|v| v * (0.86 + 0.28 * wing * (0.62 + 0.38 * col.jut)))
                    }
                };
                let light = if conversation {
                    let lin = |col: Color| col.map(|v| (v / 255.).powi(2));
                    let base = lin(light);
                    let secondary = lin(tint);
                    let warm = ((secondary[0]
                        - secondary[2].max(if self.blue_base {
                            secondary[1] * 0.82
                        } else {
                            0.
                        }))
                        * 1.65)
                        .clamp(0., 1.);
                    let b = mix(
                        base,
                        [1.14, 0.94, 0.66].map(|v| v * lum(base)),
                        warm * warm_gate,
                    );
                    mix(b, mix([lum(secondary); 3], secondary, purity), pm)
                        .map(|v| 255. * v.sqrt())
                } else {
                    light
                };
                let intensity = row_intensity * col.edge_mask;
                let mut c = mix(self.base, light, halo * intensity);
                if self.surge > 0. {
                    let dy = up_reach - col.crest;
                    let arc = (-dy * dy * if dy >= 0. { 24. } else { 5.2 }).exp()
                        * envelope
                        * col.surge_edge;
                    let color = prism_color(prism_phase + (dy - sp * 0.35) * 1.3);
                    let crest = mix(lead, color, 0.62);
                    let color = if conversation {
                        crest.map(|v| (v * 1.12).min(255.))
                    } else {
                        crest
                    };
                    c = mix(
                        c,
                        color,
                        intensity * arc * if conversation { 0.68 } else { 0.78 },
                    );
                }
                *dst = c;
            }
        }
        solid_rows
    }
}

fn workers(pixels: usize) -> usize {
    if pixels < 32_768 {
        return 1;
    }
    super::super::draw_pool().map_or(1, rayon::ThreadPool::current_num_threads)
}

// Only called when workers() found a pool with at least two threads.
fn draw_scope<'scope>(draw: impl FnOnce(&rayon::Scope<'scope>)) {
    super::super::draw_pool().expect("parallel workers").in_place_scope(draw);
}

fn linear_mix(a: Color, b: Color, f: f32) -> Color {
    mix(a.map(|v| v * v), b.map(|v| v * v), f).map(f32::sqrt)
}
// Render the wallpaper and horizon once before refraction. Keep the blur and
// optical displacement off the text surface, including during IME composition.
#[derive(Default)]
struct Backdrop {
    pixels: Vec<Color>,
    width: usize,
    height: usize,
}
impl Backdrop {
    #[cfg(test)]
    fn raster(&mut self, w: f32, h: f32, mut sample: impl FnMut(f32, f32) -> Color) {
        self.width = (w.ceil() as usize).clamp(8, 1920);
        self.height = (h.ceil() as usize).clamp(4, 1080);
        let total = self.width * self.height;
        self.pixels.resize(total, [0.; 3]);
        let wm1 = (self.width - 1) as f32;
        let hm1 = (self.height - 1) as f32;
        for y in 0..self.height {
            let v = y as f32 / hm1;
            let row = &mut self.pixels[y * self.width..(y + 1) * self.width];
            for (x, dst) in row.iter_mut().enumerate() {
                *dst = sample(x as f32 / wm1, v);
            }
        }
    }
    fn raster_par(&mut self, w: f32, h: f32, sample: impl Fn(f32, f32) -> Color + Sync) {
        self.width = (w.ceil() as usize).clamp(8, 1920);
        self.height = (h.ceil() as usize).clamp(4, 1080);
        let width = self.width;
        let height = self.height;
        let total = width * height;
        self.pixels.resize(total, [0.; 3]);
        let wm1 = (width - 1) as f32;
        let hm1 = (height - 1) as f32;
        let n_threads = workers(total);
        if n_threads <= 1 {
            for y in 0..height {
                let v = y as f32 / hm1;
                let row = &mut self.pixels[y * width..(y + 1) * width];
                for (x, dst) in row.iter_mut().enumerate() {
                    *dst = sample(x as f32 / wm1, v);
                }
            }
            return;
        }
        let rows_per = height.div_ceil(n_threads);
        draw_scope(|s| {
            for (chunk_idx, chunk) in self.pixels.chunks_mut(rows_per * width).enumerate() {
                let y0 = chunk_idx * rows_per;
                let sample = &sample;
                s.spawn(move |_| {
                    for (local_y, row) in chunk.chunks_exact_mut(width).enumerate() {
                        let v = (y0 + local_y) as f32 / hm1;
                        for (x, dst) in row.iter_mut().enumerate() {
                            *dst = sample(x as f32 / wm1, v);
                        }
                    }
                });
            }
        });
    }
    // Filter an overscanned image so crop edges include the scene beyond the window.
    fn crop(&mut self, x: f32, y: f32) {
        let x = (x.round() as usize).min((self.width - 2) / 2);
        let y = (y.round() as usize).min((self.height - 2) / 2);
        let width = self.width - 2 * x;
        let height = self.height - 2 * y;
        for row in 0..height {
            let start = (y + row) * self.width + x;
            self.pixels.copy_within(start..start + width, row * width);
        }
        self.width = width;
        self.height = height;
        self.pixels.truncate(width * height);
    }
    // Blur only the requested rows. The title strip is extended past the
    // divider before filtering, so its bottom samples the wallpaper below it.
    fn soften(&mut self, rows: usize, sigma: f32, saturation: f32) {
        let mut tmp = Vec::new();
        self.soften_with(rows, sigma, saturation, &mut tmp);
    }
    fn soften_with(&mut self, rows: usize, sigma: f32, saturation: f32, tmp: &mut Vec<Color>) {
        // SVG Gaussian blur approximation. Alternate the half-pixel centres
        // of even box widths, then finish with a centred odd pass.
        let d = (sigma * (2. * std::f32::consts::PI).sqrt() * 0.75)
            .round()
            .max(1.) as usize;
        let r = d / 2;
        let passes = if d.is_multiple_of(2) {
            [(r, r - 1), (r - 1, r), (r, r)]
        } else {
            [(r, r); 3]
        };
        let width = self.width;
        let active_len = rows * width;
        if active_len == 0 {
            return;
        }
        let apply_sat = (saturation - 1.).abs() > 1e-6;
        let sat_delta = saturation - 1.;
        let active_passes: [(usize, usize); 3] = passes;
        let any_blur = active_passes.iter().any(|&(l, r)| l + r > 0);
        if !any_blur {
            if apply_sat {
                for c in &mut self.pixels[..active_len] {
                    let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                    *c = c.map(|v| v + (v - l) * sat_delta);
                }
            }
            return;
        }
        let n_threads = workers(active_len);

        // 1. Horizontal passes: contiguous scanlines, parallelized across row chunks.
        let run_h_chunk = |chunk: &mut [Color]| {
            let mut scratch = vec![[0.; 3]; width];
            for row in chunk.chunks_exact_mut(width) {
                for (left, right) in active_passes {
                    if left + right == 0 {
                        continue;
                    }
                    scratch.copy_from_slice(row);
                    let inv = 1. / (left + right + 1) as f32;
                    let mut sum = scratch[0].map(|v| v * left as f32);
                    for i in 0..=right {
                        let s = scratch[i.min(width - 1)];
                        sum[0] += s[0];
                        sum[1] += s[1];
                        sum[2] += s[2];
                    }
                    for i in 0..width {
                        row[i] = [sum[0] * inv, sum[1] * inv, sum[2] * inv];
                        let add = scratch[(i + right + 1).min(width - 1)];
                        let sub = scratch[i.saturating_sub(left)];
                        sum[0] += add[0] - sub[0];
                        sum[1] += add[1] - sub[1];
                        sum[2] += add[2] - sub[2];
                    }
                }
            }
        };
        if n_threads <= 1 {
            run_h_chunk(&mut self.pixels[..active_len]);
        } else {
            let rows_per = rows.div_ceil(n_threads);
            draw_scope(|s| {
                for chunk in self.pixels[..active_len].chunks_mut(rows_per * width) {
                    s.spawn(move |_| run_h_chunk(chunk));
                }
            });
        }

        // 2. Vertical passes: row-major L1-tiled column strips (zero strided cache misses).
        // Each vertical pass writes into a ping-pong buffer; fuse saturation on the final pass.
        tmp.resize(active_len, [0.; 3]);
        let run_v_pass = |src: &[Color],
                          dst: &mut [Color],
                          left: usize,
                          right: usize,
                          fuse_sat: bool| {
            const TILE: usize = 64;
            let inv = 1. / (left + right + 1) as f32;
            let process_band = |dst_ptr: usize, c_start: usize, c_end: usize| {
                let mut sums = [[0f32; 3]; TILE];
                let mut c0 = c_start;
                while c0 < c_end {
                    let tw = (c_end - c0).min(TILE);
                    let r0 = &src[c0..c0 + tw];
                    for k in 0..tw {
                        sums[k] = [
                            r0[k][0] * left as f32,
                            r0[k][1] * left as f32,
                            r0[k][2] * left as f32,
                        ];
                    }
                    for r in 0..=right {
                        let rr = r.min(rows - 1) * width + c0;
                        let srow = &src[rr..rr + tw];
                        for k in 0..tw {
                            sums[k][0] += srow[k][0];
                            sums[k][1] += srow[k][1];
                            sums[k][2] += srow[k][2];
                        }
                    }
                    // SAFETY: each thread owns a disjoint column range [c_start..c_end]
                    // across all rows 0..rows, so dst[r * width + c0 + k] never aliases.
                    let dst_base = dst_ptr as *mut Color;
                    for r in 0..rows {
                        let out_off = r * width + c0;
                        let add_off = (r + right + 1).min(rows - 1) * width + c0;
                        let sub_off = r.saturating_sub(left) * width + c0;
                        let add_row = &src[add_off..add_off + tw];
                        let sub_row = &src[sub_off..sub_off + tw];
                        for k in 0..tw {
                            let mut c = [sums[k][0] * inv, sums[k][1] * inv, sums[k][2] * inv];
                            if fuse_sat {
                                let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                                c = [
                                    c[0] + (c[0] - l) * sat_delta,
                                    c[1] + (c[1] - l) * sat_delta,
                                    c[2] + (c[2] - l) * sat_delta,
                                ];
                            }
                            unsafe {
                                *dst_base.add(out_off + k) = c;
                            }
                            sums[k][0] += add_row[k][0] - sub_row[k][0];
                            sums[k][1] += add_row[k][1] - sub_row[k][1];
                            sums[k][2] += add_row[k][2] - sub_row[k][2];
                        }
                    }
                    c0 += tw;
                }
            };
            let dst_addr = dst.as_mut_ptr() as usize;
            if n_threads <= 1 || width < 128 {
                process_band(dst_addr, 0, width);
            } else {
                let cols_per = width.div_ceil(n_threads).max(TILE);
                draw_scope(|s| {
                    let mut c = 0;
                    while c < width {
                        let c_end = (c + cols_per).min(width);
                        s.spawn(move |_| process_band(dst_addr, c, c_end));
                        c = c_end;
                    }
                });
            }
        };

        let last_blur_idx = active_passes
            .iter()
            .rposition(|&(l, r)| l + r > 0)
            .unwrap();
        let mut in_tmp = false;
        for (idx, (left, right)) in active_passes.into_iter().enumerate() {
            if left + right == 0 {
                continue;
            }
            let fuse_sat = apply_sat && idx == last_blur_idx;
            if !in_tmp {
                run_v_pass(&self.pixels[..active_len], &mut tmp[..active_len], left, right, fuse_sat);
            } else {
                run_v_pass(&tmp[..active_len], &mut self.pixels[..active_len], left, right, fuse_sat);
            }
            in_tmp = !in_tmp;
        }
        if in_tmp {
            if rows == self.height && tmp.len() == self.pixels.len() {
                std::mem::swap(&mut self.pixels, tmp);
            } else {
                self.pixels[..active_len].copy_from_slice(&tmp[..active_len]);
            }
        }
    }
    // Use the same separable Gaussian for every editor size. Only the
    // cropped source is convolved, and it is reused across pointer frames.
    fn lens_blur(&mut self) {
        const R: usize = 14;
        static KERNEL: std::sync::OnceLock<[f32; R + 1]> = std::sync::OnceLock::new();
        let kernel = KERNEL.get_or_init(|| {
            let k: [f32; R + 1] = std::array::from_fn(|i| (-0.5 * (i as f32 / 4.5).powi(2)).exp());
            let sum = 2. * k.iter().sum::<f32>() - k[0];
            k.map(|v| v / sum)
        });
        let w = self.width;
        let h = self.height;
        // 1. Horizontal Gaussian convolution on contiguous scanlines.
        let mut horiz = vec![[0f32; 3]; w * h];
        let run_h = |src_chunk: &[Color], dst_chunk: &mut [Color]| {
            let mut line = vec![[0f32; 3]; w + 2 * R];
            for (src_row, dst_row) in src_chunk
                .chunks_exact(w)
                .zip(dst_chunk.chunks_exact_mut(w))
            {
                for (j, p) in line.iter_mut().enumerate() {
                    *p = src_row[j.saturating_sub(R).min(w - 1)];
                }
                for j in 0..w {
                    let mut c = [
                        line[j + R][0] * kernel[0],
                        line[j + R][1] * kernel[0],
                        line[j + R][2] * kernel[0],
                    ];
                    for d in 1..=R {
                        let (l, r) = (line[j + R - d], line[j + R + d]);
                        let kd = kernel[d];
                        c[0] += (l[0] + r[0]) * kd;
                        c[1] += (l[1] + r[1]) * kd;
                        c[2] += (l[2] + r[2]) * kd;
                    }
                    dst_row[j] = c;
                }
            }
        };
        let n_threads = if w * h >= 12_000 { workers(w * h).min(4) } else { 1 };
        if n_threads <= 1 {
            run_h(&self.pixels, &mut horiz);
        } else {
            let rows_per = h.div_ceil(n_threads);
            draw_scope(|s| {
                for (sc, dc) in self
                    .pixels
                    .chunks(rows_per * w)
                    .zip(horiz.chunks_mut(rows_per * w))
                {
                    s.spawn(move |_| run_h(sc, dc));
                }
            });
        }
        // 2. Vertical Gaussian convolution in row-major order (sequential memory reads)
        // with fused 1.22 saturation.
        let run_v = |y0: usize, dst_chunk: &mut [Color]| {
            let horiz_ref = &horiz;
            for (local_y, dst_row) in dst_chunk.chunks_exact_mut(w).enumerate() {
                let y = y0 + local_y;
                let center_row = &horiz_ref[y * w..(y + 1) * w];
                let k0 = kernel[0];
                for x in 0..w {
                    dst_row[x] = [
                        center_row[x][0] * k0,
                        center_row[x][1] * k0,
                        center_row[x][2] * k0,
                    ];
                }
                for d in 1..=R {
                    let yl = y.saturating_sub(d);
                    let yr = (y + d).min(h - 1);
                    let rl = &horiz_ref[yl * w..(yl + 1) * w];
                    let rr = &horiz_ref[yr * w..(yr + 1) * w];
                    let kd = kernel[d];
                    for x in 0..w {
                        dst_row[x][0] += (rl[x][0] + rr[x][0]) * kd;
                        dst_row[x][1] += (rl[x][1] + rr[x][1]) * kd;
                        dst_row[x][2] += (rl[x][2] + rr[x][2]) * kd;
                    }
                }
                for c in dst_row.iter_mut() {
                    let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                    c[0] = (c[0] + (c[0] - lum) * 0.22).clamp(0., 255.);
                    c[1] = (c[1] + (c[1] - lum) * 0.22).clamp(0., 255.);
                    c[2] = (c[2] + (c[2] - lum) * 0.22).clamp(0., 255.);
                }
            }
        };
        if n_threads <= 1 {
            run_v(0, &mut self.pixels);
        } else {
            let rows_per = h.div_ceil(n_threads);
            draw_scope(|s| {
                for (chunk_idx, dc) in self.pixels.chunks_mut(rows_per * w).enumerate() {
                    let y0 = chunk_idx * rows_per;
                    let run_v = &run_v;
                    s.spawn(move |_| run_v(y0, dc));
                }
            });
        }
    }
    fn sample(&self, u: f32, v: f32) -> Color {
        self.sample_at(Self::axis(u, self.width), Self::axis(v, self.height))
    }
    #[inline]
    fn axis(t: f32, size: usize) -> (usize, f32) {
        let pos = t.clamp(0., 1.) * (size - 1) as f32;
        let i = (pos as usize).min(size - 2);
        (i, pos - i as f32)
    }
    #[inline]
    fn sample_at(&self, (col, fx): (usize, f32), (row, fy): (usize, f32)) -> Color {
        let line = |r| {
            let i: usize = r * self.width + col;
            mix(self.pixels[i], self.pixels[i + 1], fx)
        };
        mix(line(row), line(row + 1), fy)
    }
}

// Positions are radial stops. Wallpaper highlights and the neutral reflection
// use different ramps from the six fixed accent families.
struct Rim {
    points: [(f32, Color, f32); 6],
    gain: f32,
    layered: bool,
}
impl Rim {
    fn new(sky: &Sky, o: Optics, warm: bool) -> Self {
        let dark = sky.dark;
        let [a, b, c, d] = sky.spectrum.map(rgb3);
        let tinted = sky.tinted;
        let white = [255.; 3];
        let points = if tinted {
            [
                (0., white, 0.98),
                (0.1, a, 1.),
                (0.34, b, 1.),
                (0.60, c, 1.),
                (0.85, d, 1.),
                (1., d, 0.),
            ]
        } else if dark && o.wallpaper != 0 {
            let last = rgb3(0xb6c4da);
            [
                (0., white, 0.98),
                (0.26, rgb3(0xdae2f0), 0.62),
                (0.6, last, 0.38),
                (1., last, 0.),
                (1., last, 0.),
                (1., last, 0.),
            ]
        } else if o.tone == 0 && !warm {
            if dark {
                [
                    (0., white, 0.96),
                    (0.24, a, 1.),
                    (0.50, b, 1.),
                    (0.74, c, 1.),
                    (0.92, d, 1.),
                    (1., d, 0.),
                ]
            } else {
                let end = rgb3(0xd97706);
                [
                    (0., a, 1.),
                    (0.24, b, 1.),
                    (0.5, c, 1.),
                    (0.76, d, 1.),
                    (0.92, end, 1.),
                    (1., end, 0.),
                ]
            }
        } else {
            let mid = match o.tone {
                0 => [0.26, 0.54, 0.82],
                4 => [0.28, 0.60, 0.88],
                _ => [0.26, 0.56, 0.86],
            };
            let start = rgb3([0xfff6ee, 0xf0f9ff, 0xf5f3ff, 0xfffbeb, 0xf8fafc][o.tone]);
            let (first, second, third, last) = if dark { (start, a, b, c) } else { (a, b, c, d) };
            [
                (
                    0.,
                    first,
                    if dark {
                        [0.95, 0.96, 0.95, 0.95, 0.92][o.tone]
                    } else {
                        1.
                    },
                ),
                (mid[0], second, 1.),
                (mid[1], third, 1.),
                (mid[2], last, 1.),
                (1., last, 0.),
                (1., last, 0.),
            ]
        };
        Self {
            points,
            layered: dark && tinted && o.material == 0,
            gain: (if o.tone == 4 { 0.58 } else { 1. }) * if dark { 1. } else { 0.86 },
        }
    }
    fn at(&self, r: f32) -> (Color, f32) {
        if r >= 1. {
            return (self.points[5].1, 0.);
        }
        let i = self.points[1..].iter().take_while(|p| p.0 < r).count();
        let (x, a, l) = self.points[i];
        let (y, b, h) = self.points[i + 1];
        let t = (r - x) / (y - x);
        (mix(a, b, t), (l + (h - l) * t) * self.gain)
    }
}

fn perimeter(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let r = r.min(w * 0.5).min(h * 0.5);
    let (u, v) = (w - 2. * r, h - 2. * r);
    let q = r * std::f32::consts::FRAC_PI_2;
    let len = 2. * (u + v) + 4. * q;
    let right = x > w * 0.5;
    let bottom = y > h * 0.5;
    let (a, b) = (r - x.min(w - x), r - y.min(h - y));
    let distance = if a > 0. && b > 0. {
        let arc = a.atan2(b) * r;
        match (right, bottom) {
            (true, false) => u + arc,
            (true, true) => u + 2. * q + v - arc,
            (false, true) => 2. * u + 2. * q + v + arc,
            (false, false) => len - arc,
        }
    } else if a > b {
        if right {
            u + q + y - r
        } else {
            len - q - y + r
        }
    } else if bottom {
        2. * u + 2. * q + v - x + r
    } else {
        x - r
    };
    distance / len.max(1.)
}
impl Layer {
    fn clear_pointer(&mut self, w: &Window, cx: &Context<Self>) {
        if self.pointer.is_some() || self.pointer_out.is_some() {
            self.pointer = None;
            self.pointer_out = None;
            self.background_at = None;
            self.dirty = true;
            w.request_isolated_view_redraw(cx.entity_id());
        }
    }
    fn input(
        &mut self,
        pt: Point<Pixels>,
        bounds: Bounds<Pixels>,
        press: bool,
        w: &Window,
        cx: &Context<Self>,
    ) {
        if !w.is_window_active()
            || !w.is_visible()
            || !settings::optics_motion()
            || (self.params.opts.mode != 2 && self.params.zone != Zone::Home)
        {
            return;
        }
        let local = pt - bounds.origin;
        let (x, y) = (f32::from(local.x), f32::from(local.y));
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let pad = if self.params.zone == Zone::Editor
            && (self.params.opts.rim
                || self.params.opts.glass > 0 && self.params.opts.highlight)
        {
            280.
        } else {
            0.
        };
        // The sidebar has its own hover targets. Do not illuminate the
        // adjacent editor just because it is within the halo radius.
        let sidebar = self.params.zone == Zone::Editor
            && self
                .scene
                .as_ref()
                .is_some_and(|scene| f32::from(pt.x) < scene.0.read(cx).rail_width);
        let size = w.viewport_size();
        let inside = pt.x >= px(0.) && pt.y >= px(0.) && pt.x < size.width && pt.y < size.height;
        let near =
            inside && !sidebar && x >= -pad && y >= -pad && x < width + pad && y < height + pad;
        if !near && self.pointer.is_none() {
            return;
        }
        let entered = self.pointer.is_none() && near;
        self.pointer_out = if near {
            None
        } else {
            self.pointer.map(|(x, y)| (Instant::now(), x, y))
        };
        self.pointer = near.then_some((x, y));
        if !near {
            self.background_at = None;
        }
        let now = Instant::now();
        if entered {
            self.entered = now;
        }
        let wake = press
            || entered
            || !near
            || !self.clock.queued
            || now.duration_since(self.clock.last_input) >= Duration::from_millis(750);
        self.clock.last_input = now;
        if wake {
            self.clock.wake(now);
            self.dirty = true;
            w.request_isolated_view_redraw(cx.entity_id());
        }
        if near && self.params.zone == Zone::Home && self.pet.is_asleep() && !press {
            self.pet.wake_stage();
        }
        if press && near && self.params.zone != Zone::Editor {
            #[cfg(windows)]
            if self.gpu_active {
                self.gpu.press(x, y);
            }
            if !self.gpu_active {
                self.field.press(x, y);
            }
            if self.params.zone == Zone::Home && self.params.opts.has_companions() {
                let team = self.params.opts.team();
                if !self
                    .pet
                    .touch(x, y - (height - 256.).max(0.), width, height.min(256.))
                    && self.params.opts.mode == 2
                {
                    self.pet.gaze(x / width.max(1.));
                    super::bond::reward(team, super::bond::Event::Wave, cx);
                }
            }
        }
    }
    fn events(&self, b: Bounds<Pixels>, w: &mut Window, cx: &Context<Self>) {
        if self.params.zone == Zone::Editor {
            let weak = cx.weak_entity();
            w.on_mouse_event(move |_: &gpui_kit::gpui::MouseExitEvent, phase, w, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = weak.update(cx, |s, cx| s.clear_pointer(w, cx));
                }
            });
        }
        if self.params.zone == Zone::Home && self.params.opts.has_companions() {
            let weak = cx.weak_entity();
            w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                if phase == DispatchPhase::Capture && e.pressed_button == Some(MouseButton::Left) {
                    let _ = weak.update(cx, |s, cx| {
                        if s.pet.dragging() {
                            let d = e.position - b.origin;
                            s.background_at = None;
                            s.pet.move_to(
                                f32::from(d.x) / f32::from(b.size.width).max(1.),
                                (f32::from(d.y) - (f32::from(b.size.height) - 256.).max(0.))
                                    / f32::from(b.size.height).clamp(1., 256.),
                            );
                            s.activity(0, w, cx);
                            s.dirty = true;
                            w.request_isolated_view_redraw(cx.entity_id());
                        }
                    });
                }
            });
            let weak = cx.weak_entity();
            w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                    let _ = weak.update(cx, |s, cx| {
                        if !s.pet.dragging() {
                            return;
                        }
                        s.background_at = None;
                        if let Some((id, mut event)) = s.pet.release() {
                            if event == companion::Event::Tap
                                && id == 1
                                && super::bond::rainbow_ready()
                                && s.pet.rainbow(id)
                            {
                                event = companion::Event::Rainbow;
                            }
                            super::bond::reward(s.pet.participants(id, event), event, cx);
                        }
                        s.activity(0, w, cx);
                        s.dirty = true;
                        w.request_isolated_view_redraw(cx.entity_id());
                    });
                }
            });
        }
        let weak = cx.weak_entity();
        w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
            if phase == DispatchPhase::Capture && e.pressed_button.is_some() {
                let _ = weak.update(cx, |s, cx| {
                    if s.params.zone == Zone::Editor {
                        s.clear_pointer(w, cx);
                    }
                });
            }
            if phase == DispatchPhase::Capture && e.pressed_button.is_none() {
                let _ = weak.update(cx, |s, cx| {
                    // The light follows the composer even when the stage has parked.
                    if s.params.zone == Zone::Home
                        && s.params.opts.has_companions()
                        && s.params.opts.rim
                        && e.position.y >= b.bottom()
                        && e.position.x >= b.left()
                        && e.position.x < b.right()
                        && s.clock.last_input.elapsed() >= Duration::from_millis(80)
                    {
                        s.activity(0, w, cx);
                    }
                    s.input(e.position, b, false, w, cx);
                });
            }
        });
        let weak = cx.weak_entity();
        w.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
            if phase == DispatchPhase::Bubble && b.contains(&e.position) {
                let feed = match e.button {
                    MouseButton::Right => Some(companion::Event::Donut),
                    MouseButton::Left if e.modifiers.alt => Some(companion::Event::Coffee),
                    _ => None,
                };
                let _ = weak.update(cx, |s, cx| {
                    if s.params.zone == Zone::Home
                        && s.params.opts.companion != 0
                        && let Some(event) = feed
                    {
                        let d = e.position - b.origin;
                        if let Some(id) = s.pet.feed(
                            f32::from(d.x),
                            f32::from(d.y) - (f32::from(b.size.height) - 256.).max(0.),
                            f32::from(b.size.width),
                            f32::from(b.size.height).min(256.),
                            event,
                        ) {
                            super::bond::reward([id, 0, 0, 0], event, cx);
                            s.activity(0, w, cx);
                            s.dirty = true;
                            w.request_isolated_view_redraw(cx.entity_id());
                            cx.stop_propagation();
                            return;
                        }
                    }
                    if e.button == MouseButton::Left {
                        s.input(e.position, b, true, w, cx);
                    }
                });
            }
        });
        let weak = cx.weak_entity();
        let freeze = self.params.opts.freeze_scroll && self.params.zone != Zone::Editor;
        w.on_mouse_event(move |e: &ScrollEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && b.contains(&e.position) && freeze {
                let _ = weak.update(cx, |s, _| {
                    s.clock.rest_until = Instant::now() + Duration::from_millis(250)
                });
            }
        });
    }

    // Only direct user input resumes a sleeping workspace. RX and log refreshes
    // do not notify this layer. Coalesce repeated scroll and key events.
    fn typing(&mut self, w: &mut Window, cx: &Context<Self>) {
        // Hold just the optical base during edits. Video pauses only in input-priority mode.
        self.clock.lens_until = Instant::now() + Duration::from_millis(180);
        let pause = self.params.opts.input_priority;
        if !pause && self.params.opts.adaptive {
            self.clock.reduced_until = Instant::now() + Duration::from_millis(300);
        }
        self.activity(if pause { 300 } else { 0 }, w, cx);
    }

    fn activity(&mut self, hold: u64, w: &mut Window, cx: &Context<Self>) {
        if !self.active {
            return;
        }
        let now = Instant::now();
        let asleep = (self.params.opts.on_demand || self.params.opts.smart_video)
            && now.duration_since(self.clock.last_input).as_secs_f32() >= 4.8;
        self.clock.last_input = now;
        if hold > 0 {
            self.wallpaper.pause();
            self.clock.rest_until = self.clock.rest_until.max(now + Duration::from_millis(hold));
        }
        if asleep && !self.pending {
            self.clock.wake(now);
            self.dirty = true;
            w.request_isolated_view_redraw(cx.entity_id());
        }
    }
    fn workspace_events(&self, w: &mut Window, cx: &Context<Self>) {
        let weak = cx.weak_entity();
        w.on_mouse_event(move |ev: &MouseMoveEvent, phase, w, cx| {
            if phase == DispatchPhase::Capture {
                let _ = weak.update(cx, |s, cx| {
                    let now = Instant::now();
                    if f32::from(ev.position.x) < s.rail_width && ev.pressed_button.is_none() {
                        let y = f32::from(ev.position.y);
                        if let Some((at, prev)) = s.rail_sample
                            && s.params.opts.adaptive
                            && now.duration_since(at) < Duration::from_millis(130)
                        {
                            if (prev - y).abs() < 24. {
                                return;
                            }
                            s.rail_sample = Some((now, y));
                            s.clock.rest_until =
                                s.clock.rest_until.max(now + Duration::from_millis(180));
                            s.wallpaper.pause();
                            return;
                        }
                        s.rail_sample = Some((now, y));
                        if now.duration_since(s.clock.last_input) >= Duration::from_millis(4800) {
                            return;
                        }
                    } else {
                        s.rail_sample = None;
                        if now.duration_since(s.clock.last_input) < Duration::from_millis(80) {
                            return;
                        }
                    }
                    s.activity(0, w, cx)
                });
            }
        });
        let weak = cx.weak_entity();
        w.on_mouse_event(move |_: &MouseDownEvent, phase, w, cx| {
            if phase == DispatchPhase::Capture {
                let _ = weak.update(cx, |s, cx| s.activity(0, w, cx));
            }
        });
        let weak = cx.weak_entity();
        w.on_mouse_event(move |ev: &ScrollEvent, phase, w, cx| {
            if phase == DispatchPhase::Capture && !w.has_active_prompt() {
                let _ = weak.update(cx, |s, cx| {
                    if ev.modifiers.control
                        || !s.bounds.contains(&ev.position)
                        || s.editor
                            .as_ref()
                            .and_then(|e| e.upgrade())
                            .is_some_and(|e| e.read(cx).bounds.contains(&ev.position))
                    {
                        return;
                    }
                    let hold = if s.params.opts.freeze_scroll {
                        let start = Instant::now();
                        s.clock.scroll_until = start + Duration::from_millis(250);
                        s.settle = Some(s.clock.scroll_until);
                        if let Some(editor) = &s.editor {
                            let _ = editor.update(cx, |e, cx| {
                                if e.clock.scroll_until <= start {
                                    e.dirty = true;
                                    e.background_at = None;
                                    w.request_isolated_view_redraw(cx.entity_id());
                                }
                                e.clock.scroll_until = s.clock.scroll_until;
                            });
                        }
                        250
                    } else {
                        if s.params.opts.adaptive {
                            s.clock.reduced_until = Instant::now() + Duration::from_millis(250);
                        }
                        0
                    };
                    s.activity(hold, w, cx);
                });
            }
        });
    }

    fn workspace(
        &mut self,
        sky: &Sky,
        now: Instant,
        running: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let o = self.params.opts;
        let (width, height) = (
            f32::from(self.bounds.size.width),
            f32::from(self.bounds.size.height),
        );
        self.present(self.bounds, w);
        if self.pending {
            return;
        }
        self.pending = true;
        let params = self.params;
        let bounds = self.bounds;
        let active = self.active;
        let rem = f32::from(w.rem_size());
        let sky = *sky;
        self.wallpaper.bind(o.wallpaper, o.media_key);
        let mut player = std::mem::take(&mut self.wallpaper);
        let mut still = self.still.take();
        let mut scratch = self.scratch.take().unwrap_or_default();
        let displayed_frost = self.frosted_key;
        let preview = params.zone == Zone::Preview;
        let source_scale = if o.wallpaper == 7 && o.spectrum_video {
            w.scale_factor().max(1.)
        } else {
            1.
        };
        let reading = o.smart_video
            && !params.task.busy()
            && now.duration_since(self.clock.last_input) >= Duration::from_millis(4800);
        let saving = o.adaptive
            && (now < self.clock.reduced_until || self.budget_until.is_some_and(|end| now < end));
        let play = running && (w.is_window_active() || !o.pause_video);
        let first_spectrum = o.wallpaper == 7
            && o.spectrum_video
            && !player.native_loaded()
            && !media::spectrum_ready();
        let pad = if o.wallpaper != 0 {
            2. * o.blur as f32
        } else {
            0.
        };
        // One job per scene. No queued snapshots during resize or continuous RX.
        cx.spawn_in(w, async move |weak, cx| {
            let (frame, pixels, player, frost, still, scratch, cost) = cx
                .background_spawn(async move {
                    let started = Instant::now();
                    player.prepare(
                        o.wallpaper,
                        o.spectrum_video,
                        reading || saving || preview,
                        o.fit,
                        o.position,
                        (width + 2. * pad) / (height + 2. * pad),
                        preview,
                        (width.max(height * 16. / 9.) * source_scale).ceil() as u32,
                        play,
                        now,
                    );
                    // Sample the broad light independently of the higher-frequency photo.
                    let bare = Optics { wallpaper: 0, ..o };
                    let solid_rows = if sky.light > 0. {
                        sky.raster_light(
                            &mut scratch.light,
                            (width / 6.).min(256.),
                            (height / 6.).min(144.),
                            bare,
                        )
                    } else {
                        0
                    };
                    let unlit = Sky { light: 0., ..sky };
                    let quality = if saving && player.animated() {
                        0.32
                    } else if preview {
                        1.
                    } else if o.wallpaper == 0 {
                        0.25
                    } else if player.animated() {
                        if reading && !(o.wallpaper == 7 && o.spectrum_video) {
                            0.48
                        } else if o.pace == 2 {
                            0.72
                        } else {
                            0.56
                        }
                    } else {
                        if params.reading || preview { 0.66 } else { 1. }
                    };
                    let key = (
                        o,
                        // The first record changes the quality budget once, never once per byte.
                        params.reading,
                        params.theme,
                        params.revision,
                        width.to_bits(),
                        height.to_bits(),
                    );
                    let fixed = !player.animated();
                    if !fixed || still.as_ref().is_none_or(|(k, _)| *k != key) {
                        let mut plate = still
                            .take()
                            .map(|(_, b)| b)
                            .unwrap_or_default();
                        let sampler = player.sampler();
                        plate.raster_par(
                            (width + 2. * pad) * quality,
                            (height + 2. * pad) * quality,
                            |x, y| unlit.sample_with(x, y, o, sampler),
                        );
                        if o.wallpaper != 0 && o.blur != 0 {
                            let scale = plate.width as f32 / (width + 2. * pad);
                            plate.soften_with(
                                plate.height,
                                scale * o.blur as f32,
                                1.,
                                &mut scratch.blur_tmp,
                            );
                            plate
                                .crop(pad * scale, pad * plate.height as f32 / (height + 2. * pad));
                        }
                        still = Some((key, plate));
                        scratch.still_title = None;
                    }
                    let mut frame = std::mem::take(&mut scratch.frame);
                    if fixed {
                        let plate = &still.as_ref().unwrap().1;
                        frame.width = plate.width;
                        frame.height = plate.height;
                        if sky.light > 0. && o.wallpaper == 0 {
                            // Every output pixel is replaced by the light pass.
                            frame.pixels.resize(plate.pixels.len(), sky.base);
                        } else {
                            frame.pixels.clone_from(&plate.pixels);
                        }
                    } else {
                        frame = still.take().unwrap().1;
                    }
                    // Exact lossless row start for ambient light: rows above the band
                    // have up >= 1.0 where light == sky.base identically.
                    let band = height.min(if sky.reading { 340. } else { 540. });
                    let light_start_row = if sky.light > 0. && o.wallpaper != 0 {
                        let raw = ((1. - band / height).max(0.) * frame.height as f32).floor();
                        (raw as usize).saturating_sub(2).min(frame.height)
                    } else {
                        0
                    };
                    if sky.light > 0. {
                        let fw = frame.width;
                        let fh = frame.height;
                        let inv_w = 1. / (fw - 1) as f32;
                        let inv_h = 1. / (fh - 1) as f32;
                        let light_ref = &scratch.light;
                        let base = sky.base;
                        let no_wall = o.wallpaper == 0;
                        let active_rows = fh - light_start_row;
                        // The light grid is separable. Reuse x across all rows,
                        // preserving the sample order and subpixel weights.
                        scratch.light_cols.clear();
                        scratch.light_cols.extend((0..fw).map(|x| {
                            Backdrop::axis(x as f32 * inv_w, light_ref.width)
                        }));
                        let cols = &scratch.light_cols;
                        let n_threads = workers(active_rows * fw).min((active_rows * fw).div_ceil(32_768));
                        let run_lit = |y0: usize, slice: &mut [Color]| {
                            for (ly, row) in slice.chunks_exact_mut(fw).enumerate() {
                                let y = Backdrop::axis((y0 + ly) as f32 * inv_h, light_ref.height);
                                if no_wall && y.0 + 1 < solid_rows {
                                    row.fill(base);
                                    continue;
                                }
                                for (bg, &x) in row.iter_mut().zip(cols) {
                                    let lit = light_ref.sample_at(x, y);
                                    if no_wall {
                                        *bg = lit;
                                    } else {
                                        bg[0] = (bg[0] + (lit[0] - base[0]) * 0.46).clamp(0., 255.);
                                        bg[1] = (bg[1] + (lit[1] - base[1]) * 0.46).clamp(0., 255.);
                                        bg[2] = (bg[2] + (lit[2] - base[2]) * 0.46).clamp(0., 255.);
                                    }
                                }
                            }
                        };
                        let lit_slice = &mut frame.pixels[light_start_row * fw..];
                        if n_threads <= 1 {
                            run_lit(light_start_row, lit_slice);
                        } else {
                            let rows_per = active_rows.div_ceil(n_threads);
                            draw_scope(|s| {
                                for (ci, chunk) in lit_slice.chunks_mut(rows_per * fw).enumerate() {
                                    let y0 = light_start_row + ci * rows_per;
                                    s.spawn(move |_| run_lit(y0, chunk));
                                }
                            });
                        }
                    }
                    let fw = frame.width;
                    let fh = frame.height;
                    let mut pixels = image::RgbaImage::new(fw as u32, fh as u32);
                    let encode = |c: Color| image::Rgba([c[2] as u8, c[1] as u8, c[0] as u8, 255]);
                    {
                        let raw_dst: &mut [u8] = pixels.as_mut();
                        let src_px = &frame.pixels;
                        // A byte conversion needs a larger batch to amortize worker wakeups.
                        let n_threads = workers(fw * fh).min((fw * fh).div_ceil(131_072));
                        let run_enc = |src: &[Color], dst: &mut [u8]| {
                            for (c, out) in src.iter().zip(dst.chunks_exact_mut(4)) {
                                out[0] = c[2] as u8;
                                out[1] = c[1] as u8;
                                out[2] = c[0] as u8;
                                out[3] = 255;
                            }
                        };
                        if n_threads <= 1 {
                            run_enc(src_px, raw_dst);
                        } else {
                            let rows_per = fh.div_ceil(n_threads);
                            draw_scope(|s| {
                                for (sc, dc) in src_px
                                    .chunks(rows_per * fw)
                                    .zip(raw_dst.chunks_mut(rows_per * fw * 4))
                                {
                                    s.spawn(move |_| run_enc(sc, dc));
                                }
                            });
                        }
                    }
                    let side = match params.theme {
                        "obsidian" => rgb3(0x09090b),
                        "warm" => rgb3(0x10100f),
                        "alabaster" => rgb3(0xebe6dc),
                        "crystal" => rgb3(0xe8eef6),
                        _ => sky.base,
                    };
                    if o.title == 1 && o.wallpaper != 0 && o.mode == 2 && o.material != 2 {
                        // h_10 in title_row is 2.5 rem. Preserve the unfiltered frame for the lens.
                        let lines = (rem * 2.5 * fh as f32 / height).ceil() as usize;
                        let rows = (lines + (36. * fh as f32 / height).ceil() as usize).min(fh);
                        let title_unlit = fixed && (sky.light <= 0. || light_start_row >= rows);
                        let cached_ok = title_unlit
                            && scratch
                                .still_title
                                .as_ref()
                                .is_some_and(|(k, l, _)| *k == key && *l == lines);
                        if !cached_ok {
                            scratch.title_strip.width = fw;
                            scratch.title_strip.height = rows;
                            scratch.title_strip.pixels.clear();
                            scratch
                                .title_strip
                                .pixels
                                .extend_from_slice(&frame.pixels[..rows * fw]);
                            scratch.title_strip.soften_with(
                                rows,
                                12. * fh as f32 / height,
                                1.14,
                                &mut scratch.blur_tmp,
                            );
                            if title_unlit {
                                scratch.still_title = Some((
                                    key,
                                    lines,
                                    scratch.title_strip.pixels[..lines * fw].to_vec(),
                                ));
                            }
                        }
                        let src_title: &[Color] = if title_unlit {
                            &scratch.still_title.as_ref().unwrap().2
                        } else {
                            &scratch.title_strip.pixels[..lines * fw]
                        };
                        for (dst, &color) in pixels.pixels_mut().take(lines * fw).zip(src_title) {
                            *dst = encode(color);
                        }
                    }
                    if o.title != 0 && o.material != 2 {
                        let rows = ((76. * fh as f32 / height).ceil() as usize).clamp(1, fh);
                        for (y, row) in pixels.rows_mut().take(rows).enumerate() {
                            let logical_y = y as f32 * height / fh as f32;
                            let first = (logical_y / 24.).min(1.);
                            let fade = ((76. - logical_y) / 52.).clamp(0., 1.);
                            let (edge, fill) = match o.title {
                                1 => (0.11, 0.26),
                                2 => (0.14, 0.),
                                _ => (0.55, 0.36),
                            };
                            let a = (edge + (fill - edge) * first) * fade;
                            let wash = if o.title == 1 {
                                mix(sky.a, side, fill * first / (edge + (fill - edge) * first))
                            } else {
                                side
                            };
                            for p in row {
                                for (dst, src) in p.0[..3].iter_mut().zip(wash.into_iter().rev()) {
                                    *dst = (*dst as f32 * (1. - a) + src * a) as u8;
                                }
                            }
                        }
                    }
                    let frost = if o.wallpaper != 0 && o.material != 2 && !preview {
                        if fixed && sky.light <= 0. && displayed_frost == Some(key) {
                            FrostUpdate::Reuse
                        } else {
                            scratch
                                .frost_buf
                                .raster_par(width / 6., height / 6., |x, y| frame.sample(x, y));
                            scratch.frost_buf.soften_with(
                                scratch.frost_buf.height,
                                3.,
                                1.18,
                                &mut scratch.blur_tmp,
                            );
                            let bw = scratch.frost_buf.width;
                            let bh = scratch.frost_buf.height;
                            let mut img = image::RgbaImage::new(bw as u32, bh as u32);
                            let raw_img: &mut [u8] = img.as_mut();
                            for (c, out) in scratch
                                .frost_buf
                                .pixels
                                .iter()
                                .zip(raw_img.chunks_exact_mut(4))
                            {
                                out[0] = c[2] as u8;
                                out[1] = c[1] as u8;
                                out[2] = c[0] as u8;
                                out[3] = 255;
                            }
                            FrostUpdate::Replace(img, (fixed && sky.light <= 0.).then_some(key))
                        }
                    } else {
                        FrostUpdate::None
                    };
                    (frame, pixels, player, frost, still, scratch, started.elapsed())
                })
                .await;
            let _ = weak.update_in(cx, |s, w, cx| {
                s.pending = false;
                if !w.is_visible() && s.params.opts.deep_sleep {
                    s.dirty = true;
                    return;
                }
                if first_spectrum && player.native_loaded() && s.params.opts == o {
                    settings::spectrum_loaded(w, cx);
                }
                let mut scratch = scratch;
                if s.params.revision == params.revision
                    && s.params.opts.media_key == o.media_key
                    && s.params.opts.wallpaper == o.wallpaper
                    && s.params.opts.spectrum_video == o.spectrum_video
                {
                    s.wallpaper = player;
                    if !s.active || Instant::now() < s.clock.rest_until {
                        s.wallpaper.pause();
                    }
                    // Reduce only compositor work when it cannot sustain 21 presentations/s.
                    if o.adaptive {
                        if cost > Duration::from_millis(47) {
                            s.costly_frames += 1;
                        } else {
                            s.costly_frames = 0;
                        }
                        if s.costly_frames >= 4 {
                            s.budget_until = Some(Instant::now() + Duration::from_secs(4));
                            s.costly_frames = 0;
                        }
                    }
                    s.still = still;
                }
                if s.params != params || s.bounds != bounds || s.active != active {
                    scratch.frame = frame;
                    s.scratch = Some(scratch);
                    s.dirty = true;
                    w.request_isolated_view_redraw(cx.entity_id());
                    return;
                }
                match frost {
                    FrostUpdate::None => {
                        s.frosted_key = None;
                        if let Some(old) = s.frosted.take() {
                            let _ = w.drop_image(old);
                        }
                    }
                    FrostUpdate::Reuse => {}
                    FrostUpdate::Replace(img, key) => {
                        // Publish only after the revision/size guard accepts this frame.
                        s.frosted_key = key;
                        if let Some(old) = s.frosted.take() {
                            let _ = w.drop_image(old);
                        }
                        s.frosted = Some(Arc::new(RenderImage::new(vec![image::Frame::new(img)])));
                    }
                }
                // Swap old backdrop buffer back into scratch.frame for zero-allocation reuse.
                scratch.frame = std::mem::replace(&mut s.backdrop, frame);
                s.scratch = Some(scratch);
                let texture = Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
                if let Some(old) = s.texture.replace(texture) {
                    let _ = w.drop_image(old);
                }
                s.dirty = false;
                w.request_isolated_view_redraw(cx.entity_id());
                if let Some(editor) = &s.editor {
                    let _ = editor.update(cx, |e, cx| {
                        e.dirty = true;
                        e.background_at = None;
                        e.lens_source_valid = false;
                        w.request_isolated_view_redraw(cx.entity_id());
                    });
                }
                let resting = o.on_demand
                    && !params.task.busy()
                    && Instant::now()
                        .duration_since(s.clock.last_input)
                        .as_millis()
                        >= 4800;
                if (play && s.wallpaper.animated())
                    || (running
                        && o.moving()
                        && sky.light > 0.
                        && (!resting || sky.surge > 0.)
                        && o.mode == 2)
                {
                    let fps = if preview || saving {
                        12
                    } else if sky.surge > 0. {
                        30
                    } else if s.wallpaper.animated() {
                        if reading || !o.high_refresh { 30 } else { 60 }
                    } else if o.high_refresh
                        && w.refresh_interval(cx)
                            .is_some_and(|v| v.as_secs_f32() < 1. / 61.)
                    {
                        if o.pace == 2 { 90 } else { 60 }
                    } else if o.pace == 2 {
                        60
                    } else {
                        30
                    };
                    s.schedule(now, w, cx, fps);
                }
            });
        })
        .detach();
    }

    fn paint(&mut self, b: Bounds<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let width = f32::from(b.size.width);
        let height = f32::from(b.size.height);
        if width < 4. || height < 4. || !w.is_visible() {
            return;
        }
        let now = Instant::now();
        let p = self.params;
        let o = p.opts;
        let editor = p.zone == Zone::Editor;
        // A selected video has its own play/pause policy. Keep the settings backdrop static.
        let playback = matches!(p.zone, Zone::Workspace | Zone::Preview) && o.wallpaper >= 7;
        let active = (o.moving() || playback)
            && settings::optics_motion()
            && !cx.reduce_motion()
            && self.can_animate(w);
        let age = now.duration_since(self.clock.last_input).as_secs_f32();
        let resting = o.on_demand && !p.task.busy() && age >= 4.8;
        let inherited_hold = if editor {
            self.scene.as_ref().map(|scene| {
                let clock = &scene.0.read(cx).clock;
                clock.rest_until.max(clock.lens_until)
            })
        } else {
            None
        };
        let composing = p.zone == Zone::Workspace
            && self.draft.as_ref().is_some_and(|(field, _)| {
                let state = field.read(cx);
                state.focus_handle(cx).is_focused(w) && state.is_composing()
            });
        if composing {
            self.clock.lens_until = now + Duration::from_millis(180);
            if o.input_priority {
                self.clock.rest_until = now + Duration::from_millis(300);
            } else if o.adaptive {
                self.clock.reduced_until = now + Duration::from_millis(300);
            }
        }
        // Wait for two closely spaced display ticks after scrolling, bounded to 400 ms.
        if active
            && let Some(deadline) = self.settle
            && now >= deadline
        {
            if now.duration_since(deadline) < Duration::from_millis(400)
                && now.saturating_duration_since(self.clock.last) >= Duration::from_millis(50)
            {
                self.present(b, w);
                self.schedule(now, w, cx, 60);
                return;
            }
            self.settle = None;
        }
        // The task indicator has its own clock. Playback always respects input and scroll holds.
        let running = active && now >= self.clock.rest_until;
        if active && p.zone == Zone::Workspace {
            self.workspace_events(w, cx);
        }
        if active
            && o.moving()
            && p.zone != Zone::Workspace
            && !self.covered
            && w.is_window_active()
        {
            self.events(b, w, cx);
        }
        if p.zone == Zone::Home && o.has_companions() {
            let covered = super::super::menus::active(w, cx);
            if covered != self.covered {
                self.covered = covered;
                self.pet.cancel_drag();
                self.dirty = true;
                self.background_at = None;
            }
        }
        let dpi = (w.scale_factor().clamp(1., 2.) * 4.).round() / 4.;
        if self.dpi != dpi {
            self.dpi = dpi;
            self.dirty = true;
            self.background_at = None;
        }
        if !self.dirty
            && self.bounds == b
            && active == self.active
            && (self.texture.is_some() || p.zone == Zone::Log)
        {
            self.present(b, w);
            return;
        }
        let deferring = editor
            && active
            && ((now >= self.clock.scroll_until && inherited_hold.is_some_and(|t| now < t))
                || super::super::menus::active(w, cx));
        // The task stroke has its own timeline and can use the last
        // committed backdrop while composition or a menu holds the scene.
        if deferring && self.sweep.is_none() && self.texture.is_some() && self.bounds == b {
            self.present(b, w);
            self.schedule(now, w, cx, 12);
            return;
        }
        if editor && active && self.bounds.size != b.size && self.lens_map.last().is_some() {
            self.resize_until = Some(now + Duration::from_millis(180));
        }
        if editor && self.bounds.size != b.size {
            self.pointer = None;
            self.pointer_out = None;
        }
        let resizing = self.resize_until.is_some_and(|deadline| deadline > now);
        if !resizing && self.resize_until.take().is_some() {
            // A deferred frame has the final bounds but samples the previous lens.
            self.editor_base = None;
            self.background_at = None;
        }
        if self.active != active || self.bounds != b {
            self.background_at = None;
            self.lens_source_valid = false;
        }
        if matches!(p.zone, Zone::Workspace | Zone::Home)
            && self.bounds == b
            && self.texture.is_some()
            && active
        {
            let sleeping = resting
                && !self.pet.dragging()
                && (!o.has_companions() || self.pet.is_asleep())
                && p.zone == Zone::Home
                && (o.ripple == 0 || o.mode != 2)
                && self.active == active;
            if !running || sleeping {
                self.present(b, w);
                self.wallpaper.pause();
                if !sleeping {
                    self.schedule(now, w, cx, 10);
                }
                return;
            }
        }
        self.active = active;
        self.dirty = false;
        self.bounds = b;
        if !running {
            self.pointer = None;
        }
        let sweep = self.sweep.and_then(|(start, done)| {
            let t = now.duration_since(start).as_secs_f32() / if done { 0.69 } else { 1.02 };
            // A brief input/scroll hold may suppress backdrop work, but must
            // not cancel the task stroke. Respect reduced motion and focus.
            (active && o.moving() && o.mode == 2 && t < 1. && o.flow).then_some((t, done))
        });
        if self.sweep.is_some() && sweep.is_none() {
            self.sweep = None;
            self.background_at = None;
        }
        let elapsed = now.duration_since(self.start).as_secs_f32();
        let t = if active { elapsed } else { 0. };
        let surge = self
            .finished
            .filter(|_| running && o.moving())
            .map_or(0., |at| {
                (1. - now.duration_since(at).as_secs_f32() / 1.25).max(0.)
            });
        let dt = now.duration_since(self.sampled).as_secs_f32().min(0.35);
        self.sampled = now;
        if running && o.moving() && !resting && o.mode == 2 {
            self.flow_time += dt * if p.task.busy() { 1.45 } else { 0.85 };
        }
        let mut sky = Sky::new(
            p,
            self.flow_time,
            surge,
            [width, height],
            active && o.moving() && !resting && o.mode == 2,
        );
        if matches!(p.zone, Zone::Workspace | Zone::Preview | Zone::Settings) {
            return self.workspace(&sky, now, running, w, cx);
        }
        let home = p.zone == Zone::Home;
        let radius = if editor { o.radius() } else { 0. };
        let glass = if editor && o.material == 0 {
            o.glass as f32 / 100.
        } else {
            0.
        };
        let visual: f32 = if editor || (home && height <= 180.) {
            1.0
        } else {
            0.5
        };
        let scale = visual
            .min((if editor { 1280. } else { 1024. }) / width)
            .min(640. / height);
        let nx = (width * scale).round().max(2.) as u32;
        let ny = (height * scale).round().max(2.) as u32;
        let glow = if p.focus { 0.16 } else { 0. };
        let strength = o.intensity as f32 / 100.;
        let dark = dark_preset(p.theme);
        let c1 = sky.spectrum[0];

        let warm = matches!(p.theme, "alabaster" | "warm");
        let tone = if o.tone == 0 && warm { 3 } else { o.tone };
        let colors = field::glyph_colors(dark, warm, o.tone);
        let nebula_lift = if p.zone == Zone::Log { 0.44 } else { 1. };
        let glyph_alpha = if p.zone == Zone::Log { 0.32 } else { 1. }
            * if o.ripple == 2 { 1.14 } else { 1. }
            * 0.88
            * 0.83
            * if dark { 1. } else { 0.72 }
            * if o.wallpaper != 0 { 0.46 } else { 1. };
        let launch = std::mem::take(&mut self.launch) && running;
        let glyphs = !editor && o.mode == 2 && o.ripple != 0 && o.intensity > 0;
        #[cfg(windows)]
        {
            if !glyphs && self.gpu.image.is_some() {
                self.gpu.clear(w);
            }
            self.gpu_active = glyphs
                && self.gpu.update(
                    w,
                    now,
                    [width, height],
                    dpi,
                    launch,
                    self.pointer,
                    age,
                    t,
                    glyph_alpha,
                    strength,
                    nebula_lift,
                    colors,
                    tone,
                    dark,
                    o.alphabet,
                    running,
                );
        }
        if self.gpu_active {
            sky.light = 0.;
        }
        if let Some(old) = self.sheet.take() {
            let _ = w.drop_image(old);
        }
        if glyphs && !self.gpu_active {
            let pixels = self.field.draw(
                colors,
                tone,
                glyph_rows(dpi),
                dpi,
                launch,
                width,
                height,
                t,
                self.pointer,
                age,
                glyph_alpha,
                strength,
                nebula_lift,
                o.alphabet,
                now,
                running,
                dark,
            );
            self.sheet = Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])));
        }
        // A populated log has its own transparent glyph plane. Never draw the
        // empty-state scrim, mascots, task props or lens over the reading area.
        if p.zone == Zone::Log {
            self.present(b, w);
            if active && glyphs {
                let fps = if !running || resting {
                    4
                } else if self.gpu_active {
                    30
                } else {
                    12
                };
                self.schedule(now, w, cx, fps);
            }
            return;
        }
        // Pointer ripples run independently of the slower background.
        // Only interactive optics need a fresh lens per input frame. Keep the
        // slowly drifting sky on its own clock even while the field is active.
        let exit = self.pointer_out.and_then(|(at, x, y)| {
            let fade = 1. - now.duration_since(at).as_secs_f32() / 0.14;
            (fade > 0. && running).then_some((x, y, fade))
        });
        let pointer = self
            .pointer
            .map(|(x, y)| {
                let t = (now.duration_since(self.entered).as_secs_f32() / 0.14).min(1.);
                (x, y, prism_core::motion::bezier(t, [0.25, 0.1, 0.25, 1.]))
            })
            .or(exit);
        let hot = pointer.map_or(0., |(x, y, fade)| {
            let distance = (x - x.clamp(0., width)).hypot(y - y.clamp(0., height));
            fade * (1. - distance / 125.).max(0.)
        });
        let beam = sweep.map(|(phase, done)| {
            let u = prism_core::motion::bezier(phase, [0.3, 0.12, 0.2, 1.]);
            let head = if done {
                0.965 + 0.435 * u
            } else {
                0.472 + 0.908 * u
            };
            (head, (u / 0.12).min(1.).min((1. - u) / 0.2), done)
        });
        let fading_focus =
            editor && o.material != 0 && now.duration_since(self.focus_at).as_millis() < 215;
        let interactive = home && self.pet.dragging()
            || editor
                && (self.pointer_out.is_some()
                    || sweep.is_some()
                    || surge > 0.
                    || self.pointer.is_some() && age < 0.75);
        let ambient_period = if self.wallpaper.animated() {
            Duration::from_millis(40)
        } else {
            Duration::from_millis(60)
        };
        let static_base = self.gpu_active && !self.wallpaper.animated() && !o.has_companions();
        // A moving wallpaper may refresh far more often than the pixel art.
        let pet_period = if self.pet.is_asleep() { 400 } else { 100 };
        let actor_frame =
            now.duration_since(self.start).as_millis() as u64 / pet_period * pet_period;
        let actor_due = home
            && o.has_companions()
            && !self.covered
            && (self.actors.is_none()
                || self.actor_frame != actor_frame
                || self.background_at.is_none()
                || self.pet.dragging());
        if interactive
            || actor_due
            || !running
            || self
                .background_at
                .is_none_or(|at| !static_base && now.duration_since(at) >= ambient_period)
        {
            self.background_at = Some(now);
            if exit.is_none() {
                self.pointer_out = None;
            }
            if editor && o.material != 2 && !self.lens_source_valid {
                // The root paints first. Map editor-local lens coordinates to
                // that exact frame, including after dock/rail or DPI changes.
                let source = self
                    .scene
                    .as_ref()
                    .map(|s| s.0.read(cx))
                    .filter(|s| !s.backdrop.pixels.is_empty());
                self.lens_source_valid = editor && source.is_some();
                self.backdrop_rev = self.backdrop_rev.wrapping_add(1);
                let src_info = source.map(|s| (&s.backdrop, s.params.zone == Zone::Preview, s.bounds));
                let sampler = self.wallpaper.sampler();
                self.backdrop.raster_par(width * 0.5, height * 0.5, |u, v| {
                    if let Some((s_backdrop, is_preview, s_bounds)) = src_info {
                        if is_preview {
                            return s_backdrop.sample(u, 0.64 + v * 0.36);
                        }
                        let pos = b.origin - s_bounds.origin;
                        let x = (f32::from(pos.x) + u * width) / f32::from(s_bounds.size.width);
                        let y = (f32::from(pos.y) + v * height) / f32::from(s_bounds.size.height);
                        s_backdrop.sample(x, y)
                    } else {
                        sky.sample_with(u, v, o, sampler)
                    }
                });
                if o.material == 0 && o.glass > 0 {
                    self.backdrop.lens_blur();
                } else if o.material != 2 && o.wallpaper != 0 && o.mode == 2 {
                    self.backdrop.soften(self.backdrop.height, 8.5, 1.16);
                }
            }
            // The empty-state veil depends on geometry and tint only. Ripple,
            // wallpaper and companion sprites are separate animated layers.
            let key = if home {
                Some(OverlayKey::Home(nx, ny, sky.base, o.wallpaper == media::LOCAL, sky.light > 0.))
            } else if editor && o.material == 2 && !resizing && !deferring {
                // Opaque material has zero transmission. The rim and task beam
                // still animate, including while the pointer enters or leaves.
                Some(OverlayKey::Opaque {
                    opts: o,
                    theme: p.theme,
                    focus: p.focus,
                    size: [width, height],
                    colors: [sky.base, sky.paper, sky.a],
                    spectrum: sky.spectrum,
                    tinted: sky.tinted,
                    dither: sky.light > 0.,
                    pointer,
                    beam,
                })
            } else {
                None
            };
            if key.is_none() || self.texture.is_none() || self.overlay_key != key {
                let mut data = image::RgbaImage::new(nx, ny);
                let bytes: &mut [u8] = data.as_mut();
                // Store unit displacement once per geometry. Strength and scroll holds
                // change only the multiplier. Cap map dimensions as in the SVG filter.
                let lens = prism_core::glass::Lens {
                    width,
                    height,
                    radius,
                    strength: 1.,
                };
                let factor = (512. / width).min(192. / height).min(1.);
                let dims = (
                    (width * factor).round().max(2.) as u32,
                    (height * factor).round().max(2.) as u32,
                );
                let power =
                    if editor && now >= self.clock.scroll_until && o.mode == 2 && o.material == 0 {
                        glass
                    } else {
                        0.
                    };
                let defer = editor
                    && (resizing || deferring)
                    && self.lens_map.last().is_some()
                    && !self.lens_map.cached(lens, dims.0, dims.1);
                let (mw, mh, map) = if !editor {
                    (0, 0, &[][..])
                } else if defer {
                    self.lens_map
                        .last()
                        .expect("resizing requires an existing lens")
                } else {
                    (dims.0, dims.1, self.lens_map.prepare(lens, dims.0, dims.1))
                };

                let spectrum_rim = Rim::new(&sky, o, matches!(p.theme, "warm" | "alabaster"));
                if editor {
                    let base_key: EditorBaseKey = (
                        o,
                        p.theme,
                        p.focus,
                        nx,
                        ny,
                        width.to_bits(),
                        height.to_bits(),
                        power.to_bits(),
                        self.backdrop_rev,
                        defer,
                        sky.paper.map(f32::to_bits),
                        sky.a.map(f32::to_bits),
                    );
                    if self.editor_base.as_ref().is_none_or(|b| b.key != base_key) {
                        let cells = build_editor_base(
                            &self.backdrop,
                            map,
                            mw,
                            mh,
                            nx,
                            ny,
                            width,
                            height,
                            power,
                            glass,
                            glow,
                            dark,
                            o,
                            &sky,
                        );
                        self.editor_base = Some(EditorBase {
                            key: base_key,
                            cells,
                        });
                    }
                    let base_cells = &self.editor_base.as_ref().unwrap().cells;
                    render_editor_frame(
                        base_cells,
                        bytes,
                        nx,
                        ny,
                        width,
                        height,
                        scale,
                        radius,
                        glass,
                        glow,
                        strength,
                        dark,
                        o,
                        &sky,
                        &spectrum_rim,
                        pointer,
                        hot,
                        beam,
                    );
                } else {
                    let mut pixels = bytes.chunks_exact_mut(4);
                    for row in 0..ny {
                        let v = (row as f32 + 0.5) / ny as f32;
                        for col in 0..nx {
                            let u = (col as f32 + 0.5) / nx as f32;
                            let mut alpha = 255;
                            let c = if home {
                                // Keep the neutral patch behind the empty-state label.
                                // The window owns the wallpaper, even after RX starts.
                                let distance = ((u - 0.5) * 5.).powi(2) + ((v - 0.5) * 7.).powi(2);
                                let veil = if o.wallpaper == media::LOCAL {
                                    216.
                                } else {
                                    116.
                                };
                                alpha = (veil / (1. + distance).powi(2)) as u8;
                                sky.base
                            } else {
                                let c = if sky.light > 0. {
                                    self.backdrop.sample(u, v)
                                } else {
                                    sky.sample(u, v, o, &self.wallpaper)
                                };
                                let scrim =
                                    (1. - ((u - 0.5) * 3.).powi(2) - ((v - 0.5) * 5.).powi(2)).max(0.);
                                mix(c, sky.base, scrim * 0.88)
                            };
                            if let Some(dst) = pixels.next() {
                                let jitter = if sky.light > 0. {
                                    ((col.wrapping_mul(73) ^ row.wrapping_mul(131)) & 255) as f32 / 255.
                                } else {
                                    0.
                                };
                                dst.copy_from_slice(&[
                                    (c[2] + jitter) as u8,
                                    (c[1] + jitter) as u8,
                                    (c[0] + jitter) as u8,
                                    alpha,
                                ]);
                            }
                        }
                    }
                }
                let image = Arc::new(RenderImage::new(vec![image::Frame::new(data)]));
                if let Some(old) = self.texture.replace(image) {
                    let _ = w.drop_image(old);
                }
                self.overlay_key = key;
            }
            if (actor_due || self.covered || !o.has_companions())
                && let Some(old) = self.actors.take()
            {
                let _ = w.drop_image(old);
            }
            if actor_due {
                self.actor_frame = actor_frame;
                if let Some(id) = self.pet.hold() {
                    super::bond::reward([id, 0, 0, 0], companion::Event::Pet, cx);
                }
                let rim = if o.rim && running && !self.pet.dragging() && w.is_window_active() {
                    let pt = w.mouse_position();
                    let local = pt - b.origin;
                    let root = SCENES.with_borrow(|m| {
                        m.get(&w.window_handle().window_id())
                            .and_then(|v| v.upgrade())
                    });
                    let editor = root
                        .as_ref()
                        .and_then(|root| root.read(cx).editor.as_ref()?.upgrade());
                    let edge_y = editor.as_ref().map_or(height, |ed| {
                        f32::from(ed.read(cx).bounds.origin.y - b.origin.y)
                    });
                    let x = f32::from(local.x);
                    let falloff = (1. - (f32::from(local.y) - edge_y).abs() / 220.).max(0.);
                    (x >= 0. && x < width && falloff > 0.)
                        .then_some((x, falloff * strength * if tone == 4 { 0.62 } else { 1. }))
                } else {
                    None
                };
                let light = companion::Lighting {
                    rim,
                    color: rgb3(c1).map(|v| v as u8),
                    accent: rgb3(sky.spectrum[1]).map(|v| v as u8),
                    dark,
                };
                let mut outfit = o;
                self.pet.rainbow_coat = super::bond::chroma();
                #[cfg(windows)]
                let hour = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }
                    .wHour as usize;
                #[cfg(not(windows))]
                let hour = if dark { 22 } else { 12 };
                if o.ornament == 1 {
                    let day = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs()
                        / 86400;
                    let pool: &[usize] = match hour {
                        6..=10 => &[10, 8, 11],
                        11..=16 => &[8, 10, 11, 12, 6],
                        17..=20 => &[3, 2, 7, 4, 12],
                        _ => &[2, 3, 4, 5, 6, 7],
                    };
                    outfit.ornament = pool[(day as usize * 7 + hour) % pool.len()];
                }
                // Keep actor pixels and hit regions in logical units, independently of the sky.
                let mut actors =
                    image::RgbaImage::new(width.round() as u32, height.round().min(256.) as u32);
                self.pet.set_worker(super::bond::worker(o.team()));
                self.pet.draw(
                    &mut actors,
                    outfit,
                    if active {
                        actor_frame as f32 / 1000.
                    } else {
                        0.
                    },
                    age,
                    dark,
                    light,
                    p.task.0.iter().position(|v| v.1),
                    !(5..23).contains(&hour),
                    super::bond::pulses(),
                    width,
                );
                self.actors = Some(Arc::new(RenderImage::new(vec![image::Frame::new(actors)])));
                let ride = self.pet.take_ride();
                let encounter = self.pet.take_encounter();
                if (ride || encounter.is_some())
                    && SCENES.with_borrow(|m| {
                        m.get(&w.window_handle().window_id())
                            .and_then(|v| v.upgrade())
                            .and_then(|root| root.read(cx).home.clone())
                            .is_some_and(|home| home.entity_id() == cx.entity_id())
                    })
                {
                    if ride {
                        super::bond::reward(o.team(), companion::Event::Mini, cx);
                    }
                    if let Some(ids) = encounter {
                        super::bond::reward(ids, companion::Event::Meet, cx);
                    }
                }
                if let Some(id) = self.pet.take_toss() {
                    super::bond::reward([id, 0, 0, 0], companion::Event::Toss, cx);
                }
            }
        }
        if editor {
            let line = if p.focus {
                sky.a
            } else {
                mix(sky.paper, sky.a, if dark { 0.32 } else { 0.42 })
            };
            let mut color =
                rgb(((line[0] as u32) << 16) | ((line[1] as u32) << 8) | line[2] as u32);
            if o.mode == 2 && (o.rim || sweep.is_some()) {
                color.a = 0.28 + 0.3 * self.focus_level(now);
            }
            self.outline = Some(color);
        }
        self.present(b, w);
        let motion = fading_focus
            || running
                && ((o.ambient && o.intensity > 0 || self.wallpaper.animated())
                    && !editor
                    && (!home || self.gpu_active)
                    || glyphs
                    || (!editor && o.has_companions()));
        if active
            && (motion
                || resizing
                || now < self.clock.scroll_until
                || self.pointer_out.is_some()
                || surge > 0.
                || sweep.is_some()
                || !running
                || (editor && self.pointer.is_some() && age < 0.75))
        {
            let fps = if fading_focus || home && self.pet.dragging() {
                60
            } else if resizing || now < self.clock.scroll_until {
                15
            } else if editor && !interactive && running && age < 5. && surge == 0. {
                if self.wallpaper.animated() { 24 } else { 15 }
            } else if !running {
                6
            } else if sweep.is_some() || surge > 0. || age < 0.75 {
                if editor && o.high_refresh {
                    if o.pace == 2 { 240 } else { 120 }
                } else if o.pace == 2 {
                    if self.gpu_active {
                        240
                    } else if editor {
                        120
                    } else {
                        90
                    }
                } else {
                    60
                }
            } else if age < 5. {
                if o.pace == 2 { 60 } else { 30 }
            } else if self.wallpaper.animated() {
                24
            } else if glyphs || (!editor && o.has_companions()) {
                if home && self.pet.settling() {
                    10
                } else if resting && !glyphs {
                    if o.pet_sleep && !self.pet.is_asleep() {
                        1
                    } else {
                        0
                    }
                } else if o.has_companions() && !o.pet_sleep && !resting {
                    15
                } else if self.gpu_active {
                    if resting { 6 } else { 10 }
                } else {
                    5
                }
            } else {
                0
            };
            if fps > 0 {
                self.schedule(
                    now,
                    w,
                    cx,
                    if !editor && !self.gpu_active && o.pace == 1 {
                        fps.min(30)
                    } else {
                        fps
                    },
                );
            }
        }
    }

    // Cached ancestors may repaint while the optical clock is idle. Re-submit the
    // existing atlas tile in that case, without allocating or touching the pixels.
    fn present(&self, b: Bounds<Pixels>, w: &mut Window) {
        let radius = if self.params.zone == Zone::Editor {
            self.params.opts.radius()
        } else {
            0.
        };
        if self.params.zone == Zone::Editor && self.params.opts.material != 0 {
            use gpui_kit::gpui::{BoxShadow, hsla};
            let k = self.focus_level(Instant::now());
            let tint = self.outline.unwrap_or_else(|| rgb(0xffffff));
            w.paint_drop_shadows(
                b,
                px(radius).into(),
                &[
                    BoxShadow {
                        inset: false,
                        color: hsla(0., 0., 0., 0.047 * (1. - k)),
                        offset: point(px(0.), px(3.)),
                        blur_radius: px(7.),
                        spread_radius: px(0.),
                    },
                    BoxShadow {
                        inset: false,
                        color: hsla(
                            0.,
                            0.,
                            0.,
                            if dark_preset(self.params.theme) {
                                0.26
                            } else {
                                0.09
                            },
                        ),
                        offset: point(px(0.), px(12. - 2. * k)),
                        blur_radius: px(32. - 2. * k),
                        spread_radius: px(-8. + 3. * k),
                    },
                    BoxShadow {
                        inset: false,
                        color: Rgba {
                            a: 0.06 * k,
                            ..tint
                        }
                        .into(),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(26.),
                        spread_radius: px(0.),
                    },
                ],
            );
        }
        if let Some(image) = &self.texture {
            let _ = w.paint_image(b, b, px(radius).into(), image.clone(), 0, false);
        }
        #[cfg(windows)]
        if self.gpu_active
            && let Some(tex) = &self.gpu.image
        {
            let _ = w.paint_image(b, b, Default::default(), tex.clone(), 0, false);
        }
        if let Some(sheet) = &self.sheet {
            let _ = w.paint_image(b, b, Default::default(), sheet.clone(), 0, false);
        }
        if !self.covered
            && self.params.zone == Zone::Home
            && self.params.opts.has_companions()
            && let Some(actors) = &self.actors
        {
            let mut stage = b;
            stage.size.height = stage.size.height.min(px(256.));
            stage.origin.y = b.bottom() - stage.size.height;
            let _ = w.paint_image(stage, stage, Default::default(), actors.clone(), 0, false);
        }
        if let Some(color) = self.outline {
            w.paint_quad(quad(
                b,
                px(radius),
                transparent_black(),
                px(1.),
                color,
                BorderStyle::Solid,
            ));
        }
    }
}

fn glyph_rows(dpi: f32) -> &'static field::GlyphRows {
    static ROWS: [std::sync::OnceLock<field::GlyphRows>; 5] =
        [const { std::sync::OnceLock::new() }; 5];
    let index = ((dpi - 1.) * 4.).round() as usize;
    ROWS[index.min(4)].get_or_init(|| {
        #[cfg(windows)]
        if let Some(rows) = windows_glyphs(dpi) {
            return rows;
        }
        field::fallback_rows()
    })
}

#[cfg(windows)]
fn windows_glyphs(dpi: f32) -> Option<field::GlyphRows> {
    use windows::Win32::Graphics::Gdi::*;
    // SAFETY: private memory DC, one selected font, caller-owned bounded byte
    // buffer. Restore the original object before releasing both GDI handles.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let font = CreateFontW(
            -(10. * dpi).round() as i32,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            windows::core::w!("Consolas"),
        );
        if font.is_invalid() {
            let _ = DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, font.into());
        let one = FIXED { fract: 0, value: 1 };
        let mat = MAT2 {
            eM11: one,
            eM22: one,
            ..Default::default()
        };
        let mut rows = [0; 3724];
        let (cw, ch) = ((7. * dpi).ceil() as i32, (15. * dpi).ceil() as i32);
        rows[..2].copy_from_slice(&[cw as u32, ch as u32]);
        let mut buf = [0u8; 1024];
        let mut valid = !old.is_invalid();
        for (i, codepoint) in b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
            .iter()
            .enumerate()
        {
            if !valid {
                break;
            }
            let mut m = GLYPHMETRICS::default();
            let n = GetGlyphOutlineW(
                dc,
                *codepoint as u32,
                GGO_GRAY8_BITMAP,
                &mut m,
                buf.len() as u32,
                Some(buf.as_mut_ptr().cast()),
                &mat,
            ) as usize;
            let (w, h) = (m.gmBlackBoxX as usize, m.gmBlackBoxY as usize);
            let stride = w.next_multiple_of(4);
            if n == 0 || n > buf.len() || stride.saturating_mul(h) > n {
                valid = false;
                break;
            }
            for y in 0..h {
                for x in 0..w {
                    let col = m.gmptGlyphOrigin.x + x as i32 + (cw - m.gmCellIncX as i32) / 2;
                    let row = (10. * dpi).round() as i32 - m.gmptGlyphOrigin.y + y as i32;
                    if (0..cw).contains(&col) && (0..ch).contains(&row) {
                        let coverage = (buf[y * stride + x] as u32 * 15 + 32) / 64;
                        rows[4 + i * 60 + row as usize * 2 + col as usize / 8] |=
                            coverage.min(15) << (4 * (col % 8));
                    }
                }
            }
        }
        if !old.is_invalid() {
            SelectObject(dc, old);
        }
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
        valid.then_some(rows)
    }
}

#[allow(clippy::too_many_arguments)]
fn build_editor_base(
    backdrop: &Backdrop,
    map: &[[f32; 4]],
    mw: u32,
    mh: u32,
    nx: u32,
    ny: u32,
    width: f32,
    height: f32,
    power: f32,
    glass: f32,
    glow: f32,
    dark: bool,
    o: Optics,
    sky: &Sky,
) -> Vec<(Color, f32, f32)> {
    let w_usize = nx as usize;
    let h_usize = ny as usize;
    let mut out = vec![([0.; 3], 0., 0.); w_usize * h_usize];
    let transmission = o.transmission();
    let inv_slant = 1. / (0.777146 * width + 0.62932 * height);
    let inv_vert = 1. / (0.06976 * width + 0.99756 * height);
    let bottom_k = if dark { 0.22 } else { 0.09 };
    let do_glass = o.material == 0 && glass > 0.;
    let run_rows = |y0: usize, chunk: &mut [(Color, f32, f32)]| {
        for (ly, row_slice) in chunk.chunks_exact_mut(w_usize).enumerate() {
            let row = (y0 + ly) as u32;
            let v = (row as f32 + 0.5) / ny as f32;
            let y = v * height;
            for (col_i, dst) in row_slice.iter_mut().enumerate() {
                let u = (col_i as f32 + 0.5) / nx as f32;
                let x = u * width;
                let [du, dv, edge, bevel] = prism_core::glass::offset(map, mw, mh, u, v);
                let mut c = if transmission == 0. {
                    sky.paper
                } else {
                    let bg = backdrop.sample(u + du * power, v + dv * power);
                    mix(sky.paper, bg, transmission)
                };
                if do_glass {
                    let slant = (0.777146 * x + 0.62932 * y) * inv_slant;
                    let vertical = (0.06976 * x + 0.99756 * y) * inv_vert;
                    c = mix(c, sky.a, 0.05 * (1. - vertical / 0.52).max(0.));
                    c = mix(c, [255.; 3], 0.115 * glass * (1. - slant / 0.22).max(0.));
                    c = mix(c, sky.a, 0.06 * ((slant - 0.72) / 0.28).max(0.));
                    let bottom = (1. - edge.max(0.) / 3.).max(0.) * v;
                    c = mix(c, [0.; 3], bottom * bottom * bottom_k);
                }
                c = mix(c, sky.a, 0.04 * glow);
                *dst = (c, edge, bevel);
            }
        }
    };
    let n_threads = workers(w_usize * h_usize);
    if n_threads <= 1 {
        run_rows(0, &mut out);
    } else {
        let rows_per = h_usize.div_ceil(n_threads);
        draw_scope(|s| {
            for (ci, chunk) in out.chunks_mut(rows_per * w_usize).enumerate() {
                let y0 = ci * rows_per;
                s.spawn(move |_| run_rows(y0, chunk));
            }
        });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn render_editor_frame(
    base: &[(Color, f32, f32)],
    bytes: &mut [u8],
    nx: u32,
    ny: u32,
    width: f32,
    height: f32,
    scale: f32,
    radius: f32,
    glass: f32,
    glow: f32,
    strength: f32,
    dark: bool,
    o: Optics,
    sky: &Sky,
    spectrum_rim: &Rim,
    pointer: Option<(f32, f32, f32)>,
    hot: f32,
    beam: Option<(f32, f32, bool)>,
) {
    let w_usize = nx as usize;
    let h_usize = ny as usize;
    // The rim is painted on the border. It needs no transparent backdrop.
    let do_rim = o.mode == 2 && o.rim;
    let do_tinted = o.mode == 2 && dark && o.rim && o.material == 0 && sky.tinted;
    let do_reflect = o.mode == 2 && o.rim && o.material == 0 && hot > 0.;
    let do_glass_bevel = glass > 0. && o.material == 0;
    let do_highlight = o.mode == 2 && o.highlight && glass > 0.;
    let hl_power = 0.4 + 0.6 * glass;
    let inv_slope = 1. / (0.788 * width + 0.616 * height);
    let layered = spectrum_rim.layered;
    let rim_span = if layered {
        278.4
    } else if dark {
        240.
    } else {
        220.
    };
    let pointer_fade = pointer.map_or(0., |q| q.2);
    let s3 = rgb3(sky.spectrum[3]);
    let s0 = rgb3(sky.spectrum[0]);
    let dither = sky.light > 0.;
    let perim_len =
        (2. * (width + height - 4. * radius) + std::f32::consts::TAU * (radius - 1.)).max(1.);

    let run_rows = |y0: usize, base_chunk: &[(Color, f32, f32)], dst_chunk: &mut [u8]| {
        for (ly, (base_row, dst_row)) in base_chunk
            .chunks_exact(w_usize)
            .zip(dst_chunk.chunks_exact_mut(w_usize * 4))
            .enumerate()
        {
            let row = (y0 + ly) as u32;
            let v = (row as f32 + 0.5) / ny as f32;
            let y = v * height;
            let top = (1. - v).powi(2);
            let reflected = mix(s3, s0, v);
            for (col_i, (&(mut c, edge, bevel), out)) in
                base_row.iter().zip(dst_row.chunks_exact_mut(4)).enumerate()
            {
                let col = col_i as u32;
                let u = (col as f32 + 0.5) / nx as f32;
                let x = u * width;
                let (dx, dy) = pointer.map_or((1e4, 1e4), |(px, py, _)| (x - px, y - py));
                let dist2 = dx * dx + dy * dy;
                let hair = (1.5 - edge.max(0.) * scale).clamp(0., 1.);
                // Lossless interior fast path: every dynamic rim/highlight/beam/bevel term
                // evaluates to exact 0.0 when far from edges and outside pointer ellipse.
                if edge < 10. || bevel > 0. || hair > 0. || dist2 < 20736. {
                    let rim = (1. - edge.max(0.) / 4.).max(0.);
                    if do_rim && edge < 10. {
                        let distance = dist2.sqrt();
                        let radial = distance / rim_span;
                        let (mut tint, gain) = spectrum_rim.at(radial);
                        if o.material == 1 {
                            tint = sky.a;
                        }
                        let light = gain * pointer_fade;
                        let outer = (1. - edge.max(0.) / 10.).max(0.).powi(2);
                        if layered {
                            let line = |w: f32| {
                                (0.5 + (w * 0.5 - (edge - 2.).abs()) * scale).clamp(0., 1.)
                            };
                            let r = distance / 129.6;
                            let core = if r < 0.26 {
                                0.98 - 0.1 * r / 0.26
                            } else if r < 0.58 {
                                0.88 - 0.58 * (r - 0.26) / 0.32
                            } else {
                                (1. - r).max(0.) * 0.30 / 0.42
                            };
                            c = mix(c, tint, strength * light * 0.42 * line(4.2));
                            c = mix(c, tint, (strength * 1.05).min(1.) * light * line(1.85));
                            c = mix(
                                c,
                                mix([255.; 3], [250., 253., 255.], (r / 0.26).min(1.)),
                                strength * core * line(1.15) * pointer_fade,
                            );
                        }
                        c = mix(
                            c,
                            tint,
                            strength
                                * ((0.09 + glow) * rim
                                    + if layered {
                                        light * 0.11 * outer
                                    } else {
                                        light * (0.24 * outer + 0.46 * rim + 0.57 * hair)
                                    }),
                        );
                    }
                    if do_tinted && dist2 < 81.6 * 81.6 {
                        let d = dist2.sqrt() / 81.6;
                        let fill = if d < 0.55 {
                            0.11 - 0.08 * d / 0.55
                        } else {
                            0.03 * (1. - d) / 0.45
                        };
                        c = mix(c, [255.; 3], strength * fill * hot);
                    }
                    if do_reflect && edge < 5. {
                        let mirror = 1. - ((dx + 0.32 * (x - width * 0.5)).abs() / 210.).min(1.);
                        let grazing = (1. - (dy.abs() / 155.).min(1.)).powi(2);
                        c = mix(
                            c,
                            reflected,
                            hot * strength * mirror.powi(2) * grazing * rim * 0.34,
                        );
                    }
                    if do_glass_bevel {
                        c = mix(c, [255.; 3], hair * top * 0.14 + bevel * top * 0.07);
                        c = mix(c, sky.base, bevel * v * 0.18);
                    }
                    if do_highlight {
                        let inner = if dist2 < 20736. {
                            (1. - (dx * dx / 20736. + dy * dy / 6400.).sqrt()).max(0.)
                        } else {
                            0.
                        };
                        let spec = if dist2 < 20164. {
                            (1. - (dx * dx / 20164. + dy * dy / 8464.).sqrt()).max(0.)
                        } else {
                            0.
                        };
                        let slope = (0.788 * x + 0.616 * y) * inv_slope;
                        let diagonal = 0.61 * (1. - slope / 0.16).max(0.)
                            + 0.28 * ((slope - 0.68) / 0.32).max(0.);
                        c = mix(
                            c,
                            sky.a,
                            hl_power
                                * (0.08 * inner * hot
                                    + hair * 0.46 * (1. - (slope - 0.92).abs() / 0.24).max(0.)),
                        );
                        c = mix(
                            c,
                            [255.; 3],
                            hl_power
                                * (0.11 * (1. - v) * bevel
                                    + hair * (diagonal + 0.84 * spec * hot)),
                        );
                    }
                    if let Some((head, opacity, done)) = beam
                        && edge < 7.
                    {
                        // SVG's negative dash offset advances the *start* of each dash.
                        let tail = (perimeter(
                            x - 1.,
                            y - 1.,
                            width - 2.,
                            height - 2.,
                            (radius - 1.).max(0.),
                        ) - head)
                            .rem_euclid(1.);
                        let color = if done { [134., 217., 176.] } else { sky.a };
                        let tip = if done {
                            [190., 249., 214.]
                        } else {
                            mix(sky.a, [255.; 3], 0.7)
                        };
                        let stroke = |start: f32, length: f32, weight: f32, blur: f32| {
                            let along =
                                ((tail - start - 0.5 * length + 0.5).rem_euclid(1.) - 0.5).abs();
                            let d = ((along - 0.5 * length).max(0.) * perim_len).hypot(edge - 1.);
                            ((weight * 0.5 + blur - d) / (2. * blur)).clamp(0., 1.) * opacity
                        };
                        c = mix(c, color, 0.5 * stroke(0., 0.115, 3.5, 2.));
                        c = mix(c, color, 0.48 * stroke(0.012, 0.085, 1.9, 0.5));
                        c = mix(c, color, stroke(0.051, 0.049, 1.9, 0.5));
                        c = mix(c, tip, stroke(0.088, 0.013, 2.3, 0.5));
                    }
                }
                let jitter = if dither {
                    ((col.wrapping_mul(73) ^ row.wrapping_mul(131)) & 255) as f32 / 255.
                } else {
                    0.
                };
                out[0] = (c[2] + jitter) as u8;
                out[1] = (c[1] + jitter) as u8;
                out[2] = (c[0] + jitter) as u8;
                out[3] = 255;
            }
        }
    };

    let n_threads = workers(w_usize * h_usize);
    if n_threads <= 1 {
        run_rows(0, base, bytes);
    } else {
        let rows_per = h_usize.div_ceil(n_threads);
        draw_scope(|s| {
            for (ci, (bc, dc)) in base
                .chunks(rows_per * w_usize)
                .zip(bytes.chunks_mut(rows_per * w_usize * 4))
                .enumerate()
            {
                let y0 = ci * rows_per;
                s.spawn(move |_| run_rows(y0, bc, dc));
            }
        });
    }
}

#[cfg(test)]
mod perf_tests {
    use super::{
        Backdrop, Color, Optics, Params, Rim, Sky, Task, Zone, build_editor_base, media, mix,
        perimeter, render_editor_frame, rgb3,
    };
    use std::time::Instant;

    fn reference_soften(b: &mut Backdrop, rows: usize, sigma: f32, saturation: f32) {
        let d = (sigma * (2. * std::f32::consts::PI).sqrt() * 0.75)
            .round()
            .max(1.) as usize;
        let r = d / 2;
        let passes = if d.is_multiple_of(2) {
            [(r, r - 1), (r - 1, r), (r, r)]
        } else {
            [(r, r); 3]
        };
        let mut scratch = vec![[0.; 3]; rows.max(b.width)];
        for (lines, count, step, stride) in [
            (rows, b.width, b.width, 1),
            (b.width, rows, 1, b.width),
        ] {
            for line in 0..lines {
                let at = line * step;
                for (left, right) in passes {
                    if left + right == 0 {
                        continue;
                    }
                    for (i, dst) in scratch[..count].iter_mut().enumerate() {
                        *dst = b.pixels[at + i * stride];
                    }
                    let inv = 1. / (left + right + 1) as f32;
                    let mut sum = scratch[0].map(|v| v * left as f32);
                    for i in 0..=right {
                        for (v, c) in sum.iter_mut().zip(scratch[i.min(count - 1)]) {
                            *v += c;
                        }
                    }
                    for i in 0..count {
                        b.pixels[at + i * stride] = sum.map(|v| v * inv);
                        let add = scratch[(i + right + 1).min(count - 1)];
                        let sub = scratch[i.saturating_sub(left)];
                        for j in 0..3 {
                            sum[j] += add[j] - sub[j];
                        }
                    }
                }
            }
        }
        for c in &mut b.pixels[..rows * b.width] {
            let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            *c = c.map(|v| v + (v - l) * (saturation - 1.));
        }
    }

    fn median_us(mut samples: Vec<u128>) -> (u128, u128) {
        samples.sort_unstable();
        let med = samples[samples.len() / 2];
        let p95 = samples[(samples.len() * 95 / 100).min(samples.len() - 1)];
        (med, p95)
    }

    fn max_color_diff(a: &[Color], b: &[Color]) -> f32 {
        assert_eq!(a.len(), b.len());
        a.iter()
            .zip(b)
            .flat_map(|(x, y)| (0..3).map(move |k| (x[k] - y[k]).abs()))
            .fold(0f32, f32::max)
    }

    #[test]
    fn prism_lossless_equivalence_and_speedup_benchmark() {
        let mut opts = Optics::default();
        opts.mode = 2;
        opts.ambient = true;
        opts.intensity = 85;
        opts.glass = 72;
        opts.highlight = true;
        opts.rim = true;
        opts.material = 0;

        // 1. Sky::raster_light lossless equivalence + timing (256x144, dark/light/reading/surge).
        let player = media::Player::default();
        for (theme, reading, surge) in [
            ("obsidian", true, 0.35),
            ("crystal", false, 0.0),
            ("warm", true, 0.6),
            ("alabaster", false, 0.25),
        ] {
            let params = Params {
                zone: Zone::Workspace,
                theme,
                opts,
                owner: gpui_kit::EntityId::from(1u64),
                reading,
                task: Task::default(),
                focus: true,
                revision: 0,
            };
            let sky = Sky::new(params, 4.2, surge, [1600., 900.], true);
            let bare = Optics { wallpaper: 0, ..opts };
            let mut ref_b = Backdrop::default();
            ref_b.raster(256., 144., |x, y| sky.sample(x, y, bare, &player));
            let mut opt_b = Backdrop::default();
            sky.raster_light(&mut opt_b, 256., 144., bare);
            let mut max_d = 0f32;
            let mut max_at = 0usize;
            for (idx, (a, b)) in ref_b.pixels.iter().zip(&opt_b.pixels).enumerate() {
                let d = (a[0] - b[0]).abs().max((a[1] - b[1]).abs()).max((a[2] - b[2]).abs());
                if d > max_d {
                    max_d = d;
                    max_at = idx;
                }
            }
            assert!(
                max_d < 0.02,
                "Sky raster_light diff {max_d} for {theme}/{reading} at row={} col={} ref={:?} opt={:?}",
                max_at / opt_b.width,
                max_at % opt_b.width,
                ref_b.pixels[max_at],
                opt_b.pixels[max_at],
            );
        }
        let sky = Sky::new(
            Params {
                zone: Zone::Workspace,
                theme: "obsidian",
                opts,
                owner: gpui_kit::EntityId::from(1u64),
                reading: true,
                task: Task::default(),
                focus: true,
                revision: 0,
            },
            4.2,
            0.35,
            [1600., 900.],
            true,
        );
        let bare = Optics { wallpaper: 0, ..opts };
        let mut ref_b = Backdrop::default();
        let mut opt_b = Backdrop::default();
        let mut ref_sky = Vec::new();
        let mut opt_sky = Vec::new();
        for i in 0..15 {
            let t0 = Instant::now();
            ref_b.raster(256., 144., |x, y| sky.sample(x, y, bare, &player));
            let d0 = t0.elapsed().as_micros();
            let t1 = Instant::now();
            sky.raster_light(&mut opt_b, 256., 144., bare);
            let d1 = t1.elapsed().as_micros();
            if i >= 3 {
                ref_sky.push(d0);
                opt_sky.push(d1);
            }
        }

        // 2. Backdrop::soften lossless equivalence + timing (1600x900, sigma=12, sat=1.14).
        let mut seed = Backdrop::default();
        seed.raster_par(1600., 900., |x, y| {
            [
                (x * 255.).clamp(0., 255.),
                (y * 255.).clamp(0., 255.),
                (((x + y) * 0.5) * 255.).clamp(0., 255.),
            ]
        });
        let mut b_ref = Backdrop {
            pixels: seed.pixels.clone(),
            width: seed.width,
            height: seed.height,
        };
        let mut b_opt = Backdrop {
            pixels: seed.pixels.clone(),
            width: seed.width,
            height: seed.height,
        };
        let bh = b_ref.height;
        reference_soften(&mut b_ref, bh, 12., 1.14);
        let mut tmp = Vec::new();
        b_opt.soften_with(b_opt.height, 12., 1.14, &mut tmp);
        let soften_diff = max_color_diff(&b_ref.pixels, &b_opt.pixels);
        assert!(soften_diff < 0.05, "Backdrop::soften diff {soften_diff}");

        let mut ref_soften = Vec::new();
        let mut opt_soften = Vec::new();
        for i in 0..8 {
            b_ref.pixels.clone_from(&seed.pixels);
            let t0 = Instant::now();
            reference_soften(&mut b_ref, bh, 12., 1.14);
            let d0 = t0.elapsed().as_micros();

            b_opt.pixels.clone_from(&seed.pixels);
            let t1 = Instant::now();
            b_opt.soften_with(b_opt.height, 12., 1.14, &mut tmp);
            let d1 = t1.elapsed().as_micros();
            if i >= 2 {
                ref_soften.push(d0);
                opt_soften.push(d1);
            }
        }

        // 3. Zone::Editor lossless equivalence + timing (1280x180, liquid glass + pointer + beam).
        let (nx, ny) = (1280u32, 180u32);
        let (width, height) = (1280f32, 180f32);
        let radius = opts.radius();
        let glass = opts.glass as f32 / 100.;
        let glow = 0.16f32;
        let strength = opts.intensity as f32 / 100.;
        let dark = true;
        let mut ed_bg = Backdrop::default();
        ed_bg.raster_par(width * 0.5, height * 0.5, |u, v| {
            [40. + 180. * u, 60. + 140. * v, 100. + 120. * (1. - u)]
        });
        ed_bg.lens_blur();
        // Verify Backdrop::lens_blur exact equivalence on a <= 32768 px crop (R=14, sigma=4.5).
        {
            let mut lb_opt = Backdrop::default();
            lb_opt.raster_par(256., 90., |u, v| {
                [40. + 180. * u, 60. + 140. * v, 100. + 120. * (1. - u)]
            });
            let mut lb_ref = Backdrop {
                pixels: lb_opt.pixels.clone(),
                width: lb_opt.width,
                height: lb_opt.height,
            };
            lb_opt.lens_blur();
            const R: usize = 14;
            let k: [f32; R + 1] = std::array::from_fn(|i| (-0.5 * (i as f32 / 4.5).powi(2)).exp());
            let sum = 2. * k.iter().sum::<f32>() - k[0];
            let k = k.map(|v| v / sum);
            let (w, h) = (lb_ref.width, lb_ref.height);
            let mut line = vec![[0f32; 3]; w.max(h) + 2 * R];
            for y in 0..h {
                let row = &mut lb_ref.pixels[y * w..(y + 1) * w];
                for j in 0..w + 2 * R {
                    line[j] = row[j.saturating_sub(R).min(w - 1)];
                }
                for (j, dst) in row.iter_mut().enumerate() {
                    let mut c = line[j + R].map(|v| v * k[0]);
                    for d in 1..=R {
                        for ch in 0..3 {
                            c[ch] += (line[j + R - d][ch] + line[j + R + d][ch]) * k[d];
                        }
                    }
                    *dst = c;
                }
            }
            for x in 0..w {
                for j in 0..h + 2 * R {
                    line[j] = lb_ref.pixels[j.saturating_sub(R).min(h - 1) * w + x];
                }
                for y in 0..h {
                    let mut c = line[y + R].map(|v| v * k[0]);
                    for d in 1..=R {
                        for ch in 0..3 {
                            c[ch] += (line[y + R - d][ch] + line[y + R + d][ch]) * k[d];
                        }
                    }
                    let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                    lb_ref.pixels[y * w + x] =
                        c.map(|v| (v + (v - lum) * 0.22).clamp(0., 255.));
                }
            }
            let lb_diff = max_color_diff(&lb_ref.pixels, &lb_opt.pixels);
            assert!(lb_diff < 0.01, "Backdrop::lens_blur diff {lb_diff}");
        }
        let mut lens_map = prism_core::glass::LensMap::default();
        let lens = prism_core::glass::Lens {
            width,
            height,
            radius,
            strength: 1.,
        };
        let (mw, mh) = (512u32, 72u32);
        let map = lens_map.prepare(lens, mw, mh);
        let rim = Rim::new(&sky, opts, false);
        let pointer = Some((420.0f32, 85.0f32, 1.0f32));
        let hot = 1.0f32;
        let beam = Some((0.62f32, 0.9f32, false));

        // Scalar reference implementation (verbatim original loop).
        let mut ref_bytes = vec![0u8; (nx * ny * 4) as usize];
        let run_ref_editor = |out_bytes: &mut [u8]| {
            let mut pixels = out_bytes.chunks_exact_mut(4);
            for row in 0..ny {
                let v = (row as f32 + 0.5) / ny as f32;
                let y = v * height;
                for col in 0..nx {
                    let u = (col as f32 + 0.5) / nx as f32;
                    let x = u * width;
                    let [du, dv, edge, bevel] = prism_core::glass::offset(map, mw, mh, u, v);
                    let bg = ed_bg.sample(u + du * glass, v + dv * glass);
                    let mut c = mix(sky.paper, bg, opts.transmission());
                    let angle = |a: f32, b: f32| (a * x + b * y) / (a * width + b * height);
                    let slant = angle(0.777146, 0.62932);
                    let vertical = angle(0.06976, 0.99756);
                    c = mix(c, sky.a, 0.05 * (1. - vertical / 0.52).max(0.));
                    c = mix(c, [255.; 3], 0.115 * glass * (1. - slant / 0.22).max(0.));
                    c = mix(c, sky.a, 0.06 * ((slant - 0.72) / 0.28).max(0.));
                    let bottom = (1. - edge.max(0.) / 3.).max(0.) * v;
                    c = mix(c, [0.; 3], bottom * bottom * 0.22);
                    c = mix(c, sky.a, 0.04 * glow);
                    let (dx, dy) = (x - 420., y - 85.);
                    let dist2 = dx * dx + dy * dy;
                    let rim_k = (1. - edge.max(0.) / 4.).max(0.);
                    let hair = (1.5 - edge.max(0.)).clamp(0., 1.);
                    if edge < 10. {
                        let distance = dist2.sqrt();
                        let (tint, gain) = rim.at(distance / 240.);
                        let outer = (1. - edge.max(0.) / 10.).max(0.).powi(2);
                        c = mix(
                            c,
                            tint,
                            strength
                                * ((0.09 + glow) * rim_k
                                    + gain * (0.24 * outer + 0.46 * rim_k + 0.57 * hair)),
                        );
                    }
                    if edge < 5. {
                        let mirror = 1. - ((dx + 0.32 * (x - width * 0.5)).abs() / 210.).min(1.);
                        let grazing = (1. - (dy.abs() / 155.).min(1.)).powi(2);
                        let reflected = mix(rgb3(sky.spectrum[3]), rgb3(sky.spectrum[0]), v);
                        c = mix(
                            c,
                            reflected,
                            hot * strength * mirror.powi(2) * grazing * rim_k * 0.34,
                        );
                    }
                    let top = (1. - v).powi(2);
                    c = mix(c, [255.; 3], hair * top * 0.14 + bevel * top * 0.07);
                    c = mix(c, sky.base, bevel * v * 0.18);
                    let inner = (1. - (dx * dx / 20736. + dy * dy / 6400.).sqrt()).max(0.);
                    let spec = (1. - (dx * dx / 20164. + dy * dy / 8464.).sqrt()).max(0.);
                    let slope = (0.788 * x + 0.616 * y) / (0.788 * width + 0.616 * height);
                    let diagonal = 0.61 * (1. - slope / 0.16).max(0.)
                        + 0.28 * ((slope - 0.68) / 0.32).max(0.);
                    let pwr = 0.4 + 0.6 * glass;
                    c = mix(
                        c,
                        sky.a,
                        pwr * (0.08 * inner * hot
                            + hair * 0.46 * (1. - (slope - 0.92).abs() / 0.24).max(0.)),
                    );
                    c = mix(
                        c,
                        [255.; 3],
                        pwr * (0.11 * (1. - v) * bevel + hair * (diagonal + 0.84 * spec * hot)),
                    );
                    if edge < 7. {
                        let tail =
                            (perimeter(x - 1., y - 1., width - 2., height - 2., radius - 1.)
                                - 0.62)
                                .rem_euclid(1.);
                        let color = sky.a;
                        let tip = mix(sky.a, [255.; 3], 0.7);
                        let len = (2. * (width + height - 4. * radius)
                            + std::f32::consts::TAU * (radius - 1.))
                            .max(1.);
                        let stroke = |start: f32, length: f32, weight: f32, blur: f32| {
                            let along =
                                ((tail - start - 0.5 * length + 0.5).rem_euclid(1.) - 0.5).abs();
                            let d = ((along - 0.5 * length).max(0.) * len).hypot(edge - 1.);
                            ((weight * 0.5 + blur - d) / (2. * blur)).clamp(0., 1.) * 0.9
                        };
                        c = mix(c, color, 0.5 * stroke(0., 0.115, 3.5, 2.));
                        c = mix(c, color, 0.48 * stroke(0.012, 0.085, 1.9, 0.5));
                        c = mix(c, color, stroke(0.051, 0.049, 1.9, 0.5));
                        c = mix(c, tip, stroke(0.088, 0.013, 2.3, 0.5));
                    }
                    let jitter =
                        ((col.wrapping_mul(73) ^ row.wrapping_mul(131)) & 255) as f32 / 255.;
                    let dst = pixels.next().unwrap();
                    dst.copy_from_slice(&[
                        (c[2] + jitter) as u8,
                        (c[1] + jitter) as u8,
                        (c[0] + jitter) as u8,
                        255,
                    ]);
                }
            }
        };
        run_ref_editor(&mut ref_bytes);

        let base_cells = build_editor_base(
            &ed_bg, map, mw, mh, nx, ny, width, height, glass, glass, glow, dark, opts, &sky,
        );
        let mut opt_bytes = vec![0u8; (nx * ny * 4) as usize];
        render_editor_frame(
            &base_cells,
            &mut opt_bytes,
            nx,
            ny,
            width,
            height,
            1.,
            radius,
            glass,
            glow,
            strength,
            dark,
            opts,
            &sky,
            &rim,
            pointer,
            hot,
            beam,
        );
        let max_ed_diff = ref_bytes
            .iter()
            .zip(&opt_bytes)
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        assert!(
            max_ed_diff <= 1,
            "Editor lossless pixel diff exceeded 1 LSB: {max_ed_diff}"
        );

        let mut ref_ed = Vec::new();
        let mut opt_ed = Vec::new();
        for i in 0..15 {
            let t0 = Instant::now();
            run_ref_editor(&mut ref_bytes);
            let d0 = t0.elapsed().as_micros();
            let t1 = Instant::now();
            render_editor_frame(
                &base_cells,
                &mut opt_bytes,
                nx,
                ny,
                width,
                height,
                1.,
                radius,
                glass,
                glow,
                strength,
                dark,
                opts,
                &sky,
                &rim,
                pointer,
                hot,
                beam,
            );
            let d1 = t1.elapsed().as_micros();
            if i >= 3 {
                ref_ed.push(d0);
                opt_ed.push(d1);
            }
        }

        let (sky_r_m, sky_r_p95) = median_us(ref_sky);
        let (sky_o_m, sky_o_p95) = median_us(opt_sky);
        let (sof_r_m, sof_r_p95) = median_us(ref_soften);
        let (sof_o_m, sof_o_p95) = median_us(opt_soften);
        let (ed_r_m, ed_r_p95) = median_us(ref_ed);
        let (ed_o_m, ed_o_p95) = median_us(opt_ed);
        eprintln!(
            "PRISM_BENCH sky_256x144: ref={sky_r_m}us(p95={sky_r_p95}us) opt={sky_o_m}us(p95={sky_o_p95}us) speedup={:.2}x",
            sky_r_m as f64 / sky_o_m.max(1) as f64
        );
        eprintln!(
            "PRISM_BENCH soften_1600x900: ref={sof_r_m}us(p95={sof_r_p95}us) opt={sof_o_m}us(p95={sof_o_p95}us) speedup={:.2}x max_diff={soften_diff:.5}",
            sof_r_m as f64 / sof_o_m.max(1) as f64
        );
        eprintln!(
            "PRISM_BENCH editor_1280x180: ref={ed_r_m}us(p95={ed_r_p95}us) opt={ed_o_m}us(p95={ed_o_p95}us) speedup={:.2}x max_lsb_diff={max_ed_diff}",
            ed_r_m as f64 / ed_o_m.max(1) as f64
        );
    }
}
