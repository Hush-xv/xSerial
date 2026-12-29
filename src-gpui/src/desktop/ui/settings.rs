//! Application appearance is shared by the GPUI windows on the UI thread.
//! Only metrics are read in the log paint path. No preferences I/O during rendering.
use super::*;
mod cards;
mod optics;
mod transfer;
mod backup;
mod hsv;
pub(in crate::desktop) use transfer::{defaults, swatch_color,swatch_colors};
mod fonts;
mod rail;
mod section_rail;
mod shortcuts;
pub(in crate::desktop) use shortcuts::{binding, key_name};
mod performance;
mod picker;
use performance::Performance;
pub(in crate::desktop) use performance::{motion_enabled, optics_motion};

mod extension;
pub(in crate::desktop) use extension::*;
pub(in crate::desktop) use performance::windows_motion;
const PAGES: [&str; 10] = [
    "外观与阅读",
    "动画与性能",
    "日志显示",
    "收发设置",
    "快捷键",
    "图形渲染",
    "关于",
    "Prism 光效",
    "启动与窗口","数据与更新",
];
/// Visual display order for Settings sections: Appearance & Prism first, serial workflow next,
/// performance & system after, and About pinned at the very bottom.
pub(super) const PAGE_ORDER: [usize; 10] = [0, 7, 2, 3, 4, 1, 8, 5, 9, 6];
pub(super) fn page_slot(page: usize) -> usize {
    PAGE_ORDER.iter().position(|&p| p == page).unwrap_or(0)
}
pub(super) const ACTIONS: [&str; 4] = ["通信监视器", "窗口置顶", "上次使用的会话", "高亮设置"];
const KEYS: [&str; 5] = ["未绑定", "F6", "F7", "F8", "F9"];
fn default_keys() -> [usize; 4] {
    [1, 2, 3, 4]
}
fn keys_valid(keys: [usize; 4]) -> bool {
    keys.iter()
        .enumerate()
        .all(|(i, k)| shortcuts::valid(*k) && (*k == 0 || !keys[..i].contains(k)))
}

// V6.3 wrote indices into the original fixed presets. New files store names only.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum SavedFont {
    Name(String),
    Index(usize),
}
fn read_name<'de, D: serde::Deserializer<'de>>(d: D, legacy: &[&str]) -> Result<Rc<str>, D::Error> {
    match <SavedFont as serde::Deserialize>::deserialize(d)? {
        SavedFont::Name(n)
            if !n.trim().is_empty() && n.len() <= 1024 && !n.contains(char::is_control) =>
        {
            Ok(n.into())
        }
        SavedFont::Index(i) if i < legacy.len() => Ok(legacy[i].into()),
        _ => Err(serde::de::Error::custom("无效字体")),
    }
}
fn read_ui<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Rc<str>, D::Error> {
    read_name(d, &UI)
}
fn read_mono<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Rc<str>, D::Error> {
    read_name(d, &MONO)
}

