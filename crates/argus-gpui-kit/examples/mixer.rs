//! An editable mix level and a small list of scaled preset values.
mod common;
use argus_gpui_kit::{
    cell_text::{ShapePoolHandle, cell_text},
    integer_slider,
    plain::{PlainStyled as _, plain},
};
use gpui_kit::{
    component::{
        input::{Input, InputState},
        slider::{Slider, SliderState},
    },
    *,
};

struct Mixer {
    level: u16,
    field: Entity<InputState>,
    slider: Entity<SliderState>,
    pool: ShapePoolHandle,
    _subscriptions: [Subscription; 2],
}
impl Mixer {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (slider, a) = integer_slider::slider(100, window, cx, Self::set);
        let (field, b) = integer_slider::field(window, cx, Self::commit);
        Self {
            level: 60,
            field,
            slider,
            pool: ShapePoolHandle::new(relative(1.3)),
            _subscriptions: [a, b],
        }
    }
    fn set(&mut self, value: u16, _: &mut Window, cx: &mut Context<Self>) {
        self.level = value.min(100);
        cx.notify();
    }
    fn commit(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), u16> {
        let value = text.trim().parse().map_err(|_| self.level)?;
        self.set(value, window, cx);
        Ok(())
    }
    fn sync(&self, window: &mut Window, cx: &mut App) {
        integer_slider::sync(&self.slider, &self.field, self.level, 100, window, cx);
    }
}
impl Render for Mixer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        let style = common::style();
        let p = style.colors;
        let field = style.text_field(
            &self.field,
            Input::new(&self.field),
            "0–100".into(),
            true,
            window,
            cx,
        );
        let mut panel = div()
            .size_full()
            .bg(p.background)
            .text_color(p.ink)
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child("Mix level")
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div().flex_1().child(
                            Slider::new(&self.slider)
                                .bg(p.accent)
                                .text_color(p.accent)
                                .accessibility_label("Mix level"),
                        ),
                    )
                    .child(div().w(px(96.)).child(field)),
            );
        for (name, weight) in [("Lead", 100), ("Harmony", 75), ("Room", 40)] {
            let value = format!("{}%", self.level * weight / 100);
            panel = panel.child(
                plain()
                    .flex()
                    .h(px(32.))
                    .child(div().flex_1().child(
                        cell_text(name.into(), px(14.), px(6.), self.pool.clone()).truncate(),
                    ))
                    .child(div().w(px(80.)).child(
                        cell_text(value.into(), px(14.), px(6.), self.pool.clone()).end(true),
                    )),
            );
        }
        panel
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
                |window, cx| cx.new(|cx| Mixer::new(window, cx)),
            );
            if hidden {
                cx.spawn(async move |cx| {
                    let (window, panel) = opened.await.unwrap();
                    window
                        .update(cx, |_, window, cx| {
                            assert!(!window.is_window_active());
                            panel.update(cx, |view, cx| {
                                view.set(75, window, cx);
                                view.sync(window, cx);
                                assert_eq!(view.field.read(cx).value().as_ref(), "75");
                                assert_eq!(view.slider.read(cx).value().end(), 75.);
                                assert_eq!(view.commit("bad", window, cx), Err(75));
                                assert!(view.commit("30", window, cx).is_ok());
                                view.sync(window, cx);
                                assert_eq!(view.slider.read(cx).value().end(), 30.);
                            });
                            println!("hidden mixer: sync and validation OK");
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
