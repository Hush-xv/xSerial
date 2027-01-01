//! Measured segments and shared control indicators.
use crate::controls::Controls;
use crate::{motion::LiveMotions, placement::PlacedAt as _};
use gpui_kit::{base::Button, prelude::FluentBuilder as _, *};
use std::time::Duration;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
/// The sliding selection of one segmented control.
#[derive(Clone)]
pub struct Slide {
    pub selected: usize,
    /// The transform it is drawn gliding with, until the glide ends.
    pub live: Option<LiveTransform>,
    pub to: Option<(f32, f32)>,
    /// The page visit it was last drawn in.
    pub epoch: u64,
}

/// An option of a segmented control and where its selection was drawn.
struct Drawn {
    /// The control's id (`ui.slides`) and its track's anchor.
    control: SharedString,
    track: SharedString,
    slides: Rc<RefCell<HashMap<SharedString, Slide>>>,
    option: usize,
}

/// Records the bounds of a segmented control's track or of one of its
/// options. The sliding selection is placed by the chosen option's place in
/// the track: when that changes from where the selection was drawn (`drawn`),
/// or a part is measured for the first time, the view it is in (its region)
/// draws again once, so that the selection catches up on the next frame. The
/// control moving as a whole (a window resized under a right-aligned one)
/// changes nothing drawn. Notifying the desktop would draw every region and
/// table again: a page's controls move on its first frame, in the middle of
/// its entrance.
fn remember(
    key: SharedString,
    anchors: crate::anchors::AnchorRegistry,
    drawn: Option<Drawn>,
) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
    move |bounds, window, cx| {
        let previous = {
            let mut map = anchors.borrow_mut();
            if let Some(slot) = map.get_mut(&key) {
                Some(std::mem::replace(slot, bounds))
            } else {
                map.insert(key.clone(), bounds);
                None
            }
        };
        if previous == Some(bounds) {
            return;
        }
        let moved = previous.is_none()
            || drawn.as_ref().is_some_and(|drawn| {
                let place = anchors.borrow().get(&drawn.track).map(|track| {
                    (
                        f32::from(bounds.left() - track.left()),
                        f32::from(bounds.size.width),
                    )
                });
                drawn
                    .slides
                    .borrow()
                    .get(&drawn.control)
                    .is_some_and(|slide| {
                        slide.selected == drawn.option && place.is_some() && slide.to != place
                    })
            });
        if moved {
            let view = window.current_view();
            window.defer(cx, move |_, cx| cx.notify(view));
        }
    }
}
/// How long a segmented control's selection takes to glide to another choice.
const SLIDE: Duration = Duration::from_millis(250);
pub struct SegmentMotion<'a> {
    pub anchors: crate::anchors::AnchorRegistry,
    pub slides: Rc<RefCell<HashMap<SharedString, Slide>>>,
    pub epoch: u64,
    pub motions: &'a LiveMotions,
}
impl SegmentMotion<'_> {
    pub fn track(
        &self,
        id: SharedString,
        style: Controls,
        selected: usize,
        cx: &App,
    ) -> (Segments, Stateful<Div>) {
        let anchors = self.anchors.clone();
        let item_key = |index: usize| SharedString::from(format!("seg:{id}:{index}"));
        let track_key = SharedString::from(format!("seg:{id}"));
        let geometry = {
            let anchors = anchors.borrow();
            match (anchors.get(&track_key), anchors.get(&item_key(selected))) {
                (Some(track), Some(item)) => Some((
                    f32::from(item.left() - track.left()),
                    f32::from(item.size.width),
                )),
                _ => None,
            }
        };
        let (to, live) = {
            let mut slides = self.slides.borrow_mut();
            let epoch = self.epoch;
            let glide = SharedString::from(format!("seg-slide:{id}"));
            let slide = slides.entry(id.clone()).or_insert(Slide {
                selected,
                live: None,
                to: geometry,
                epoch,
            });
            if slide.epoch != epoch {
                slide.epoch = epoch;
                slide.live = None;
                slide.selected = selected;
                self.motions.stop(&glide);
            } else if slide.selected != selected {
                slide.selected = selected;
                slide.live = None;
                // Glide over `SLIDE` on `crate::foundation::ease_move`. Laid out at the
                // new choice and drawn gliding there with a live transform
                // (moved, and stretched without thickening its ring or
                // changing its corners), so that the view around it replays
                // its paint instead of rendering on every frame of the glide.
                if let (Some((from_x, from_width)), Some((x, width))) = (slide.to, geometry)
                    && (from_x, from_width) != (x, width)
                    && !cx.reduce_motion()
                {
                    let transform = LiveTransform::default();
                    let stepped = transform.clone();
                    let slides = self.slides.clone();
                    let key = id.clone();
                    self.motions.start(
                        glide,
                        SLIDE,
                        move |elapsed| {
                            let (left, wide) = if elapsed >= SLIDE {
                                (x, width)
                            } else {
                                let t = crate::foundation::ease_move(
                                    elapsed.as_secs_f32() / SLIDE.as_secs_f32(),
                                );
                                (
                                    from_x + (x - from_x) * t,
                                    from_width + (width - from_width) * t,
                                )
                            };
                            // The pill is the option's box plus its 1 px ring.
                            stepped.set(LiveTransformValue {
                                offset: point(px(left - x), px(0.)),
                                scale_x: (wide + 2.) / (width + 2.),
                                ..LiveTransformValue::default()
                            });
                        },
                        move |_| {
                            if let Some(slide) = slides.borrow_mut().get_mut(&key) {
                                slide.live = None;
                            }
                        },
                    );
                    slide.live = Some(transform);
                }
            }
            if geometry.is_some() {
                slide.to = geometry;
            }
            (slide.to, slide.live.clone())
        };
        let group = Segments {
            style,
            id: id.clone(),
            selected,
            measured: to.is_some(),
        };
        let mut track = group
            .track()
            // The track's padding box, the frame the sliding selection is placed
            // in: `on_prepaint` would measure from where its probe happens to sit.
            .child({
                let remember = remember(track_key.clone(), anchors.clone(), None);
                canvas(
                    move |bounds, window, cx| remember(bounds, window, cx),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
            });
        if let Some((x, width)) = to {
            // The option's box plus a 1 px `Palette::stroke` ring around it.
            // The ring is a border of its own, with the face inside it: GPUI
            // paints a shadow, and a background, under the whole box, where they
            // would show through the translucent dark-theme face and ring.
            // Positions are inside the track's stroke, as the track is measured.
            let x = x - 1.;
            let pill = group.indicator(width).left_at(px(x));
            track = track.child(match live {
                Some(live) => crate::motion::live(
                    pill,
                    live,
                    crate::motion::Anchor::TopLeft,
                    Rc::new(Cell::new(Point::default())),
                )
                .into_any_element(),
                None => pill.into_any_element(),
            });
        }
        (group, track)
    }
    pub fn measure(
        &self,
        id: &SharedString,
        index: usize,
    ) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + use<> {
        remember(
            format!("seg:{id}:{index}").into(),
            self.anchors.clone(),
            Some(Drawn {
                control: id.clone(),
                track: format!("seg:{id}").into(),
                slides: self.slides.clone(),
                option: index,
            }),
        )
    }
}
pub struct Segments {
    pub style: Controls,
    pub id: SharedString,
    pub selected: usize,
    pub measured: bool,
}
impl Segments {
    pub fn track(&self) -> Stateful<Div> {
        let p = self.style.colors;
        let id = &self.id;
        div()
            .id(ElementId::Name(id.clone()))
            .relative()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .flex_shrink_0()
            .border_1()
            .border_color(p.stroke)
            .rounded(px(6.))
            .bg(p.layer)
    }
    pub fn indicator(&self, width: f32) -> Div {
        let p = self.style.colors;
        div()
            .absolute()
            .top(px(1.))
            .bottom(px(1.))
            .w(px(width + 2.))
            .rounded(px(5.))
            .border_1()
            .border_color(p.stroke)
            .child(div().size_full().rounded(px(4.)).bg(p.control_checked))
            .when(p.control_checked.a >= 1., |pill| {
                pill.shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., 0.08),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(2.),
                    spread_radius: px(0.),
                    inset: false,
                }])
            })
    }
    pub fn option(&self, index: usize, icon_only: bool, accessible: String) -> Button {
        let p = self.style.colors;
        let id = &self.id;
        let chosen = index == self.selected;
        let color = if chosen { p.ink } else { p.muted };
        let hover = p.hover;
        let ink = p.ink;
        gpui_kit::base::Button::new(ElementId::NamedInteger(
            format!("seg-{id}").into(),
            index as u64,
        ))
        .relative()
        .h(px(26.))
        .px(px(if icon_only { 8. } else { 10. }))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(4.))
        .text_size((self.style.font)(13.))
        .whitespace_nowrap()
        .text_color(color)
        // Before the first layout there is no pill yet: paint the choice itself.
        .when(chosen && !self.measured, |b| b.bg(p.control_checked))
        .when(!chosen, |b| b.hover(move |s| s.bg(hover).text_color(ink)))
        .role(Role::Tab)
        .accessibility_label(accessible)
    }
}
pub fn spinner(size: f32, color: Hsla) -> AnyElement {
    let track = color.opacity(0.22);
    div()
        .size(px(size))
        .flex_shrink_0()
        .with_animation(
            "spinner",
            Animation::new(Duration::from_millis(800)).repeat(),
            move |element, delta| {
                element.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let stroke = (size / 8.).max(1.5);
                            let center = bounds.center();
                            let radius = f32::from(bounds.size.width) / 2. - stroke / 2.;
                            let ring = |from: f32, sweep: f32| {
                                let mut path = PathBuilder::stroke(px(stroke));
                                let steps = 24;
                                for step in 0..=steps {
                                    let angle = from + sweep * step as f32 / steps as f32;
                                    let at = point(
                                        center.x + px(radius * angle.cos()),
                                        center.y + px(radius * angle.sin()),
                                    );
                                    if step == 0 {
                                        path.move_to(at);
                                    } else {
                                        path.line_to(at);
                                    }
                                }
                                path.build().ok()
                            };
                            let tau = std::f32::consts::TAU;
                            if let Some(path) = ring(0., tau) {
                                window.paint_path(path, track);
                            }
                            if let Some(path) = ring(delta * tau - tau / 4., tau / 4.) {
                                window.paint_path(path, color);
                            }
                        },
                    )
                    .size_full(),
                )
            },
        )
        .into_any_element()
}
pub fn state_pill(
    style: Controls,
    layer: Hsla,
    text: String,
    color: Hsla,
    busy: bool,
) -> AnyElement {
    let p = style.colors;
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .h(px(26.))
        .px(px(11.))
        .flex_shrink_0()
        .border_1()
        .border_color(p.stroke)
        .rounded(px(13.))
        .bg(layer)
        .text_size((style.font)(12.))
        .text_color(p.ink)
        .whitespace_nowrap()
        .child(if busy {
            spinner(10., color)
        } else {
            div()
                .size(px(8.))
                .rounded_full()
                .bg(color)
                .into_any_element()
        })
        .child(text)
        .into_any_element()
}