const UI: [&str; 4] = [
    "Segoe UI",
    "Microsoft YaHei UI",
    "Microsoft JhengHei UI",
    "Arial",
];
const MONO: [&str; 3] = ["Cascadia Mono", "Consolas", "Courier New"];

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::desktop) struct Appearance {
    #[serde(default)]
    pub(in crate::desktop) desktop: DesktopPrefs,
    theme: usize,
    #[serde(default)]
    pub(super) optics: prism::Optics,
    // Local gallery references never travel in settings backups.
    #[serde(default)]
    gallery: Rc<Vec<(u64,std::path::PathBuf)>>,
    #[serde(default)]
    saved_walls: Rc<Vec<(usize,u64)>>,
    #[serde(default)]
    recent_walls: Rc<Vec<(usize,u64)>>,
    #[serde(default)]
    colors: [Option<[u8;3]>;8],
    #[serde(default = "default_keys")]
    pub(in crate::desktop) keys: [usize; 4],
    #[serde(deserialize_with = "read_ui")]
    ui: Rc<str>,
    #[serde(deserialize_with = "read_mono")]
    mono: Rc<str>,
    #[serde(default)] code_family: Rc<str>,
    body: u8,
    log: u8,
    zoom: u8,
    #[serde(default)]
    pub(in crate::desktop) performance: Performance,
    #[serde(default)]
    pub(in crate::desktop) enter_send: bool,
    #[serde(default)]
    pub(in crate::desktop) spacing: Option<usize>,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            desktop: Default::default(),
            theme: 0,
            optics: Default::default(),
            gallery: Default::default(),
            saved_walls: Default::default(),
            recent_walls: Default::default(),
            colors: [None;8],
            keys: default_keys(),
            ui: UI[0].into(),
            mono: MONO[0].into(),
            code_family: "".into(),
            body: appearance::UI_BODY.default as u8,
            log: appearance::LOG_SIZE.default as u8,
            zoom: appearance::SCALE.default as u8,
            performance: Performance::default(),
            enter_send: false,
            spacing: None,
        }
    }
}
thread_local! {
    static SAVED: std::cell::RefCell<Appearance> = std::cell::RefCell::new(Appearance::default());
    static SAVE_PENDING: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};
    // Keep the requested family in preferences even when this PC lacks it.
    static UNAVAILABLE: std::cell::RefCell<[Option<Rc<str>>; 2]> = const {std::cell::RefCell::new([None,None])};
    static CURRENT: std::cell::RefCell<Appearance> = std::cell::RefCell::new(Appearance::default());
}
pub(super) fn spectrum_loaded(w: &Window, cx: &mut App) {
    let a = current();
    let o = prism::effective(a.optics);
    if o.wallpaper == 7 && o.spectrum_video && o.tone == 0 && o.tint {
        Palette::apply(a.theme, appearance(a.theme, w.appearance()), None, cx);
        cx.refresh_windows();
    }
}
pub(super) fn host_effects()->bool { CURRENT.with_borrow(|a|a.optics.host_effects) }
pub(super) fn optics() -> prism::Optics {
    CURRENT.with_borrow(|a| a.optics)
}
// Hot layout paths need a scalar or a shared font, not a cloned preference snapshot.
pub(in crate::desktop) fn with_current<T>(read: impl FnOnce(&Appearance) -> T) -> T {
    CURRENT.with_borrow(read)
}
pub(in crate::desktop) fn current() -> Appearance {
    CURRENT.with_borrow(Clone::clone)
}
pub(in crate::desktop) fn performance() -> Performance {
    CURRENT.with_borrow(|a| a.performance)
}
impl Appearance {
    fn valid(&self) -> bool {
        keys_valid(self.keys) && self.desktop.valid() && self.performance.charts<4 && self.performance.background<5 && self.performance.release<4
            && self.optics.valid()
            && self.gallery.len()<=16
            && self.saved_walls.len()<=23 && self.recent_walls.len()<=12 && self.code_family.len()<=256 && !self.code_family.chars().any(char::is_control)
            && self.saved_walls.iter().chain(self.recent_walls.iter()).all(|&(index,key)|
                (1..prism::WALLS.len()).contains(&index) && key==0 ||
                index==prism::WALLS.len() && key!=0 && self.gallery.iter().any(|e|e.0==key))
            && (self.optics.wallpaper!=prism::WALLS.len() || self.optics.media_key!=0 && self.gallery.iter().any(|v|v.0==self.optics.media_key))
            && self.spacing.is_none_or(|i| i < 3)
            && self.theme < THEMES.len()
            && appearance::UI_BODY.contains(self.body)
            && appearance::LOG_SIZE.contains(self.log)
            && appearance::SCALE.contains(self.zoom)
    }
    fn path() -> std::io::Result<std::path::PathBuf> {
        Ok(preference_file()?.with_file_name("xserial.appearance.json"))
    }
    fn migrate_prism(&mut self, json:&serde_json::Value) {
        if let Some(o)=json.get("optics") && o.get("liquid_glass").is_none() && o.get("coats").is_some() {
            if self.optics.winter {self.optics.coats=[true;4]}
            else if self.optics.coats.contains(&true) {self.optics.winter=true}
            else {self.optics.coats=[true;4]}
        }
    }
    fn read() -> std::io::Result<Self> {
        Self::read_path(&Self::path()?)
    }
    fn read_path(path: &std::path::Path) -> std::io::Result<Self> {
        if std::fs::metadata(path)?.len() <= 16384 {
            let json: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
            let mut data: Self = serde_json::from_value(json.clone())?;
            data.migrate_prism(&json);

            if data.valid() {
                return Ok(data);
            }
        }
        Err(std::io::ErrorKind::InvalidData.into())
    }
    fn save(&self) -> std::io::Result<()> {
        let path = Self::path()?;
        SAVED.with_borrow(|base| crate::desktop::persistence::save(
            &path, base, self, 16384, Self::read_path, Self::valid, true
        ))?;
        SAVED.replace(self.clone());
        Ok(())
    }
    pub(in crate::desktop) fn scale(&self) -> f32 {
        f32::from(self.zoom) / 100.
    }
    pub(in crate::desktop) fn size(&self) -> f32 {
        self.body as f32 * self.scale()
    }
    pub(in crate::desktop) fn log_size(&self) -> f32 {
        self.log as f32 * self.scale()
    }
    pub(in crate::desktop) fn log_height(&self) -> f32 {
        (self.log_size()
            + match self.spacing {
                Some(1) => 4.,
                Some(2) => 14.,
                _ => 9.,
            })
        .round()
    }
    fn unavailable(&self, mono: bool) -> bool {
        let name = if mono { &self.mono } else { &self.ui };
        UNAVAILABLE.with_borrow(|names| names[mono as usize].as_ref() == Some(name))
    }
    fn family(&self, mono: bool) -> &str {
        match (mono, self.unavailable(mono)) {
            (true, true) => MONO[0],
            (false, true) => UI[0],
            (true, false) => &self.mono,
            (false, false) => &self.ui,
        }
    }
    pub(in crate::desktop) fn face(&self, mono: bool) -> Font {
        thread_local! {
            static FACES: std::cell::RefCell<[Option<Font>; 2]> =
                const { std::cell::RefCell::new([None, None]) };
        }
        let family = self.family(mono);
        FACES.with_borrow_mut(|faces| {
            let cached = &mut faces[mono as usize];
            if let Some(face) = cached && face.family.as_ref() == family {
                return face.clone();
            }
            let mut face = font(family.to_string());
            face.fallbacks = Some(FontFallbacks::from_fonts(vec![
                if mono { "Consolas".into() } else { "Segoe UI".into() },
                "Microsoft YaHei UI".into(),
                "Segoe UI Symbol".into(),
            ]));
            *cached = Some(face.clone());
            face
        })
    }
    pub(super) fn code_face(&self) -> Font {
        match self.optics.code_font {
            0 => self.face(false),
            1 => self.face(true),
            i => {
                let mut face = if i==6 {
                    if self.code_family.is_empty(){return self.face(true)}
                    font(self.code_family.to_string())
                }else{font(["Cascadia Mono", "Consolas", "JetBrains Mono", "Fira Code"][i - 2])};
                face.fallbacks = Some(FontFallbacks::from_fonts(vec![
                    self.family(true).to_string().into(),
                    "Consolas".into(),
                    "Microsoft YaHei UI".into(),
                ]));
                face
            }
        }
    }
    pub(super) fn style(&self, t: &mut Theme) {
        t.font_family = self.family(false).to_string().into();
        t.mono_font_family = self.family(true).to_string().into();
        t.font_size = px(16. * self.scale());
    }
}
pub(in crate::desktop) fn init() -> (usize, bool) {
    let (mut state, bad) = match Appearance::read() {
        Ok(value) => (value, false),
        Err(e) => (
            Appearance::path().and_then(|p| Appearance::read_path(&p.with_extension("json.bak")))
                .unwrap_or_else(|_| Appearance { theme: read_appearance(), ..Default::default() }),
            e.kind() != std::io::ErrorKind::NotFound,
        ),
    };
    #[cfg(windows)]
    {state.desktop.autorun=shell_options::registered();}
    prism::bond::load();
    SAVED.replace(state.clone());
    state.resolve_fonts();
    CURRENT.replace(state.clone());
    (state.theme, bad)
}
impl Appearance {
    fn resolve_fonts(&self) {
    let state = self;
    UNAVAILABLE.replace([
        (!fonts::available(&state.ui, false)).then(|| state.ui.clone()),
        (!fonts::available(&state.mono, true)).then(|| state.mono.clone()),
    ]);
    }
}

