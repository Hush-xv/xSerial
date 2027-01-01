use super::*;

#[derive(Default, Copy, Clone)]
pub(in crate::desktop) struct Fit {
    floor: [f32; 3],
    style: (f32, f32, bool, bool),
}

impl Console {
    pub(super) fn fit_level(&self, slot: usize, width: f32, breaks: [f32; 3], cx: &App) -> usize {
        let (scale, size) = settings::with_current(|a| (a.scale(), a.size()));
        let style = (
            scale,
            size,
            self.log().read(cx).mode == Mode::Hex,
            self.collapsed,
        );
        let mut fit = self.fits[slot].get();
        if fit.style != style {
            fit = Fit {
                style,
                ..Default::default()
            };
            self.fits[slot].set(fit);
        }
        let scale = style.0.max(style.1 / 13.).max(0.8);
        (0..3)
            .take_while(|&i| width >= (breaks[i] * scale).max(fit.floor[i]))
            .count()
    }

    // Measure inside the actual lane. A failed tier only retries after growth.
    pub(super) fn fit_band(&self, slot: usize, tier: usize, bar: Div, cx: &Context<Self>) -> Div {
        if tier == 0 {
            return bar;
        }
        let state = self.fits[slot].clone();
        let owner = cx.weak_entity();
        bar.relative()
            .child(div().absolute().left_0().top_0().size_full())
            .on_children_prepainted(move |bounds, _, cx| {
                let Some((lane, children)) = bounds.split_first() else {
                    return;
                };
                let Some(tail) = children.last() else { return };
                let excess = f32::from(tail.right() - lane.right());
                if excess <= 0.5 || lane.size.width <= px(0.) {
                    return;
                }
                let mut fit = state.get();
                let min = f32::from(lane.size.width) + excess + 16.;
                if fit.floor[tier - 1] >= min {
                    return;
                }
                fit.floor[tier - 1] = min;
                state.set(fit);
                let owner = owner.clone();
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |console, cx| {
                        // The measured band belongs to a cached child. Redrawing
                        // only Console can replay the overflowing tier unchanged.
                        let part = match slot {
                            1 => Part::Composer,
                            2 => Part::Page,
                            3 => Part::Offline,
                            _ => Part::Toolbar, // text, Trice and HEX
                        };
                        console.regions.refresh(&[part], cx);
                        // The parent also reserves height for the composer tier.
                        if part == Part::Composer {
                            cx.notify();
                        }
                    });
                });
            })
    }
}
