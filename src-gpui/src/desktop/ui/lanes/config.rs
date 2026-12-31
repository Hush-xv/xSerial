//! Project the active session into the Argus-GPUI flyout only on open / user edit.
use super::*;
use argus_gpui_kit::{
    Action, Chip, ClosePolicy, ConfigFlyoutModel, Event, FloatingWindow, Group, Tab as TrackTab,
    visual, window::anchored,
};

const HINT: &str = "勾选显示 · 拖动轨道或通道排序";

fn palette(p: Palette) -> visual::Palette {
    visual::Palette {
        muted: p.sub,
        ink: p.ink,
        faint: p.sub,
        hover: p.hover,
        accent: p.accent,
        layer: p.chrome,
        stroke: p.stroke,
        stroke_strong: p.stroke_strong,
        control_face: p.panel,
        control_checked: p.selected,
        flyout: p.flyout,
        dark: p.dark,
        font: widgets::font_size,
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
            let i = match name {
                "CheckIcon" => I::Check,
                "InfoIcon" => I::Info,
                _ => I::X,
            };
            Icon::new(i)
                .size(px(size))
                .text_color(color)
                .into_any_element()
        },
        tooltip: |text, w, cx| widgets::tooltip(text, w, cx),
        scrollbar: |handle, dark| {
            scrollbar::scrollbar("track-scroll", handle, dark).into_any_element()
        },
    }
}

fn projection(
    layout: &Layout,
    items: &Signals,
    channel: impl Fn(u64) -> (bool, Hsla),
) -> Vec<Group> {
    layout
        .rows(items)
        .into_iter()
        .enumerate()
        .map(|(index, row)| {
            let options = row
                .iter()
                .filter_map(|&id| {
                    let (_, unit, name) = items.iter().find(|c| c.0 == id)?;
                    let label = if unit.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} · {unit}")
                    };
                    Some(Chip {
                        key: id.to_string(),
                        order_key: id.to_string(),
                        text: label.chars().take(24).collect(),
                        tip: label,
                        on: channel(id).0,
                        marked: false,
                    })
                })
                .collect();
            Group {
                key: row[0].to_string(),
                title: format!("轨道 {}", index + 1),
                tone: channel(row[0]).1,
                sortable: true,
                tabs: vec![TrackTab {
                    id: "signals".into(),
                    options,
                    ..Default::default()
                }],
                ..Default::default()
            }
        })
        .collect()
}

impl Layout {
    // The flyout reorders its local projection before dispatch. Reject stale lists,
    // and carry the original height along when the leading channel changes.
    fn apply_order(&mut self, items: &Signals, groups: &[Group]) -> bool {
        let mut rows = self.rows(items);
        let mut next = Vec::with_capacity(groups.len());
        let mut moves = Vec::new();
        for group in groups {
            let Some(tab) = group.tabs.first() else {
                return false;
            };
            let Ok(row) = tab
                .options
                .iter()
                .map(|o| o.key.parse::<u64>())
                .collect::<Result<Vec<_>, _>>()
            else {
                return false;
            };
            let Some(i) = rows
                .iter()
                .position(|r| r.len() == row.len() && r.iter().all(|id| row.contains(id)))
            else {
                return false;
            };
            let old = rows.remove(i);
            if old[0] != row[0] {
                moves.push((old[0], row[0]));
            }
            next.push(row);
        }
        if !rows.is_empty() {
            return false;
        }
        for (old, new) in moves {
            self.heights.remove(&new);
            if let Some(h) = self.heights.remove(&old) {
                self.heights.insert(new, h);
            }
        }
        self.groups = next;
        self.hover = None;
        true
    }
}

