//! Data owned by the product. Keys must be stable across reordering.
use gpui_kit::{Hsla, RenderImage};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ClosePolicy {
    #[default]
    KeepOpen,
    Close,
    AwaitHost,
}

#[derive(Clone, Debug, Default)]
pub struct Action {
    pub id: String,
    pub icon: String,
    pub label: String,
    pub trailing: bool,
    pub close: ClosePolicy,
}
#[derive(Clone, Default)]
pub struct Preview {
    pub id: String,
    pub label: String,
    pub image: Option<Arc<RenderImage>>,
}
#[derive(Clone, Default)]
pub struct ConfigFlyoutModel {
    pub title: String,
    pub style_title: String,
    pub style: String,
    pub previews: Vec<Preview>,
    pub ground: Hsla,
    pub scale: f32,
    pub choice_title: String,
    pub choices: Vec<(String, String)>,
    pub selected: String,
    pub groups_title: String,
    pub groups: Vec<Group>,
    pub actions: Vec<Action>,
    pub note: Option<String>,
    pub badge: String,
    pub width: f32,
}
impl ConfigFlyoutModel {
    pub fn logical_width(&self) -> f32 {
        self.width.max(380.)
    }
}
#[derive(Clone, Default)]
pub struct Group {
    pub key: String,
    pub title: String,
    pub tip: String,
    pub tone: Hsla,
    pub tabs: Vec<Tab>,
    pub sortable: bool,
}
#[derive(Clone, Default)]
pub struct Tab {
    pub id: String,
    pub tab: String,
    pub tip: String,
    pub chosen: bool,
    pub options: Vec<Chip>,
}
#[derive(Clone, Default)]
pub struct Chip {
    pub key: String,
    pub order_key: String,
    pub text: String,
    pub tip: String,
    pub on: bool,
    pub marked: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Style(String),
    Choice(String),
    Toggle {
        key: String,
        checked: bool,
    },
    Groups(Vec<String>),
    Options {
        group: String,
        tab: String,
        order: Vec<String>,
    },
    Action(String, ClosePolicy),
    Dismissed,
}

pub mod anchors;
pub mod cards;
pub mod cell_text;
pub mod controls;
pub mod dialog;
pub mod foundation;
pub mod gestures;
pub mod icon_motion;
pub mod indicators;
pub mod inline;
pub mod integer_slider;
pub mod motion;
pub mod overlays;
pub mod pane;
pub mod picker;
pub mod placement;
pub mod plain;
pub mod popup;
pub mod recorder;
pub mod row_navigation;
pub mod scrolling;
pub mod section_search;
pub mod sections;
pub mod select;
pub mod settings;
pub mod table_tips;
pub mod toolbar;
pub mod type_search;
pub mod visual;

pub mod flip;
mod panel;
pub mod reorder;
pub mod shift;
pub use panel::{ConfigFlyout, ConfigHost};

pub mod window;
pub use window::FloatingWindow;
