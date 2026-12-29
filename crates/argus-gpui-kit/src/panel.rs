use crate::{
    Action, Chip, ConfigFlyoutModel, Event, Group, Preview,
    reorder::{Flow, Lift, Lifted, Reorder, Unseen},
    shift,
    visual::*,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{collections::HashMap, time::Instant};
#[derive(Default)]
pub struct ConfigFlyout {
    pub model: ConfigFlyoutModel,
    pub tabs: HashMap<String, String>,
    pub order: Reorder,
    pub scroll: ScrollHandle,
}
const KIND_LIST: &str = "kinds";

fn chip_list(kind: &str) -> String {
    format!("chips/{kind}")
}

/// Where tests and the drag find a part of the panel.
fn record(order: &Reorder, list: &str, part: &str, key: &str) -> impl IntoElement {
    canvas(order.recorder(list, part, key), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

pub trait ConfigHost: Sized + 'static {
    fn config(&self) -> &ConfigFlyout;
    fn config_mut(&mut self) -> &mut ConfigFlyout;
    fn dispatch(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>);
    fn config_button(
        &self,
        id: impl Into<ElementId>,
        name: String,
        event: Event,
        hover: Hsla,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(name)
            .rounded(px(4.))
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.dispatch(event.clone(), window, cx)
            }))
    }
    fn config_panel(
        &self,
        p: Palette,
        tallest: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let model = &self.config().model;
        let now = Instant::now();
        let lift = self.config().order.current();
        // Let go where nothing takes the drop: it ends all the same.
        if lift.is_some() && !cx.has_active_drag() {
            cx.defer_in(window, |this, window, cx| this.finish_order(window, cx));
        }
        if self.config().order.moving(now) {
            window.request_animation_frame();
        }
        let caption = |text: String| {
            div()
                .text_size((p.font)(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.muted)
                .child(text)
        };
        let styles = model
            .previews
            .iter()
            .enumerate()
            .map(|(index, style)| self.style_card(index, style, p, cx))
            .collect::<Vec<_>>();
        // The kinds, and each one's options, as the drag has arranged them.
        let mut kinds = self.config().model.groups.clone();
        if let Some(lift) = &lift {
            arrange_panel(&mut kinds, lift);
        }
        // As they were before the drag: what it moves takes no more room.
        let names = Names::of(model, p, window, cx);
        let rows = kinds
            .iter()
            .map(|kind| self.kind_row(kind, &kinds, lift.as_ref(), names, now, p, cx))
            .collect::<Vec<_>>();
        let raised = lift
            .as_ref()
            .and_then(|lift| self.raised(&kinds, lift, names, p));
        let animate = !cx.reduce_motion();
        let readings = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .child(record(&self.config().order, KIND_LIST, "", ""))
            .children(rows)
            .children(raised)
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Lifted>, _, cx| {
                    if this.config().order.dragging() {
                        this.config()
                            .order
                            .follow(event.event.position, animate, Instant::now());
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(|this, _: &Lifted, window, cx| this.finish_order(window, cx)));
        let displays =
            (!self.config().model.choices.is_empty()).then(|| self.display_choice(p, cx));
        let note = model.note.clone().map(|text| {
            div()
                .mt(px(ROW_PAD))
                .mb(px(8. - ROW_PAD))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(4.))
                .bg(p.hover)
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size((p.font)(12.))
                .text_color(p.muted)
                .child((p.icon)("InfoIcon", p.muted, 14.))
                .child(text)
        });
        let mut footer_button = |action: &Action| {
            let name = action.label.clone();
            self.config_button(
                SharedString::from(action.id.clone()),
                name.clone(),
                Event::Action(action.id.clone(), action.close),
                p.hover,
                cx,
            )
            .max_w_full()
            .min_h(px(30.))
            .px(px(8.))
            .py(px(4.))
            .flex()
            .items_center()
            .gap(px(7.))
            .text_size((p.font)(12.5))
            .child((p.icon)(&action.icon, p.muted, 15.))
            .child(div().min_w_0().child(name))
            .when(action.trailing, |b| b.ml_auto())
        };
        div()
            .max_h(px(tallest))
            .flex()
            .flex_col()
            .child(
                // Its scrollbar goes in the right padding, clear of the chips.
                div()
                    .id("config-panel-body")
                    .relative()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.config().scroll)
                    .child((p.scrollbar)(&self.config().scroll, p.dark))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .px(px(PANEL_PAD))
                            .pt(px(12.))
                            .pb(px(12. - ROW_PAD))
                            .when(!styles.is_empty(), |body| {
                                body.child(caption(model.style_title.clone()).mb(px(8.)))
                                    .child(div().grid().grid_cols(2).gap(px(6.)).children(styles))
                            })
                            .when_some(displays, |panel, displays| {
                                panel
                                    .child(
                                        caption(model.choice_title.clone()).mt(px(14.)).mb(px(8.)),
                                    )
                                    .child(div().flex().child(displays))
                            })
                            .when(!model.groups.is_empty(), |body| {
                                body.child(
                                    caption(model.groups_title.clone())
                                        .mt(px(14.))
                                        .mb(px(8. - ROW_PAD)),
                                )
                                .children(note)
                                .child(readings)
                            }),
                    ),
            )
            .when(!model.actions.is_empty(), |body| {
                body.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(2.))
                        .px(px(8.))
                        .py(px(6.))
                        .border_t_1()
                        .border_color(p.stroke)
                        .bg(p.layer)
                        .children(model.actions.iter().map(&mut footer_button)),
                )
            })
    }
    fn finish_order(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lift) = self
            .config()
            .order
            .release(!cx.reduce_motion(), Instant::now())
        else {
            return;
        };
        if let Some(keys) = lift.moved() {
            let keys = keys.to_vec();

            arrange_panel(&mut self.config_mut().model.groups, &lift);
            let choice = if lift.list == KIND_LIST {
                Event::Groups(keys)
            } else {
                let Some(group) = lift.list.strip_prefix("chips/") else {
                    return;
                };
                let Some(tab) = self
                    .config()
                    .model
                    .groups
                    .iter()
                    .find(|g| g.key == group)
                    .and_then(|g| g.tabs.get(lift.part.parse::<usize>().ok()?))
                else {
                    return;
                };
                Event::Options {
                    group: group.to_string(),
                    tab: tab.id.clone(),
                    order: keys,
                }
            };
            self.dispatch(choice, window, cx);
        }
        cx.notify();
    }

    /// Where a part of the panel the drag knows was last drawn, in the
    /// panel's window: a kind (`kinds`, its key), the name it is dragged by
    /// (`kinds`, `name`, its key) or a reading of the kind's device tab
    /// shown (`chips/<kind>`, the tab, its metric).
    fn item_bounds(&self, list: &str, part: &str, key: &str) -> Option<Bounds<Pixels>> {
        self.config().order.bounds(list, part, key)
    }

    fn style_card(
        &self,
        index: usize,
        style: &Preview,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = self.config().model.style == style.id;
        let name = style.label.clone();
        let preview = style.image.clone();
        let mark = div()
            .size(px(14.))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .border_color(if on { p.accent } else { p.stroke_strong })
            .flex()
            .items_center()
            .justify_center()
            .when(on, |mark| {
                mark.child(div().size(px(6.)).rounded_full().bg(p.accent))
            });
        self.config_button(
            ("config-style", index),
            name.clone(),
            Event::Style(style.id.clone()),
            if on { p.accent.opacity(0.12) } else { p.hover },
            cx,
        )
        .role(Role::RadioButton)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .p(px(4.))
        .rounded(px(7.))
        .border_1()
        .border_color(if on { p.accent } else { p.stroke_strong })
        .when(on, |card| card.bg(p.accent.opacity(0.08)))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .h(px(PREVIEW[1]))
                .rounded(px(4.))
                .bg(self.config().model.ground)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .children(preview.map(|image| {
                    let size = image.size(0);
                    let scale = self.config().model.scale.max(1.);
                    let width = u32::from(size.width) as f32 / scale;
                    let height = u32::from(size.height) as f32 / scale;
                    let fit = (PREVIEW[0] / width).min(PREVIEW[1] / height).min(1.);
                    img(image).w(px(width * fit)).h(px(height * fit))
                })),
        )
        .child(
            div()
                .h(px(18.))
                .px(px(2.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size((p.font)(12.5))
                .child(mark)
                .child(name),
        )
        .into_any_element()
    }

    /// Choose a display from the available tabs.
    fn display_choice(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(6.))
            .bg(p.control_face)
            .border_1()
            .border_color(p.stroke)
            .children(
                self.config()
                    .model
                    .choices
                    .iter()
                    .enumerate()
                    .map(|(index, (key, name))| {
                        let current = *key == self.config().model.selected;
                        self.config_button(
                            ("config-display", index),
                            name.clone(),
                            Event::Choice(key.clone()),
                            if current {
                                gpui_kit::gpui::transparent_black()
                            } else {
                                p.hover
                            },
                            cx,
                        )
                        .role(Role::RadioButton)
                        .aria_toggled(if current {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .relative()
                        .h(px(24.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .text_size((p.font)(12.))
                        .text_color(if current { p.ink } else { p.muted })
                        .when(current, |tab| tab.child(segment_face(p)))
                        .child(div().max_w(px(140.)).truncate().child(name.clone()))
                    }),
            )
    }

    /// The device tab of `kind` shown.
    fn tab(&self, kind: &Group) -> usize {
        self.config()
            .tabs
            .get(&kind.key)
            .and_then(|id| kind.tabs.iter().position(|t| t.id == *id))
            .unwrap_or(0)
    }

    /// A kind of reading: its name in its device's colour, to drag it by,
    /// placed as `names` says, and its options; with several devices, a tab
    /// per device above them. Dragged, its place stays as a tinted slot.
    #[allow(clippy::too_many_arguments)]
    fn kind_row(
        &self,
        kind: &Group,
        kinds: &[Group],
        lift: Option<&Lift>,
        names: Names,
        now: Instant,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(kind.key.clone());
        let at = self.tab(kind);
        let row = div()
            .relative()
            .mx(px(-ROW_BLEED))
            .px(px(ROW_BLEED))
            .py(px(ROW_PAD))
            .rounded(px(6.))
            .child(record(&self.config().order, KIND_LIST, "", &kind.key));
        if lift.is_some_and(|lift| lift.list == KIND_LIST && lift.key == kind.key) {
            return row
                .bg(p.accent.opacity(0.08))
                .child(self.kind_face(kind, at, names, p).invisible())
                .into_any_element();
        }
        let tabs = (kind.tabs.len() > 1).then(|| {
            div()
                .flex()
                .gap(px(2.))
                .p(px(2.))
                .rounded(px(6.))
                .bg(p.control_face)
                .border_1()
                .border_color(p.stroke)
                .children(kind.tabs.iter().enumerate().map(|(tab, device)| {
                    let key = kind.key.clone();
                    let tab_id = device.id.clone();
                    let current = tab == at;
                    let tip = device.tip.clone();
                    div()
                        .id(SharedString::from(format!(
                            "config-tab-{}-{}",
                            kind.key, device.id
                        )))
                        .role(Role::Tab)
                        .aria_label(device.tab.clone())
                        .aria_toggled(if current {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .relative()
                        .h(px(22.))
                        .px(px(8.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .text_size((p.font)(12.))
                        .text_color(if current { p.ink } else { p.muted })
                        .when(current, |tab| tab.child(segment_face(p)))
                        .when(!current, |tab| tab.hover(move |s| s.bg(p.hover)))
                        .child(div().max_w(px(120.)).truncate().child(device.tab.clone()))
                        .when(device.chosen, |tab| {
                            tab.child(
                                div()
                                    .absolute()
                                    .top(px(3.))
                                    .right(px(2.))
                                    .size(px(4.))
                                    .rounded_full()
                                    .bg(kind.tone),
                            )
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.config_mut().tabs.insert(key.clone(), tab_id.clone());
                            cx.notify();
                        }))
                        .when(!tip.is_empty(), |tab| {
                            tab.tooltip(move |window, cx| (p.tooltip)(tip.clone(), window, cx))
                        })
                }))
        });
        let list = chip_list(&kind.key);
        let part = at.to_string();
        let options = kind.tabs.get(at).map(|device| {
            let keys = device
                .options
                .iter()
                .map(|option| option.order_key.to_owned())
                .collect::<Vec<_>>();
            let sortable = kind.sortable && keys.len() > 1;
            device
                .options
                .iter()
                .map(|choice| {
                    let lifted = lift.is_some_and(|lift| {
                        lift.list == list && lift.part == part && lift.key == choice.order_key
                    });
                    let chip = if lifted {
                        div()
                            .relative()
                            .rounded(px(6.))
                            .bg(p.accent.opacity(0.08))
                            .child(
                                chip_face(div(), choice, kind.tone, p, &self.config().model.badge)
                                    .invisible(),
                            )
                            .child(record(
                                &self.config().order,
                                &list,
                                &part,
                                &choice.order_key,
                            ))
                            .into_any_element()
                    } else {
                        let drag = sortable.then(|| (list.clone(), part.clone(), keys.clone()));
                        self.option_chip(choice, kind.tone, drag, p, cx)
                    };
                    let offset = self
                        .config()
                        .order
                        .offset(&list, &part, &choice.order_key, now);
                    shift::shifted(chip, offset, 1.).into_any_element()
                })
                .collect::<Vec<_>>()
        });
        let keys = kinds
            .iter()
            .map(|kind| kind.key.to_owned())
            .collect::<Vec<_>>();
        let key = kind.key.clone();
        let tip = kind.tip.clone();
        let flyout = cx.entity().downgrade();
        let name = kind_name(div().id(id), kind, names.column)
            .relative()
            .child(record(&self.config().order, KIND_LIST, "name", &kind.key))
            .cursor_grab()
            .when(!tip.is_empty(), |name| {
                name.tooltip(move |window, cx| (p.tooltip)(tip.clone(), window, cx))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.config().order.press(event.position)
                }),
            )
            .on_drag(Lifted, move |_, _, window, cx| {
                let pointer = window.mouse_position();
                let _ = flyout.update(cx, |this, cx| {
                    let gap = ROW_GAP;
                    this.config().order.take(
                        KIND_LIST,
                        "",
                        &key,
                        Flow::Stack { gap },
                        keys.clone(),
                        pointer,
                    );
                    cx.notify();
                });
                cx.new(|_| Unseen)
            });
        let row = row.child(
            names.place(
                name,
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(6.))
                    .children(tabs)
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_wrap()
                            .gap(px(CHIP_GAP))
                            .child(record(&self.config().order, &list, &part, ""))
                            .children(options.unwrap_or_default()),
                    ),
            ),
        );
        shift::shifted(
            row,
            self.config().order.offset(KIND_LIST, "", &kind.key, now),
            1.,
        )
        .into_any_element()
    }

    /// A kind as it looks, taking no input: its name placed as `names`
    /// says, its tabs and the options of the tab `at`.
    fn kind_face(&self, kind: &Group, at: usize, names: Names, p: Palette) -> Div {
        let tabs = (kind.tabs.len() > 1).then(|| {
            div()
                .flex()
                .gap(px(2.))
                .p(px(2.))
                .rounded(px(6.))
                .bg(p.control_face)
                .border_1()
                .border_color(p.stroke)
                .children(kind.tabs.iter().enumerate().map(|(tab, device)| {
                    let current = tab == at;
                    div()
                        .relative()
                        .h(px(22.))
                        .px(px(8.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .text_size((p.font)(12.))
                        .text_color(if current { p.ink } else { p.muted })
                        .when(current, |tab| tab.child(segment_face(p)))
                        .child(div().max_w(px(120.)).truncate().child(device.tab.clone()))
                }))
        });
        let options = kind.tabs.get(at).map(|device| {
            device
                .options
                .iter()
                .map(|choice| chip_face(div(), choice, kind.tone, p, &self.config().model.badge))
                .collect::<Vec<_>>()
        });
        names.place(
            kind_name(div(), kind, names.column),
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(6.))
                .children(tabs)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(CHIP_GAP))
                        .children(options.unwrap_or_default()),
                ),
        )
    }

    /// The kind or the reading dragged, drawn under the pointer over the
    /// others, where the list of kinds is.
    fn raised(&self, kinds: &[Group], lift: &Lift, names: Names, p: Palette) -> Option<AnyElement> {
        let list = self.config().order.bounds(KIND_LIST, "", "")?;
        let at = lift.origin() - list.origin;
        // On the panel's own colour, as the chips' and rows' colours are
        // see-through.
        let raised = div()
            .absolute()
            .map(|row| {
                if gpui_kit::gpui::is_right_to_left_interface() {
                    row.right(at.x)
                } else {
                    row.left(at.x)
                }
            })
            .top(at.y)
            .w(lift.start.size.width)
            .rounded(px(6.))
            .bg(solid(p.flyout))
            .cursor_grabbing();
        if lift.list == KIND_LIST {
            let kind = kinds.iter().find(|kind| kind.key == lift.key)?;
            // Its content where the slot's is, inside its border.
            return Some(
                raised
                    .px(px(ROW_BLEED - 1.))
                    .py(px(ROW_PAD - 1.))
                    .border_1()
                    .border_color(p.accent.opacity(0.6))
                    .child(self.kind_face(kind, self.tab(kind), names, p))
                    .into_any_element(),
            );
        }
        let kind = kinds
            .iter()
            .find(|kind| chip_list(&kind.key) == lift.list)?;
        let device = kind.tabs.get(lift.part.parse::<usize>().ok()?)?;
        let choice = device
            .options
            .iter()
            .find(|option| option.order_key == lift.key)?;
        Some(
            raised
                .child(
                    chip_face(div(), choice, kind.tone, p, &self.config().model.badge)
                        .border_color(p.accent.opacity(0.6)),
                )
                .into_any_element(),
        )
    }

    /// A selectable item that can also be reordered when dragging is enabled.
    fn option_chip(
        &self,
        option: &Chip,
        tone: Hsla,
        drag: Option<(String, String, Vec<String>)>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = option.on;
        let tip = option.tip.clone();
        let key = option.order_key.clone();
        let flyout = cx.entity().downgrade();
        let chip = self
            .config_button(
                SharedString::from(format!("config-option-{}", option.key)),
                option.text.clone(),
                Event::Toggle {
                    key: option.key.clone(),
                    checked: !option.on,
                },
                if on { tone.opacity(0.24) } else { p.hover },
                cx,
            )
            .role(Role::CheckBox)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .relative();
        let recorded = drag
            .as_ref()
            .map(|(list, part, _)| record(&self.config().order, list, part, &key));
        chip_face(chip, option, tone, p, &self.config().model.badge)
            .children(recorded)
            .when(!tip.is_empty(), |chip| {
                chip.tooltip(move |window, cx| (p.tooltip)(tip.clone(), window, cx))
            })
            .when_some(drag, |chip, (list, part, keys)| {
                chip.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, _| {
                        this.config().order.press(event.position)
                    }),
                )
                .on_drag(Lifted, move |_, _, window, cx| {
                    let pointer = window.mouse_position();
                    let _ = flyout.update(cx, |this, cx| {
                        let flow = Flow::Lines {
                            gap: CHIP_GAP,
                            line_gap: CHIP_GAP,
                        };
                        this.config()
                            .order
                            .take(&list, &part, &key, flow, keys.clone(), pointer);
                        cx.notify();
                    });
                    cx.new(|_| Unseen)
                })
            })
            .into_any_element()
    }
}

/// `kinds` as `lift` has arranged them so far: the kinds, or one kind's
/// options in each of its device tabs.
fn arrange_panel(kinds: &mut [Group], lift: &Lift) {
    let place = |key: &str| lift.order.iter().position(|ordered| ordered == key);
    if lift.list == KIND_LIST {
        kinds.sort_by_key(|kind| place(&kind.key));
    } else if let Some(kind) = kinds
        .iter_mut()
        .find(|kind| chip_list(&kind.key) == lift.list)
    {
        for device in &mut kind.tabs {
            device
                .options
                .sort_by_key(|option| place(&option.order_key));
        }
    }
}
