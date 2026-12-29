//! A standalone, in-memory channel selector.
use argus_gpui_kit::{
    Action, Chip, ClosePolicy, ConfigFlyoutModel, Event, FloatingWindow, Group, Preview, Tab,
    visual::Palette, window::anchored,
};
use gpui_kit::{
    component::{ActiveTheme as _, tooltip::Tooltip},
    *,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

fn palette() -> Palette {
    let color = |hex| Hsla::from(rgb(hex));
    Palette {
        ink: color(0xe6e8eb),
        muted: color(0xb9c2cc),
        faint: color(0xaab4c0),
        flyout: color(0x2d3238),
        layer: color(0x23282e),
        accent: color(0xffeb68),
        control_face: color(0x272b31),
        control_checked: color(0x40454b),
        stroke: color(0x3a4149),
        stroke_strong: color(0x505962),
        hover: hsla(0., 0., 1., 0.08),
        dark: true,
        font: px,
        text_run: |text, weight, cx| {
            let mut font = font(cx.theme().font_family.clone());
            font.weight = weight;
            TextRun {
                len: text.len(),
                font,
                color: Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }
        },
        icon: |name, color, size| {
            div()
                .size(px(size))
                .text_color(color)
                .child(match name {
                    "CheckIcon" => "✓",
                    "InfoIcon" => "i",
                    _ => "×",
                })
                .into_any_element()
        },
        tooltip: |text, window, cx| Tooltip::new(text).build(window, cx),
        scrollbar: |_, _| div().absolute().into_any_element(),
    }
}
fn sample() -> ConfigFlyoutModel {
    let previews = ["Trace", "Bars"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let pixels = image::RgbaImage::from_fn(156, 40, |x, y| {
                let line = if i == 0 {
                    (y as i32 - 20 - ((x as f32 / 12.).sin() * 13.) as i32).abs() < 2
                } else {
                    x % 16 < 12 && y > 6 + (x / 16 * 7) % 28
                };
                image::Rgba(if line {
                    [230, 196, 60, 255]
                } else {
                    [45, 37, 34, 255]
                })
            });
            Preview {
                id: name.into(),
                label: name.into(),
                image: Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))),
            }
        })
        .collect();
    let groups = ["Input", "Output"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Group {
            key: name.into(),
            title: name.into(),
            tone: rgb(if i == 0 { 0x44cff7 } else { 0xb399ff }).into(),
            sortable: true,
            tabs: ["A", "B"]
                .into_iter()
                .map(|tab| Tab {
                    id: tab.into(),
                    tab: tab.into(),
                    chosen: true,
                    options: ["Rate", "Peak", "Mean"]
                        .into_iter()
                        .map(|key| Chip {
                            key: format!("{name}/{tab}/{key}"),
                            order_key: key.into(),
                            text: key.into(),
                            on: key == "Rate",
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        })
        .collect();
    ConfigFlyoutModel {
        title: "Channels".into(),
        style_title: "Style".into(),
        style: "Trace".into(),
        previews,
        groups_title: "Channels".into(),
        groups,
        actions: vec![Action {
            id: "close".into(),
            label: "Close".into(),
            close: ClosePolicy::Close,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn apply(model: &mut ConfigFlyoutModel, event: Event) {
    match event {
        Event::Style(id) => model.style = id,
        Event::Toggle { key, checked } => {
            for t in model.groups.iter_mut().flat_map(|g| &mut g.tabs) {
                if let Some(o) = t.options.iter_mut().find(|o| o.key == key) {
                    o.on = checked;
                    t.chosen = t.options.iter().any(|o| o.on);
                }
            }
        }
        // The component has already applied the drag to its local projection.
        _ => {}
    }
}

struct Demo(Rc<RefCell<ConfigFlyoutModel>>);
impl Render for Demo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x20242a))
            .child(
                div()
                    .id("open")
                    .cursor_pointer()
                    .rounded(px(6.))
                    .p(px(12.))
                    .bg(rgb(0xffeb68))
                    .text_color(rgb(0x191919))
                    .child("Configure channels")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        let Some(display) = window.display(cx) else {
                            return;
                        };
                        let at = window.bounds().origin + window.mouse_position();
                        let saved = this.0.clone();
                        let model = saved.borrow().clone();
                        let bounds = anchored(
                            Bounds::new(at, Size::default()),
                            display.visible_bounds(),
                            size(px(model.logical_width()), px(460.)),
                        );
                        FloatingWindow::open(
                            model,
                            palette(),
                            bounds,
                            cx,
                            move |model, event, _, _| {
                                apply(model, event);
                                *saved.borrow_mut() = model.clone();
                            },
                        )
                        .detach_and_log_err(cx);
                    })),
            )
    }
}
fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            if std::env::args().any(|arg| arg == "--test") {
                use argus_gpui_kit::ConfigHost;
                let opened = FloatingWindow::open_with_visibility(
                    sample(),
                    palette(),
                    Bounds::new(point(px(20.), px(20.)), size(px(380.), px(460.))),
                    false,
                    cx,
                    |model, event, _, _| apply(model, event),
                );
                cx.spawn(async move |cx| {
                    let (window, panel) = opened.await.unwrap();
                    window
                        .update(cx, |_, window, cx| {
                            assert!(!window.is_window_active());
                            panel.update(cx, |view, cx| {
                                view.dispatch(
                                    Event::Toggle {
                                        key: "Input/A/Peak".into(),
                                        checked: true,
                                    },
                                    window,
                                    cx,
                                );
                                assert!(view.config().model.groups[0].tabs[0].options[1].on);
                                view.dispatch(Event::Style("Bars".into()), window, cx);
                                assert_eq!(view.config().model.style, "Bars");
                                view.dismiss(window, cx);
                            });
                            println!("hidden popup: selection, style, dismissal OK");
                            cx.quit();
                        })
                        .unwrap();
                })
                .detach();
                return;
            }
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Demo(Rc::new(RefCell::new(sample()))))
            })
            .detach_and_log_err(cx);
        });
}
