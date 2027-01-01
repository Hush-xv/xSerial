pub(super) mod menus;
gpui_kit::gpui::actions!(xserial, [ClearSendDraft]);
use menus::{DropdownMenu,MenuItem as PopupMenuItem,ReasonContext};
mod columns;
mod adaptive;
pub(super) use adaptive::Fit;
mod appearance;
mod bounce;
mod caption;
pub(super) mod charts;
mod fade;
pub(super) mod icon_motion;
mod motion;
mod regions;
mod rail_rates;
pub(super) mod widgets;
mod select;
mod dialogs;
pub(in crate::desktop) mod tips;
mod theme;
mod flip;
pub(super) mod lanes;
pub(in crate::desktop) mod paging;
mod presence;
mod prism;
mod island;
mod scrollbar;
mod type_search;
use regions::{Part,band_style,fill_style};
pub(super) use regions::Regions;
mod shift;
mod live_motion;
pub(super) use columns::{ColumnDraft, Grid, Widths};
mod offline;
pub(super) mod settings;
mod toolbox;
mod tools;
pub(super) use tools::ToolsForm;
mod trice;
mod trice_projects;
pub(in crate::desktop) mod terminal;
pub(super) use trice_projects::{ProjectModal, ProjectWatcher};

pub(super) use offline::Offline;
mod device_browser;
mod monitor_panel;
mod watch_panel;
mod trend_panel;
mod scope_panel;
pub(super) use device_browser::DeviceBrowser;
mod panels;
mod port_panel;
const DRAFT_HEIGHT: f32 = 100.;
mod views;
use ports::Kind;

// One bounded pool for pixel work across windows. Never enqueue serial I/O here.
fn draw_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        if cores < 2 {
            return None;
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(cores.min(8))
            .thread_name(|i| format!("xserial-draw-{i}"))
            .build()
            .ok()
    }).as_ref()
}

thread_local! {
    static CELL_POOLS: std::cell::RefCell<Vec<(u32, argus_gpui_kit::cell_text::ShapePoolHandle)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Bounded dual-generation shaped-line cache shared by single-line log/Trice table cells.
/// Keeps up to 4 distinct line heights (e.g. compact log vs standard Trice) to avoid
/// thrashing the pool when views with different row heights alternate.
pub(in crate::desktop) fn cell_pool(line_height: f32) -> argus_gpui_kit::cell_text::ShapePoolHandle {
    use argus_gpui_kit::cell_text::ShapePoolHandle;
    const MAX_CELL_POOLS: usize = 4;
    let bits = line_height.to_bits();
    CELL_POOLS.with_borrow_mut(|pools| {
        if let Some(pos) = pools.iter().position(|(key, _)| *key == bits) {
            let entry = pools.remove(pos);
            let handle = entry.1.clone();
            pools.push(entry);
            return handle;
        }
        if pools.len() >= MAX_CELL_POOLS {
            let (_, oldest) = pools.remove(0);
            oldest.release();
        }
        let handle = ShapePoolHandle::new(px(line_height).into());
        pools.push((bits, handle.clone()));
        handle
    })
}

/// Releases retained single-line cell glyph caches when the window is hidden.
pub(in crate::desktop) fn release_cell_pools() {
    CELL_POOLS.with_borrow_mut(|pools| {
        for (_, pool) in pools.drain(..) {
            pool.release();
        }
    });
}

struct TabDrag(Entity<Lab>);
struct TabPreview(String);
impl Render for TabPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(p.primary)
            .text_color(p.on_danger)
            .child(self.0.clone())
    }
}

const THEMES: [&str; 8] = [
    "跟随系统",
    "浅色",
    "深色",
    "琉璃浅",
    "暖白",
    "黑曜深",
    "暖碳深",
    "Prism · 跟随系统",
];
const SETTINGS: [&str; 8] = [
    "system",
    "light",
    "dark",
    "crystal",
    "alabaster",
    "obsidian",
    "warm",
    "prism-system",
];

pub(super) const MIN_RAIL: f32 = 200.;
pub(super) const MAX_RAIL: f32 = 300.;
pub(super) fn default_rail() -> f32 {
    220.
}
pub(super) const MIN_LOG: f32 = 650.;
pub(super) const MIN_ADC: f32 = 480.;
pub(super) const SPLIT_WIDTH: f32 = 1170.;

const CAPTION_SIZE: f32 = 12.;
const GRIP: f32 = 10.;

fn preference_file() -> std::io::Result<std::path::PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("xserial.theme"))
}
pub(super) fn read_appearance() -> usize {
    preference_file()
        .and_then(std::fs::read_to_string)
        .ok()
        .and_then(|s| SETTINGS.iter().position(|&v| v == s.trim()))
        .unwrap_or(0)
}
pub(super) fn preset_id(choice: usize) -> &'static str {
    SETTINGS.get(choice).copied().unwrap_or("system")
}
pub(super) fn appearance(choice: usize, system: WindowAppearance) -> ThemeMode {
    match choice {
        1 | 3 | 4 => ThemeMode::Light,
        2 | 5 | 6 => ThemeMode::Dark,
        _ => system.into(),
    }
}
pub(super) fn hexstr(b: &[u8]) -> String {
    b.iter()
        .map(|v| format!("{v:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}
use super::*;
use gpui_kit::assets::IconName as I;
use gpui_kit::component::{Disableable, Icon, Selectable, Sizable};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) dark: bool,
    pub(super) blue: Hsla,
    pub(super) bg: Hsla,
    pub(super) panel: Hsla,
    pub(super) chrome: Hsla,
    pub(super) ink: Hsla,
    pub(super) sub: Hsla,
    pub(super) edge: Hsla,
    pub(super) stroke: Hsla,
    #[allow(dead_code)]
    pub(super) stroke_strong: Hsla,
    #[allow(dead_code)]
    pub(super) flyout: Hsla,
    pub(super) accent: Hsla,
    pub(super) selected: Hsla,
    pub(super) selected_ink: Hsla,
    pub(super) row_selected: Hsla,
    pub(super) search_match: Hsla,
    pub(super) search_current: Hsla,
    pub(super) search_ink: Hsla,
    hover: Hsla,
    #[allow(dead_code)]
    pub(super) hover_strong: Hsla,
    pressed: Hsla,
    primary_hover: Hsla,
    pub(super) rx: Hsla,
    pub(super) tx: Hsla,
    pub(super) good: Hsla,
    pub(super) bad: Hsla,
    danger_active: Hsla,
    on_danger: Hsla,
    pub(super) primary: Hsla,
}

pub(super) struct Tint {
    pub(super) base: Hsla,
    pub(super) hover: Hsla,
    pub(super) selected: Hsla,
    pub(super) edge: Hsla,
    pub(super) ink: Hsla,
}

impl Palette {
    pub(super) fn get(cx: &App) -> Self {
        thread_local! {
            static CACHE: std::cell::Cell<Option<(theme::PaletteKey, Palette)>> =
                const { std::cell::Cell::new(None) };
        }
        let active = cx.theme();
        let preset = theme::active();
        let key = (
            preset,
            active.mode,
            active.colors.primary,
            active.colors.foreground,
            active.colors.background,
        );
        CACHE.with(|slot| theme::cached(slot, key, || Self::build(preset, active.is_dark())))
    }

    fn build(preset: &str, dark: bool) -> Self {
        let color = |night, day| Hsla::from(rgb(if dark { night } else { day }));
        let mut p = Self {
            dark,
            bg: color(0x141415, 0xffffff),
            panel: color(0x1b1b1c, 0xf7f7f9),
            chrome: color(0x212224, 0xf5f5f7),
            ink: color(0xd4d4d4, 0x1d1d1f),
            sub: color(0xaeaeb2, 0x595961),
            edge: color(0x38383a, 0xe5e5ea),
            stroke: color(0x57575e, 0xb8bbca),
            stroke_strong: color(0x6e6e76, 0x9c9faa),
            flyout: color(0x2b2b2e, 0xfcfcfd),
            accent: color(0x62afff, 0x0066cc),
            primary: color(0x409cff, 0x0066cc),
            primary_hover: color(0x68b2ff, 0x0057af),
            // GPUI halves the ghost hover fill in dark mode.
            hover: color(0x383a3e, 0xeceff2),
            hover_strong: color(0x42454b, 0xdfe3e8),
            pressed: color(0x44474e, 0xcbd1d9),
            selected: color(0x293d54, 0xe1edfc),
            selected_ink: color(0xe4e4e7, 0x1e222a),
            row_selected: color(0x25384d, 0xe5f0ff),
            search_match: color(0x463a25, 0xffefc9),
            search_current: color(0xffdb84, 0xffda79),
            search_ink: rgb(0x291c08).into(),
            blue: color(0x88b8fb, 0x295ca6),
            rx: color(0x53a9fd, 0x135c99),
            tx: color(0xffb45b, 0x8c470a),
            good: color(0x58c667, 0x126b41),
            bad: color(0xff6d7f, 0xc52828),
            danger_active: color(0xd9433b, 0xa81f1f),
            on_danger: rgb(0xffffff).into(),
        };
        match preset {
            "crystal" => {
                p.bg = rgb(0xffffff).into();
                p.panel = rgb(0xf4f7fb).into();
                p.chrome = rgb(0xe8eef6).into();
                p.ink = rgb(0x192237).into();
                p.sub = rgb(0x465976).into();
                p.edge = rgb(0xd4dfee).into();
                p.stroke = rgb(0xaec0d8).into();
                p.stroke_strong = rgb(0x8ea6c7).into();
                p.flyout = rgb(0xffffff).into();
                p.accent = rgb(0x2c6ac6).into();
                p.primary = rgb(0x2c6ac6).into();
                p.primary_hover = rgb(0x2157ab).into();
                p.hover = rgb(0xeaf2ff).into();
                p.hover_strong = rgb(0xdceaff).into();
                p.pressed = rgb(0xc9defc).into();
                p.selected = rgb(0xdceaff).into();
                p.selected_ink = rgb(0x192237).into();
                p.row_selected = rgb(0xe3eeff).into();
                p.blue = rgb(0x2768bc).into();
            }
            "alabaster" => {
                p.bg = rgb(0xfffdf9).into();
                p.panel = rgb(0xf6f4ee).into();
                p.chrome = rgb(0xebe6dc).into();
                p.ink = rgb(0x28211c).into();
                p.sub = rgb(0x615043).into();
                p.edge = rgb(0xdfd6c7).into();
                p.stroke = rgb(0xc6b7a3).into();
                p.stroke_strong = rgb(0xa8957e).into();
                p.flyout = rgb(0xfffdf9).into();
                p.accent = rgb(0xae5529).into();
                p.primary = rgb(0xae5529).into();
                p.primary_hover = rgb(0x95461f).into();
                p.hover = rgb(0xfbf1e5).into();
                p.hover_strong = rgb(0xf6e4d2).into();
                p.pressed = rgb(0xebd2ba).into();
                p.selected = rgb(0xf6e4d2).into();
                p.selected_ink = rgb(0x28211c).into();
                p.row_selected = rgb(0xf7e9da).into();
                p.blue = rgb(0xa45630).into();
            }
            "obsidian" => {
                p.bg = rgb(0x0e0e11).into();
                p.panel = rgb(0x18191e).into();
                p.chrome = rgb(0x09090b).into();
                p.ink = rgb(0xf1f2f5).into();
                p.sub = rgb(0xbbc2d2).into();
                p.edge = rgb(0x272a34).into();
                p.stroke = rgb(0x3a404f).into();
                p.stroke_strong = rgb(0x525a6e).into();
                p.flyout = rgb(0x202229).into();
                p.accent = rgb(0x76bdea).into();
                p.primary = rgb(0x76bdea).into();
                p.primary_hover = rgb(0x8dcfff).into();
                p.hover = rgb(0x292f3a).into();
                p.hover_strong = rgb(0x313948).into();
                p.pressed = rgb(0x394354).into();
                p.selected = rgb(0x28394b).into();
                p.selected_ink = rgb(0xf1f2f5).into();
                p.row_selected = rgb(0x213244).into();
                p.blue = rgb(0x8dcfff).into();
            }
            "warm" => {
                p.bg = rgb(0x141413).into();
                p.panel = rgb(0x201f1c).into();
                p.chrome = rgb(0x10100f).into();
                p.ink = rgb(0xf5f0e6).into();
                p.sub = rgb(0xcfc1b0).into();
                p.edge = rgb(0x33302b).into();
                p.stroke = rgb(0x4b453c).into();
                p.stroke_strong = rgb(0x635b4f).into();
                p.flyout = rgb(0x2b2824).into();
                p.accent = rgb(0xefb77b).into();
                p.primary = rgb(0xefb77b).into();
                p.primary_hover = rgb(0xf7c595).into();
                p.hover = rgb(0x383028).into();
                p.hover_strong = rgb(0x473729).into();
                p.pressed = rgb(0x524030).into();
                p.selected = rgb(0x473729).into();
                p.selected_ink = rgb(0xf5f0e6).into();
                p.row_selected = rgb(0x3c2e22).into();
                p.blue = rgb(0xf7c595).into();
            }
            _ => {}
        }
        if matches!(preset,"obsidian"|"warm"|"crystal"|"alabaster") {
            prism::accent(&mut p, preset, prism::effective(settings::optics()));
        }
        p
    }
    pub(super) fn tint(self, tone: Hsla) -> Tint {
        let (base, hover, selected, edge) = if self.dark {
            (0.16, 0.22, 0.28, 0.40)
        } else {
            (0.10, 0.16, 0.22, 0.30)
        };
        // Preserve the hue while compensating for the stronger selected fill.
        let mut ink = tone;
        ink.l = if self.dark { ink.l.max(0.83) } else { ink.l.min(0.25) };
        Tint {
            base: tone.opacity(base),
            hover: tone.opacity(hover),
            selected: tone.opacity(selected),
            edge: tone.opacity(edge),
            ink,
        }
    }

    pub(super) fn log_selection(self) -> Hsla {
        self.row_selected.blend(self.bg.opacity(if self.dark { 0.12 } else { 0.18 }))
    }

    fn log_badge(self, tone: Hsla, selected: bool, height: f32) -> Div {
        let tint = self.tint(tone);
        let inner = px(height - 4.);
        // Explicit height prevents the inherited row line-height joining consecutive badges.
        div().flex().items_center().justify_center().max_w_full()
            .h(inner).my(px(2.)).line_height(inner).rounded(px(4.))
            .when(selected, |d| d.bg(tint.selected).text_color(tint.ink)
                .border_1().border_color(tint.edge))
            .when(!selected, |d| d.bg(tint.base).text_color(tone)
                .group_hover("log-record", move |s| s.bg(tint.hover)))
    }

    pub(super) fn direction(self, tx: bool, label: impl IntoElement, selected: bool, height: f32) -> Div {
        self.log_badge(if tx { self.tx } else { self.rx }, selected, height)
            .w(px(48.)).text_size(px(log_size().min(14.))).child(label)
    }

    fn level_badge(self, tone: Hsla, label: impl IntoElement, selected: bool) -> Div {
        self.log_badge(tone, selected, log_height())
            .px(px(4.)).text_size(px(log_size().min(13.))).child(label)
    }

    pub(super) fn apply(choice: usize, mode: ThemeMode, w: Option<&mut Window>, cx: &mut App) {
        let preset = preset_id(settings::current().optics.theme(choice,mode == ThemeMode::Dark));
        theme::set_active(preset);
        Theme::change(mode, w, cx);
        let p = Self::build(preset, mode == ThemeMode::Dark);
        Theme::update(cx, |theme| {
            settings::current().style(theme);
            theme.background = p.bg;
            theme.foreground = p.ink;
            theme.border = p.edge;
            theme.title_bar = p.chrome;
            theme.title_bar_border = p.chrome;
            theme.primary = p.primary;
            theme.primary_foreground = p.bg;
            theme.primary_hover = p.primary_hover;
            theme.button_primary = p.primary;
            theme.button_primary_foreground = p.bg;
            theme.button_primary_hover = p.primary_hover;
            theme.button_primary_active = p.primary_hover;
            theme.button_active = p.pressed;
            theme.secondary_hover = p.hover;
            theme.secondary_foreground = p.ink;
            theme.secondary_active = p.pressed;
            theme.danger = p.bad;
            theme.danger_active = p.danger_active;
            theme.danger_foreground = p.on_danger;
            theme.muted = p.chrome;
            theme.muted_foreground = p.sub;
            theme.accent = p.hover;
            theme.accent_foreground = p.ink;
            theme.selection = p.blue.opacity(0.28);
            theme.input = p.stroke;
            theme.ring = p.accent;
        });
        scrollbar::style_library(mode == ThemeMode::Dark, cx);
        cx.refresh_windows();
    }
}
// Logical dimensions shared by the rail, log controls and composer.
const BAR_HEIGHT: f32 = 40.;
fn unit(n: f32) -> Pixels {
    px((n * settings::with_current(|a| a.scale())).round())
}
fn section_title(label: &'static str, p: Palette) -> Div {
    row().flex_shrink_0().gap(unit(8.)).h(unit(24.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
        .child(div().flex_1().h(px(1.)).bg(p.edge))
}
fn row() -> Div {
    div().flex().flex_row().items_center().whitespace_nowrap()
}
fn band(p: Palette, h: f32) -> Div {
    row()
        .w_full()
        .flex_shrink_0()
        .h(px(h * settings::with_current(|a| a.scale())))
        .px_4()
        .gap_2()
        .bg(p.panel)
        .border_b_1()
        .border_color(p.edge)
}
fn sep(p: Palette) -> Div {
    div().mx_1().w(px(1.)).h_4().bg(p.edge)
}
fn spacer() -> Div {
    div().flex_1()
}
fn mono(s: impl Into<SharedString>) -> Div {
    div().font(log_font()).child(s.into())
}
fn icon(i: I) -> Icon {
    Icon::new(i).size_4()
}
fn monitor_shortcut() -> Option<String> {
    let index = settings::current().keys[0];
    (index != 0).then(|| settings::key_name(index).to_owned())
}
fn btn(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    motion::button(widgets::ghost(id).label(label))
}
fn tool(id: &'static str, i: I, tip: &'static str) -> Button {
    widgets::ghost(id)
        .icon(icon(i))
        .accessibility_label(tip)
        .tooltip(tip)
}
// Reasonix frontend/layout.rs icon controls, with a window-local hit target.
fn moving_tool(id: &'static str, motion: &'static str, glyph: I, tip: &'static str, p: Palette, cx: &App) -> Stateful<Div> {
    div().id(id).relative().size(unit(26.)).flex_none().flex()
        .items_center().justify_center().rounded_md().cursor_pointer()
        .hover(move |d| d.bg(p.hover)).role(Role::Button).aria_label(tip)
        .tooltip(move |w,cx| widgets::tooltip(tip,w,cx))
        .child(icon_motion::moving_icon(id,motion,icon(glyph),p.ink,cx))
        .child(icon_motion::probe(id))
}
fn mark(b: Button, on: bool, p: Palette) -> Button {
    b.selected(on).when(on, |b| {
        b.text_color(p.selected_ink)
            .font_weight(FontWeight::SEMIBOLD)
            .border_1()
            .border_color(p.stroke)
            .active(|s| s.bg(p.pressed))
    })
}
fn segment(b: Button, on: bool, p: Palette) -> Button {
    mark(b, on, p).when(on, |b| b.bg(rgba(0)))
}
fn led(color: Hsla) -> Div {
    div().size_2().rounded_full().bg(color)
}
fn live_led(tab: &Tab, p: Palette, w: &mut Window, cx: &mut App) -> AnyElement {
    let sim = tab.log.read(cx).sim();
    let connected = sim.connected;
    let pending = !connected
        && (tab.serial.notice == "正在打开…" || tab.serial.reconnect.is_some());
    let color = if pending { p.accent } else { indicator(tab, p, cx) };
    if !motion::enabled(cx) {
        return led(color).into_any_element();
    }
    let id = tab.log.entity_id();
    let state = w.use_keyed_state(("led-pulse", id), cx, |_, _| {
        std::cell::Cell::new((connected, None::<Instant>))
    });
    let (was_connected, mut burst_at) = state.read(cx).get();
    if !was_connected && connected {
        burst_at = Some(Instant::now());
        state.read(cx).set((true, burst_at));
    } else if was_connected != connected {
        state.read(cx).set((connected, None));
        burst_at = None;
    }
    if pending {
        return div()
            .size_2()
            .rounded_full()
            .bg(color)
            .with_animation(
                ElementId::NamedInteger("led-breathe".into(), id.as_u64()),
                Animation::new(Duration::from_millis(1100)).repeat(),
                move |d, t| {
                    let wave = 0.5 - 0.5 * (t * std::f32::consts::TAU).cos();
                    d.opacity(0.38 + 0.62 * wave)
                },
            )
            .into_any_element();
    }
    if let Some(at) = burst_at {
        let elapsed = at.elapsed().as_secs_f32() / 0.26;
        if elapsed < 1. {
            w.request_animation_frame();
            let ease = theme::ease_out(elapsed);
            let ring_size = 8. + 12. * ease;
            let offset = (8. - ring_size) * 0.5;
            return div()
                .relative()
                .size_2()
                .child(
                    div()
                        .absolute()
                        .left(px(offset))
                        .top(px(offset))
                        .w(px(ring_size))
                        .h(px(ring_size))
                        .rounded_full()
                        .border_1()
                        .border_color(p.good.opacity((1. - ease) * 0.72)),
                )
                .child(led(color))
                .into_any_element();
        } else {
            state.read(cx).set((connected, None));
        }
    }
    led(color).into_any_element()
}
fn field(label: &'static str, width: f32, p: Palette) -> Div {
    row().h_7().w(px(width)).gap_2().child(sep(p)).child(label)
}
fn indicator(t: &Tab, p: Palette, cx: &App) -> Hsla {
    let sim = t.log.read(cx).sim();
    if t.serial.kind == Kind::Network && t.serial.link.is_some() && !sim.connected {
        return p.sub;
    }
    if !sim.connected
        && !matches!(
            t.serial.notice.as_str(),
            "" | "已断开" | "正在打开…" | "正在断开…"
        )
    {
        p.bad
    } else if sim.connected {
        p.good
    } else {
        p.sub
    }
}
fn rate_label(n:usize)->String {
    if settings::desktop_prefs().bits {format!("{} bit/s",count(n.saturating_mul(8)))}else{format!("{}/s",brief(n))}
}
fn brief(n: usize) -> String {
    if settings::desktop_prefs().decimal && n>=1000 {
        return if n<1000000{format!("{:.1} KB", n as f64/1000.)}else{format!("{:.2} MB",n as f64/1000000.)};
    }
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KiB", n as f64 / 1024.)
    } else {
        format!("{:.2} MiB", n as f64 / 1048576.)
    }
}
fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut value = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            value.push(',')
        }
        value.push(c);
    }
    value
}
fn status_color(message: &str, p: Palette) -> Hsla {
    if message == "已断开" {
        return p.sub;
    }
    if [
        "失败",
        "无效",
        "不能",
        "缺少",
        "超",
        "已满",
        "不是 HEX",
        "已断开 ·",
        "未确认",
        "部分写入",
        "移除",
        "未发送",
        "溢出",
        "占用",
    ]
    .iter()
    .any(|s| message.contains(s))
    {
        p.bad
    } else if message.starts_with("已暂停") || message.starts_with("仅前") {
        p.tx
    } else if message.starts_with("已") && !message.contains("取消") {
        p.good
    } else {
        p.sub
    }
}
// Scope actions to the session that opened the menu, even if a shortcut switches tabs.
fn parameter<F: Fn(&mut Console, usize, &mut Window, &mut Context<Console>) + Clone + 'static>(
    log: Entity<Lab>,
    trigger: Button,
    labels: Vec<String>,
    current: usize,
    cx: &Context<Console>,
    action: F,
) -> select::Picker {
    let owner=cx.weak_entity();
    select::picker(trigger,labels,current,164.,move |index,w,cx|{
        let _=owner.update(cx,|s,cx|{
            if s.log()==log && !s.exit_dialog && !s.exiting && !s.offline.visible {
                action(s,index,w,cx);
                cx.notify()
            }
        });
    })
}