impl Console {
    fn set_appearance(&mut self, state: Appearance, w: &mut Window, cx: &mut Context<Self>) {
        let old = current();
        if old.ui != state.ui || old.mono != state.mono {
            state.resolve_fonts();
        }
        self.theme_choice = state.theme;
        let saved = state.save();
        self.theme_error = saved.is_err();
        if let Err(e) = saved {
            self.offline.report(format!("外观保存异常 · {e}"), false);
        }
        SAVE_PENDING.set(self.theme_error);
        // Capture row offsets before switching metrics, including inactive sessions.
        let resize = old.spacing != state.spacing
            || old.log_size() != state.log_size()
            || old.mono != state.mono;
        let rows: Vec<_> = self
            .tabs
            .iter()
            .filter(|_| resize)
            .map(|tab| {
                let l = tab.log.read(cx);
                if l.mode == Mode::Flow || l.sim().live() {
                    0
                } else {
                    probe::first_row(l, cx).unwrap_or(0)
                }
            })
            .collect();
        CURRENT.replace(state.clone());
        if prism::effective(old.optics).wallpaper != prism::effective(state.optics).wallpaper
            || old.optics.media_key != state.optics.media_key {
            self.restore_prism(cx);
        }
        if old.optics!=state.optics || old.theme!=state.theme { cx.refresh_windows(); }
        window_motion::set_enabled_from_window(Some(w), windows_motion());
        cx.refresh_windows();
        Palette::apply(
            state.theme,
            appearance(state.theme, w.appearance()),
            Some(w),
            cx,
        );
        if old.ui != state.ui {
            for slot in &self.fits {
                slot.set(Default::default());
            }
        }
        if old.colors != state.colors && !resize {
            for tab in &self.tabs { tab.log.update(cx, |_,cx| cx.notify()); }
        }
        if resize {
            let ts = w.text_system();
            let advance = ts
                .advance(ts.resolve_font(&log_font()), px(log_size()), '0')
                .map_or(log_size() * 0.6, |a| f32::from(a.width));
            self.offline.remeasure(advance);
            for (t, first) in self.tabs.iter().zip(rows) {
                t.log.update(cx, |l, cx| {
                    if old.spacing != state.spacing {
                        l.sim_mut().compact = state.spacing == Some(1);
                    }
                    l.stop_drag();
                    l.advance = advance;
                    let top = l.flow.logical_scroll_top();
                    if l.mode == Mode::Flow {
                        l.flow.reset(if l.filtered() {
                            l.displayed()
                        } else {
                            l.wrap.item(l.displayed())
                        });
                        l.flow.scroll_to(top);
                    } else {
                        l.uniform = UniformListScrollHandle::new();
                        if !l.sim().live() && l.displayed() > 0 {
                            l.uniform.scroll_to_item_strict(first, ScrollStrategy::Top);
                        }
                    }
                    if l.sim().live() {
                        l.publish();
                    }
                    cx.notify()
                });
            }
        }
        cx.notify()
    }
    pub(in crate::desktop) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.open_settings_at(None, cx);
    }
    pub(in crate::desktop) fn open_settings_page(&mut self, page: usize, cx: &mut Context<Self>) {
        self.open_settings_at(Some(page), cx);
    }
    fn open_settings_at(&mut self, page: Option<usize>, cx: &mut Context<Self>) {
        if self
            .settings
            .is_some_and(|h| h.update(cx, |_, w, _| w.activate_window()).is_ok())
        {
            if let Some(index) = page {
                let live = OPEN_SETTINGS.with_borrow(Clone::clone);
                if let Some(view) = live {
                    let _ = view.update(cx, |s, cx| s.change_page(index, cx));
                }
            }
            return;
        }
        let owner = cx.weak_entity();
        let creating = graphics_startup::hold();
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1120.), px(740.)),
                    cx,
                ))),
                window_min_size: Some(size(px(720.), px(520.))),
                ..Default::default()
            },
            cx,
            move |w, cx| {
                graphics_startup::opened(creating, w);
                w.set_window_title(&format!("{} · xSerial {VERSION}",if english(){"Settings"}else{"设置中心"}));
                let h = w.window_handle();
                let weak = owner.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |s, _| s.settings = Some(h));
                });
                let settings = cx.new(|cx| {
                    OPEN_SETTINGS.with_borrow_mut(|slot| *slot = Some(cx.weak_entity()));
                    #[cfg(feature = "motion-bench")]
                    BENCH_SETTINGS.with_borrow_mut(|slot| *slot = Some(cx.weak_entity()));
                    let focus = cx.focus_handle();
                    focus.focus(w, cx);
                    let weak = cx.weak_entity();
                    w.on_window_should_close(cx, move |w, cx| {
                        weak.update(cx, |s: &mut Settings, cx| {
                            if s.picker.open {
                                s.finish_picker(false, w, cx);
                                false
                            } else if s.dirty() {
                                s.request_close(w, cx);
                                false
                            } else {
                                true
                            }
                        })
                        .unwrap_or(true)
                    });
                    let query = cx.new(|cx| InputState::new(w, cx).placeholder(tr("搜索设置")));
                    cx.subscribe(&query, |s: &mut Settings, _, e: &InputEvent, cx| {
                        if matches!(e, InputEvent::Blur | InputEvent::Focus) {
                            cx.notify();
                        }
                        if matches!(e, InputEvent::Change) {
                            s.result = 0;
                            s.matches = rail::results(&s.query.read(cx).value());
                            if !s.query.read(cx).value().is_empty() {
                                s.located = None
                            }
                            s.capture = None;
                            cx.notify()
                        }
                    })
                    .detach();
                    cx.observe_window_activation(w, |s: &mut Settings, w, cx| {
                        if !w.is_window_active() {
                            s.finish_color_drag(w, cx);
                            s.capture = None;
                            cx.notify()
                        }
                    })
                    .detach();
                    let mut view = Settings {
                        query,
                        result: 0,
                        matches: rail::results(""),
                        located: None,
                        history_preview:None,
                        capture: None,
                        rail: Default::default(),
                        hex: cx.new(|cx| InputState::new(w,cx).placeholder("#RRGGBB")),
                        preview: hsv::Preview::new(cx),
                        swatch: 0,
                        backup: backup::Backup::new(),
                        hsv: Default::default(),
                        numbers: Settings::number_fields(w, cx),
                        details: false,
                        closing: false,
                        close_choice: 0,
                        picker: picker::Picker::new(w, cx),
                        owner,
                        prism_demo: Default::default(),
                        draft: current(),
                        applied: current(),
                        focus,
                        note: "",
                    };
                    if let Some(index) = page {
                        view.change_page(index, cx);
                    }
                    view
                });
                cx.new(|_| SettingsFrame(settings))
            },
        )
        .detach_and_log_err(cx)
    }
}
thread_local! {
    static OPEN_SETTINGS: std::cell::RefCell<Option<WeakEntity<Settings>>> = const { std::cell::RefCell::new(None) };
}
pub(super) fn notify_open_settings(cx: &mut App) {
    let live = OPEN_SETTINGS.with_borrow(Clone::clone);
    if let Some(view) = live {
        let _ = view.update(cx, |_, cx| cx.notify());
    }
}
// An outer cache lets GPUI replay the page around a moving color preview.
struct SettingsFrame(Entity<Settings>);
impl Render for SettingsFrame {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone().cached(StyleRefinement::default().size_full())
    }
}