impl Console {
    pub(in crate::desktop::ui) fn track_config(
        &mut self,
        src: Source,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(display) = w.display(cx) else { return };
        let p = Palette::get(cx);
        let log = self.trend_log();
        let groups = match src {
            Source::Text => {
                let t = &log.read(cx).sim().watch.trend;
                projection(&t.lanes, &signals(t), |id| {
                    let c = t.channels.iter().find(|c| c.map.id == id);
                    c.map(|c| (c.visible, trend_panel::color(p, &c.map.group)))
                        .unwrap_or((false, p.sub))
                })
            }
            Source::Scope(o) => {
                let Some(Some(q)) = self.scope_slot(o) else {
                    return;
                };
                let v = &q.view;
                let colors = scope_panel::palette(p);
                projection(&v.lanes, &wave_items(v), |id| {
                    v.channels
                        .iter()
                        .find(|c| key(c.id, c.col) == id)
                        .map(|c| (c.visible, colors[c.color]))
                        .unwrap_or((false, p.sub))
                })
            }
        };
        if groups.is_empty() {
            return;
        }
        let model = ConfigFlyoutModel {
            title: "波形通道".into(),
            groups_title: HINT.into(),
            width: 420. * settings::current().scale().max(1.),
            actions: vec![Action {
                id: "done".into(),
                icon: "CheckIcon".into(),
                label: "完成".into(),
                trailing: true,
                close: ClosePolicy::Close,
            }],
            groups,
            ..Default::default()
        };
        let at = w.bounds().origin + w.mouse_position();
        // Match the flyout caption, padding, footer and 28 px chips with 10 px row gaps.
        let height = 103.
            + model
                .groups
                .iter()
                .map(|g| 38. * (g.tabs[0].options.len().div_ceil(2) as f32))
                .sum::<f32>();
        let bounds = anchored(
            Bounds::new(at, Size::default()),
            display.visible_bounds(),
            size(
                px(model.logical_width()),
                super::super::unit(height.min(520.)).max(px(height.min(520.))),
            ),
        );
        let owner = cx.weak_entity();
        let session = log.entity_id();
        FloatingWindow::open(model, palette(p), bounds, cx, move |model, event, w, cx| {
            if matches!(event, Event::Dismissed | Event::Action(..)) {
                return;
            }
            let valid = owner
                .update(cx, |s, cx| {
                    if s.trend_log().entity_id() != session {
                        return false;
                    }
                    let toggle = match event {
                        Event::Toggle { key, checked } => match key.parse::<u64>() {
                            Ok(id) => Some((id, checked)),
                            Err(_) => return false,
                        },
                        Event::Groups(_) | Event::Options { .. } => None,
                        _ => return false,
                    };
                    let mut applied = false;
                    match src {
                        Source::Text => s.trend_change(cx, |a| {
                            let t = &mut a.trend;
                            if let Some((id, on)) = toggle {
                                applied = t.set_channel_visible(id, on);
                            } else {
                                applied = t.lanes.apply_order(&signals(t), &model.groups);
                            }
                        }),
                        Source::Scope(o) => {
                            let Some(Some(q)) = s.scope_slot(o) else {
                                return false;
                            };
                            let v = &mut q.view;
                            if let Some((id, on)) = toggle {
                                applied = v.set_channel_visible(id, on);
                            } else {
                                applied = v.lanes.apply_order(&wave_items(v), &model.groups);
                            }
                            s.regions.scope_layout(cx);
                            cx.notify();
                        }
                    }
                    // Keep the pointer target still when the last visible channel is protected.
                    model.groups_title = HINT.into();
                    if let Some((id, on)) = toggle {
                        if !applied {
                            model.groups_title = if on {
                                "最多显示 8 个通道"
                            } else {
                                "至少保留 1 个可见通道"
                            }
                            .into();
                            return true;
                        }
                        let key = id.to_string();
                        for chip in model
                            .groups
                            .iter_mut()
                            .flat_map(|g| &mut g.tabs)
                            .flat_map(|t| &mut t.options)
                        {
                            if chip.key == key {
                                chip.on = on;
                            }
                        }
                    } else if applied {
                        for (i, g) in model.groups.iter_mut().enumerate() {
                            g.title = format!("轨道 {}", i + 1);
                        }
                    }
                    applied
                })
                .unwrap_or(false);
            if !valid {
                w.remove_window();
            }
        })
        .detach_and_log_err(cx);
    }
}
