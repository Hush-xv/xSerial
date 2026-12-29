use super::*;
use std::cell::Cell;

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
        &self,
        p: Palette,
        compact: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let tab = self.tab();
        let cursor = w.use_keyed_state(("rail-cursor", tab.log.entity_id()), cx, |_, _| {
            Cell::new(None::<usize>)
        });
        let hover = cursor.read(cx).get();
        let sim = tab.log.read(cx).sim();
        let rates = &sim.monitor.live_rates;
        let now = if sim.connected && settings::motion_enabled() {
            Instant::now()
        } else {
            rates.data.back().map_or_else(Instant::now, |s| s.end)
        };
        let current = rates.rate;
        let totals = [sim.rx, sim.tx];
        let errors = tab.serial.faults.iter().sum::<u64>();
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
            let log = tab.log.clone();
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
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, w, cx| {
                            area.set(b);
                            let rates = &log.read(cx).sim().monitor.live_rates;
                            paint_rates(b, rates, i, now, hover, color, p.edge, w);
                        },
                    )
                    .absolute()
                    .size_full(),
                );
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
        for (name, total) in [(settings::tr("累计接收"), totals[0]), (settings::tr("累计发送"), totals[1])] {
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
    if b.size.height <= px(4.) || b.size.width <= px(0.) {
        return;
    }
    let dx = b.size.width / 60.;
    let height = b.size.height - px(4.);
    let base = b.bottom() - px(2.);
    let max = rates.scale[direction].max(1.);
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
    let x_at = |t: Instant| b.right() - dx * now.saturating_duration_since(t).as_secs_f32().min(60.);
    let base_f = f32::from(base);
    let top_f = f32::from(base - height);
    let mut line = PathBuilder::stroke(px(1.5));
    let mut area = PathBuilder::fill();
    let mut drew_line = false;
    let mut drew_area = false;

    type ScratchBuffers = (Vec<(f32, f32)>, Vec<std::ops::Range<usize>>);
    thread_local! {
        static SCRATCH: std::cell::RefCell<ScratchBuffers> =
            const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
    }
    SCRATCH.with_borrow_mut(|(points, runs)| {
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
            let gap = last_end.is_some_and(|prev| {
                sample.start.saturating_duration_since(prev) > Duration::from_millis(350)
            });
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
            let tip = if now.saturating_duration_since(sample.end) <= Duration::from_millis(350) {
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
            drew_line = true;
            let first = pts[0];
            let last = pts[pts.len() - 1];
            // Idle zero-rate run: emit one baseline segment and skip zero-area fill.
            if pts.iter().all(|&(_, y)| (base_f - y).abs() < 0.05) {
                line.move_to(point(px(first.0), base));
                line.line_to(point(px(last.0), base));
                continue;
            }
            drew_area = true;
            line.move_to(point(px(first.0), px(first.1)));
            area.move_to(point(px(first.0), base));
            area.line_to(point(px(first.0), px(first.1)));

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
                if (x1 - x0) < 2.0
                    || ((y1 - y0).abs() < 0.25 && m0.abs() < 0.25 && m1.abs() < 0.25)
                {
                    let p1 = point(px(x1), px(y1));
                    line.line_to(p1);
                    area.line_to(p1);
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
                        let pt = point(px(x), px(y));
                        line.line_to(pt);
                        area.line_to(pt);
                    }
                }
            }
            area.line_to(point(px(last.0), base));
            area.close();
        }
    });
    if drew_area
        && let Ok(path) = area.build()
    {
        w.paint_path(path, color.opacity(0.16));
    }
    if drew_line
        && let Ok(path) = line.build()
    {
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