fn choices<F: Fn(&mut Console, usize, &mut Window, &mut Context<Console>) + Clone + 'static>(
    log: Entity<Lab>,
    trigger: Button,
    labels: Vec<String>,
    current: usize,
    cx: &Context<Console>,
    action: F,
) -> impl IntoElement + use<F> {
    choice_menu(
        log,
        trigger.dropdown_caret(true),
        labels,
        current,
        cx,
        action,
    )
}

fn choice_menu<F: Fn(&mut Console, usize, &mut Window, &mut Context<Console>) + Clone + 'static>(
    log: Entity<Lab>,
    trigger: Button,
    labels: Vec<String>,
    current: usize,
    cx: &Context<Console>,
    action: F,
) -> impl IntoElement + use<F> {
    let owner = cx.weak_entity();

    trigger.dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
        for (i, label) in labels.iter().enumerate() {
            let owner = owner.clone();
            let action = action.clone();
            let log = log.clone();
            menu = menu.item(
                PopupMenuItem::new(label)
                    .target(log.entity_id(), i)
                    .checked(i == current)
                    .on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            if s.log() == log || (s.offline.visible && s.trend_log() == log) {
                                action(s, i, w, cx);
                                cx.notify()
                            }
                        });
                    }),
            );
        }
        menu
    }).fixed_options()
}
fn endings() -> Vec<String> {
    ENDINGS.iter().map(|e| e.0.to_string()).collect()
}
fn resolve_status_message<'a>(
    serial_notice: &'a str,
    status: &'a str,
    file_recent: bool,
    file_note: &'a str,
    receipt: Option<&'a str>,
    follow: bool,
    evicted: usize,
    rolled: &'a str,
    near_full: bool,
    connected: bool,
) -> (&'a str, bool) {
    let persistent_error = status.starts_with("自动保存失败")
        || status.starts_with("自动保存队列")
        || status.starts_with("保存失败")
        || status.starts_with("无法打开另存为")
        || status.starts_with("线路异常");
    let save_notice = [
        "已保存 ", "请选择原始字节", "正在保存原始字节", "已取消保存",
        "文件已存在", "选中范围含隐藏行",
    ]
    .iter()
    .any(|prefix| status.starts_with(prefix));
    let routine_serial = matches!(serial_notice, "已断开" | "正在打开…" | "正在断开…");
    let serial_fault = !serial_notice.is_empty() && !routine_serial;
    let message = if persistent_error {
        status
    } else if serial_fault {
        serial_notice
    } else if save_notice {
        status
    } else if !serial_notice.is_empty() {
        serial_notice
    } else if file_recent {
        file_note
    } else if let Some(receipt) = receipt {
        receipt
    } else if !follow {
        "已暂停显示 · 仍在接收"
    } else if evicted != 0 {
        rolled
    } else if near_full {
        "缓存已达 90% · 满后淘汰旧记录"
    } else if !connected {
        "已断开"
    } else {
        status
    };
    (message, persistent_error)
}

impl Console {
    // Only enumerated states and counters. Never include free-form session or error text.
    fn diagnostic_lines(&self, cx: &App) -> Vec<String> {
        let t = self.tab();
        let l = t.log.read(cx);
        let s = l.sim();
        let source = match t.serial.kind {
            Kind::Demo => "模拟回环",
            Kind::Pair => "虚拟对连",
            Kind::Network => "网络",
            Kind::Physical => "真实串口",
        };
        let mode = match l.mode {
            Mode::Flow => "C2 自动折行",
            Mode::Hex => "HEX",
            _ => "B 等高列表",
        };
        let yes = |on: bool| if on { "是" } else { "否" };
        vec![
            format!(
                "xSerial {VERSION} · {} · {} 路会话",
                source,
                self.tabs.len()
            ),
            format!(
                "连接 {} · 跟随 {} · {}",
                yes(s.connected),
                yes(s.live()),
                mode
            ),
            format!(
                "异常累计 {} · 记录中 {}",
                s.monitor.count,
                yes(s.recorder.is_some())
            ),
            format!("RX   {} B · {}", count(s.rx), rate_label(s.rate[0])),
            format!("TX   {} B · {}", count(s.tx), rate_label(s.rate[1])),
            format!(
                "日志容量   {} / {} B",
                count(s.stored),
                count(simulation::LIMIT)
            ),
            format!(
                "记录数   {} / {} 行",
                count(s.row_count()),
                count(simulation::ROWS)
            ),
            format!(
                "显示区   {} 行 · 待显示 {} B",
                count(l.doc.lines()),
                count(s.paused_bytes)
            ),
            format!("缓存已淘汰   {} B", count(s.evicted)),
            format!(
                "查找中 {} · 过滤中 {}",
                yes(l.analysis().progress.is_some()),
                yes(l.analysis().applying)
            ),
            format!(
                "定时发送 {} · 文件发送 {}",
                yes(t.timer.is_some()),
                yes(t.opts.file.running)
            ),
            format!(
                "Trice 已解码 {} 条 · 异常 {}",
                count(t.trice.count),
                yes(t.trice.failed)
            ),
            format!("Trice 录制未保存   {} B", count(t.trice.protected_bytes())),
        ]
    }
    pub(super) fn new_serial(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.exiting || self.exit_dialog { return; }
        if self.tabs.len() >= 4 {
            if !self.offline.busy {
                self.offline.report("最多同时打开 4 路会话，请先关闭一个标签".into(), false);
                cx.notify();
            }
            return;
        }
        self.offline.visible = false;
        self.add(0, w, cx);
        self.collapsed = false;
        if f32::from(w.viewport_size().width) < 1200. { self.pane = None; }
        self.zen = false;
        self.focus_workspace(w, cx);
        cx.notify();
    }

    fn begin_tab_close(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        // Keep a live destination even while several links drain asynchronously.
        if self.tabs.iter().enumerate().all(|(j, t)| j == i || t.opts.closing) {
            if self.tabs.len() == 4 {
                self.offline.report("正在关闭其他会话，请稍后再关闭最后一个标签".into(), false);
                cx.notify();
                return;
            }
            self.new_serial(w, cx);
        }
        let t = &mut self.tabs[i];
        t.opts.confirm_close = false;
        t.timer = None;
        t.serial.reconnect = None;
        t.opts.closing = true;
        if t.serial.link.is_some() || t.log.read(cx).sim().connected {
            self.connection_at(i, cx);
        } else {
            self.remove_tab(i, cx);
        }
    }

    pub(super) fn close_sessions(&mut self, anchor: usize, scope: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.exiting || self.exit_dialog || anchor >= self.tabs.len() { return; }
        let targets: Vec<_> = (0..self.tabs.len()).rev().filter(|&i| {
            !self.tabs[i].opts.closing && match scope {
                0 => i == anchor,
                1 => i != anchor,
                _ => i > anchor,
            }
        }).collect();
        // Preflight the entire batch. A confirmation only authorizes the displayed session.
        for &i in &targets {
            let t = &self.tabs[i];
            if self.offline.busy_session.as_ref() == Some(&t.log) {
                self.offline.notice = format!("{} · 请等待字典或采集操作完成后再关闭", t.target());
                cx.notify();
                return;
            }
            let writing = t.log.read(cx).sim().recorder.is_some() || t.opts.export.busy;
            if writing || Self::protected(t) || t.automation.active() || t.timer.is_some() || t.opts.file.running
                || t.serial.pending.is_some() || t.opts.file.pending.is_some()
            {
                self.offline.visible = false;
                self.activate_tab(i);
                self.focus_workspace(w, cx);
                if scope != 0 && !self.offline.busy {
                    self.offline.report(format!("批量关闭已暂停 · 请先处理 {}，再重新选择批量关闭", self.tab().target()), false);
                }
                self.zen = false;
                if writing {
                    self.pane = Some(Pane::Export);
                    self.tabs[i].opts.export.note = "请先停止保存并等待导出完成".into();
                } else {
                    self.pane = None;
                    self.tabs[i].opts.confirm_close = true;
                }
                cx.notify();
                return;
            }
        }
        if scope != 0 && !self.offline.visible && targets.contains(&self.active) {
            self.activate_tab(anchor);
        }
        for i in targets { self.begin_tab_close(i, w, cx); }
        if !self.offline.visible && !self.tab().opts.closing { self.focus_workspace(w, cx); }
        cx.notify();
    }