struct Settings {
    query: Entity<InputState>,
    result: usize,
    matches: Vec<usize>,
    located: Option<(usize, Instant)>,
    capture: Option<usize>,
    rail: section_rail::SectionRail,
    hex: Entity<InputState>,
    preview: Entity<hsv::Preview>,
    swatch: usize,
    backup: backup::Backup,
    hsv: hsv::Picker,
    numbers: [Entity<InputState>; 3],
    history_preview: Option<(usize,usize)>,
    details: bool,
    closing: bool,
    close_choice: usize,
    picker: picker::Picker,
    owner: WeakEntity<Console>,
    prism_demo: optics::Demo,
    draft: Appearance,
    applied: Appearance,
    focus: FocusHandle,
    note: &'static str,
}
impl Settings {
    fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        let include_prerelease = self.draft.desktop.beta;
        let Some(generation) = super::super::update::begin_manual_check(include_prerelease) else {
            return;
        };
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_spawn(async move {
                    super::super::update::check_latest(VERSION, include_prerelease)
                })
                .await;
            super::super::update::finish_check(generation, res);
            let _ = weak.update(cx, |s, cx| {
                let _ = s.owner.update(cx, |_, cx| cx.notify());
                cx.notify();
            });
        })
        .detach();
    }
    fn open_release_page(&mut self, url: String, cx: &mut Context<Self>) {
        let safe = super::super::update::safe_release_url(&url);
        super::super::update::allow_browser_foreground();
        let target = safe.clone();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_spawn(async move {
                    std::thread::spawn(move || super::super::update::open_release_url(&target))
                        .join()
                        .unwrap_or_else(|_| Err("浏览器打开线程异常".into()))
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                match res {
                    Ok(()) => {
                        s.note = "已在浏览器中打开发布页";
                    }
                    Err(_) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(safe));
                        s.note = "打开浏览器失败，已复制发布页链接";
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn dirty(&self) -> bool {
        self.backup.pending() || self.draft != self.applied || SAVE_PENDING.get()
    }
    fn request_close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.finish_color_drag(w, cx);
        self.capture = None;
        if self.dirty() {
            self.close_choice = 0;
            self.closing = true;
            self.focus.focus(w, cx);
            cx.notify()
        } else {
            w.remove_window()
        }
    }
    fn apply(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.draft.valid() {
            return;
        }
        let result = self.owner.update(cx, |app, cx| {
            #[cfg(windows)]
            let changed=self.draft.desktop.autorun!=self.applied.desktop.autorun;
            #[cfg(windows)]
            if changed{shell_options::register(self.draft.desktop.autorun)?;}
            if let Err(error)=self.backup.commit(app,cx){
                #[cfg(windows)]
                if changed{shell_options::register(self.applied.desktop.autorun)?;}
                return Err(error);
            }
            let wall=(prism::effective(self.draft.optics).wallpaper,self.draft.optics.media_key);
            if wall.0!=0 && wall != (prism::effective(self.applied.optics).wallpaper,self.applied.optics.media_key) {
                let recent=Rc::make_mut(&mut self.draft.recent_walls);
                recent.retain(|e|*e!=wall);
                recent.insert(0,wall);
                recent.truncate(12);
            }
            app.set_appearance(self.draft.clone(), w, cx);
            Ok::<bool,&'static str>(app.theme_error)
        });
        self.note = match result {
            Ok(Err(message))=>{self.note=message;self.closing=false;cx.notify();return;}
            Ok(Ok(false)) => "已应用并保存",
            Ok(Ok(true)) => "已临时应用，保存失败，可重试",
            Err(_) => "应用失败，主窗口已关闭",
        };
        let prev_beta = self.applied.desktop.beta;
        self.applied = current();
        if self.applied.desktop.beta != prev_beta {
            super::super::update::on_channel_changed(self.applied.desktop.beta);
            let _ = self.owner.update(cx, |_, cx| cx.notify());
        }
        if self.closing && matches!(result, Ok(Ok(false))) {
            w.remove_window();
            return;
        }
        self.closing = false;
        cx.notify();
    }
    fn select<F: Fn(&mut Appearance, usize) + Copy + 'static>(
        &self,
        id: &'static str,
        values: Vec<String>,
        index: usize,
        change: F,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<F> {
        let owner = cx.weak_entity();
        let trigger = widgets::plain(id, Palette::settings(cx))
            .w(widgets::font_size(184.).max(px(164.)))
            .justify_between()
            .label(values[index].clone());
        select::picker(trigger, values, index, 184., move |i, _, cx| {
            let _ = owner.update(cx, |s, cx| {
                if !s.closing {
                    change(&mut s.draft, i);
                    s.note = "";
                    cx.notify()
                }
            });
        })
        .palette(Palette::settings(cx))
    }
}
#[cfg(feature = "motion-bench")]
thread_local! {
    static BENCH_SETTINGS: std::cell::RefCell<Option<WeakEntity<Settings>>> = const {std::cell::RefCell::new(None)};
}
#[cfg(feature = "motion-bench")]
pub(in crate::desktop) fn bench_change(index: usize, cx: &mut App) {
    let view = BENCH_SETTINGS
        .with_borrow(Clone::clone)
        .expect("settings window");
    view.update(cx, |s, cx| s.change_page([0, 1, 5, 4][index], cx))
        .expect("settings page");
}
impl Render for Settings {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "motion-bench")]
        let begin = Instant::now();
        let p = Palette::settings(cx);
        let applied = current();
        if self.applied != applied {
            if self.draft.theme == self.applied.theme {
                self.draft.theme = applied.theme;
            }
            self.applied = applied;
            self.note = "";
        }
        self.prism_demo.scene.take();
        let body = self.section_page(p, w, cx);
        let d = &self.draft;
        let conflict = !keys_valid(d.keys);
        let typing_number = self.hex.read(cx).focus_handle(cx).is_focused(w) || self
            .numbers
            .iter()
            .any(|n| n.read(cx).focus_handle(cx).is_focused(w));
        let searching = self.query.read(cx).focus_handle(cx).is_focused(w);
        let search_entity = self.query.clone();
        let composer = type_search::composer_element(
            self.query.clone(),
            !self.picker.open
                && !self.closing
                && self.capture.is_none()
                && !searching
                && !typing_number,
            move |w, cx| {
                search_entity.update(cx, |state, cx| state.focus(w, cx));
            },
        );
        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.panel)
            .when((d.theme>=3 || d.optics.host_effects) && d.optics.mode!=0, |root| {
                let opts=prism::effective(d.optics);
                root.child(prism::Scene::settings(opts,optics::preview_preset(d,w),cx.entity_id(),w,cx).view())
                // Section labels and the navigation rail sit directly above the wallpaper.
                .child(div().absolute().inset_0().bg(p.panel.opacity(if opts.material==2 {1.} else {0.86})))
        })
            .text_color(p.ink)
            .font(current().face(false))
            .text_size(px(current().size()))
            .line_height(px((current().size() * 1.45).round()))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::settings_key))
            .children(composer)
            .child(select::host(w, cx))
            .child(div().flex_1().min_h_0().pt(px(12.)).child(body))
            .child(
                row()
                    .px_4()
                    .gap_2()
                    .h(px(54.))
                    .flex_shrink_0()
                    .bg(p.bg)
                    .border_t_1()
                    .border_color(p.edge)
                    .child(
                        btn("reset", tr("恢复默认")).on_click(cx.listener(|s, _, w, cx| {
                            s.capture = None;
                            s.backup.discard();
                            s.draft = Appearance::default();
                            s.draft.desktop.autorun=s.applied.desktop.autorun;
                            s.history_preview=None;
                            s.hex.update(cx, |v,cx| v.set_value("", w, cx));
                            s.sync_numbers(w, cx);
                            s.note = "";
                            cx.notify()
                        })),
                    )
                    .child(spacer())
                    .child(
                        div()
                            .text_size(widgets::font_size(12.))
                            .text_color(if conflict || self.note.contains("失败") {
                                p.bad
                            } else {
                                p.sub
                            })
                            .child(if conflict {
                                "快捷键重复，请调整".to_string()
                            } else if SAVE_PENDING.get() {
                                "已临时应用，保存失败，可重试".into()
                            } else if self.capture.is_some() && self.note.is_empty() {
                                "按下快捷键".into()
                            } else if *d != self.applied && self.note.is_empty() {
                                format!("{} {}", rail::changes(d, &self.applied),if english(){"pending"}else{"项未应用"})
                            } else {
                                tr(self.note).to_string()
                            }),
                    )
                    .child(
                        btn("close", if english(){"Close"}else{"关闭"})
                            .on_click(cx.listener(|s, _, w, cx| s.request_close(w, cx))),
                    )
                    .child(
                        Button::new("apply")
                            .disabled(conflict || !self.dirty() || self.capture.is_some())
                            .min_w(px(88.))
                            .primary()
                            .when(!conflict && self.dirty() && self.capture.is_none(), |b| {
                                b.bg(p.accent).border_color(p.accent)
                            })
                            .label(if SAVE_PENDING.get() {
                                tr("重试保存")
                            } else {
                                tr("应用")
                            })
                            .on_click(cx.listener(|s, _, w, cx| s.apply(w, cx))),
                    ),
            );
        let viewport = w.viewport_size();
        let fonts = self.picker.open && !self.closing;
        let mut host = dialogs::Host::new();
        host.present(
                "font-pose",
                fonts.then_some(&()),
                w,
                cx,
                |_, cx| {
                    dialogs::scrim().child(self.font_browser(
                        p,
                        f32::from(viewport.height),
                        f32::from(viewport.width),
                        cx,
                    ))
                },
            );
        host.present(
            "preferences-pose",
            self.closing.then_some(&()),
            w,
            cx,
            |_, cx| {
                dialogs::scrim().child(
                    dialogs::card(p, 440.)
                        .child(tr("关闭设置中心？"))
                        .child(if SAVE_PENDING.get() {
                            "临时设置尚未保存。放弃后本次运行仍保留已应用的效果。"
                        } else {
                            tr("有未应用的修改，关闭前是否保存？")
                        })
                        .child(
                            row()
                                .gap_2()
                                .child(
                                    btn("discard-settings", tr("放弃并关闭"))
                                        .when(self.close_choice == 2, |b| {
                                            b.outline().border_color(p.accent)
                                        })
                                        .on_click(|_, w, _| w.remove_window()),
                                )
                                .child(spacer())
                                .child(
                                    btn("cancel-settings",tr("取消"))
                                        .outline()
                                        .when(self.close_choice == 0, |b| {
                                            b.border_2().border_color(p.accent)
                                        })
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            s.closing = false;
                                            cx.notify()
                                        })),
                                )
                                .child(
                                    btn("save-settings", tr("应用并关闭"))
                                        .primary()
                                        .when(!conflict, |b| b.bg(p.accent).border_color(p.accent))
                                        .when(self.close_choice == 1, |b| {
                                            b.border_2().border_color(p.ink)
                                        })
                                        .disabled(conflict)
                                        .on_click(cx.listener(|s, _, w, cx| s.apply(w, cx))),
                                ),
                        ),
                )
            },
        );
        let root = self.track_picker(host.finish(root,p,w,cx),cx);
        let root = self.track_optics(root,cx);
        #[cfg(feature = "motion-bench")]
        let root = root.child(
            canvas(
                |_, _, _| (),
                move |_, _, _, _| motion_bench::paint(begin, true),
            )
            .absolute()
            .size_0(),
        );
        root
    }
}
