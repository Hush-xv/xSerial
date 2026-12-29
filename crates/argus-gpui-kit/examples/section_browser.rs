//! Searchable shortcut reference. All data stays in the window.
mod common;
use argus_gpui_kit::{
    anchors::AnchorRegistry,
    icon_motion::{IconMotions, Motion},
    section_search::{RailSection, SearchBox, SectionCard, filter_sections},
    sections::{Navigation, RailEntry, SectionRail},
};
use common::style;
use gpui_kit::{
    assets::IconName,
    component::{
        Icon,
        input::{Input, InputState},
    },
    *,
};
struct Browser {
    rail: SectionRail,
    anchors: AnchorRegistry,
    icons: IconMotions,
    input: Entity<InputState>,
    _changes: Subscription,
}

impl Browser {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (input, changes) = SearchBox::create(window, cx);
        Self {
            rail: SectionRail::default(),
            anchors: Default::default(),
            icons: IconMotions::default(),
            input,
            _changes: changes,
        }
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = style();
        let p = style.colors;
        let query = self.input.read(cx).value().to_string();
        let needle = query.trim().to_lowercase();
        let filtering = !needle.is_empty();
        let sections = [
            (
                "files",
                "Files",
                [
                    ("New", "Ctrl + N"),
                    ("Open", "Ctrl + O"),
                    ("Save", "Ctrl + S"),
                    ("Print", "Ctrl + P"),
                ],
            ),
            (
                "editing",
                "Editing",
                [
                    ("Undo", "Ctrl + Z"),
                    ("Cut", "Ctrl + X"),
                    ("Copy", "Ctrl + C"),
                    ("Paste", "Ctrl + V"),
                ],
            ),
            (
                "view",
                "View",
                [
                    ("Zoom in", "Ctrl + +"),
                    ("Zoom out", "Ctrl + -"),
                    ("Actual size", "Ctrl + 0"),
                    ("Full screen", "F11"),
                ],
            ),
        ]
        .into_iter()
        .map(|(key, name, items)| RailSection {
            entry: RailEntry {
                key,
                name: name.into(),
                icon: key,
                dot: None,
            },
            overlays: Vec::new(),
            cards: items
                .into_iter()
                .map(|(title, keys)| {
                    SectionCard::new(
                        div()
                            .flex()
                            .justify_between()
                            .px_4()
                            .py_3()
                            .bg(p.layer)
                            .rounded_md()
                            .child(title)
                            .child(div().text_color(p.accent).child(keys))
                            .into_any_element(),
                        [title.to_owned(), keys.to_owned()],
                    )
                })
                .collect(),
        })
        .collect();
        let (visible, visibility) = filter_sections(query, filtering, sections, |name, terms| {
            name.to_lowercase().contains(&needle)
                || terms.iter().any(|t| t.to_lowercase().contains(&needle))
        });
        self.rail.update(visibility, window, cx);
        self.icons.set_still(cx.reduce_motion());
        let mut entries = Vec::new();
        let mut bodies = Vec::new();
        for section in visible {
            let count = section.cards.len();
            bodies.push(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pb_6()
                    .child(div().text_color(p.muted).child(section.entry.name.clone()))
                    .children(section.cards.into_iter().map(|c| c.element)),
            );
            entries.push((section.entry, count));
        }
        let search = SearchBox {
            id: "find".into(),
            style,
            focused_face: p.layer,
            placeholder: "Find shortcuts".into(),
            anchors: Some(self.anchors.clone()),
        }
        .render(
            &self.input,
            Input::new(&self.input),
            |color| {
                Icon::empty()
                    .path(IconName::Search.path())
                    .text_color(color)
            },
            window,
            cx,
        );
        let menu = Navigation {
            page: "guide",
            style,
            selected: self.rail.current,
            filtering,
            highlight: p.layer,
            line_height: relative(1.4),
            anchors: Some(self.anchors.clone()),
        }
        .render(
            entries,
            |this: &mut Browser| &mut this.rail,
            |id, name| {
                let asset = match name {
                    "files" => IconName::Folder,
                    "editing" => IconName::FileText,
                    _ => IconName::Eye,
                };
                self.icons.render(
                    id,
                    name,
                    Motion::Pop,
                    Icon::empty().path(asset.path()).size_4(),
                    None,
                )
            },
            |id| self.icons.probe(id, None),
            window,
            cx,
        );
        let empty = bodies.is_empty().then_some("No matching shortcuts");
        div()
            .size_full()
            .flex()
            .p_5()
            .gap_6()
            .bg(p.background)
            .text_color(p.ink)
            .child(
                div()
                    .w(px(205.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(search)
                    .children(menu),
            )
            .child(
                div()
                    .id("sections")
                    .flex_1()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.rail.scroll)
                    .on_scroll(cx.listener(|this, _, _, _| this.rail.release_pick()))
                    .children(bodies)
                    .children(empty),
            )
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
                |window, cx| cx.new(|cx| Browser::new(window, cx)),
            );
            if hidden {
                cx.spawn(async move |cx| {
                    let (window, _panel) = opened.await.unwrap();
                    window
                        .update(cx, |_, window, cx| {
                            assert!(!window.is_window_active());
                            println!("hidden sections: opened without activation");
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