    fn title(&self, p: Palette,chip:Option<Entity<island::Center>>, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let selected = self.active;
        let mut bar = motion::track(row().gap_2(), "session-mark",
            selected + 1, motion::Mark::Tab, p).child(
            row()
                .w(px(96.))
                .gap_2()
                .child(
                    row()
                        .justify_center()
                        .size_6()
                        .rounded_md()
                        .bg(p.primary)
                        .text_color(p.on_danger)
                        .child(icon(I::SquareTerminal)),
                )
                .child(
                    caption::title_text("xSerial".to_owned(),p)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15.)),
                ),
        );
        for (idx, tab) in self.tabs.iter().enumerate() {
            let label = tab.target();
            let on = idx == self.active;
            let connected = tab.log.read(cx).sim().connected;
            let owner = cx.weak_entity();
            let session = tab.log.clone();
            let session_id = tab.log.entity_id();
            let middle_session = session.clone();
            let click_session = session.clone();
            let close_session = session.clone();
            let target = session.clone();
            let preview = label.clone();
            let len = self.tabs.len();
            bar = bar.child(shift::reorder(("session-flip",session_id),idx,false,
                row()
                    .id(("session", session_id))
                    // Exclude interactive tabs from the native caption hit test.
                    .occlude()
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if let Some(i) = s.tabs.iter().position(|t| t.log == middle_session) {
                            s.close_sessions(i, 0, w, cx);
                        }
                    }))
                    .drag_over::<TabDrag>(move |d, _, _, _| d.bg(p.selected))
                    .on_drop(cx.listener(move |s, drag: &TabDrag, _, cx| {
                        let Some(from) = s.tabs.iter().position(|t| t.log == drag.0) else { return };
                        let Some(to) = s.tabs.iter().position(|t| t.log == target) else { return };
                        if from == to { return; }
                        let active = s.log();
                        let tab = s.tabs.remove(from);
                        s.tabs.insert(to, tab);
                        s.active = s.tabs.iter().position(|t| t.log == active).unwrap_or(to);
                        cx.notify()
                    }))
                    .h_8()
                    .rounded_md()
                    .px_1()
                    .when(on, |d| d.bg(p.bg))
                    .child(
                        div().id(("session-drag", session_id))
                            .on_drag(TabDrag(tab.log.clone()), move |_, _, _, cx| {
                                cx.new(|_| TabPreview(preview.clone()))
                            })
                            .child(Button::new(("tab", session_id))
                            .when(tab.log.read(cx).sim().monitor.unread, |b| {
                                b.child(div().text_color(p.bad).child("!"))
                            })
                            .accessibility_label(format!(
                                "{} {}{}",
                                label,
                                if connected { settings::tr("已连接") } else { settings::tr("已断开") },
                                if tab.automation.active() {
                                    " 自动化运行中"
                                } else if tab.timer.is_some() {
                                    " 定时发送中"
                                } else {
                                    ""
                                }
                            ))
                            .tooltip(format!(
                                "{} · {}{} · Ctrl+Tab 切换会话",
                                tab.target(),
                                if connected { settings::tr("已连接") } else { settings::tr("已断开") },
                                if tab.automation.active() {
                                    " · 自动化运行中"
                                } else if tab.timer.is_some() {
                                    " · 定时发送中"
                                } else {
                                    ""
                                }
                            ))
                            .ghost()
                            .small()
                            .child(
                                row()
                                    .gap_1()
                                    .child(
                                        div()
                                            .w(px(16.))
                                            .flex()
                                            .justify_center()
                                            .items_center()
                                            .when(tab.automation.active(), |d| d.text_color(p.tx).child(icon(I::SquareTerminal)))
                                            .when(tab.timer.is_some(), |d| {
                                                d.text_color(p.tx).child(icon(I::Timer))
                                            }),
                                    )
                                    .when(!on && tab.opts.unread, |d| {
                                        d.child(mono("↓").text_color(p.rx))
                                    })
                                    .child(live_led(tab, p, w, cx))
                                    .child(
                                        caption::title_text(if tab.opts.closing { "正在关闭…".to_string() } else { label.clone() },p)
                                            .text_color(if on { p.ink } else { p.sub })
                                            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD)),
                                    )
                                    .when(tab.serial.kind != Kind::Physical, |r| {
                                        r.child(
                                            div()
                                                .px_1()
                                                .rounded_sm()
                                                .text_size(px(10.))
                                                .bg(if tab.serial.kind == Kind::Demo {
                                                    p.tx.opacity(0.14)
                                                } else {
                                                    p.blue.opacity(0.14)
                                                })
                                                .text_color(if tab.serial.kind == Kind::Demo {
                                                    p.tx
                                                } else {
                                                    p.blue
                                                })
                                                .child(if tab.serial.kind == Kind::Demo {
                                                    "模拟"
                                                } else if tab.serial.kind == Kind::Network {
                                                    "网络"
                                                } else {
                                                    "虚拟"
                                                }),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |s, _, w, cx| {
                                let Some(i) = s.tabs.iter().position(|t| t.log == click_session) else {
                                    return;
                                };
                                if s.offline.visible {
                                    s.return_to_live(w, cx);
                                    if s.active == i { return; }
                                }
                                s.activate_tab(i);
                                s.focus_workspace(w, cx);
                                s.search = false;
                                s.table_only = false;
                                s.note.clear();
                                cx.notify()
                            }))),
                    )
                    .child(
                        Button::new(("close", session_id))
                            .ghost()
                            .small()
                            .icon(icon(I::X))
                            .accessibility_label(format!("关闭 {label}"))
                            .size_6()
                            .tooltip(if tab.opts.closing { "正在关闭…" }
                                else if self.offline.busy_session.as_ref() == Some(&tab.log) { "请等待字典或采集操作完成" }
                                else { "关闭会话 · Ctrl+W / 中键" })
                            .disabled(tab.opts.closing || self.offline.busy_session.as_ref() == Some(&tab.log))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if let Some(i) = s.tabs.iter().position(|t| t.log == close_session) {
                                    s.close_sessions(i, 0, w, cx);
                                }
                            })),
                    )
                    .reason_context(move |mut menu, _, _| {
                        for (scope, name) in [settings::tr("关闭会话"), settings::tr("关闭其他会话"), settings::tr("关闭右侧会话")].into_iter().enumerate() {
                            if (scope == 1 && len < 2) || (scope == 2 && idx + 1 == len) { continue; }
                            let owner = owner.clone();
                            let session = session.clone();
                            menu = menu.item(PopupMenuItem::new(name).target(session.entity_id(),scope).danger().on_click(move |_, w, cx| {
                                let _ = owner.update(cx, |s, cx| {
                                    if let Some(i) = s.tabs.iter().position(|t| t.log == session) {
                                        s.close_sessions(i, scope, w, cx);
                                    }
                                });
                            }));
                        }
                        menu
                    }),
            ));
        }
        let mut bar = row().flex_1().min_w_0().gap_1().child(
            div().id("session-scroll").min_w_0().h_10().flex().items_center()
                .overflow_x_scroll().child(bar.flex_shrink_0())
        );
        let mut kinds = vec![settings::tr("真实串口").into(), settings::tr("模拟回环").into()];
        if self.tabs.len() <= 2 && !self.tabs.iter().any(|t| t.serial.kind == Kind::Pair) {
            kinds.push(format!("虚拟对连 · {} · 占两路", self.tab().serial.codec()))
        }
        let network = kinds.len();
        kinds.push("TCP / UDP 调试".into());
        if self.tabs.len() >= 4 { kinds.clear(); }
        kinds.push(settings::tr("打开日志…").into());
        let open = kinds.len() - 1;
        bar = bar.child(row().occlude().gap_1().child(
            btn("new", settings::tr("新建")).icon(icon(I::Plus)).tooltip("新建串口会话 · Ctrl+T · 最多四路")
                .disabled(self.tabs.len() >= 4)
                .on_click(cx.listener(|s, _, w, cx| s.new_serial(w, cx)))
        ).child(choices(
            self.log(), Button::new("new-options").small().ghost().tooltip("更多新建方式和打开日志"),
            kinds, usize::MAX, cx,
            move |s, i, w, cx| {
                if i == open { s.pick_trace(w, cx); return; }
                if i == network { s.offline.visible = false; s.open_joint(0, w, cx); return; }
                if s.tabs.len() >= 4 { return; }
                s.offline.visible = false;
                if i == 0 {
                    s.new_serial(w, cx);
                } else if i == 2 {
                    s.add_pair(s.tab().serial.cfg.codec, w, cx);
                } else if let Some(id) = [12, 15, 18, 21].into_iter().find(|n| !s.tabs.iter().any(|t| t.port == *n)) {
                    s.add(id, w, cx);
                    s.pane = None;
                }
                s.focus_workspace(w, cx);
            },
        )));
        let sessions = bar.child(chip.map(island::slot).unwrap_or_else(spacer));
        let mut bar = row().occlude().gap_1().flex_shrink_0();
        if !self.offline.visible {
            if !self.zen {
                let presets = ["收发调试", "波形监控", "协议排查"];
                bar = bar.child(choices(
                    self.log(),
                    btn("layout-preset", presets[self.layout_preset.min(2)])
                        .tooltip("调试布局预设 · 切换并记住各模式面板比例"),
                    presets.map(String::from).to_vec(),
                    self.layout_preset.min(2),
                    cx,
                    |s, i, _, cx| s.apply_layout_preset(i, cx),
                ));
            }
            if self.zen {
                bar = bar.child(
                    btn("leave-zen", settings::tr("退出专注"))
                        .icon(icon(I::Maximize))
                        .tooltip("退出专注 · F11 / Esc")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.zen = false;
                            cx.notify()
                        })),
                );
            } else {
                bar = bar.child(
                    tool("zen", I::Maximize, "专注模式 · F11").size_6().on_click(cx.listener(
                        |s, _, _, cx| {
                            s.zen = true;
                            cx.notify()
                        },
                    )),
                );
            }
        }
        if let Some(rel) = super::update::available_release() {
            let label = format!("新版本 {}", rel.version);
            let tip = format!("发现新版本 {} · 点击查看更新详情", rel.version);
            bar = bar.child(
                widgets::plain("update-pill", p)
                    .icon(icon(I::Download))
                    .label(label)
                    .text_color(p.accent)
                    .tooltip(tip)
                    .on_click(cx.listener(|s, _, _, cx| s.open_settings_page(9, cx))),
            );
        }
        self.title_row(
            sessions.child(
                bar.child(
                    btn(
                        "theme",
                        if self.theme_error {
                            settings::tr("外观未保存")
                        } else {
                            settings::tr("设置")
                        },
                    )
                    .icon(icon(I::Settings))
                    .tooltip("设置中心 · Ctrl+,")
                    .on_click(cx.listener(|s, _, _, cx| s.open_settings(cx))),
                ),
            ),
            p,
            w,
            cx,
        )
    }
    pub(super) fn rail_limit(width: f32) -> f32 {
        (width - 730.).clamp(MIN_RAIL, MAX_RAIL)
    }
    pub(super) fn rail_width(&self, width: f32) -> f32 {
        if self.zen || self.collapsed {
            0.
        } else {
            self.rail.min(Self::rail_limit(width))
        }
    }
    pub(super) fn side_limit(total: f32, usable: f32) -> f32 {
        if total < 1200. {
            460.
        } else {
            (usable - 590.).clamp(360., 460.)
        }
    }
    pub(super) fn toggle_rail(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.collapsed = !self.collapsed;
        if self.collapsed
            && self
                .tab()
                .serial
                .baud
                .read(cx)
                .focus_handle(cx)
                .is_focused(w)
        {
            self.focus_workspace(w, cx)
        }
        self.drag = None;
        cx.notify()
    }
    fn toolbar(&self, p: Palette, width: f32, inspect: bool, cx: &mut Context<Self>) -> Div {
        let log = self.tab().log.read(cx);
        let sim = log.sim();
        if self.tab().opts.confirm_close {
            let unsaved = self.tab().trice.protected_bytes();
            let discard = unsaved != 0;
            let target = self.tab().target();
            let connected = sim.connected || self.tab().serial.link.is_some();
            let session = self.log();
            return band(p, 44.)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(if discard { p.tx } else { p.ink })
                        .child(if discard {
                            format!("{target} · Trice 录制未保存 {} B", count(unsaved))
                        } else if connected {
                            format!("停止任务并断开 {target}？已提交的数据无法撤回")
                        } else {
                            format!("关闭 {target} 会话？")
                        }),
                )
                .child(spacer())
                .when(discard, |bar| {
                    bar.child(
                        btn("save-before-close", "保存 XLOG…")
                            .disabled(self.offline.busy)
                            .tooltip("保存紧凑版快照，保留会话和采集")
                            .on_click(cx.listener(|s, _, _, cx| s.save_live(true, cx))),
                    )
                })
                .child(
                    btn("keep-session", "取消").on_click(cx.listener(|s, _, _, cx| {
                        s.tabs[s.active].opts.confirm_close = false;
                        cx.notify()
                    })),
                )
                .child(
                    btn(
                        "end-session",
                        match (discard, connected) {
                            (true, true) => "丢弃并断开",
                            (true, false) => "丢弃并关闭",
                            (false, true) => "确认断开",
                            (false, false) => "确认关闭",
                        },
                    )
                    .disabled(self.offline.busy_session.as_ref() == Some(&session))
                    .text_color(p.bad)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.offline.busy_session.as_ref() == Some(&session) || s.log() != session || !s.tab().opts.confirm_close
                        {
                            return;
                        }
                        let i = s.active;
                        let t = &mut s.tabs[i];
                        if t.log.read(cx).sim().recorder.is_some() || t.opts.export.busy {
                            t.opts.confirm_close = false;
                            s.pane = Some(Pane::Export);
                            t.opts.export.note = "请先停止保存并等待导出完成".into();
                            cx.notify();
                            return;
                        }
                        if discard != (t.trice.protected_bytes() != 0) {
                            cx.notify();
                            return;
                        }
                        if discard {
                            t.trice.disable();
                            t.trice.reset();
                        }
                        s.begin_tab_close(i, w, cx);
                        cx.notify()
                    })),
                );
        }
        if self.decoded_text(cx) {return self.trice_toolbar(p,width,cx)}
        let added = sim.waiting_rows();
        let lane = if self.log().read(cx).mode == Mode::Hex { 5 } else { 0 };
        let tier = self.fit_level(lane, width, [740., 960., 1100.],cx);
        let compact = tier < 2;
        self.fit_band(lane, tier, Self::log_band(p), cx)
            .when(tier <= 1, |d| d.gap_0().px_1())
            .bg(prism::panel(p.bg, 0.74))
            .when(self.collapsed && !self.zen, |d| {
                d.child(
                    btn("port-config", settings::tr("串口设置"))
                        .icon(icon(I::ChevronRight))
                        .tooltip("展开串口设置 · Ctrl+B")
                        .on_click(cx.listener(|s, _, w, cx| s.toggle_rail(w, cx))),
                )
                .child(sep(p))
            })
            .child({
                let term_on = self.tab().term.active;
                let view_slot = if term_on {
                    2
                } else if log.mode == Mode::Hex {
                    1
                } else {
                    0
                };
                Self::log_controls(tier)
                .child(
                    motion::track(row().rounded_md().bg(p.bg).p(px(2.)), "view-format-mark",
                        view_slot, motion::Mark::Segment, p)
                        .child(
                            segment(btn("text", settings::tr("文本")), view_slot == 0, p).on_click(cx.listener(
                                |s, _, w, cx| {
                                    s.set_mode(if s.tab().wrap { Mode::Flow } else { Mode::B }, w, cx)
                                },
                            )),
                        )
                        .child(
                            segment(btn("hex", "HEX"), view_slot == 1, p)
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.set_mode(Mode::Hex, w, cx)
                                })),
                        )
                        .child(
                            segment(btn("terminal", "终端"), view_slot == 2, p)
                                .tooltip("交互式 VT100/xterm 终端（SecureCRT 风格 · 支持 FinSH / U-Boot / Linux vim & top）")
                                .on_click(cx.listener(|s, _, w, cx| s.set_terminal_mode(true, w, cx))),
                        ),
                )
                .child(self.codec_picker(cx))
                .when(!term_on && log.mode == Mode::Hex, |d| {
                    let n = log.hex_stride();
                    let choices_count = if log.analysis().width >= 1400. { 3 } else { 2 };
                    d.child(choices(
                        self.log(),
                        btn("hex-count", format!("{n} B"))
                            .tooltip("每行字节数 · 32 B 需要 1400 像素数据区"),
                        [8, 16, 32]
                            .iter()
                            .take(choices_count)
                            .map(|n| format!("{n} B/行"))
                            .collect(),
                        if n == 8 {
                            0
                        } else if n == 16 {
                            1
                        } else {
                            2
                        },
                        cx,
                        |s, i, _, cx| {
                            s.log().update(cx, |l, cx| {
                                let anchor = l.hex_anchor(cx);
                                l.analysis_mut().hex_columns = [8, 16, 32][i];
                                l.position_hex(anchor, cx);
                            });
                        },
                    ))
                })
                .when(!term_on && log.mode == Mode::Hex && !self.zen, |d| {
                    d.child(
                        tool("inspect", I::Columns2, "展开或收起字节检查器")
                            .when(tier == 3, |b| b.label("检查器"))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.pane = None;
                                s.table_only = false;
                                s.tabs[s.active].inspector = Some(!inspect);
                                cx.notify()
                            })),
                    )
                })
                .when(!term_on && log.mode != Mode::Hex, |d| {
                    let session = self.log();
                    let wrap_on = self.tab().wrap;
                    let line_break = sim.line_break;
                    let owner = cx.weak_entity();
                    d.child(
                        tool("wrap", I::TextWrap, "折行显示与换行符")
                            .when(wrap_on, |b| b.text_color(p.blue))
                            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                                #[derive(Clone, Copy)]
                                enum Act {
                                    Wrap(bool),
                                    Break(serial_core::LineBreak),
                                }
                                let rows: [(&'static str, bool, Act); 6] = [
                                    ("自动折行（按窗口宽度）", wrap_on, Act::Wrap(true)),
                                    ("不折行（单行横向移动）", !wrap_on, Act::Wrap(false)),
                                    (
                                        "换行符：自动（\\r\\n、\\n、\\r）",
                                        line_break == serial_core::LineBreak::Auto,
                                        Act::Break(serial_core::LineBreak::Auto),
                                    ),
                                    (
                                        "换行符：\\r\\n（CRLF）",
                                        line_break == serial_core::LineBreak::CrLf,
                                        Act::Break(serial_core::LineBreak::CrLf),
                                    ),
                                    (
                                        "换行符：\\n（LF）",
                                        line_break == serial_core::LineBreak::Lf,
                                        Act::Break(serial_core::LineBreak::Lf),
                                    ),
                                    (
                                        "换行符：\\r（CR）",
                                        line_break == serial_core::LineBreak::Cr,
                                        Act::Break(serial_core::LineBreak::Cr),
                                    ),
                                ];
                                for (i, (label, checked, act)) in rows.into_iter().enumerate() {
                                    if i == 2 {
                                        menu = menu.separator();
                                    }
                                    let owner = owner.clone();
                                    let session = session.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label)
                                            .checked(checked)
                                            .on_click(move |_, w, cx| {
                                                let _ = owner.update(cx, |s, cx| {
                                                    if s.exiting
                                                        || s.offline.visible
                                                        || s.log() != session
                                                    {
                                                        return;
                                                    }
                                                    match act {
                                                        Act::Wrap(wrap) => {
                                                            s.tabs[s.active].wrap = wrap;
                                                            let target = if wrap {
                                                                Mode::Flow
                                                            } else {
                                                                Mode::B
                                                            };
                                                            if session.read(cx).mode != target {
                                                                s.set_mode(target, w, cx);
                                                            }
                                                        }
                                                        Act::Break(lb) => {
                                                            session.update(cx, |l, cx| {
                                                                l.set_line_break(lb, cx)
                                                            });
                                                        }
                                                    }
                                                });
                                            }),
                                    );
                                }
                                menu
                            }),
                    )
                })
                .when(!term_on && log.mode != Mode::Hex, |d| {
                    d.child(
                        mark(
                            tool("show-time", I::Clock, "显示时间戳"),
                            log.analysis().columns[0],
                            p,
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.log().update(cx, |l, cx| {
                                l.analysis_mut().columns[0] ^= true;
                                l.analysis().pan.set(0.);
                                cx.notify()
                            })
                        })),
                    )
                })
                .when(!term_on && log.mode != Mode::Hex && tier > 0, |d| {
                    let on = sim.ansi_active();
                    let blocked = Self::ansi_unavailable(log);
                    let tip = blocked.unwrap_or(if on {
                        "关闭 ANSI 颜色，显示原始控制码"
                    } else {
                        "开启 ANSI 颜色，隐藏颜色控制码"
                    });
                    // Reserve the selected style's footprint so Trice stays in place.
                    let button = btn("log-ansi", "ANSI")
                        .font_weight(FontWeight::SEMIBOLD)
                        .border_1()
                        .border_color(rgba(0));
                    d.child(
                        mark(button, on, p)
                            .icon(icon(if on { I::CircleCheck } else { I::Palette }))
                            .accessibility_label(tip)
                            .tooltip(tip)
                            .disabled(blocked.is_some())
                            .on_click(cx.listener(|s, _, _, cx| s.toggle_ansi(cx))),
                    )
                })
            })
            .child(sep(p))
            .child(self.trice_badge(p, cx))
            .child(spacer())
            .when(!sim.live() && sim.paused_bytes > 0 && !compact, |d| {
                let label = if added > 0 {
                    format!("+{} 行", count(added))
                } else {
                    format!("+{} B", count(sim.paused_bytes))
                };
                d.child(
                    btn("tail-new", label)
                        .tooltip("查看新增日志并恢复跟随 · End")
                        .on_click(
                            cx.listener(|s, _, _, cx| s.log().update(cx, |l, cx| l.resume(cx))),
                        ),
                )
            })
            .child(
                Button::new("search").small().ghost().when(tier > 0, |b| motion::button(b.label(settings::tr("查找"))))
                    .tooltip("查找 · Ctrl+F")
                    .icon(icon(I::Search))
                    .on_click(cx.listener(|s, _, w, cx| s.find(w, cx))),
            )
            .child(
                Button::new("pause").small().ghost().when(tier > 0, motion::button)
                    .when(tier > 0, |b| b.label(if sim.follow { settings::tr("暂停显示") } else { "恢复跟随" }))
                    .tooltip(if sim.follow {
                        "暂停显示，后台继续接收"
                    } else {
                        "恢复跟随 · 日志聚焦时按 End"
                    })
                    .icon(icon(if sim.follow { I::Pause } else { I::Play }))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.log().update(cx, |l, cx| {
                            if l.sim().follow {
                                l.pause_manual()
                            } else {
                                l.resume(cx)
                            }
                            cx.notify()
                        })
                    })),
            )
            .when(tier > 0, |d| d.child(sep(p)))
            .child(self.record_control(p,tier,cx))
            .child(self.open_trace_button(cx))
            .child(
                tool(
                    "save",
                    I::Download,
                    "导出与自动保存 · Ctrl+S 快速保存原始字节",
                )
                .on_click(cx.listener(|s, _, _, cx| {
                    s.zen = false;
                    s.pane(Pane::Export, cx)
                })),
            )
            .when(tier > 0, |d| d.child(sep(p)))
            .child(self.more_menu(tier, cx))
    }

    fn log_band(p: Palette) -> Div {
        band(p, BAR_HEIGHT).gap(unit(4.)).px(unit(12.))
    }
    fn log_controls(tier: usize) -> Div {
        // Reserve the same space before Clear in all live views.
        let scale = settings::with_current(|a| a.scale());
        row().flex_shrink_0().gap_1()
            .min_w(px(if tier == 3 { 228. * scale } else { 190. * scale }))
    }
    fn record_control(&self, p: Palette, tier: usize, cx: &Context<Self>) -> Div {
        let tab = self.tab();
        let live = &tab.trice;
        let rec = tab.log.read(cx).sim().recorder.as_ref();
        // Switching views must never change the target of a running Stop button.
        let trace = live.recording() || (rec.is_none() && self.decoded_text(cx));
        let running = live.recording() || rec.is_some();
        let stopping = rec.is_some_and(|r| r.stopping());
        let elapsed = if trace { live.elapsed() } else {
            rec.map_or(0, |r| r.elapsed())
        };
        let blocked = trace && !running && (live.protected_bytes()>0 || live.confirm || self.offline.busy);
        let optics = prism::effective(settings::optics());
        let island_active = running && theme::prism_enabled() && optics.mode != 0 && optics.task_island
            && self.regions.island.as_ref().and_then(|v|v.upgrade()).is_some_and(|v|v.read(cx).shows_recording());
        let clock = format!("{:02}:{:02}:{:02}", elapsed / 3600, elapsed / 60 % 60, elapsed % 60);
        let label = if stopping {
            "写入中".to_string()
        } else if running {
            if island_active {
                "■ 停止录制".to_string()
            } else {
                format!("■ {clock}")
            }
        } else {
            "○ 录制".to_string()
        };
        row().flex_shrink_0()
            .child(btn("record-live", if tier == 0 {
                if running && !island_active && theme::prism_enabled() {format!("■ {}:{:02}",elapsed/60,elapsed%60)} else if running {"■".to_owned()} else {"○".to_owned()}
            } else {label})
            .when(tier > 0, |b|b.w(unit(104.)))
            .when(running, |b| b.text_color(p.bad))
            .disabled(stopping || blocked)
            .tooltip(if blocked {"请先处理上次 Trice 录制或等待保存完成".to_string()}
                else if running {format!("停止录制 · 已录制 {clock}")}
                else if trace {"录制 Trice RX 到内存，停止后请保存 XLOG".to_string()}
                else {"开始实时写入磁盘 · 右侧设置格式、目录和分卷".to_string()})
            .on_click(cx.listener(move |s,_,_,cx| {
                let tab=&mut s.tabs[s.active];
                let current=tab.log.read(cx).sim().recorder.as_ref();
                if tab.trice.recording() {
                    if running && trace { tab.trice.stop_recording(); }
                } else if let Some(r)=current {
                    if running && !trace && !r.stopping(){s.toggle_archive(cx);}
                } else if !running {
                    if trace {
                        if !tab.trice.confirm && !s.offline.busy {tab.trice.start_recording();}
                    } else {
                        s.toggle_archive(cx);
                        if s.log().read(cx).sim().recorder.is_none() { s.pane=Some(Pane::Export); }
                    }
                }
                s.clear_arm=None;
                s.sync_island(cx);
                cx.notify()
            })))
            .child(tool("record-settings",I::ChevronDown,"录制设置")
                .on_click(cx.listener(move |s,_,_,cx|{
                    s.zen=false;
                    s.pane=Some(if trace {Pane::Trice} else {Pane::Export});
                    cx.notify()
                })))
    }
    fn clear_button(&self, cx: &Context<Self>) -> Button {
        let decoded = self.decoded_text(cx);
        let empty = if decoded {
            self.tab().trice.bytes == 0
        } else {
            self.log().read(cx).sim().stored == 0
        };
        let protected = self.clear_recording_protected(cx);
        if self.clear_armed(cx) && !empty {
            widgets::action("confirm-clear-log")
                .small()
                .danger()
                .icon(icon(I::Eraser))
                .label("确认清空？")
                .accessibility_label("确认清空日志")
                .tooltip(if protected {
                    "3 秒内再次点击或按 Ctrl+L 确认清空（保留录制）"
                } else {
                    "3 秒内再次点击或按 Ctrl+L 确认清空当前内存日志（不可撤销）"
                })
                .on_click(cx.listener(|s, _, w, cx| s.quick_clear(w, cx)))
        } else {
            let tip = if protected {
                "清空显示日志 · 录制中需二次确认（保留录制文件）"
            } else {
                "清空内存日志（需二次确认，不可撤销） · 日志聚焦时 Ctrl+L"
            };
            widgets::action("clear-log")
                .icon(icon(I::Eraser))
                .label(settings::tr("清空日志"))
                .tooltip(tip)
                .disabled(empty)
                .on_click(cx.listener(|s, _, w, cx| s.quick_clear(w, cx)))
        }
    }
    fn codec_picker(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = self.tab();
        // Terminal keystrokes briefly occupy the write slot. Keep the picker
        // stable and recheck the slot below before applying a selection.
        let busy = t.automation.active() || t.timer.is_some() || t.opts.file.running
            || (!t.term.active && t.serial.pending.is_some());
        choices(self.log(), btn("session-codec", t.serial.codec())
            .disabled(busy)
            .tooltip("收发编码 · 不改变 HEX 和 Trice 原始数据，发送任务期间锁定"),
            ["UTF-8","ASCII","GBK"].map(String::from).to_vec(), t.serial.cfg.codec as usize, cx,
            |s, i, _, cx| {
                let t = &mut s.tabs[s.active];
                if t.automation.active() || t.timer.is_some() || t.opts.file.running
                    || t.serial.pending.is_some() || (t.term.active && !t.term.tx.is_empty())
                {
                    if t.term.active {
                        t.term.view.update(cx, |v, cx| {
                            v.set_status("正在发送，编码未切换，请稍后重试".into());
                            cx.notify();
                        });
                        s.regions.batch(cx);
                    } else {
                        t.log.update(cx, |l, cx| {
                            l.status = "正在发送，编码未切换，请稍后重试".into();
                            cx.notify();
                        });
                        s.regions.status(cx);
                    }
                    return;
                }
                t.serial.cfg.codec = i as u8;
                if let Some(cfg) = &mut t.serial.reconnect { cfg.codec = i as u8; }
                // Keyboard, IME and paste use the view's codec even before the next RX.
                t.term.view.update(cx, |v, cx| {
                    v.codec = i as u8;
                    if t.term.active {
                        v.set_status(format!("当前编码 · {}", t.serial.codec()));
                        cx.notify();
                    }
                });
                t.opts.display = None;
                t.log.update(cx, |l,cx| {
                    l.sim_mut().codec = i as u8;
                    let c = l.analysis().criteria.clone();
                    l.clear_results();
                    if l.filtered() { l.project(c,cx); }
                    cx.notify()
                });
                s.regions.batch(cx);
            })
    }
    fn ansi_unavailable(log: &Lab) -> Option<&'static str> {
        if log.sim().codec == 3 {
            Some("关闭混合 HEX 后可使用 ANSI 颜色")
        } else if log.sim().controls {
            Some("关闭显示控制符后可使用 ANSI 颜色")
        } else if log.analysis().applying {
            Some("筛选完成后可切换 ANSI 颜色")
        } else {
            None
        }
    }

    fn toggle_ansi(&mut self, cx: &mut Context<Self>) {
        if self.offline.visible || self.decoded_text(cx) {
            return;
        }
        self.log().update(cx, |l, cx| {
            if l.mode == Mode::Hex || Self::ansi_unavailable(l).is_some() {
                return;
            }
            l.sim_mut().ansi_enabled ^= true;
            if l.filtered() {
                // Rebuild the projection and any active search with the same byte map.
                l.project(l.analysis().criteria.clone(), cx);
                return;
            }
            if l.mode == Mode::Flow {
                let top = l.flow.logical_scroll_top();
                l.flow.reset(l.flow.item_count());
                if l.sim().live() {
                    l.flow.scroll_to_end();
                } else {
                    l.flow.scroll_to(top);
                }
            }
            if !l.query_text.is_empty() {
                l.lookup(false, true, cx);
            }
            cx.notify();
        });
    }

    fn more_menu(&self, tier: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        let session = self.log();
        let decoded = self.decoded_text(cx);
        let log = session.read(cx);
        let space = (log.analysis().width - log.sim().meta_width()
            - if log.pan_limit() > 0. {54.} else {0.}) / settings::with_current(|a| a.scale()).max(1.);
        let no_header = log.mode == Mode::Hex;
        let ansi_overflow = tier == 0 && !no_header && !decoded;
        let ansi_on = log.sim().ansi_active();
        let ansi_blocked = Self::ansi_unavailable(log);
        let active_pane = self.pane;
        let is_split = session.read(cx).analysis().split;
        let latency_on = session.read(cx).analysis().tx_latency;
        let monitor_page = session.read(cx).sim().monitor.page;
        let cache_open = session.read(cx).sim().watch.cache_open;
        let mon_sc = monitor_shortcut();
        btn("overflow", settings::tr("更多"))
            .tooltip("更多工具")
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                let session = session.clone();
                #[derive(Clone, Copy, PartialEq)]
                enum SessionTool {
                    Tools, Monitor, Watch, Storage, Filter, Highlight, Latency, Split, Ansi,
                }
                use SessionTool::*;
                let mut last_group = 0;
                for (action, label, shortcut) in [
                    (Tools, "收发设置与指令序列", None),
                    (Monitor, "通信监视器", mon_sc.as_deref()),
                    (Watch, "日志观察", None),
                    (Storage, "数据与存储", None),
                    (Filter, "过滤条件", Some("Ctrl+Shift+F")),
                    (Highlight, "高亮规则", None),
                    (Latency, "TX→RX 事务耗时", None),
                    (Split, "多视图联动", None),
                    (Ansi, ansi_blocked.unwrap_or("ANSI 颜色"), None),
                ] {
                    if (action == Ansi && !ansi_overflow)
                        || decoded && matches!(action, Filter | Highlight | Latency | Split)
                        || (no_header && action == Latency)
                        || (!no_header
                            && ((action == Filter && space >= 255.)
                                || (action == Highlight && space > 490.)
                                || (action == Latency && space > 560.)))
                    {
                        continue;
                    }
                    let group = match action {
                        Tools => 0,
                        Monitor | Watch | Storage => 1,
                        Filter | Highlight | Latency | Split | Ansi => 2,
                    };
                    if group != last_group {
                        menu = menu.separator();
                        last_group = group;
                    }
                    let checked = match action {
                        Tools => active_pane == Some(Pane::Tools),
                        Monitor => active_pane == Some(Pane::Stats) && monitor_page == 1,
                        Watch => active_pane == Some(Pane::Stats) && monitor_page == 2 && !cache_open,
                        Storage => active_pane == Some(Pane::Stats) && monitor_page == 2 && cache_open,
                        Latency => latency_on,
                        Split => is_split,
                        Ansi => ansi_on,
                        _ => false,
                    };
                    let owner = owner.clone();
                    let session = session.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .target(session.entity_id(), action as usize)
                            .disabled(action == Ansi && ansi_blocked.is_some())
                            .checked(checked)
                            .shortcut(shortcut.map(str::to_owned))
                            .on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            if s.offline.visible || s.log() != session {
                                return;
                            }
                            if !matches!(action, Ansi | Latency) {
                                s.zen = false;
                            }
                            match action {
                                Ansi => s.toggle_ansi(cx),
                                Latency => {
                                    session.update(cx, |l, cx| {
                                        let a = l.analysis_mut();
                                        a.tx_latency = !a.tx_latency;
                                        cx.notify();
                                    });
                                }
                                Filter | Highlight => {
                                    s.pane = Some(Pane::Filter);
                                    s.highlights = action == Highlight;
                                }
                                Monitor | Watch | Storage => {
                                    s.pane = Some(Pane::Stats);
                                    session.update(cx, |l, cx| {
                                        let sim = l.sim_mut();
                                        sim.monitor.page = if action == Monitor { 1 } else { 2 };
                                        sim.watch.cache_open = action == Storage;
                                        cx.notify()
                                    });
                                }
                                Tools => s.pane = Some(Pane::Tools),
                                Split => s.split(w, cx),
                            }
                            cx.notify()
                        });
                    }))
                }
                #[cfg(windows)]
                {
                    let owner = owner.clone();
                    menu = menu.separator().item(
                        PopupMenuItem::new("最小化到托盘（后台采集）").on_click(
                            move |_, w, cx| {
                                let _ = owner.update(cx, |s, cx| s.hide_to_tray(w, cx));
                            },
                        ),
                    );
                }
                menu
            })
    }

    fn side(&self, dest: Pane, p: Palette, width: f32, cx: &mut Context<Self>) -> Div {
        let title = match dest {
            Pane::Commands => "快捷指令",
            Pane::History => "发送历史",
            Pane::Filter => "过滤与高亮",
            Pane::Stats if self.tab().log.read(cx).sim().monitor.page == 0 => "速率历史分析",
            Pane::Stats => "通信监视器",
            Pane::Help => "快捷键",
            Pane::Ports => "串口设置",
            Pane::Tools => "收发设置",
            Pane::Export => "日志导出",
            Pane::Trice => "Trice 设置",
        };
        let side =
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .w(px(width))
                .h_full()
                .bg(p.panel)
                .border_l_1()
                .border_color(p.edge)
                .child(
                    band(p, BAR_HEIGHT).px(unit(12.))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(unit(14.))
                                .child(title),
                        )
                        .child(spacer())
                        .when(
                            dest == Pane::Commands
                                && self.editing.is_none()
                                && !self.file_busy
                                && self.storage_error.is_none()
                                && self.import_preview.is_none(),
                            |d| {
                                d.child(btn("new-command", settings::tr("新建")).icon(icon(I::Plus)).on_click(
                                    cx.listener(|s, _, w, cx| s.edit(None, 4, false, w, cx)),
                                ))
                            },
                        )
                        .child(
                            mark(
                                tool(
                                    "pin",
                                    if self.pinned { I::PinOff } else { I::Pin },
                                    "固定面板，防止 Esc 收起",
                                ),
                                self.pinned,
                                p,
                            )
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.pinned = !s.pinned;
                                cx.notify()
                            })),
                        )
                        .child(tool("dismiss", I::X, "收起面板").on_click(cx.listener(
                            |s, _, w, cx| {
                                s.pane = None;
                                s.restore_focus(w, cx);
                                cx.notify()
                            },
                        ))),
                );
        let mut list = div()
            .id(("side", dest as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2();
        let tab = self.tab();
        match dest {
            Pane::Tools => return side.child(self.settings_panel(p, cx)),
            Pane::Export => return side.child(self.export_panel(p, cx)),
            Pane::Trice => return side.child(self.trice_panel(p, cx)),
            Pane::Ports => unreachable!("legacy layout migrated at startup"),
            Pane::Filter => return side.child(self.rules_panel(p, cx)),
            Pane::Commands => return side.child(self.library_panel(p, cx)),
            Pane::History => {
                if tab.history.is_empty() {
                    list = list.child(
                        div()
                            .p_3()
                            .text_color(p.sub)
                            .child("发送成功后在这里查看历史"),
                    )
                }
                let query = tab.history_filter.read(cx).value().to_lowercase();
                let mut matched = false;
                let mut selection = None;
                for (i, (entry, time, n)) in tab.history.iter().enumerate() {
                    if !query.is_empty() && !entry.0.to_lowercase().contains(&query) {
                        continue;
                    }
                    matched = true;
                    let selected = tab.recall.as_ref() == Some(entry);
                    let item = entry.clone();
                    if selected {
                        selection = Some(entry.clone())
                    }
                    list = list.child(
                        mark(
                            widgets::action(("history", i))
                                .ghost()
                                .w_full()
                                .h(px(56.))
                                .tooltip("单击预览，双击填入草稿"),
                            selected,
                            p,
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    row()
                                        .gap_2()
                                        .text_color(p.sub)
                                        .text_size(px(12.))
                                        .child(mono(time.clone()))
                                        .child(if entry.1 { "HEX" } else { settings::tr("文本") })
                                        .child(ENDINGS[entry.2].0)
                                        .child(spacer())
                                        .child(format!("{n} B")),
                                )
                                .child(mono(entry.0.replace(['\n', '\r'], " ")).truncate()),
                        )
                        .on_click(cx.listener(
                            move |s, ev: &ClickEvent, w, cx| {
                                if ev.click_count() == 2 && s.tab().recall.as_ref() == Some(&item) {
                                    s.fill_from(item.clone(), true, w, cx);
                                    return;
                                }
                                s.tabs[s.active].feedback[Source::History as usize] = None;
                                s.tabs[s.active].recall = Some(item.clone());
                                cx.notify()
                            },
                        )),
                    );
                }
                if !matched && !tab.history.is_empty() {
                    list = list.child(div().p_3().text_color(p.sub).child("没有匹配的历史记录"))
                }
                let selected = selection;
                return side
                    .child(
                        div()
                            .p_2()
                            .child(widgets::input(&tab.history_filter).small().cleanable(true)),
                    )
                    .child(list)
                    .child(self.entry_actions(selected, p, cx));
            }
            Pane::Help => {
                for (label, i) in settings::ACTIONS.into_iter().zip(settings::current().keys) {
                    list = list.child(
                        row()
                            .p_2()
                            .child(label)
                            .child(spacer())
                            .child(widgets::keycaps(&settings::key_name(i),p)),
                    );
                }
                for (key, text) in [
                    ("Ctrl+C", "复制选中文本"),
                    ("Ctrl+Shift+C", "复制全部（含行号/时间/方向等元信息）"),
                    ("Ctrl+A", "日志聚焦时全选"),
                    ("Ctrl+F", settings::tr("查找")),
                    ("Ctrl+L", "日志聚焦时清空 · 保留录制"),
                    ("PageUp / PageDown", "日志聚焦时上下翻页"),
                    ("Home / End", "日志聚焦时回到顶部 / 恢复跟随"),
                    ("右键表头", "管理列 · 拖动列名排序"),
                    ("F3 / Shift+F3", "下一处 / 上一处"),
                    ("F2 / Shift+F2", "下一条 / 上一条书签"),
                    ("Ctrl+Shift+F", settings::tr("过滤")),
                    ("Ctrl+Shift+D", "设备管理"),
                    ("Ctrl+Shift+L", "管理列"),
                    ("Ctrl+K", "快捷指令"),
                    ("Ctrl+T", "新建串口会话"),
                    ("Ctrl+W", "关闭当前标签"),
                    ("Ctrl+Tab", "切换会话"),
                    ("Ctrl+Enter / Enter", "编辑器内发送（可在发送栏切换 Enter 发送）"),
                    ("Enter / Shift+Enter", "草稿换行"),
                    ("Ctrl+B", "展开或收起串口设置"),
                    ("Ctrl+Shift+↑/↓", "日志聚焦时调整发送区"),
                    ("Ctrl+Shift+←/→", "日志聚焦时调整分栏"),
                    ("Shift+滚轮", "单行日志横向阅读"),
                    ("↑ / ↓ / Enter", "记录表选择与定位"),
                    ("A / B / Tab", "波形聚焦时切换双游标"),
                    ("← / → / Shift+←/→", "波形聚焦时逐点 / 10 步微调游标"),
                    ("Home / End", "波形聚焦时重置视口 / 恢复跟随"),
                    ("Enter", "波形定位原文 / 触发与衍生条快速提交"),
                    ("F11", "进入 / 退出专注"),
                    ("Esc", "清选区 / 恢复隐式暂停 / 逐层退出"),
                    ("Ctrl+,", "设置中心"),
                    ("Ctrl+/", "快捷键"),
                ] {
                    list = list.child(
                        row()
                            .p_2()
                            .child(text)
                            .child(spacer())
                            .child(widgets::keycaps(key,p)),
                    )
                }
                list = list.child(
                    div()
                        .p_2()
                        .text_color(p.sub)
                        .child("串口设置仅在手动确认后打开设备。"),
                )
            }
            Pane::Stats => {
                let sim = tab.log.read(cx).sim();
                list = list
                    .child(
                        row()
                            .p_3()
                            .gap_2()
                            .child(led(indicator(tab, p, cx)))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!(
                                        "{} {}",
                                        tab.target(),
                                        tab.opts.alias.read(cx).value()
                                    )),
                            )
                            .child(
                                div()
                                    .text_color(if sim.connected { p.good } else { p.sub })
                                    .child(if sim.connected {
                                        settings::tr("已连接")
                                    } else {
                                        settings::tr("已断开")
                                    }),
                            ),
                    )
                    .child(self.monitor_panel(p, cx));
                if sim.monitor.page==2 && tab.watch_form.numeric.is_some(){
                    return side.child(list).child(self.number_actions(p,cx))
                }
                if sim.monitor.page != 1 { return side.child(list); }
                if sim.monitor.diagnostics {
                    for item in self.diagnostic_lines(cx) {
                        list = list.child(div().p_2().child(item))
                    }
                }
                return side.child(list).child(
                    band(p, 42.)
                        .child(
                            btn(
                                "diagnostic-details",
                                if sim.monitor.diagnostics {
                                    settings::tr("收起诊断")
                                } else {
                                    "诊断信息"
                                },
                            )
                            .icon(icon(if sim.monitor.diagnostics {
                                I::ChevronDown
                            } else {
                                I::ChevronRight
                            }))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.log().update(cx, |l, cx| {
                                    let m = &mut l.sim_mut().monitor;
                                    m.diagnostics = !m.diagnostics;
                                    cx.notify()
                                })
                            })),
                        )
                        .child(spacer())
                        .child(
                            btn(
                                "copy-diagnostics",
                                if self.note == "诊断已复制" {
                                    "已复制"
                                } else {
                                    "复制诊断"
                                },
                            )
                            .tooltip("不含设备名、路径和报文")
                            .on_click(cx.listener(|s, _, _, cx| {
                                let text = s.diagnostic_lines(cx).join("\r\n");
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                s.note = "诊断已复制".into();
                                cx.notify();
                            })),
                        ),
                );
            }
        }
        side.child(list).child(
            band(p, 42.)
                .text_color(p.sub)
                .child(if matches!(dest, Pane::Stats | Pane::Help) {
                    if tab.serial.kind == Kind::Physical {
                        "真实串口 · UTC 时间"
                    } else {
                        "离线数据"
                    }
                } else {
                    "单击填入，不自动发送"
                })
                .child(spacer())
                .child(self.note.clone()),
        )
    }
    fn entry_actions(&self, selected: Option<Entry>, p: Palette, cx: &Context<Self>) -> Div {
        let (source, name) = if self.pane == Some(Pane::History) {
            (Source::History, "历史")
        } else {
            (Source::Command, "指令")
        };
        let target = self.tab().target();
        let session = self.log();
        let enabled = selected.is_some();
        let load = selected.clone();
        let mut footer = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .border_t_1()
            .border_color(p.edge);
        if let Some((text, hex, end)) = &selected
            && let Ok(data) = self.tab().encode(text, *hex, *end)
        {
            let bytes = hexstr(&data);
            footer = footer
                .child(
                    row()
                        .px_3()
                        .pt_1()
                        .gap_2()
                        .child(format!(
                            "{} · {} · {} B",
                            if *hex {
                                "HEX"
                            } else {
                                self.tab().serial.codec()
                            },
                            ENDINGS[*end].0,
                            data.len()
                        ))
                        .child(
                            mono(text.replace(['\r', '\n'], " "))
                                .min_w_0()
                                .flex_1()
                                .truncate(),
                        ),
                )
                .child(
                    div()
                        .id("preview-bytes")
                        .mx_3()
                        .overflow_x_scroll()
                        .child(mono(bytes).whitespace_nowrap().text_color(p.blue)),
                );
        }
        if let Some((_, result, sent)) = &self.tab().feedback[source as usize]
            && (result.is_err() || *sent == selected)
        {
            footer = footer.child(
                div()
                    .px_3()
                    .text_color(if result.is_ok() { p.good } else { p.bad })
                    .child(match result {
                        Ok(n) => format!("{name}已写入 {n} B → {target}"),
                        Err(err) => format!("{name} · {err}"),
                    }),
            );
        }
        footer.child(
            band(p, 44.)
                .child(
                    btn("load-entry", "填入草稿")
                        .disabled(!enabled || self.tab().pending.is_some())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(e) = &load {
                                s.fill_from(e.clone(), matches!(source, Source::History), w, cx)
                            }
                        })),
                )
                .child(spacer())
                .child(
                    widgets::action("send-entry")
                        .small()
                        .label(format!("单次发送至 {target}"))
                        .disabled(
                            !enabled
                                || !self.tab().ready(cx)
                                || selected
                                    .as_ref()
                                    .is_some_and(|(x, h, e)| self.tab().encode(x, *h, *e).is_err())
                                || self.tab().pending.is_some(),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.log() == session
                                && s.tab().pending.is_none()
                                && let Some(e) = &selected
                            {
                                s.tabs[s.active].submit(e.clone(), source, cx)
                            }
                        })),
                ),
        )
    }
    fn choose(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        match self.library[i].resolved(self.tab()) {
            Ok(e) => self.fill(e, w, cx),
            Err(err) => {
                self.offline.report(format!("填入指令失败 · {err}"), false);
                cx.notify()
            }
        }
    }
    fn prism_task(&self, cx: &App) -> prism::Task { Self::tab_task(self.tab(), cx) }
    fn tab_task(tab: &Tab, cx: &App) -> prism::Task {
        let file = &tab.opts.file;
        let export = &tab.opts.export;
        let trice = &tab.trice;
        // A replay stays marked after processing. Only a published replacement is a success.
        let replay = trice.enabled && trice.replay && !trice.failed && !trice.lost
            && !trice.changed && !trice.needs_choice && !trice.frozen;
        let sim = tab.log.read(cx).sim();
        let recording = trice.recording() || sim.recorder.is_some();
        // Match only this archive result. An older alert can remain until acknowledged.
        let archive_failed = !trice.enabled && sim.monitor.failure.as_ref()
            .is_some_and(|(_, message)| message == &export.note);
        let periodic = tab.timer.is_some();
        prism::Task([
            (file.send_epoch, file.running && !file.stopping, file.sent_all),
            (export.epoch, export.busy, export.saved),
            (trice.generation, replay && trice.processed < trice.replay_bytes,
                replay && trice.processed >= trice.replay_bytes && !trice.replacing()),
            (1, recording, false),
            (1, periodic, false),
        ],[file.stopping || file.note.starts_with("已停止") || file.note.starts_with("末包已写入"),
            export.note.starts_with("已取消"), !trice.failed && !trice.lost, !archive_failed, true])
    }

    fn composer(&self, p: Palette, width: f32, extra: f32, scene: Option<&prism::Scene>, w:&mut Window, cx: &mut Context<Self>) -> Div {
        let tab = self.tab();
        let favorites = self.favorites;
        let mut quick = band(p, if width < 1100. { 30. } else { 34. })
            .bg(prism::panel(p.chrome, 0.72))
            .gap_1()
            .border_b_0()
            .child(
                btn("quick", settings::tr("常用"))
                    .icon(icon(if favorites {
                        I::ChevronDown
                    } else {
                        I::ChevronRight
                    }))
                    .tooltip("展开或收起常用指令")
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.quick_manual = true;
                        s.favorites = false;
                        cx.notify()
                    })),
            )
            .child(sep(p));
        let input = tab.draft.read(cx).value();
        let payload = tab.payload(cx);
        let locked = tab.pending.is_some() || tab.draft.read(cx).is_composing();
        let invalid_draft = payload.is_err();
        let mut remaining = if favorites {
            (((width - 548.) / 114.) as usize).min(7)
        } else {
            0
        };
        let mut hidden = vec![];
        for slot in 1..=7 {
            let Some((i, c)) = self
                .library
                .iter()
                .enumerate()
                .find(|(_, v)| v.slot == slot)
            else {
                continue;
            };
            if remaining == 0 {
                hidden.push(c.clone());
                continue;
            }
            remaining -= 1;
            let selected = input.as_ref() == c.data && tab.hex == c.hex && tab.ending == c.end;
            let name = c.name.clone();
            let cmd = format!("{} · 点击填入草稿", c.name);
            quick = quick.child(
                widgets::action(("quick", i))
                    .ghost()
                    .small()
                    .w(px(108.))
                    .tooltip(cmd)
                    .child(
                        row()
                            .gap_2()
                            .child(
                                mono(format!("{:02}", slot))
                                    .text_size(px(CAPTION_SIZE))
                                    .text_color(if selected { p.selected_ink } else { p.sub }),
                            )
                            .child(div().min_w_0().truncate().child(name)),
                    )
                    .selected(selected)
                    .when(selected, |b| {
                        b.text_color(p.selected_ink).active(|s| s.bg(p.pressed))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.choose(i, w, cx))),
            );
        }
        if !hidden.is_empty() {
            let names = hidden
                .iter()
                .map(|c| format!("{:02}  {}", c.slot, c.name))
                .collect();
            quick = quick.child(choices(
                self.log(),
                btn("overflow-quick", format!("+{}", hidden.len()))
                    .tooltip("更多常用指令 · 填入草稿"),
                names,
                usize::MAX,
                cx,
                move |s, i, w, cx| {
                    if s.library.contains(&hidden[i]) {
                        match hidden[i].resolved(s.tab()) {
                            Ok(e) => s.fill(e, w, cx),
                            Err(err) => {
                                s.offline.report(format!("填入指令失败 · {err}"), false);
                                cx.notify()
                            }
                        }
                    }
                },
            ));
        }
        let can_save = !input.is_empty() && !invalid_draft && !locked && !self.file_busy
            && self.editing.is_none() && self.import_preview.is_none() && self.storage_error.is_none();
        quick = quick
            .child(
                live_motion::press(
                    "press-save",
                    tool("save-draft", I::Bookmark, "将当前草稿存为快捷指令")
                        .label(settings::tr("存为指令"))
                        .disabled(!can_save)
                        .on_click(cx.listener(|s, _, w, cx| s.edit(None, 4, true, w, cx))),
                    can_save, w, cx,
                ),
            )
            .when(
                self.library.iter().filter(|c| c.slot > 0).count() < 7,
                |d| {
                    d.child(
                        live_motion::press(
                            "press-add",
                            btn(
                                "pin-new",
                                    if width < 650. { "添加" } else { settings::tr("添加常用指令") },
                            )
                            .icon(icon(I::Plus))
                            .tooltip("新建空白常用指令，自动选择空位")
                            .on_click(cx.listener(|s, _, w, cx| {
                                if s.editing.is_some() {
                                    s.pane = Some(Pane::Commands);
                                    cx.notify();
                                    return;
                                }
                                let slot = (1..=7)
                                    .find(|slot| !s.library.iter().any(|c| c.slot == *slot))
                                    .unwrap_or(0);
                                s.edit(None, 4, false, w, cx);
                                if let Some(edit) = &mut s.editing {
                                    edit.slot = slot;
                                }
                            })),
                            true, w, cx,
                        ),
                    )
                },
            )
            .child(spacer())
            .child(
                live_motion::press(
                    "press-history",
                    mark(
                        tool("sent", I::Clock, settings::tr("发送历史")).when(width >= 650., |b| b.label(settings::tr("发送历史"))),
                        self.pane == Some(Pane::History),
                        p,
                    )
                    .on_click(cx.listener(|s, _, _, cx| s.pane(Pane::History, cx))),
                    true, w, cx,
                ),
            )
            .child(sep(p))
            .child(
                live_motion::press(
                    "press-commands",
                    btn(
                        "all",
                        if self.pane == Some(Pane::Commands) {
                            "收起指令"
                        } else {
                            settings::tr("指令库")
                        },
                    )
                    .tooltip("指令库 · Ctrl+K")
                    .icon(icon(I::PanelRight))
                    .on_click(cx.listener(|s, _, _, cx| s.pane(Pane::Commands, cx))),
                    true, w, cx,
                ),
            );
        let mut formats = motion::track(row().p(px(2.)).rounded_md().bg(p.bg),
            "send-format-mark", usize::from(tab.hex), motion::Mark::Segment, p);
        for (hex, name) in [(false, settings::tr("文本")), (true, "HEX")] {
            formats = formats.child(
                live_motion::press(
                    if hex { "press-hex" } else { "press-text" },
                    segment(btn(("format", hex as usize), name), tab.hex == hex, p)
                        .disabled(tab.pending.is_some())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let tab = &mut s.tabs[s.active];
                            if tab.hex != hex && tab.pending.is_none() {
                                tab.format(hex);
                                cx.notify()
                            }
                        })),
                    tab.pending.is_none(), w, cx,
                ),
            )
        }
        let expanded_mode = extra > 0.;
        let show_preview = expanded_mode && payload.is_ok();
        let byte_count = payload.as_ref().map_or_else(
            |_| {
                if input.is_empty() {
                    "0 B".to_string()
                } else {
                    "格式待修正".to_string()
                }
            },
            |v| format!("{} B", v.len()),
        );
        let line_count = input.split('\n').count();
        let mut data = div()
            .id("send-bytes")
            .w(px(if width > 800. { 330. } else { 232. }))
            .h_full()
            .overflow_y_scroll()
            .bg(p.panel)
            .p_2()
            .border_l_1()
            .border_color(p.edge);
        if extra > 0.
            && let Ok(bytes) = &payload
        {
            data = data.child(
                row()
                    .child("发送预览")
                    .child(spacer())
                    .child(mono(format!("{} B", bytes.len())).text_color(p.ink)),
            );
            let mut at = 0;
            let max = if width > 800. { 12 } else { 7 };
            for b in bytes
                .split_inclusive(|&x| x == 10)
                .flat_map(|b| b.chunks(max))
                .take(128)
            {
                data = data.child(
                    row()
                        .gap_2()
                        .child(mono(format!("{at:04X}")).text_color(p.sub))
                        .child(mono(hexstr(b)))
                        .text_size(px(12.)),
                );
                at += b.len()
            }
            if at < bytes.len() {
                data = data.child("… 仅预览前 128 行")
            }
        }
        let valid = tab.send_available(cx) && !locked && !invalid_draft;
        let mut preview = row()
            .gap_2()
            .text_size(px(12.))
            .text_color(p.sub)
            .pl_3()
            .h_6()
            .overflow_hidden();
        if let Some(entry) = &tab.pending {
            let (current, end) = if tab.hex == entry.1 {
                (&tab.draft, tab.ending)
            } else {
                (&tab.alternate, tab.other_end)
            };
            let before = if current.read(cx).value().is_empty() {
                "空草稿".to_owned()
            } else {
                tab.encode(&current.read(cx).value(), entry.1, end)
                    .map_or_else(|_| "格式无效".to_string(), |v| format!("{} B", v.len()))
            };
            let after = tab
                .encode(&entry.0, entry.1, entry.2)
                .map_or(0, |v| v.len());
            preview = preview
                .bg(p.row_selected)
                .rounded_md()
                .child(div().min_w_0().flex_1().truncate().child(format!(
                    "{} {before} → {after} B · {}",
                    if entry.1 { "HEX" } else { settings::tr("文本") },
                    entry.0.replace(['\r', '\n'], " ")
                )))
                .child(
                    widgets::action("replace")
                        .small()
                        .label(if tab.history_fill && tab.opts.check != 0 {
                            "关闭校验并填入"
                        } else {
                            "替换草稿"
                        })
                        .disabled(tab.history_fill && tab.opts.check != 0 && tab.timer.is_some())
                        .tooltip(if tab.history_fill && tab.opts.check != 0 {
                            "历史按原发送内容填入，自动校验开启时请先停止定时"
                        } else {
                            "替换当前草稿，不发送"
                        })
                        .on_click(cx.listener(|s, _, w, cx| {
                            if let Some(entry) = s.tabs[s.active].pending.take() {
                                let tab = &mut s.tabs[s.active];
                                if tab.history_fill {
                                    tab.opts.check = 0;
                                }
                                tab.format(entry.1);
                                let old =
                                    (tab.draft.read(cx).value().to_string(), tab.hex, tab.ending);
                                let expected = entry.0.clone();
                                s.apply(entry, w, cx);
                                s.tabs[s.active].cleared = Some((old, expected));
                            }
                        })),
                )
                .when(
                    entry.1 == tab.hex && !(tab.history_fill && tab.opts.check != 0),
                    |d| {
                        d.child(
                            widgets::action("append")
                                .small()
                                .label("追加")
                                .tooltip(if entry.1 {
                                    "用空格分隔 HEX 字节，保留当前结束符"
                                } else {
                                    "换行追加，保留当前结束符"
                                })
                                .on_click(cx.listener(|s, _, w, cx| {
                                    if let Some((value, hex, _)) = s.tabs[s.active].pending.take() {
                                        let tab = s.tab();
                                        let input = format!(
                                            "{}{}{}",
                                            tab.draft.read(cx).value(),
                                            if hex { " " } else { "\n" },
                                            value
                                        );
                                        s.apply((input, hex, tab.ending), w, cx)
                                    }
                                })),
                        )
                    },
                )
                .child(btn("cancel", "取消").on_click(cx.listener(|s, _, _, cx| {
                    s.tabs[s.active].pending = None;
                    cx.notify()
                })));
        } else if tab.can_restore(cx) {
            preview = preview
                .child(if tab.draft.read(cx).value().is_empty() {
                    "草稿已清空".to_string()
                } else {
                    format!("已替换 · {} B", payload.as_ref().map_or(0, Vec::len))
                })
                .child(btn("restore", "撤销").on_click(cx.listener(|s, _, w, cx| {
                    if s.tab().can_restore(cx)
                        && let Some((entry, _)) = s.tabs[s.active].cleared.take()
                    {
                        s.apply(entry, w, cx)
                    }
                })));
        } else if tab.draft.read(cx).value().is_empty() {
            if !expanded_mode {
                preview = preview.child("0 B")
            }
        } else if let Ok(data) = &payload
            && !expanded_mode
        {
            let bytes = &data[..data.len() - ENDINGS[tab.ending].1.len()];
            let hex = |b: &[u8]| {
                b.iter()
                    .map(|x| format!("{x:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let limit = if width < 1100. && !favorites {
                2
            } else if width < 1100. {
                5
            } else if width < 1250. {
                9
            } else {
                14
            };
            preview = preview
                .child(mono(if tab.hex {
                    format!("{} B", data.len())
                } else {
                    let lines = tab.draft.read(cx).value().split('\n').count();
                    format!("{lines} 行 · {} B", data.len())
                }))
                .when(width >= 900. || favorites, |d| {
                    d.child(sep(p))
                        .child(mono(hex(&bytes[..bytes.len().min(limit)])))
                        .when(bytes.len() > limit, |d| d.child("…"))
                })
                .child(mono(hex(ENDINGS[tab.ending].1)).text_color(p.blue))
                .when(tab.ending != 3 && width > 990., |d| d.child("含结束符"));
        } else if let Err(err) = payload {
            let value = tab.draft.read(cx).value();
            let offset = tab
                .hex
                .then(|| {
                    value
                        .char_indices()
                        .find(|(_, c)| !c.is_ascii_hexdigit() && !c.is_ascii_whitespace())
                        .or_else(|| {
                            value
                                .char_indices()
                                .rev()
                                .find(|(_, c)| c.is_ascii_hexdigit())
                        })
                })
                .flatten()
                .filter(|_| value.len() <= serial_core::WIDE);
            if let Some((i, c)) = offset {
                preview = preview.child(
                    btn("locate-error", err)
                        .text_color(p.bad)
                        .tooltip("点击定位到出错字符")
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.tab().draft.update(cx, |e, cx| {
                                e.focus(w, cx);
                                e.set_selected_range(i..i + c.len_utf8(), cx)
                            })
                        })),
                )
            } else {
                preview = preview.child(div().text_color(p.bad).child(err))
            }
        }
        let tier = self.fit_level(1, width, [730., 1020., 1230.],cx);
        let density = [690., 850., 1100., 1230.][tier];
        let tools = self.fit_band(1, tier, band(p, if tier < 2 { 36. } else { BAR_HEIGHT }).bg(prism::panel(p.panel, 0.75)).px(unit(12.)).gap(unit(4.)), cx)
            .when(tier < 2, |d| d.gap_0().px_1())
            .when(density >= 820., |d| {
                d.child(div().text_color(p.sub).child(if density < 1100. {
                    settings::tr("发送")
                } else {
                    settings::tr("发送格式")
                }))
            })
            .child(formats)
            .when(tab.opts.check != 0 && tab.pending.is_none(), |d| {
                d.child(
                    btn(
                        "check-active",
                        checksum::SHORT[tab.opts.check],
                    )
                    .text_color(p.blue)
                    .tooltip("自动追加校验 · 点击修改")
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.tabs[s.active].opts.section = 2;
                        s.pane = Some(Pane::Tools);
                        cx.notify()
                    })),
                )
            })
            .when(density >= 1100., |d| {
                d.child(div().text_color(p.sub).child(settings::tr("结束符")))
            })
            .child(parameter(
                self.log(),
                widgets::action("ending")
                    .small()
                    .disabled(tab.pending.is_some())
                    .label(ENDINGS[tab.ending].0)
                    .tooltip("不追加仅省略末尾结束符，文本内部换行统一为 LF；逐字节发送请用 HEX"),
                endings(),
                tab.ending,
                cx,
                |s, i, _, _| {
                    let t = &mut s.tabs[s.active];
                    if t.ending != i {
                        t.feedback[Source::Draft as usize] = None;
                        t.cleared = None;
                        t.ending = i;
                    }
                },
            ))
            .when(tab.pending.is_none(), |d| {
                d.when(tier >= 2, |d| d.child(sep(p)))
                    .when(tab.opts.check == 0, |d| {
                        d.child(
                            live_motion::press(
                                "press-check",
                                btn("open-check", settings::tr("校验"))
                                    .tooltip("数据校验与字节序")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.tabs[s.active].opts.section = 2;
                                        s.pane = Some(Pane::Tools);
                                        cx.notify()
                                    })),
                                true, w, cx,
                            ),
                        )
                    })
                    .child(
                        live_motion::press(
                            "press-file",
                            btn(
                                "open-file",
                                if density < 1000. {
                                    "文件"
                                } else {
                                    settings::tr("发送文件")
                                },
                            )
                            .tooltip("分包发送原始文件")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.tabs[s.active].opts.section = 1;
                                s.pane = Some(Pane::Tools);
                                cx.notify()
                            })),
                            true, w, cx,
                        ),
                    )
            })
            .when(tier >= 2, |d| d.child(sep(p)))
            .child(preview.flex_1().min_w_0())
            .when(tab.hex && !input.is_empty() && tab.pending.is_none(), |d| {
                d.child(
                    btn("format-hex", "整理")
                        .disabled(locked || invalid_draft)
                        .tooltip("将 HEX 草稿整理为大写两位空格分隔，例如 AA 55 01")
                        .on_click(cx.listener(|s, _, w, cx| {
                            let tab = &s.tabs[s.active];
                            let raw = tab.draft.read(cx).value().to_string();
                            if let Ok(formatted) = format_hex_draft(&raw)
                                && formatted != raw
                            {
                                let old = (raw, true, tab.ending);
                                let end = tab.ending;
                                s.apply((formatted.clone(), true, end), w, cx);
                                s.tabs[s.active].cleared = Some((old, formatted));
                            }
                        })),
                )
            })
            .when(!favorites && tab.pending.is_none(), |d| {
                d.child(
                    tool("restore-quick", I::ChevronUp, "展开常用指令").on_click(cx.listener(
                        |s, _, _, cx| {
                            s.quick_manual = true;
                            s.favorites = true;
                            cx.notify()
                        },
                    )),
                )
                .child(
                    live_motion::press(
                        "press-compact-history",
                        tool("history-compact", I::Clock, settings::tr("发送历史"))
                            .when(density >= 1230., |b| b.label(settings::tr("发送历史")))
                            .on_click(cx.listener(|s, _, _, cx| s.pane(Pane::History, cx))),
                        true, w, cx,
                    ),
                )
                .child(
                    live_motion::press(
                        "press-compact-library",
                        tool("library-compact", I::SquareTerminal, "指令库 · Ctrl+K")
                            .when(density >= 1230., |b| b.label(settings::tr("指令库")))
                            .on_click(cx.listener(|s, _, _, cx| s.pane(Pane::Commands, cx))),
                        true, w, cx,
                    ),
                )
            })
            .when(tab.automation.active(), |d| {
                d.child(btn("stop-rules", "停止自动化").text_color(p.bad)
                    .tooltip("停止后续自动发送，已提交的写入仍会完成")
                    .on_click(cx.listener(|s, _, _, cx| s.stop_rules(cx))))
            })
            .when(tab.relay.is_some(), |d| {
                d.child(btn("stop-relay","停止桥接").text_color(p.bad)
                    .on_click(cx.listener(|s,_,_,cx| s.stop_joint(cx))))
            })
            .when(tab.relay.is_none() && !tab.automation.active() && tab.timer.is_none() && tab.pending.is_none(), |d| {
                d.when(tier >= 2, |d| d.child(sep(p)))
                    .child(
                        live_motion::press(
                            "press-timer",
                            btn(
                                "timer",
                                tab.opts
                                    .count
                                    .map_or_else(|| "启动定时".to_owned(), |n| format!("定时 ×{n}")),
                            )
                            .icon(icon(I::Timer))
                            .tooltip(if tab.dirty_timer(cx) {
                                "先在收发设置中应用周期和次数"
                            } else {
                                "按已应用的间隔与次数发送当前草稿"
                            })
                            .disabled(!valid || tab.dirty_timer(cx) || !tab.term.tx.is_empty())
                            .on_click(cx.listener(|s, _, _, cx| {
                                let can_start = !s.zen;
                                let t = &mut s.tabs[s.active];
                                if t.timer.take().is_none()
                                    && can_start
                                    && t.pending.is_none()
                                    && !t.draft.read(cx).is_composing()
                                    && t.ready_for_task(cx)
                                    && let Ok(bytes) = t.payload(cx)
                                {
                                    let mut summary = hexstr(&bytes[..bytes.len().min(12)]);
                                    if bytes.len() > 12 {
                                        summary.push('…')
                                    }
                                    t.feedback[Source::Timer as usize] = None;
                                    t.timer = Some(RepeatTask {
                                        steps: vec![(
                                            (t.draft.read(cx).value().to_string(), t.hex, t.ending),
                                            t.period,
                                            bytes.len(),
                                        )],
                                        cursor: 0,
                                        left: t.opts.count,
                                        sent: 0,
                                        next: Instant::now() + Duration::from_millis(t.period),
                                        entry: (t.draft.read(cx).value().to_string(), t.hex, t.ending),
                                        summary,
                                        sequence: false,
                                    })
                                }
                                s.sync_island(cx);
                                cx.notify()
                            })),
                            valid && !tab.dirty_timer(cx), w, cx,
                        ),
                )
                .when(density >= 730., |d| {
                    d.child(parameter(
                        self.log(),
                        widgets::action("period")
                            .small()
                            .label(format!("{} ms", tab.period))
                            .disabled(tab.timer.is_some())
                            .tooltip("选择定时发送间隔"),
                        INTERVALS
                            .iter()
                            .map(|t| format!("{t} ms"))
                            .chain(["自定义周期与次数…".into()])
                            .collect(),
                        INTERVALS.iter().position(|n| *n == tab.period).unwrap_or(INTERVALS.len()),
                        cx,
                        |s, i, w, cx| {
                            if i == INTERVALS.len() {
                                s.pane = Some(Pane::Tools);
                                s.tabs[s.active].opts.section = 0;
                                return;
                            }
                            let t = &mut s.tabs[s.active];
                            if t.timer.is_none() {
                                t.period = INTERVALS[i];
                                t.opts
                                    .period
                                    .update(cx, |v, cx| v.set_value(t.period.to_string(), w, cx));
                            }
                        },
                    ).repeatable(INTERVALS.len()))
                })
            })
            .child(
                live_motion::press(
                    "press-expand",
                    tool(
                        "expand-send",
                        if self.expanded > 0. {
                            I::ChevronDown
                        } else {
                            I::ChevronUp
                        },
                        "展开或折叠发送区",
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.expanded = if s.expanded > 0. { 0. } else { 129. };
                        cx.notify()
                    })),
                    true, w, cx,
                ),
            );
        let optics=prism::effective(settings::optics());
        let optical=theme::prism_enabled() && optics.mode!=0;
        let editor = || {
            let draft = tab.draft.clone();
            Textarea::new(&draft).context_menu(move |menu, _, cx| {
                let state = draft.read(cx);
                gpui_kit::component::input::default_context_menu(menu, state.context_menu_capabilities())
                    .separator()
                    .menu_with_disabled(
                        "清空草稿",
                        locked || state.is_composing() || state.value().is_empty(),
                        Box::new(ClearSendDraft),
                    )
            })
        };
        let task = self.prism_task(cx);
        let pane=|height:Pixels,w:&mut Window,cx:&mut Context<Self>|{
            div().relative().flex_1().min_w_0().h(height)
                .when(optical,|d|d.rounded(px(optics.radius()))
                .when(optics.material==0,|d|d.overflow_hidden())
                    .when(optics.material==0,|d|d.shadow(vec![
                        BoxShadow{inset:false,color:black().opacity(0.051),offset:point(px(0.),px(2.)),blur_radius:px(5.),spread_radius:px(0.)},
                        BoxShadow{inset:false,color:black().opacity(if p.dark {0.26}else{0.09}),offset:point(px(0.),px(10.)),blur_radius:px(32.),spread_radius:px(-8.)}
                    ]))
                    .child(prism::surface(prism::Zone::Editor,optics,theme::optical_preset(p.dark),tab.log.entity_id(),task,Some(&tab.draft),scene,w,cx)))
                .child({
                    let input = editor().appearance(!optical && !expanded_mode).h(height)
                        .when(optical,|e|e.px_3().py_2().font(settings::current().code_face())).into_any_element();
                    if optical && optics.caret && optics.moving() && settings::optics_motion() {
                        prism::caret::Caret { scene:scene.cloned(), child: input, editor: tab.draft.clone(), fast: optics.pace == 2 }.into_any_element()
                    } else { input }
                })
        };
        let expanded = row()
            .h(px(extra))
            .w_full()
            .bg(prism::panel(p.bg, 0.32))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px_1()
                    .py_1()
                    .font(log_font())
                    .text_size(px(log_size()))
                    .when(expanded_mode, |d| {
                        d.child(
                            pane(px((extra - 8.).max(1.)),w,cx),
                        )
                    }),
            )
            .when(show_preview, |d| d.child(data));
        let enter_send = settings::current().enter_send;
        let edit_height = if expanded_mode { 40. } else { DRAFT_HEIGHT };
        let submit = {
            let write_waiting = tab.serial.write_waiting();
            let connected = tab.log.read(cx).sim().connected;
            let periodic = tab.timer.is_some();
            let send_fg: Hsla = if valid {
                if p.dark { p.bg } else { rgb(0xffffff).into() }
            } else {
                p.sub
            };
            let send_icon = icon_motion::moving_icon(
                "send-submit-icon",
                "SendIcon",
                icon(I::Send),
                send_fg,
                cx,
            );
            let label = if write_waiting {
                "等待写入回执…"
            } else if periodic {
                "单次发送"
            } else {
                settings::tr("发送")
            };
            let button = Button::new("send")
                .primary()
                .when(valid, motion::button)
                .disabled(!valid)
                .h(unit(46.))
                .w_full()
                .flex_shrink_0()
                .child(
                    row()
                        .gap_1p5()
                        .items_center()
                        .justify_center()
                        .child(send_icon)
                        .child(label),
                )
                .tooltip(if !connected {
                    "未连接串口，请先连接"
                } else if tab.serial.stopping {
                    "正在断开串口…"
                } else if tab.opts.file.running {
                    "文件发送进行中，完成后可手动发送"
                } else if tab.relay.is_some() {
                    "桥接期间已锁定手动发送"
                } else if tab.automation.active() {
                    "请先停止自动化"
                } else if tab.serial.pending.is_some() {
                    "正在等待串口写入回执…"
                } else if tab.pending.is_some() {
                    "请先确认或取消待替换的草稿"
                } else if input.is_empty() {
                    "请输入要发送的内容"
                } else if !valid {
                    "发送内容格式有误，请检查上方红色提示"
                } else if enter_send {
                    "发送当前草稿 · Enter（Shift+Enter 换行）"
                } else {
                    "发送当前草稿 · Ctrl+Enter"
                })
                .on_click(cx.listener(|s, _, w, cx| s.send(w, cx)));
            let button = live_motion::press("press-submit", button, valid, w, cx);
            if periodic && motion::enabled(cx) {
                div()
                    .relative()
                    .w_full()
                    .flex_shrink_0()
                    .child(button)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(6.))
                            .border_2()
                            .border_color(p.tx)
                            .with_animation(
                                "periodic-send-pulse",
                                Animation::new(Duration::from_millis(1200)).repeat(),
                                |d, t| {
                                    let wave = 0.5 - 0.5 * (t * std::f32::consts::TAU).cos();
                                    d.opacity(0.18 + 0.52 * wave)
                                },
                            ),
                    )
                    .into_any_element()
            } else {
                button.into_any_element()
            }
        };
        let controls = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(unit(8.))
            .w(unit(if width >= 760. { 164. } else { 134. }))
            .child(submit)
            .child(live_motion::press(
                "press-clear",
                self.clear_button(cx).w_full().h(unit(46.)),
                if self.decoded_text(cx) { tab.trice.bytes != 0 } else { tab.log.read(cx).sim().stored != 0 },
                w, cx,
            ));
        let send = row()
            .w_full()
            .h(px(
                (if expanded_mode { 50. } else { DRAFT_HEIGHT + 14. }) * settings::with_current(|a| a.scale()).max(1.)
            ))
            .bg(prism::panel(p.chrome, 0.22))
            .when(expanded_mode, |d| {
                d.border_t_1().border_color(p.edge)
            })
            .child(
                div().flex_1().min_w_0().child(
                    row()
                        .gap(unit(12.))
                        .h(unit(edit_height))
                        .when(expanded_mode, |d| {
                            d.pl_1()
                                .text_size(px(CAPTION_SIZE))
                                .text_color(p.sub)
                                .child(mono(format!("{line_count} 行 · {byte_count}")))
                                .when(width >= 690., |d| {
                                    d.child(sep(p)).child(if enter_send {
                                        "Shift+Enter 换行"
                                    } else {
                                        "Enter 换行"
                                    })
                                })
                        })
                        .when(extra == 0., |d| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font(log_font())
                                    .text_size(px(log_size()))
                                    .child(pane(unit(edit_height),w,cx)),
                            )
                        }),
                ),
            );
        div()
            .flex_shrink_0()
            .relative()
            .on_action(cx.listener(|s, _: &ClearSendDraft, w, cx| {
                if !s.offline.visible && s.tab().draft.read(cx).focus_handle(cx).is_focused(w) {
                    s.tabs[s.active].clear_draft(w, cx);
                }
            }))
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if !settings::current().enter_send || s.zen || s.offline.visible {
                    return;
                }
                if e.keystroke.key != "enter" || e.keystroke.modifiers.control || e.keystroke.modifiers.alt || e.keystroke.modifiers.platform {
                    return;
                }
                let draft = s.tab().draft.clone();
                let editor = draft.read(cx);
                if !editor.focus_handle(cx).is_focused(w)
                    || editor.is_composing()
                    || s.tab().opts.confirm_close
                    || s.tab().trice.confirm
                    || s.tab().pending.is_some()
                {
                    return;
                }
                if e.keystroke.modifiers.shift {
                    draft.update(cx, |ed, cx| {
                        let mut text = ed.value().to_string();
                        let range = ed.selected_range();
                        let start = text.floor_char_boundary(range.start.min(text.len()));
                        let end = text.floor_char_boundary(range.end.min(text.len()));
                        text.replace_range(start..end, "\n");
                        let caret = start + 1;
                        ed.replace_all(text, w, cx);
                        ed.set_selected_range(caret..caret, cx);
                    });
                } else {
                    s.send(w, cx);
                }
                cx.stop_propagation();
                w.prevent_default();
            }))
            .when(favorites, |d| d.child(quick))
            .when_some(tab.timer.as_ref(), |d, task| {
                let entry = &task.entry;
                let changed =
                    entry.0 != input.as_ref() || entry.1 != tab.hex || entry.2 != tab.ending;

                d.child(
                    band(p, 32.)
                        .bg(p.row_selected)
                        .child(icon(I::Timer))
                        .child(div().text_color(p.ink).child(format!(
                            "{} · {} · 已发 {} 次 · {} ms 后 · 剩余 {} · {} B",
                            if task.sequence { "序列" } else { "定时" },
                            tab.target(),
                            count(task.sent),
                            task.next
                                .saturating_duration_since(Instant::now())
                                .as_millis(),
                            task.left.map_or("∞".into(), |n| n.to_string()),
                            task.steps[task.cursor].2
                        )))
                        .child(mono(task.summary.clone()).min_w_0().flex_1().truncate())
                        .when(changed && !task.sequence, |d| {
                            d.child(div().text_color(p.tx).child("草稿已改 · 仍发原内容"))
                        })
                        .child(
                            widgets::action("stop-task")
                                .small()
                                .icon(icon(I::Square))
                                .label(if task.sent > 0 {
                                    format!("停止定时 · #{}", count(task.sent))
                                } else {
                                    "停止定时".to_owned()
                                })
                                .text_color(p.bad)
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.tabs[s.active].timer = None;
                                    cx.notify()
                                })),
                        ),
                )
            })
            .when_some(
                tab.feedback[Source::Timer as usize].as_ref(),
                |d, (_, r, _)| {
                    d.when_some(r.as_ref().err(), |d, e| {
                        d.child(
                            band(p, 30.)
                                .text_color(p.bad)
                                .child(format!("定时已停止 · {e}")),
                        )
                    })
                },
            )
            .child(tools)
            .child(
                row().w_full().flex_shrink_0().bg(prism::panel(p.chrome, 0.57)).px(unit(12.)).gap(unit(8.))
                    .child(
                        div().flex().flex_col().flex_1().min_w_0()
                            .when(expanded_mode, |d| {
                                d.my(px(6.)).rounded(px(6.)).border_1()
                                    .border_color(p.edge).overflow_hidden().child(expanded)
                            })
                            .child(send),
                    )
                    .child(controls),
            )
            .child(
                div()
                    .absolute()
                    .top(px(-4.))
                    .left(px(width / 2. - 46.))
                    .w(px(92.))
                    .h(px(15.))
                    .rounded_md()
                    .hover(|d| d.bg(p.selected))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_row_resize()
                    .child(div().w(px(54.)).h(px(4.)).rounded_full().bg(p.stroke))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            s.drag = Some(Resize::Send(f32::from(e.position.y), extra));
                            cx.stop_propagation()
                        }),
                    ),
            )
    }
    fn resize_handle(
        &self,
        id: &'static str,
        p: Palette,
        cx: &Context<Self>,
        start: impl Fn(f32) -> Resize + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::Splitter)
            .absolute()
            .top_0()
            .h_full()
            .w(px(GRIP))
            .cursor_col_resize()
            .occlude()
            .aria_label(if id == "port-size" {
                "调整串口设置宽度"
            } else if id == "inspector-size" {
                "调整字节检查器宽度"
            } else if id == "side-size" {
                "调整侧栏宽度"
            } else {
                "调整记录表宽度"
            })
            .hover(|d| d.bg(p.blue.opacity(0.18)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        s.drag = None;
                        match id {
                            "port-size" => s.rail = default_rail(),
                            "side-size" => s.panel_width = 360.,
                            "inspector-size" => s.inspector_width = None,
                            _ => s.split_ratio = 0.62,
                        }
                        cx.notify()
                    } else {
                        s.drag = Some(start(f32::from(e.position.x)));
                    }
                    cx.stop_propagation()
                }),
            )
    }
    fn reset_counts_button(&self, cx: &Context<Self>) -> Button {
        let sim = self.tab().log.read(cx).sim();
        tool("reset-counts", I::RotateCcw, "清零收发统计与速率历史，保留日志和错误计数")
            .disabled(sim.rx == 0 && sim.tx == 0)
            .on_click(cx.listener(|s, _, _, cx| {
                s.log().update(cx, |l, cx| {
                    l.sim_mut().reset_counts();
                    l.status = "统计已清零".into();
                    cx.notify()
                });
                s.regions.status(cx);
            }))
    }
    fn footer(&self, p: Palette, width: f32, cx: &Context<Self>) -> Div {
        let s = self.tab().log.read(cx).sim();
        let seconds = s.connected_at.map_or(0, |start| start.elapsed().as_secs());
        let selected = self.tab().log.read(cx).selection.range().len();
        let selection = format!("选区跨度 {} B", count(selected));
        let status = &self.tab().log.read(cx).status;
        let receipt = self.tab().feedback[Source::Draft as usize].as_ref().map(|(_, r, _)| {
            match r {
                Ok(n) => format!("已写入 {n} B"),
                Err(err) => err.clone(),
            }
        });
        let rolled = format!("滚动缓存 · 已淘汰 {}", brief(s.evicted));
        let near_full = s.stored * 10 >= simulation::LIMIT * 9
            || s.row_count() * 10 >= simulation::ROWS * 9;
        // Priority: persistent errors / serial notice > save/file/receipt > pause/buffer warnings > disconnected > routine status.
        // Selection count is rendered in its own slot so it never masks errors, pause, or buffer warnings.
        let (message, persistent_error) = resolve_status_message(
            &self.tab().serial.notice,
            status.as_str(),
            self.tab().opts.file.recent_result(),
            &self.tab().opts.file.note,
            receipt.as_deref(),
            s.live(),
            s.evicted,
            &rolled,
            near_full,
            s.connected,
        );
        let status_full = message.to_owned();
        let status_is_alert = status_color(message, p) == p.bad || persistent_error;
        let compact_footer = width < 1120.;
        let show_rates = self.rail_width(width) == 0.;
        band(p, 26.)
            .text_size(px(12.))
            .border_t_1()
            .gap_2()
            .child(led(indicator(self.tab(), p, cx)))
            .child(mono(self.tab().target()))
            .when(self.tab().serial.kind != Kind::Physical, |d| {
                d.child(
                    div()
                        .px_1()
                        .rounded_sm()
                        .text_size(px(10.))
                        .bg(if self.tab().serial.kind == Kind::Demo {
                            p.tx.opacity(0.14)
                        } else {
                            p.blue.opacity(0.14)
                        })
                        .text_color(if self.tab().serial.kind == Kind::Demo {
                            p.tx
                        } else {
                            p.blue
                        })
                        .child(if self.tab().serial.kind == Kind::Demo {
                            "模拟"
                        } else if self.tab().serial.kind == Kind::Network {
                            "网络"
                        } else {
                            "虚拟"
                        }),
                )
            })
            .when(!compact_footer, |d| {
                d.child(div().text_color(p.sub).child(self.tab().serial.summary(cx)))
            })
            .child(sep(p))
            .when(show_rates, |mut d| {
                for (i, id, name, total, color) in [
                    (0, "rx-count", "↓ RX", s.rx, p.rx),
                    (1, "tx-count", "↑ TX", s.tx, p.tx),
                ] {
                    d = d.child(
                        btn(id, format!("{name} {}/s", brief(s.monitor.live_rates.rate[i])))
                            .font(log_font()).text_color(color).text_size(px(12.))
                            .w(px(126.))
                            .tooltip(format!("{name} · 累计 {} B · 查看速率历史", count(total)))
                            .on_click(cx.listener(|s, _, _, cx| s.open_rate_history(cx))),
                    );
                }
                d.child(self.reset_counts_button(cx)).child(sep(p))
            })
            .when(self.tab().serial.kind != ports::Kind::Demo, |d| {
                let serial = &self.tab().serial;
                let w = serial.water();
                let load = w.percent();
                let errors = serial.faults.iter().sum::<u64>();
                let color = if load >= 90 || serial.boundaries > 0 {
                    p.bad
                } else if load >= 70 {
                    p.tx
                } else {
                    p.sub
                };
                d.child(
                    btn("link-health", if show_rates || errors > 0 {
                        format!("错误 {errors} · 缓冲 {load}%")
                    } else {
                        format!("缓冲 {load}%")
                    })
                        .font(log_font())
                        .text_color(color)
                        .text_size(px(12.))
                        .tooltip(format!(
                            "接收 {} B / 1 MiB · 事件 {} / {} · 查看链路健康",
                            count(w.bytes),
                            w.events,
                            transport::EVENT_LIMIT
                        ))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.zen = false;
                            s.tabs[s.active].serial.show_health = true;
                            s.log().update(cx, |l, cx| {
                                l.sim_mut().monitor.page = 1;
                                cx.notify()
                            });
                            s.pane = Some(Pane::Stats);
                            cx.notify()
                        })),
                )
            })
            .when(s.monitor.unread || s.monitor.failure.is_some(), |d| {
                d.child(
                    btn(
                        "alerts",
                        if s.monitor.failure.is_some() && s.recorder.is_some() {
                            "记录缺口"
                        } else if s.monitor.failure.is_some() {
                            "记录已停止 · 查看原因"
                        } else {
                            "! 异常"
                        },
                    )
                    .text_color(p.bad)
                    .tooltip("查看未确认的通信异常")
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.zen = false;
                        s.open_events(cx);
                        cx.notify()
                    })),
                )
            })
            .when(s.watch.cache.is_some()||!self.cache_entries.is_empty()||!self.cache_notice.is_empty(),|d|{
                let label=if let Some(c)=&s.watch.cache{if !c.error.is_empty(){"缓存中断".into()}else{format!("{} {} K",c.last.status,c.last.synced/1024)}}else if !self.cache_notice.is_empty(){"缓存扫描异常".into()}else{format!("待检查 {}",self.cache_entries.len())};
                d.child(btn("cache-state",label).text_color(if s.watch.cache.as_ref().is_some_and(|c|!c.error.is_empty()||c.last.status.contains("失败")){p.bad}else{p.accent}).on_click(cx.listener(|s,_,_,cx|{
                    s.zen=false;s.pane=Some(Pane::Stats);s.log().update(cx,|l,cx|{let sim=l.sim_mut();sim.monitor.page=2;sim.watch.cache_open=true;cx.notify()});cx.notify()
                })))
            })
            .when_some(s.recorder.as_ref(), |d, rec| {
                d.child(
                    btn("archive-running", format!("{} · {} B", rec.state(), count(rec.written())))
                        .text_color(if rec.written() > 0 { p.good } else { p.sub })
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.zen = false;
                            s.pane = Some(Pane::Export);
                            cx.notify()
                        })),
                )
            })
            .child(spacer())
            .when(selected > 0, |d| {
                d.child(
                    mono(selection.clone())
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .text_color(p.accent),
                )
                .when(!status_full.is_empty(), |d| d.child(sep(p)))
            })
            .child({
                let tip_text = if status_full.is_empty() {
                    String::new()
                } else if status_is_alert {
                    format!("{status_full}\n点击打开通信监视器")
                } else {
                    status_full.clone()
                };
                div()
                    .id("session-status")
                    .role(Role::Status)
                    .aria_label(format!(
                        "{} {} {} {}",
                        self.tab().target(),
                        if s.connected {
                            settings::tr("已连接")
                        } else {
                            settings::tr("已断开")
                        },
                        if self.tab().timer.is_some() {
                            "正在定时发送"
                        } else {
                            ""
                        },
                        message
                    ))
                    .text_color(status_color(message, p))
                    .min_w_0()
                    .truncate()
                    .when(!tip_text.is_empty(), |d| {
                        d.tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip_text.clone())
                                .build(w, cx)
                        })
                        .when(status_is_alert, |d| d.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|s, _, _, cx| {
                                s.zen = false;
                                s.open_events(cx);
                                cx.notify();
                            }),
                        ))
                    })
                    .child(status_full)
            })
            .when(!message.is_empty(), |d| {
                let copy_text = message.to_owned();
                d.child(btn("copy-status", "复制").tooltip("复制完整状态")
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                        s.offline.report("已复制状态信息".into(), true);
                        cx.notify();
                    })))
            })
            .when_some(
                self.tab()
                    .log
                    .read(cx)
                    .saved_raw
                    .clone()
                    .filter(|_| message.starts_with("已保存 ")),
                |d, path| {
                    d.child(
                        btn("reveal-raw", "打开目录")
                            .tooltip(path.display().to_string())
                            .on_click(move |_, _, cx| cx.reveal_path(&path)),
                    )
                },
            )
            .when(self.zen && self.tab().timer.is_some(), |d| {
                d.child(
                    btn("stop-zen", format!("停止定时 · {}", self.tab().target()))
                        .text_color(p.bad)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.tabs[s.active].timer = None;
                            cx.notify()
                        })),
                )
            })
            .child(sep(p))
            .child(if self.decoded_text(cx) {
                let t = &self.tab().trice;
                if !t.enabled { "采集已停止" }
                else if t.frozen { "显示已暂停" }
                else if !t.follow { "查看历史" }
                else { settings::tr("正在跟随") }
            } else if s.connected && s.live() {
                settings::tr("正在跟随")
            } else {
                settings::tr("会话")
            })
            .child(mono(format!(
                "{:02}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            )))
    }
}
#[derive(Clone,Copy)]
struct PageLayout {
    main:f32,rail:f32,split:bool,hex:bool,only:bool,both:bool,
    left:f32,inspect:bool,inspector_width:f32,available:f32,
}
impl Console {
    fn terminal_bar_height(&self) -> f32 {
        let base = if self.prefs.borrow().terminal_quick_bar() {
            68.
        } else {
            36.
        };
        base * settings::with_current(|a| a.scale())
    }
    fn composer_height(&self,width:f32,extra:f32,cx:&Context<Self>)->f32 {
        let tab=self.tab();
        let scale=settings::with_current(|a| a.scale());
        let tier=self.fit_level(1,width,[730.,1020.,1230.],cx);
        let mut bands=if tier<2 {36.} else {BAR_HEIGHT};
        if self.favorites {
            bands+=if width<1100. {30.} else {34.};
        }
        if tab.timer.is_some(){bands+=32.;}
        if tab.feedback[Source::Timer as usize].as_ref().is_some_and(|(_,r,_)|r.is_err()){bands+=30.;}
        bands*scale+if extra>0. {extra+14.+50.*scale.max(1.)} else {(DRAFT_HEIGHT+14.)*scale.max(1.)}
    }
    fn live_page(&mut self,page:PageLayout,p:Palette,w:&mut Window,cx:&mut Context<Self>)->Div {
        let PageLayout{main,rail,split,hex,only,both,left,inspect,inspector_width,available}=page;
        let log=self.log();
        let area = if self.tab().term.active {
            self.terminal_page(p, cx)
        } else if self.decoded_text(cx) {
            self.trice_main(p,main,cx)
        } else {
        let mut column = div()
            .flex()
            .flex_col()
            .w(px(left))
            .flex_shrink_0()
            .min_w_0()
            .h_full();
        if split {
            column = column.child(self.tabs_bar(p, main, cx))
        }
        if let Some(interval) = log.read(cx).analysis().interval {
            let l = log.read(cx);
            let status = if l.analysis().applying { "筛选中…".to_owned() } else { format!("{} 行",count(l.displayed())) };
            column = column.child(band(p,32.).gap_1()
                .child(div().flex_1().min_w_0().truncate().text_color(p.sub)
                    .child(format!("区间  {} – {} UTC · {}", simulation::clock_text(interval.start),simulation::clock_text(interval.time),status)))
                .child(btn("leave-interval","退出区间").tooltip("保留原过滤条件和暂停状态")
                    .on_click(cx.listener(|s,_,_,cx| {
                        s.log().update(cx,|l,cx|l.leave_interval(cx));
                        cx.notify()
                    }))));
        }
        let search = motion::reveal("search-height", self.search, self.zen, 120, 100, w, cx);
        if self.search || search > 0. {
            column = column.child(div().relative().w_full().flex_shrink_0()
                .h(px((44. * settings::with_current(|a| a.scale()) * search).round()))
                .overflow_hidden()
                .child(self.search_bar(p, left, cx))
                .when(!self.search, |d| d.child(motion::shield())))
        }
        let header_height = 36. * settings::with_current(|a| a.scale());
        let mut viewport = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.region(
                Part::LogHeader,
                band_style(header_height),
                cx,
                move |s, _, cx| s.header(p, available, cx),
            ));
        let empty = if hex {
            log.read(cx).doc.byte_len() == 0
        } else {
            log.read(cx).displayed() == 0
        };
        // Keep actual records over a quiet surface, even for a bright local image.
        // No opacity, blur or refraction is applied to text, highlights or selection.
        if theme::prism_enabled() && settings::current().optics.mode != 0 {
            let reading = !empty || hex || log.read(cx).doc.byte_len() > 0;
            viewport = viewport.bg(if reading {
                let o = prism::effective(settings::optics());
                let mask = (o.log_mask as f32 / 100. + if hex { 0.06 } else { 0. }).min(1.);
                p.bg.opacity(match o.material {
                    2 => 1.,
                    1 => mask + (1. - mask) * 0.48,
                    _ => mask,
                })
            } else {
                p.bg.opacity(0.18)
            });
        }
        if empty {
            let l = log.read(cx);
            let filtered = !hex && l.filtered() && l.doc.lines() > 0;
            let (title, hint) = if filtered {
                ("没有符合条件的日志", "调整条件或重置过滤".to_string())
            } else if !l.sim().connected {
                (
                    if self.tab().serial.kind == Kind::Physical {
                        settings::tr("串口未连接")
                    } else {
                        if self.tab().serial.kind == Kind::Network && self.tab().serial.link.is_some() { "等待网络连接" } else { settings::tr("会话已断开") }
                    },
                    if self.tab().serial.kind == Kind::Physical {
                        if rail > 0. {
                            settings::tr("在左侧选择串口，确认参数后连接").into()
                        } else {
                            "选择设备并确认参数后连接 · 不自动打开串口".into()
                        }
                    } else {
                        if self.tab().serial.kind == Kind::Network { "在左侧查看网络状态".into() } else { "离线会话".into() }
                    },
                )
            } else if !l.sim().live() {
                ("已暂停显示", "恢复跟随以查看新数据".into())
            } else if self.zen {
                (settings::tr("暂无收发数据"), "按 F11 返回调试界面输入内容".into())
            } else if hex {
                ("暂无字节数据", "发送后可查看 HEX 与 ASCII 对照".into())
            } else {
                (
                    settings::tr("暂无收发数据"),
                    format!("{} · 等待收发数据", self.tab().target()),
                )
            };
            let opts=prism::effective(settings::optics());
            let focus=l.focus.clone();
            let reconnect=rail == 0. && !l.sim().connected && !matches!(self.tab().serial.kind, Kind::Pair|Kind::Network);
            viewport = viewport.relative().when(theme::prism_enabled() && opts.mode!=0 && !filtered && !hex && l.doc.byte_len()==0, |d| {
                d.child(div().absolute().inset_0().top(px(28.)).overflow_hidden()
                    .child(prism::surface(prism::Zone::Home,opts,theme::optical_preset(p.dark),log.entity_id(),self.prism_task(cx),None,None,w,cx)))
            }).child(
                div()
                    .track_focus(&focus)
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .text_color(p.sub)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.ink)
                            .child(title),
                    )
                    .child(hint)
                    .when(
                        reconnect,
                        |d| {
                            let is_physical = self.tab().serial.kind == Kind::Physical;
                            d.child(
                                btn(
                                    "reconnect-empty",
                                    if is_physical {
                                        "打开串口设置"
                                    } else {
                                        settings::tr("重新连接")
                                    },
                                )
                                .primary()
                                .disabled(!is_physical && self.tab().serial.link.is_some())
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if is_physical {
                                        s.open_rail(cx);
                                    } else {
                                        s.connection(cx);
                                    }
                                })),
                            )
                        },
                    )
                    .when(filtered, |d| {
                        d.child(
                            btn("reset-empty", "重置过滤")
                                .on_click(cx.listener(|s, _, w, cx| s.reset_filter(w, cx))),
                        )
                    }),
            )
        }
        {
            if !empty {
                let opts = prism::effective(settings::optics());
                if theme::prism_enabled()
                    && opts.mode == 2
                    && opts.intensity > 0
                    && opts.ripple > 0
                    && opts.ripple_on_log
                    && !hex
                {
                    viewport = viewport.relative().child(
                        div()
                            .absolute()
                            .inset_0()
                            .top(px(28.))
                            .overflow_hidden()
                            .child(prism::surface(
                                prism::Zone::Log,
                                opts,
                                theme::optical_preset(p.dark),
                                log.entity_id(),
                                prism::Task::default(),
                                None,
                                None,
                                w,
                                cx,
                            )),
                    );
                }
                let sim = log.read(cx).sim();
                if !sim.live() && sim.paused_bytes > 0 {
                    let added = sim.waiting_rows();
                    let bytes = sim.paused_bytes;
                    let manual = !sim.follow;
                    viewport = viewport.child(
                        band(p, 28.)
                            .bg(p.row_selected)
                            .border_b_1()
                            .border_color(p.edge)
                            .child(icon(I::Pause).text_color(p.blue))
                            .child(div().text_color(p.ink).child(if added > 0 {
                                format!(
                                    "{} · 后台新增 +{} 行（{} B）",
                                    if manual { "已手动暂停显示" } else { "显示已暂停" },
                                    count(added),
                                    count(bytes)
                                )
                            } else {
                                format!(
                                    "{} · 后台新增 {} B",
                                    if manual { "已手动暂停显示" } else { "显示已暂停" },
                                    count(bytes)
                                )
                            }))
                            .child(spacer())
                            .child(
                                widgets::action("resume-banner")
                                    .small()
                                    .primary()
                                    .label("立即恢复跟随")
                                    .tooltip("立即显示积压日志并恢复实时滚动 · End")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.log().update(cx, |l, cx| l.resume(cx));
                                    })),
                            ),
                    );
                }
                let owner = cx.weak_entity();
                let session = log.clone();
                viewport = viewport.child(
                    div()
                        .id("log-actions")
                        .hover_fills_in_place()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        // Keep Lab cached in live_page so steady-state updates and
                        // resume splice only Lab without rebuilding Page chrome.
                        .child(
                            log.clone()
                                .cached(StyleRefinement::default().size_full())
                                .into_any_element(),
                        )
                        .reason_context(move |mut menu, _, cx| {
                            let generation = session.read(cx).generation;
                            let selected = session.read(cx).selection.range();
                            let empty = selected.is_empty();
                            let can_mark = {
                                let l = session.read(cx);
                                if l.mode == Mode::Hex { l.doc.row_at(selected.start).is_some() }
                                else { l.found.or(l.analysis().selected).is_some() }
                            };
                            if session.read(cx).sim().live() {
                                session.update(cx,|l,cx|l.hold_display(cx));
                                let once = std::rc::Rc::new(std::cell::Cell::new(false));
                                let target = session.downgrade();
                                let release = move |cx:&mut App| {
                                    if !once.replace(true) {
                                        let _=target.update(cx,|l,cx|l.release_display(cx));
                                    }
                                };
                                menus::cleanup(cx,release);
                            }
                            for (i, (label, sc)) in [
                                ("复制文本", Some("Ctrl+C")),
                                ("复制全部（含元信息）", Some("Ctrl+Shift+C")),
                                ("全选", Some("Ctrl+A")),
                                ("查找…", Some("Ctrl+F")),
                                ("切换选中行书签", None),
                                ("保存原始字节…", None),
                                ("清空收发日志", None),
                                ("复制为 HEX", None),
                                ("过滤条件…", None),
                                ("高亮设置…", None),
                                ("通信监视器", None),
                                ("添加到观察…", None),
                            ]
                            .iter()
                            .enumerate()
                            {
                                let owner = owner.clone();
                                let session = session.clone();
                                if matches!(i, 6 | 7) {
                                    menu = menu.separator();
                                }
                                let shortcut = if i == 10 {
                                    monitor_shortcut()
                                } else {
                                    sc.map(str::to_owned)
                                };
                                menu = menu.item(
                                    PopupMenuItem::new(*label)
                                        .shortcut(shortcut)
                                        .disabled(
                                            (matches!(i, 0 | 1 | 7 | 11) && empty)
                                                || (i == 4 && !can_mark)
                                                || (matches!(i, 2 | 5 | 6)
                                                    && session.read(cx).byte_count() == 0),
                                        )
                                        .on_click(move |_, w, cx| {
                                            let _ = owner.update(cx, |s, cx| {
                                                if s.offline.visible
                                                    || s.log() != session
                                                    || session.read(cx).generation != generation
                                                {
                                                    return;
                                                }
                                                match i {
                                                    0 => session
                                                        .update(cx, |l, cx| l.copy_selection(cx)),
                                                    1 => session
                                                        .update(cx, |l, cx| l.copy_full(cx)),
                                                    2 => session.update(cx, |l, cx| {
                                                        l.selection.all(l.byte_count());
                                                        cx.notify()
                                                    }),
                                                    3 => s.find(w, cx),
                                                    4 => s.bookmark(cx),
                                                    5 => session
                                                        .update(cx, |l, cx| l.save_selection(cx)),
                                                    6 => s.quick_clear(w, cx),
                                                    7 => session
                                                        .update(cx, |l, cx| l.copy_as(true, cx)),
                                                    8 | 9 => {
                                                        s.zen = false;
                                                        s.highlights = i == 9;
                                                        s.pane = Some(Pane::Filter);
                                                    }
                                                    10 => {
                                                        s.zen = false;
                                                        s.open_events(cx);
                                                    }
                                                    11 => s.watch_selection(w, cx),
                                                    _ => return,
                                                }
                                                cx.notify()
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                );
            }
            let max = log.read(cx).pan_limit();
            if log.read(cx).analysis().pan.get() > max && !hex {
                log.update(cx, |l, cx| {
                    l.analysis().pan.set(max);
                    cx.notify()
                });
            }
            viewport = viewport.when(max > 0., |d| {
                d.on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                    let delta = e.delta.pixel_delta(px(22.));
                    let x = if e.modifiers.shift && delta.x == px(0.) {
                        delta.y
                    } else {
                        delta.x
                    };
                    if x != px(0.) {
                        s.log().update(cx, |l, cx| l.pan_by(-f32::from(x), cx));
                        cx.stop_propagation();
                    }
                }))
            });
        }
        let body = row()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(viewport)
            .relative()
            .when(inspect, |d| {
                d.child(self.inspector(p, inspector_width, cx)).child(
                    self.resize_handle("inspector-size", p, cx, move |x| {
                        Resize::Inspector(x, inspector_width)
                    })
                    .right(px(inspector_width - GRIP / 2.)),
                )
            });
        column = column.child(body);
        if both {
            let l = log.read(cx);
            let a = l.analysis();
            let label = a.selected.map_or_else(
                || "点选一条日志定位记录".into(),
                |i| format!("{}    原始行 {}", l.sim().time(i), i + 1),
            );
            column = column.child(
                band(p, 38.)
                    .child(mono(label).text_color(p.sub))
                    .child(spacer())
                    .child(
                        btn("raw", "定位到原始字节")
                            .disabled(a.selected.is_none())
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.set_mode(Mode::Hex, w, cx);
                                let target = s.log().downgrade();
                                w.on_next_frame(move |_, cx| {
                                    let _ = target.update(cx, |l, cx| {
                                        if let Some(i) = l.analysis().selected {
                                            let r = l.doc.row_range(i);
                                            l.selection.origin = r.start;
                                            l.selection.end = r.end;
                                            l.seek(r.start, cx)
                                        }
                                    });
                                })
                            })),
                    ),
            )
        }
        let mut area = row().relative().w_full().flex_1().min_h_0();
        if !only {
            area = area.child(column)
        }
        if both || only {
            area = area.child(self.adc_table(p, cx))
        }
        if both {
            area = area.child(
                self.resize_handle("split-size", p, cx, move |x| Resize::Split(x, left, main))
                    .left(px(left - GRIP / 2.)),
            )
        }
        area
        };
        div().size_full().flex().flex_col().child(area)
    }
}
impl Render for Console {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "motion-bench")]
        let begin = Instant::now();
        self.regions.begin(cx);
        let p = Palette::get(cx);
        let width = f32::from(w.viewport_size().width);
        let off=self.offline.visible;
        let wave=self.wave_ref(off).filter(|_|off||self.decoded_text(cx));
        let full = wave.is_some_and(|q| q.view.focus);
        let replay = self.offline.view.as_ref().filter(|_|off && wave.is_none())
            .filter(|v|v.trend_log.read(cx).sim().watch.trend.open);
        let readings = replay.is_some_and(|v|v.readings);
        let focused = replay.is_some_and(|v|v.trend_log.read(cx).sim().watch.trend.focus);
        let plotting = replay.is_some();
        let side_open = readings || wave
            .filter(|q| !q.view.folded && (off || full || self.pane.is_none()))
            .is_some();
        let dock_side = full || if off { width - self.rail_width(width) >= 1150. } else { width >= 1280. };
        let side = side_open.then(|| {
            let panel = self.region(
                if readings {Part::Details} else {Part::Channels},
                StyleRefinement::default().w(px(310.)).h_full().flex_shrink_0(),
                cx,
                move |s, _, cx| {
                    if readings {
                        let close = tool("offline-readings-close", I::X, "关闭读数")
                            .on_click(cx.listener(|s,_,_,cx| {
                                if let Some(v) = &mut s.offline.view {v.readings=false;}
                                cx.notify();
                            }));
                        let inner = s.trend_detail(div().flex().flex_col().gap_2().p_2(),p,cx);
                        return div().size_full().flex().flex_col().bg(p.panel)
                            .child(band(p,36.).child("测量读数").child(spacer()).child(close))
                            .child(div().id("offline-readings").flex_1().min_h_0().overflow_y_scroll().child(inner))
                            .into_any_element();
                    }
                        s.wave_ref(off).map(|q| s.wave_side(q, off, p, cx))
                        .unwrap_or_else(div)
                        .into_any_element()
                },
            );
            if dock_side {
                panel.into_any_element()
            } else {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(310.))
                    .shadow_lg()
                    .occlude()
                    .child(panel)
                    .into_any_element()
            }
        });
        let wave_width = if side_open && dock_side { 310. } else { 0. };
        let rail = self.rail_width(width);
        let usable = width - rail-wave_width;
        // Keep the decoded table and its filter controls clear of the inspector.
        let inspect_trice = self.pane == Some(Pane::Trice) && self.decoded_text(cx);
        let overlay = width < 1200. && !inspect_trice;
        if self.pane.is_none() && !self.zen {
            self.prior_focus = w.focused(cx).filter(|h| {
                *h == self.tab().draft.read(cx).focus_handle(cx)
                    || *h == self.log().read(cx).query.read(cx).focus_handle(cx)
                    || *h == self.table_focus || *h == self.log().read(cx).focus
            }).or_else(||self.prior_focus.clone());
        }
        let limit = Self::side_limit(width, usable);
        let panel_width = self.panel_width.min(if inspect_trice {
            limit.min((usable - 420.).max(360.))
        } else {
            limit
        });
        let right = if self.pane.is_some() && !self.zen { panel_width } else { 0. };
        let main = usable - if overlay { 0. } else { right };
        let log = self.log();
        let h = f32::from(w.viewport_size().height);
        if width >= 960. && h >= 600. {
            self.layout.set(Layout {
                width,
                height: h,
                panel: self.panel_width,
                rail: self.rail,
                collapsed: self.collapsed,
                split: self.split_ratio,
                editor: self.expanded,
                favorites: self.favorites,
                quick_manual: self.quick_manual,
                pinned: self.pinned,
                pane: self.pane,
                ..self.layout.get()
            });
        }
        let optics = prism::effective(settings::optics());
        let scene = (theme::prism_enabled() && optics.mode != 0).then(|| {
            prism::Scene::new(optics, theme::optical_preset(p.dark), log.entity_id(), log.read(cx).doc.byte_len()!=0, rail, self.prism_task(cx),
                &self.tab().draft, w, cx)
        });
        self.regions.island=None;
        let mut chip=None;
        if scene.is_some() {
            // Keep one clock per session even while its tab isn't selected.
            for (idx,t) in self.tabs.iter().enumerate(){
                let (_,changed) = prism::feedback::indicator(t.log.entity_id(), Self::tab_task(t, cx),
                    optics, false, if t.trice.recording(){t.trice.elapsed()}else{t.log.read(cx).sim().recorder.as_ref().map_or(0,|r|r.elapsed())}, w, cx);
                if idx==self.active && !self.offline.visible {
                    if optics.task_island {
                        let view=island::create(self,optics,w,cx);
                        self.regions.island=Some(view.downgrade());
                        chip=Some(view);
                    }
                    if changed && self.pane.is_some(){
                        let owner=cx.weak_entity();
                        w.on_next_frame(move |_,cx|{
                            let _=owner.update(cx,|s,cx|s.regions.status(cx));
                        });
                    }
                }
            }
        }
        let (face, size) = settings::with_current(|a| (a.face(false), a.size()));
        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(if theme::prism_enabled() { p.chrome } else { p.bg })
            .children(scene.as_ref().map(prism::Scene::view))
            .text_color(p.ink)
            .font(face)
            .text_size(px(size))
            .line_height(px((size * 1.45).round()))
            .when_some(scene.clone(), |root,scene|root.capture_key_down(move |e,w,cx|scene.key_input(e,w,cx)))
            .capture_key_down(cx.listener(Self::keys))
            .on_drop(cx.listener(Self::drop_trace))
            .child(tips::layer(w,cx))
            .child(menus::host(w,cx))
            .child(select::host(w,cx))
            .child(self.region(Part::Title,StyleRefinement::default().w_full().h_10().flex_shrink_0(),cx,move |s,w,cx|s.title(p,chip.clone(),w,cx).into_any_element()))
            .when(self.offline.visible && !self.offline.notice.is_empty(), |d| {
                d.child(self.trace_notice(p, cx))
            });
        if full {
            let root=root.child(div().relative().flex().flex_1().min_h_0().child(self.region(Part::Scope,fill_style(),cx,move |s,_,cx|{
                div().size_full().flex().children(s.wave_ref(off).map(|q|s.scope_panel(q,off,p,cx))).into_any_element()
            })).children(side))
            ;return self.overlays(root,p,42.,12. + wave_width,w,cx);
        }
        if off {
            let root = root.children(self.offline.search_composer(w));
            let body = self.region(Part::Offline, fill_style(), cx, move |s, _, cx| {
                let height=if usable<1030.*settings::with_current(|a|a.scale()){64.}else{40.};
                let bar=s.region(Part::Playback,band_style(height),cx,move |s,_,cx|{
                    div().size_full().children(s.offline.view.as_ref().map(|v|s.playback_bar(v,p,usable,cx))).into_any_element()
                });
                if focused {
                    return div().w_full().track_focus(&s.offline.focus).child(bar).into_any_element()
                }
                div().size_full().flex().bg(p.bg).child(s.trace_body(p, usable,bar,cx)).into_any_element()
            });
            // Only the log source changes. Do not mount live send controls or
            // the interactive terminal while the file owns the keyboard.
            let mut center = div().flex().flex_col().flex_1().min_w_0().h_full()
                .child(div().flex().when(!focused,|d|d.flex_1()).when(focused,|d|d.flex_shrink_0().h(px(if usable < 1030.*settings::with_current(|a|a.scale()) {64.} else {40.}))).min_h_0().child(fade::cross_fade(
                    div().size_full().flex().child(body),
                    "offline-view-fade", self.offline.fade_revision(), 140, w, cx,
                )));
            if plotting {
                let style=if focused {fill_style()} else {band_style(self.trend_height(h,cx))};
                center=center.child(self.region(Part::Trend,style,cx,move |s,_,cx| {
                    div().size_full().flex().flex_col().track_focus(&s.rate_focus)
                        .child(s.trend_view(p,usable,h,cx)).into_any_element()
                }));
            }
            let root = self.log_workspace(root, center, side, p, w, cx)
                .child(band(p, 28.)
                    .child(mono(self.tab().target()))
                    .child(sep(p))
                    .child("文件回放 · 发送已禁用")
                    .child(div().flex_1().min_w_0().truncate().text_color(p.sub)
                        .when(usable < 1000., |d| d.child(self.offline.file_name().to_owned())))
                    .child(btn("back-to-live", "返回实时")
                        .icon(icon(I::ChevronLeft))
                        .tooltip("返回串口会话，保留文件和阅读位置")
                        .on_click(cx.listener(|s, _, w, cx| s.return_to_live(w, cx)))));
            return self.overlays(root, p, 44., 12. + wave_width, w, cx);
        }
        let immediate = self.zen || self.drag.is_some();
        let progress = motion::reveal("drawer-right", right > 0., immediate, 180, 150, w, cx);
        let split = log.read(cx).analysis().split;
        let hex = log.read(cx).mode == Mode::Hex;
        let only = split && main < SPLIT_WIDTH && self.table_only;
        let both = split && main >= SPLIT_WIDTH;
        let left = if both {
            (main * self.split_ratio).clamp(MIN_LOG, main - MIN_ADC)
        } else {
            main
        };
        let inspect = !self.zen
            && hex
            && self.pane.is_none()
            && self.tab().inspector.unwrap_or(left >= 1100.);
        let inspector_width = self
            .inspector_width
            .unwrap_or(left * 0.20)
            .clamp(224., (left - 424.).clamp(224., 420.));
        let available = left - if inspect { inspector_width } else { 0. } - scroll::GUTTER;
        let grids = [self.widths(Grid::Text), self.widths(Grid::Hex)];
        if !self.decoded_text(cx) && ((log.read(cx).analysis().width - available).abs() > 0.5
            || log.read(cx).analysis().grids != grids)
        {
            log.update(cx, |l, cx| {
                let old = l.hex_stride();
                let anchor = if hex { l.hex_anchor(cx) } else { 0 };
                l.analysis_mut().width = available;
                l.analysis_mut().grids = grids;
                if hex && old != l.hex_stride() {
                    l.position_hex(anchor, cx);
                }
                cx.notify()
            })
        }
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(!theme::prism_enabled() || optics.mode == 0 || self.decoded_text(cx), |d| d.bg(p.bg))
            .overflow_hidden();
        let page=PageLayout{main,rail,split,hex,only,both,left,inspect,inspector_width,available};
        self.regions.sync_log(&self.tabs[self.active], cx);
        let trend=&log.read(cx).sim().watch.trend;
        let plotting=trend.open&&!self.zen&&!self.decoded_text(cx);
        let focused=plotting&&trend.focus;
        if !focused {
            content=content.child(self.region(Part::Page,fill_style(),cx,move |s,w,cx|s.live_page(page,p,w,cx).into_any_element()));
        }
        if plotting {
            let style=if focused {fill_style()} else {band_style(self.trend_height(h,cx))};
            content=content.child(self.region(Part::Trend,style,cx,move |s,_,cx|{
                div().size_full().flex().flex_col().child(s.trend_view(p,main,h,cx)).into_any_element()
            }));
        }

        let mut work = row().relative().w_full().min_h_0().flex_1().child(content);
        // Keep only the outgoing panel kind for its clipped exit, never a second session.
        let last = w.use_keyed_state("drawer-kind", cx, |_, _| std::cell::Cell::new(None));
        // The outgoing drawer is still laid out until its exit completes.
        if self.pane.is_none() && progress == 0. && w.is_visible()
            && last.read(cx).get().is_some_and(|(_, owner)| owner == log.entity_id())
        {
            w.text_system().park_dropped_layouts();
        }
        if self.pane.is_some() || progress == 0. {
            last.read(cx).set(self.pane.map(|pane| (pane, log.entity_id())));
        }
        if let Some((dest, owner)) = last.read(cx).get()
            && !self.zen && owner == log.entity_id()
        {
            let panel = panel_width;
            let body=self.region(Part::Details,StyleRefinement::default().size_full(),cx,move |s,w,cx|{
            let side = s
                .side(dest, p, panel, cx)
                .when(dest == Pane::Trice, |d| {
                    d.on_mouse_move(
                        cx.listener(|s, e: &MouseMoveEvent, _, cx| s.drag_column(e, cx)),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|s, _, _, cx| {
                            if matches!(s.drag, Some(Resize::Column(..))) {
                                s.drag = None;
                                cx.notify()
                            }
                        }),
                    )
                })
                .occlude();
            motion::pane_content(side, dest, s.highlights, w,cx)
            });
            work = work
                .when(!overlay, |d| d.child(div().flex_shrink_0().w(px(right))))
                .child(motion::drawer(body, panel, progress, false, right > 0., p)
                    .when(overlay, |d| d.shadow_lg()))
                .when(right > 0. && progress >= 1., |d| d.child(
                    self.resize_handle("side-size", p, cx, move |x| Resize::Sidebar(x, right))
                        .right(px(right - GRIP / 2.)),
                ));
        }
        if !self.offline.notice.is_empty() {
            let notice = self.trace_notice(p, cx)
                .rounded_md().border_1().border_color(p.edge).shadow(widgets::flyout_shadow(p.bg.l < 0.5)).occlude();
            work = work.child(div().absolute().left_2().bottom_2()
                .w(px((main - 16.).clamp(200., 560.)))
                .child(motion::notice(notice, cx)));
        }
        // The file panel already owns progress and Stop. Keep its button under the pointer.
        let file_panel =
            !self.zen && self.pane == Some(Pane::Tools) && self.tab().opts.section == 1;
        let target = self.expanded.min((h - 530.).max(0.));
        let editor = motion::reveal("editor-height", target > 0., immediate, 180, 150, w, cx);
        let previous = w.use_keyed_state("editor-expanded-height", cx, |_, _| std::cell::Cell::new(target));
        if target > 0. {
            previous.read(cx).set(target);
        }
        // Start the expanded editor at the same total height as the stacked composer.
        let base = (DRAFT_HEIGHT + 14. - 50.) * settings::with_current(|a| a.scale()).max(1.) - 14.;
        let extra = if editor > 0. { base + (previous.read(cx).get() * editor).round() } else { 0. };
        let center = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(!focused,|d|{
                let height=if self.tab().opts.confirm_close {44.} else {BAR_HEIGHT};
                d.child(self.region(Part::Toolbar,band_style(height*settings::with_current(|a| a.scale())),cx,move |s,_,cx|
                    s.toolbar(p,usable,inspect,cx).into_any_element()))
            })
            .child(work)
            .when(self.tab().opts.file.running && !file_panel, |d| {
                let f = &self.tab().opts.file;
                d.child(
                    band(p, 32.)
                        .child(mono(format!("文件 → {}", self.tab().target())))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(tools::meter(f.progress(), p)),
                        )
                        .child(mono(f.note.clone()))
                        .child(
                            btn("stop-file-now", f.stop_label())
                                .disabled(f.stopping)
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.tabs[s.active].opts.file.cancel();
                                    cx.notify()
                                })),
                        ),
                )
            })
            .when(!self.zen && !focused, |d| {
                if self.tab().term.active {
                    let height = self.terminal_bar_height();
                    d.child(self.region(Part::Composer, band_style(height), cx, move |s, _, cx| {
                        s.terminal_bar(p, cx).into_any_element()
                    }))
                } else {
                    let height=self.composer_height(usable,extra,cx);
                    d.child(self.region(Part::Composer,band_style(height),cx,move |s,w,cx|
                        s.composer(p,usable,extra,scene.as_ref(),w,cx).into_any_element()))
                }
            });
        let root = self.log_workspace(root, center, side, p, w, cx)
        .child(self.region(Part::Status,band_style(26.*settings::with_current(|a| a.scale())),cx,move |s,_,cx|s.footer(p,width,cx).into_any_element()))
        ;
        let toast_bottom = if self.zen || focused {
            42.
        } else if self.tab().term.active {
            self.terminal_bar_height() + 26. * settings::with_current(|a| a.scale()) + 16.
        } else {
            self.composer_height(usable, extra, cx) + 60.
        };
        let toast_right = 12. + if right > 0. { right } else { wave_width };
        let root = self.overlays(root, p, toast_bottom, toast_right, w, cx);
        #[cfg(feature = "motion-bench")]
        let root = root.child(canvas(|_,_,_| (), move |_,_,_,_| motion_bench::paint(begin, false)).absolute().size_0());
        root
    }
}

