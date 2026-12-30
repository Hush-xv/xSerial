use super::*;
use std::cell::Cell;

const TIP: Duration = Duration::from_millis(350);

// Only two small rail images are retained per window. Their clips stay fixed
// while the sample timeline moves by a fraction of a pixel each frame.
#[derive(Default, Clone)]
pub(super) struct RateStrip(Rc<std::cell::RefCell<Option<Strip>>>);

struct Strip {
    session: EntityId,
    end: Instant,
    bounds: Bounds<Pixels>,
    color: Hsla,
    scale: f32,
    image: Arc<RenderImage>,
    handle: Option<gpui_kit::gpui::PaintedPrimitive>,
}

impl Strip {
    fn position(&self, now: Instant) -> Bounds<Pixels> {
        let mut b = self.bounds;
        let step = b.size.width / 60.;
        b.origin.x -= step * now.saturating_duration_since(self.end).as_secs_f32();
        // Extend the live tip beyond the clip, up to the existing gap cutoff.
        b.size.width += step * TIP.as_secs_f32();
        b
    }
}

impl RateStrip {
    pub(super) fn translate(&self, session: EntityId, now: Instant, w: &mut Window) -> bool {
        self.0.borrow().as_ref().is_some_and(|s| {
            s.session == session
                && now.saturating_duration_since(s.end) <= TIP
                && s.handle
                    .as_ref()
                    .is_some_and(|h| w.update_painted_bounds(h, s.position(now)))
        })
    }

    fn paint(
        &self,
        session: EntityId,
        b: Bounds<Pixels>,
        rates: &monitor::rates::Rates,
        direction: usize,
        now: Instant,
        color: Hsla,
        w: &mut Window,
    ) -> bool {
        let Some(end) = rates.data.back().map(|v| v.end) else {
            return false;
        };
        if now.saturating_duration_since(end) > TIP
            || b.size.height <= px(4.)
            || b.size.width <= px(0.)
        {
            return false;
        }
        let mut slot = self.0.borrow_mut();
        if slot.as_ref().is_none_or(|s| {
            s.session != session
                || s.end != end
                || s.bounds.size != b.size
                || s.scale != w.scale_factor()
                || s.color != color
        }) {
            let mut runs = Vec::new();
            let height = f32::from(b.size.height);
            let width = f32::from(b.size.width) * (1. + TIP.as_secs_f32() / 60.);
            let local = Bounds::new(point(px(0.), px(0.)), b.size);
            rate_runs(local, rates, direction, end, |points| {
                runs.push(
                    points
                        .iter()
                        .map(|&(x, y)| (x as f64, (height - 2. - y) as f64))
                        .collect::<Vec<_>>(),
                );
            });
            let Some(tip) = runs.last_mut() else {
                return false;
            };
            if let Some(&(x, y)) = tip.last()
                && x >= f32::from(b.size.width) as f64 - 0.1
            {
                tip.push((width as f64, y));
            }
            let input = charts::RasterInput {
                lanes: vec![charts::RasterLane {
                    runs: Arc::new(runs),
                    lane_top: 2.,
                    lane_bottom: height - 2.,
                    min: 0.,
                    max: (height - 4.) as f64,
                    pad_fraction: 0.,
                    color,
                    stroke: 1.5,
                    fill: 0.16,
                }],
                start: 0.,
                end: width as f64,
                width,
                height,
                density: charts::raster_density(w, width, height),
                #[cfg(test)]
                direct: false,
            };
            let Some(tex) = charts::raster::draw_rate_strip(&input) else {
                return false;
            };
            if let Some(old) = slot.take() {
                let _ = w.drop_image(old.image);
            }
            *slot = Some(Strip {
                session,
                end,
                bounds: b,
                color,
                scale: w.scale_factor(),
                image: tex.image,
                handle: None,
            });
        }
        let strip = slot.as_mut().unwrap();
        strip.bounds = b;
        match w.paint_image_subpixel(strip.position(now), strip.image.clone(), 0) {
            Ok(handle) => {
                strip.handle = handle;
                true
            }
            Err(_) => {
                strip.handle = None;
                false
            }
        }
    }
}

