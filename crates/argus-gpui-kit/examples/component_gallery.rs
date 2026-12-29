//! In-memory controls and live card preview. No service, files or device needed.
use argus_gpui_kit::{
    cards::MetricCard,
    controls::Tone,
    overlays,
    settings::{SettingsCard, commit_input},
};
use argus_gpui_kit::{
    dialog::folding,
    indicators::{SegmentMotion, Slide, state_pill},
    inline::{Align, inline_text, part},
    motion::LiveMotions,
    scrolling::{self, ThumbColors},
    select::{Leaving, Popup, SelectHost, Trigger},
};
use gpui_kit::{
    base::ElementExt as _,
    component::input::{Input, InputState},
    *,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Instant};

mod common;
use common::style;

fn thumb() -> ThumbColors {
    let p = style().colors;
    ThumbColors {
        normal: p.faint,
        active: p.ink,
    }
}
fn rates() -> Vec<String> {
    ["Slow", "Medium", "Fast"].map(String::from).into()
}
struct Gallery {
    shape: usize,
    speed: usize,
    popup: Option<Popup<Self>>,
    leaving: Leaving<Self>,
    trigger: FocusHandle,
    anchors: Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    slides: Rc<RefCell<HashMap<SharedString, Slide>>>,
    motions: LiveMotions,
    scroll: ScrollHandle,
    enabled: bool,
    level: u8,
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl SelectHost for Gallery {
    fn current(&self) -> &Option<Popup<Self>> {
        &self.popup
    }
    fn leaving(&self) -> &Leaving<Self> {
        &self.leaving
    }
    fn current_mut(&mut self) -> &mut Option<Popup<Self>> {
        &mut self.popup
    }
    fn leaving_mut(&mut self) -> &mut Leaving<Self> {
        &mut self.leaving
    }
    fn trigger_focus(&self, _: &SharedString) -> Option<FocusHandle> {
        Some(self.trigger.clone())
    }
    fn list_scrollbar(&self, scroll: &ScrollHandle) -> AnyElement {
        scrolling::scrollbar("rates-scroll", scroll, thumb())
            .border(1.)
            .into_any_element()
    }
    fn gutter(&self) -> f32 {
        scrolling::SIZE
    }
}
impl Gallery {
    fn toggle_rates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.trigger.focus(window, cx);
        if self.popup.is_some() {
            self.dismiss_select()
        } else {
            let anchor = self
                .anchors
                .borrow()
                .get("rates")
                .copied()
                .unwrap_or_default();
            self.show_options(
                "rates".into(),
                rates(),
                Some(self.speed),
                None,
                Rc::new(|this, n, _, _| this.speed = n),
                anchor,
            );
        }
        cx.notify();
    }
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (input, subscription) = commit_input("65".into(), window, cx, |view, window, cx| {
            let value = view.input.read(cx).value().trim().parse::<u8>();
            if let Ok(n @ 0..=100) = value {
                view.level = n;
            }
            view.sync(window, cx);
        });
        Self {
            shape: 0,
            speed: 1,
            popup: None,
            leaving: None,
            trigger: cx.focus_handle(),
            anchors: Rc::default(),
            slides: Rc::default(),
            motions: LiveMotions::default(),
            scroll: ScrollHandle::new(),
            enabled: true,
            level: 65,
            input,
            _subscription: subscription,
        }
    }
    fn sync(&self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.level.to_string();
        if self.input.read(cx).value().as_ref() != value.as_str() {
            self.input
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.enabled = !self.enabled;
        cx.notify();
    }
    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shape = 0;
        self.speed = 1;
        self.dismiss_select();
        self.enabled = true;
        self.level = 65;
        self.sync(window, cx);
        cx.notify();
    }
}
impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = style();
        let p = style.colors;
        let switch = style
            .switch(
                "preview-toggle".into(),
                "Preview".into(),
                self.enabled,
                false,
                window,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle(cx)));
        let field = style.text_field(
            &self.input,
            Input::new(&self.input),
            "0–100".into(),
            true,
            window,
            cx,
        );
        let reset = style
            .button(
                "reset".into(),
                "Reset".into(),
                Tone::Accent,
                false,
                false,
                |button, _, _| button,
            )
            .on_click(cx.listener(|this, _, window, cx| this.reset(window, cx)));
        let dot = || div().size(px(10.)).rounded_full().bg(p.accent);
        let card = SettingsCard {
            glyph: dot().into_any_element(),
            title: div().child("Preview level").into_any_element(),
            description: Some(
                inline_text(
                    "Enter 0–100 and press ◇ or leave the field.",
                    vec![part(
                        '◇',
                        style.keycaps(&["Enter".into()], false, 0.),
                        px(1.),
                        Align::Middle,
                    )],
                )
                .into_any_element(),
            ),
            controls: vec![
                div().w(px(88.)).child(field).into_any_element(),
                style
                    .labeled_switch("Preview".into(), switch)
                    .into_any_element(),
                reset.into_any_element(),
            ],
            below: None,
            error: None,
        }
        .render("preview", style, p.stroke, p.layer, |d| d);
        let motion = SegmentMotion {
            anchors: self.anchors.clone(),
            slides: self.slides.clone(),
            motions: &self.motions,
            epoch: 0,
        };
        let (group, track) = motion.track("shape".into(), style, self.shape, cx);
        if self.motions.active() {
            self.motions.tick(Instant::now(), cx);
            if self.motions.active() {
                let gallery = cx.weak_entity();
                window.on_next_frame(move |_, cx| {
                    let _ = gallery.update(cx, |_, cx| cx.notify());
                });
                window.request_animation_frame();
            }
        }
        let shapes = track.children(["Sine", "Pulse"].into_iter().enumerate().map(
            |(index, name)| {
                group
                    .option(index, false, name.into())
                    .on_prepaint(motion.measure(&group.id, index))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shape = index;
                        cx.notify();
                    }))
            },
        ));
        let speed = self.render_trigger(
            Trigger {
                id: "rates".into(),
                name: "Frequency".into(),
                options: rates(),
                selected: Some(self.speed),
                compact: false,
                disabled: false,
                superseded: false,
                focus: self.trigger.clone(),
                anchors: self.anchors.clone(),
                line_height: relative(1.4),
                opening: Some(Rc::new(|this, window, cx| this.trigger.focus(window, cx))),
                pick: Rc::new(|this, n, _, _| this.speed = n),
            },
            style,
            "⌄",
            cx,
        );
        let controls = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(12.))
            .child(shapes)
            .child(speed)
            .child(state_pill(
                style,
                p.layer,
                if self.enabled { "Enabled" } else { "Paused" }.into(),
                p.accent,
                false,
            ));
        let phase = [0.12, 0.25, 0.5][self.speed];
        let level = if self.enabled { self.level } else { 0 };
        let ratio = f32::from(level) / 100.;
        let stats = [
            ("Minimum".into(), "0 %".into(), false),
            ("Target".into(), format!("{} %", self.level), false),
            ("Maximum".into(), "100 %".into(), false),
        ];
        let preview = MetricCard {
            title: "Signal".into(),
            subtitle: "Generated samples",
            figure: &level.to_string(),
            unit: "%",
            note: "",
            second: if self.enabled { "Enabled" } else { "Paused" },
            curves: vec![
                (0..80)
                    .map(|i| {
                        let wave = (i as f32 * phase).sin();
                        ratio * (0.65 + 0.35 * if self.shape == 0 { wave } else { wave.signum() })
                    })
                    .collect(),
            ],
            stats: &stats,
            color: p.accent,
        }
        .render(style, dot(), None, |s| s.split_once(' ').unwrap_or((s, "")));
        let detail = folding(
            "gallery-preview".into(),
            self.enabled,
            0,
            0.,
            div()
                .bg(p.layer)
                .rounded(px(8.))
                .child(preview)
                .into_any_element(),
            window,
            cx,
        );
        let popup = self.render_select(style, window, cx);
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("gallery")
                    .size_full()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if this.trigger.is_focused(window) {
                            let key = event.keystroke.key.as_str();
                            if this.popup.is_some() {
                                if this.handle_select_key(key, window, cx) {
                                    cx.stop_propagation();
                                }
                            } else if matches!(key, "enter" | "space" | "down" | "up") {
                                this.toggle_rates(window, cx);
                                cx.stop_propagation();
                            }
                        }
                    }))
                    .bg(p.background)
                    .text_color(p.ink)
                    .text_size(px(14.))
                    .p(px(24.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .child(overlays::dialog_title(
                                style,
                                "Segoe UI".into(),
                                "Component gallery",
                            ))
                            .child(card)
                            .child(controls)
                            .children(detail)
                            .child(overlays::progress_bar(p, Some(ratio))),
                    ),
            )
            .child(scrolling::scrollbar(
                "gallery-scroll",
                &self.scroll,
                thumb(),
            ))
            .children(popup)
    }
}
fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            let hidden = std::env::args().any(|arg| arg == "--test");
            let opened = gpui_kit::open_window(
                WindowOptions {
                    show: !hidden,
                    focus: !hidden,
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| Gallery::new(window, cx)),
            );
            if hidden {
                cx.spawn(async move |cx| {
                    let (window, panel) = opened.await.unwrap();
                    window
                        .update(cx, |_, window, cx| {
                            assert!(!window.is_window_active());
                            panel.update(cx, |view, cx| {
                                view.toggle(cx);
                                assert!(!view.enabled);
                                view.toggle_rates(window, cx);
                                view.handle_select_key("end", window, cx);
                                view.handle_select_key("enter", window, cx);
                                assert_eq!(view.speed, 2);
                                assert!(view.popup.is_none());
                                view.reset(window, cx);
                                assert_eq!(view.speed, 1);
                                assert!(view.enabled);
                            });
                            println!("hidden gallery: toggle, selection, reset OK");
                            cx.quit();
                        })
                        .unwrap();
                })
                .detach();
            } else {
                cx.on_window_closed(|cx, _| {
                    if cx.windows().is_empty() {
                        cx.quit();
                    }
                })
                .detach();
                opened.detach_and_log_err(cx);
            }
        });
}