impl Console {
    fn log_workspace(
        &mut self, root: Div, center: Div, side: Option<AnyElement>, p: Palette,
        w: &mut Window, cx: &mut Context<Self>,
    ) -> Div {
        let width = f32::from(w.viewport_size().width);
        let h = f32::from(w.viewport_size().height);
        let rail = self.rail_width(width);
        let immediate = self.zen || self.drag.is_some();
        let rail_progress = motion::reveal("drawer-left", rail > 0., immediate, 180, 150, w, cx);
        let workspace = div()
            .relative()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(div().flex_shrink_0().w(px(rail)))
            .child(center).children(side)
            .when(rail_progress > 0. || rail > 0., |d| {
                let panel = self.rail.min(Self::rail_limit(width));
                let body = self.region(Part::Rail,StyleRefinement::default().size_full(),cx,move |s,w,cx|
                    if s.offline.visible && s.offline.view.is_some(){
                        s.file_rail(p,cx).into_any_element()
                    }else{s.rail_panel(p,panel,h<660.,w,cx).into_any_element()});
                d.child(motion::drawer(body, panel, rail_progress, true, rail > 0., p))
            })
            .when(rail > 0. && rail_progress >= 1., |d| {
                d.child(
                    self.resize_handle("port-size", p, cx, move |x| Resize::Ports(x, rail))
                        .left(px(rail - GRIP / 2.)),
                )
            });
        root.on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
            if e.pressed_button != Some(MouseButton::Left) {
                s.drag = None;
                return;
            }
            let x = f32::from(e.position.x);
            match s.drag {
                Some(Resize::Column(..)) => s.drag_column(e, cx),
                Some(Resize::ScopeLane(o,above,below,y,h1,h2,scale))=>{
                    if let Some(Some(q))=s.scope_slot(o){
                        let delta=((f32::from(e.position.y)-y)*scale).clamp((82.-h1).max(h2-800.),(h2-82.).min(800.-h1));
                        q.view.lanes.heights.insert(above,h1+delta);
                        q.view.lanes.heights.insert(below,h2-delta);
                        s.regions.scope_layout(cx);
                    }
                }
                Some(Resize::Lane(id,y,h))=>s.trend_change(cx,|a|{a.trend.lanes.heights.insert(id,(h+f32::from(e.position.y)-y).clamp(82.,800.));}),
                Some(Resize::Trend(from,start))=>s.trend_log().update(cx,|l,_|{
                    l.sim_mut().watch.trend.height=(start+from-f32::from(e.position.y)).max(180.);
                }),
                Some(Resize::Send(from, start)) => {
                    s.expanded = (from + start - f32::from(e.position.y)).clamp(
                        0.,
                        (f32::from(w.viewport_size().height) - 530.).clamp(0., 325.),
                    )
                }
                Some(Resize::Ports(from, start)) => {
                    s.rail = (start + x - from).clamp(
                        MIN_RAIL,
                        Self::rail_limit(f32::from(w.viewport_size().width)),
                    )
                }
                Some(Resize::Sidebar(from, start)) => {
                    let total = f32::from(w.viewport_size().width);
                    s.panel_width = (start + from - x)
                        .clamp(360., Self::side_limit(total, total - s.rail_width(total)))
                }
                Some(Resize::Inspector(from, start)) => {
                    s.inspector_width = Some((start + from - x).clamp(224., 420.))
                }
                Some(Resize::Split(from, start, total)) => {
                    s.split_ratio = (start + x - from).clamp(MIN_LOG, total - MIN_ADC) / total
                }
                None => return,
            }
            cx.notify()
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|s, _, _, cx| {
                    s.column_start = None;
                if matches!(s.drag, Some(Resize::Column(..))) {
                    cx.notify()
                }
                if matches!(s.drag.take(), Some(Resize::Send(..))) && s.expanded < 45. {
                    s.expanded = 0.;
                    cx.notify()
                }
            }),
        )
        .child(workspace)
    }

    fn exit_overlay(&self, p: Palette, cx: &Context<Self>) -> Div {
        let dirty = self.tabs.iter().filter(|t| Self::protected(t)).collect::<Vec<_>>();
        let save = !dirty.is_empty();
        let mut body = dialogs::card(p,488.)
            .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD)
                .child(if self.exiting { "正在退出 xSerial" } else if self.tray_failed {
                    if settings::english() { "Tray unavailable. Quit xSerial?" } else { "无法创建托盘图标，是否退出 xSerial？" }
                } else { "退出 xSerial？" }));
        if self.exiting {
            body = body.child(if self.offline.busy { self.offline.notice.clone() }
                else { "正在等待发送回执、断开连接并写完记录…".to_string() });
        } else {
            if save {
                let bytes = dirty.iter().map(|t| t.trice.protected_bytes()).sum::<usize>();
                let names = dirty.iter().map(|t| t.target()).collect::<Vec<_>>().join("、");
                body = body.child(div().text_color(p.tx).child(format!(
                    "{} 个会话有未保存的 Trice 录制，共 {} B",dirty.len(),count(bytes))))
                    .child(div().child(names));
            }
            body = body.child(div().text_color(p.sub).child(if save {
                "退出将停止发送和录制，断开所有连接。保存时会为每个会话分别选择 XLOG 文件，取消保存不会恢复连接。"
            } else {
                "退出将停止定时和文件发送，断开所有连接并写完自动记录。已提交的数据无法撤回。"
            }))
            .child(row().mt_2().gap_2()
                .when(save, |d| d.child(btn("exit-discard","丢弃并退出").text_color(p.bad).when(self.exit_choice==2,|b|b.outline().border_color(p.accent))
                    .on_click(cx.listener(|s,_,w,cx| {
                        if s.exit_dialog && s.begin_exit(false,true,w,cx) { w.remove_window(); }
                    }))))
                .child(spacer())
                .child(btn("exit-cancel","取消").outline().when(self.exit_choice==0,|b|b.border_color(p.accent).border_2()).on_click(cx.listener(|s,_,w,cx| {
                    s.cancel_exit(w,cx);
                })))
                .child(btn("exit-confirm",if save {"保存并退出…"} else {"停止并退出"}).primary().when(self.exit_choice==1,|b|b.border_color(p.ink).border_2())
                    .on_click(cx.listener(move |s,_,w,cx| {
                        if s.exit_dialog && s.begin_exit(save,false,w,cx) { w.remove_window(); }
                    }))));
        }
        dialogs::scrim().track_focus(&self.exit_focus)
            .child(body)
    }
}