impl Console {
    pub(super) fn open_events(&mut self, cx: &mut Context<Self>) {
        self.zen = false;
        self.pane = Some(Pane::Stats);
        self.log().update(cx, |log, cx| {
            log.sim_mut().monitor.page = 1;
            cx.notify();
        });
        cx.notify();
    }
    pub(super) fn open_rate_history(&mut self, cx: &mut Context<Self>) {
        self.zen = false;
        self.pane = Some(Pane::Stats);
        self.log().update(cx, |log, cx| {
            log.sim_mut().monitor.page = 0;
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn rail_rates(
        &mut self,
        p: Palette,
        compact: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let session = self.log();
        let cursor = w.use_keyed_state(("rail-cursor", session.entity_id()), cx, |_, _| {
            Cell::new(None::<usize>)
        });
        let hover = cursor.read(cx).get();
        let sim = session.read(cx).sim();
        let rates = &sim.monitor.live_rates;
        let now = if sim.connected && settings::motion_enabled() {
            Instant::now()
        } else {
            rates.data.back().map_or_else(Instant::now, |s| s.end)
        };
        self.regions.rate_time = Some(now);
        self.regions.rate_sample = rates.data.back().map(|v| v.end);
        self.regions.rate_hover = hover.is_some();
        let current = rates.rate;
        let totals = [sim.rx, sim.tx];
        let errors = self.tab().serial.faults.iter().sum::<u64>();
        let picked = &rates.data;
        let sample = hover.and_then(|bin| {
            if bin == 599 {
                return picked.back().copied();
            }
            let age = (599.5 - bin as f64) * 0.1;
            let at = now.checked_sub(Duration::from_secs_f64(age))?;
            let i = picked.partition_point(|v| v.end < at);
            picked.get(i).filter(|v| v.start <= at).copied()
        });
        let when = match (hover, sample) {
            (_, Some(v)) => simulation::clock_text(v.time)[..10].to_owned(),
            (Some(_), _) => "无采样".into(),
            _ => "60 s".into(),
        };
        let mut panel = div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(unit(12.))
            .gap(unit(if compact { 2. } else { 5. }))
            .child(
                row()
                    .gap_1()
                    .flex_shrink_0()
                    .child(section_title(settings::tr("通信速率"), p).flex_1())
                    .child(mono(when).text_color(p.sub))
                    .child(
                        tool("rail-monitor", I::Maximize, "展开速率历史分析")
                            .on_click(cx.listener(|s, _, _, cx| s.open_rate_history(cx))),
                    ),
            );
        for (i, label, color) in [(0, "↓ RX", p.rx), (1, "↑ TX", p.tx)] {
            let log = session.clone();
            let value = match hover {
                None => rate_label(current[i]),
                Some(_) => sample.map_or_else(|| "—".into(), |v| rate_label(v.rate[i])),
            };
            let area = Rc::new(Cell::new(Bounds::<Pixels>::default()));
            let bounds = area.clone();
            let moved = cursor.clone();
            let left = cursor.clone();
            let chart = div()
                .id(("rail-chart", i))
                .w_full()
                .flex_1()
                .min_h_0()
                .relative()
                .overflow_hidden()
                .on_mouse_move(cx.listener(move |s, event: &MouseMoveEvent, _, cx| {
                    let rect = bounds.get();
                    if rect.size.width <= px(0.) {
                        return;
                    }
                    let bin = (((event.position.x - rect.origin.x) / rect.size.width * 600.)
                        as usize)
                        .min(599);
                    if moved.read(cx).replace(Some(bin)) != Some(bin) {
                        s.regions.rates(cx);
                    }
                }))
                .on_hover(cx.listener(move |s, over: &bool, _, cx| {
                    if !over && left.read(cx).take().is_some() {
                        s.regions.rates(cx);
                    }
                }))
                .child(self.region(
                    if i == 0 { Part::RateRx } else { Part::RateTx },
                    StyleRefinement::default().absolute().size_full(),
                    cx,
                    move |s, _, _| {
                        let now = s.regions.rate_time.unwrap_or(now);
                        let strip = s.regions.strips[i].clone();
                        let log = log.clone();
                        let area = area.clone();
                        canvas(
                            |_, _, _| (),
                            move |b, _, w, cx| {
                                area.set(b);
                                let sim = log.read(cx).sim();
                                let rates = &sim.monitor.live_rates;
                                paint_grid(b, p.edge, w);
                                if hover.is_none()
                                    && sim.connected
                                    && rates.moving(now)
                                    && settings::motion_enabled()
                                    && strip.paint(log.entity_id(), b, rates, i, now, color, w)
                                {
                                    return;
                                }
                                paint_curve(b, rates, i, now, hover, color, w);
                            },
                        )
                        .size_full()
                        .into_any_element()
                    },
                ));
            panel = panel
                .child(
                    row()
                        .text_color(color)
                        .flex_shrink_0()
                        .child(mono(label).font_weight(FontWeight::SEMIBOLD))
                        .child(spacer())
                        .child(mono(value)),
                )
                .child(chart);
        }
        panel = panel.child(
            row()
                .gap_1()
                .flex_shrink_0()
                .child(section_title(settings::tr("通信统计"), p).flex_1())
                .child(self.reset_counts_button(cx)),
        );
        for (name, total) in [
            (settings::tr("累计接收"), totals[0]),
            (settings::tr("累计发送"), totals[1]),
        ] {
            panel = panel.child(
                row()
                    .flex_shrink_0()
                    .child(div().text_color(p.sub).child(name))
                    .child(spacer())
                    .child(mono(brief(total))),
            );
        }
        panel.child(
            row()
                .flex_shrink_0()
                .child(div().text_color(p.sub).child(settings::tr("通信错误")))
                .child(spacer())
                .child(mono(count(errors as usize)).text_color(if errors > 0 {
                    p.bad
                } else {
                    p.sub
                })),
        )
    }
}

// Monotonic sample positions move continuously with smooth monotone cubic interpolation.
pub(super) fn paint_rates(
    b: Bounds<Pixels>,
    rates: &monitor::rates::Rates,
    direction: usize,
    now: Instant,
    hover: Option<usize>,
    color: Hsla,
    edge: Hsla,
    w: &mut Window,
) {
    paint_grid(b, edge, w);
    paint_curve(b, rates, direction, now, hover, color, w);
}

fn paint_grid(b: Bounds<Pixels>, edge: Hsla, w: &mut Window) {
    if b.size.height <= px(4.) || b.size.width <= px(0.) {
        return;
    }
    let dx = b.size.width / 60.;
    let height = b.size.height - px(4.);
    let base = b.bottom() - px(2.);
    let mut grid = PathBuilder::stroke(px(1.));
    for k in 0..=4 {
        let x = b.origin.x + dx * (k * 15) as f32;
        grid.move_to(point(x, b.origin.y));
        grid.line_to(point(x, base));
    }
    for y in [base - height, base - height * 0.5, base] {
        grid.move_to(point(b.origin.x, y));
        grid.line_to(point(b.right(), y));
    }
    if let Ok(path) = grid.build() {
        w.paint_path(path, edge);
    }
}

fn paint_curve(
    b: Bounds<Pixels>,
    rates: &monitor::rates::Rates,
    direction: usize,
    now: Instant,
    hover: Option<usize>,
    color: Hsla,
    w: &mut Window,
) {
    if b.size.height <= px(4.) || b.size.width <= px(0.) {
        return;
    }
    let dx = b.size.width / 60.;
    let base = b.bottom() - px(2.);
    let base_f = f32::from(base);
    let mut line = PathBuilder::stroke(px(1.5));
    let mut area = PathBuilder::fill();
    let mut drew_line = false;
    let mut drew_area = false;

    rate_runs(b, rates, direction, now, |pts| {
        drew_line = true;
        let first = pts[0];
        let last = pts[pts.len() - 1];
        // Idle zero-rate run: emit one baseline segment and skip zero-area fill.
        if pts.iter().all(|&(_, y)| (base_f - y).abs() < 0.05) {
            line.move_to(point(px(first.0), base));
            line.line_to(point(px(last.0), base));
            return;
        }
        drew_area = true;
        line.move_to(point(px(first.0), px(first.1)));
        area.move_to(point(px(first.0), base));
        area.line_to(point(px(first.0), px(first.1)));

        for &(x, y) in &pts[1..] {
            let pt = point(px(x), px(y));
            line.line_to(pt);
            area.line_to(pt);
        }
        area.line_to(point(px(last.0), base));
        area.close();
    });
    if drew_area && let Ok(path) = area.build() {
        w.paint_path(path, color.opacity(0.16));
    }
    if drew_line && let Ok(path) = line.build() {
        w.paint_path(path, color);
    }
    if let Some(bin) = hover {
        let xx = b.origin.x + dx * ((bin as f32 + 0.5) / 10.);
        w.paint_quad(fill(
            Bounds::new(point(xx, b.origin.y), size(px(1.5), b.size.height)),
            color.opacity(0.65),
        ));
    }
}

// Use the same discontinuities and interpolation for vector and retained charts.
fn rate_runs(
    b: Bounds<Pixels>,
    rates: &monitor::rates::Rates,
    direction: usize,
    now: Instant,
    mut emit: impl FnMut(&[(f32, f32)]),
) {
    let dx = b.size.width / 60.;
    let height = b.size.height - px(4.);
    let base = b.bottom() - px(2.);
    let max = rates.scale[direction].max(1.);
    let x_at =
        |t: Instant| b.right() - dx * now.saturating_duration_since(t).as_secs_f32().min(60.);
    let base_f = f32::from(base);
    let top_f = f32::from(base - height);
    type ScratchBuffers = (
        Vec<(f32, f32)>,
        Vec<std::ops::Range<usize>>,
        Vec<(f32, f32)>,
    );
    thread_local! {
        static SCRATCH: std::cell::RefCell<ScratchBuffers> =
            const { std::cell::RefCell::new((Vec::new(), Vec::new(), Vec::new())) };
    }
    SCRATCH.with_borrow_mut(|(points, runs, vertices)| {
        points.clear();
        runs.clear();
        let mut last_end: Option<Instant> = None;
        for sample in &rates.data {
            let left = f32::from(x_at(sample.start));
            let right = f32::from(x_at(sample.end));
            if right <= left {
                continue;
            }
            let y = f32::from(base - height * (sample.rate[direction] as f32 / max).min(1.));
            let gap =
                last_end.is_some_and(|prev| sample.start.saturating_duration_since(prev) > TIP);
            if runs.is_empty() || sample.boundary || gap {
                let start = points.len();
                points.push((left, y));
                runs.push(start..points.len());
            }
            let mid = 0.5 * (left + right);
            if let Some(run) = runs.last_mut()
                && points[run.start..run.end]
                    .last()
                    .is_none_or(|&(px_x, _)| mid > px_x + 0.1)
            {
                points.push((mid, y));
                run.end = points.len();
            }
            last_end = Some(sample.end);
        }
        // Anchor the trailing tip smoothly up to the latest edge so it glides continuously.
        if let (Some(run), Some(sample)) = (runs.last_mut(), rates.data.back()) {
            let right = f32::from(x_at(sample.end));
            let tip = if now.saturating_duration_since(sample.end) <= TIP {
                f32::from(b.right())
            } else {
                right
            };
            let y = f32::from(base - height * (sample.rate[direction] as f32 / max).min(1.));
            if points[run.start..run.end]
                .last()
                .is_none_or(|&(px_x, _)| tip > px_x + 0.1)
            {
                points.push((tip, y));
                run.end = points.len();
            }
        }

        for range in runs.iter() {
            let pts = &points[range.start..range.end];
            if pts.len() < 2 {
                continue;
            }
            vertices.clear();
            vertices.push(pts[0]);
            let n = pts.len();
            // Each tangent is reused as the next segment's left slope.
            let mut tangent = 0.0f32;
            for k in 0..n - 1 {
                let (x0, y0) = pts[k];
                let (x1, y1) = pts[k + 1];
                let m0 = tangent;
                let d0 = y1 - y0;
                let d1 = pts.get(k + 2).map_or(0., |next| next.1 - y1);
                tangent = if d0 * d1 > 0. {
                    let avg = 0.5 * (d0 + d1);
                    let lim = 2.0 * d0.abs().min(d1.abs());
                    avg.clamp(-lim, lim)
                } else {
                    0.
                };
                let m1 = tangent;
                // Sub-pixel / narrow (<2 px) or flat segments gain nothing from 4-step Hermite.
                if (x1 - x0) < 2.0 || ((y1 - y0).abs() < 0.25 && m0.abs() < 0.25 && m1.abs() < 0.25)
                {
                    vertices.push((x1, y1));
                } else {
                    const STEPS: usize = 4;
                    for s in 1..=STEPS {
                        let t = s as f32 / STEPS as f32;
                        let t2 = t * t;
                        let t3 = t2 * t;
                        let h00 = 2. * t3 - 3. * t2 + 1.;
                        let h10 = t3 - 2. * t2 + t;
                        let h01 = -2. * t3 + 3. * t2;
                        let h11 = t3 - t2;
                        let x = x0 + (x1 - x0) * t;
                        let y = (h00 * y0 + h10 * m0 + h01 * y1 + h11 * m1).clamp(top_f, base_f);
                        vertices.push((x, y));
                    }
                }
            }
            emit(vertices);
        }
    });
}