#[cfg(test)]
mod menu_tests {
    use super::resolve_status_message;
    use crate::desktop::trend::Trend;

    #[test]
    fn p0_5_status_priority_keeps_errors_and_warnings_above_disconnect() {
        // Persistent save error is NEVER masked by disconnect.
        let (msg, err) = resolve_status_message(
            "",
            "自动保存失败 · 磁盘已满",
            false,
            "",
            None,
            true,
            0,
            "",
            false,
            false,
        );
        assert_eq!(msg, "自动保存失败 · 磁盘已满");
        assert!(err);

        let (msg, err) = resolve_status_message("已断开", "保存失败 · 空间不足",
            false, "", None, true, 0, "", false, false);
        assert!(err && msg.starts_with("保存失败"));

        // Save confirmation beats routine disconnect so "打开目录" stays reachable.
        let (msg, err) = resolve_status_message(
            "已断开",
            "已保存 capture.bin",
            false,
            "",
            None,
            true,
            0,
            "",
            false,
            false,
        );
        assert_eq!(msg, "已保存 capture.bin");
        assert!(!err);

        // Line fault is persistent and is never shadowed by pause or write receipts.
        let (msg, err) = resolve_status_message(
            "",
            "线路异常 · 帧错误",
            false,
            "",
            Some("已写入 8 B"),
            false,
            0,
            "",
            false,
            true,
        );
        assert_eq!(msg, "线路异常 · 帧错误");
        assert!(err);

        // Serial fault notice beats disconnect and non-error save notices.
        let (msg, _) = resolve_status_message(
            "写入失败 · 超时",
            "已保存 capture.bin",
            false,
            "",
            None,
            true,
            0,
            "",
            false,
            false,
        );
        assert_eq!(msg, "写入失败 · 超时");

        // Pause indicator and 90% buffer warning remain visible (not shadowed by selection or disconnect).
        let (msg, _) = resolve_status_message("", "", false, "", None, false, 0, "", true, true);
        assert_eq!(msg, "已暂停显示 · 仍在接收");

        let (msg, _) = resolve_status_message("", "", false, "", None, true, 0, "", true, true);
        assert_eq!(msg, "缓存已达 90% · 满后淘汰旧记录");

        // Routine disconnect shows when no higher-priority error/warning is active.
        let (msg, err) = resolve_status_message("", "", false, "", None, true, 0, "", false, false);
        assert_eq!(msg, "已断开");
        assert!(!err);
    }

    #[test]
    fn p1_6_trend_default_capacity_matches_ascending_64k_slot() {
        assert_eq!(Trend::default().capacity, 1);
    }

    #[test]
    fn p1_5_proportional_line_height_never_clips_at_high_scale() {
        for base in [13.0f32, 14.0, 15.0] {
            for scale in [1.0f32, 1.25, 1.5] {
                let sz = base * scale;
                let lh = (sz * 1.45).round();
                assert!(lh >= sz + 4.0, "size {sz} clipped by line_height {lh}");
            }
        }
    }
}
