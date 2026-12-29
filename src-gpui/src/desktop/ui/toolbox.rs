use super::*;
mod browser;
mod integration;

fn title(s: &'static str) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(15.))
        .child(s)
}
fn label(s: impl Into<SharedString>, p: Palette) -> Div {
    div().text_color(p.sub).child(s.into())
}
fn copy(text: String, cx: &mut Context<Toolbox>) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    let o = settings::current().optics;
    if theme::prism_enabled() && o.mode != 0 && o.companion != 0 {
        prism::bond::reward([prism::bond::worker(o.team()), 0, 0, 0], prism::bond::Event::Copy, cx);
    }
    cx.notify();
}
fn copy_button(
    id: &'static str,
    name: &'static str,
    value: String,
    cx: &Context<Toolbox>,
) -> Button {
    btn(id, name)
        .icon(icon(I::Copy))
        .tooltip(value.clone())
        .on_click(cx.listener(move |s, _, _, cx| {
            copy(value.clone(), cx);
            s.note = "已复制到剪贴板".into();
            s.error = false;
        }))
}
struct Scan {
    report: Report,
    all: Arc<Vec<u16>>,
    changed: Arc<Vec<u16>>,
    stats: [usize; 4],
    only_changes: bool,
    scroll: UniformListScrollHandle,
}
impl Scan {
    fn new(report: Report) -> Self {
        let (changed, stats) = differences(&report.profile, report.previous.as_deref());
        let mut all = changed.clone();
        all.extend(
            report
                .profile
                .templates
                .keys()
                .copied()
                .filter(|id| change(&report.profile, report.previous.as_deref(), *id).is_empty()),
        );
        Self {
            report,
            all: Arc::new(all),
            changed: Arc::new(changed),
            stats,
            only_changes: false,
            scroll: Default::default(),
        }
    }
}
const CHANGES: [&str; 4] = ["新增", "位置", "变更", "移除"];
fn differences(profile: &Profile, base: Option<&Profile>) -> (Vec<u16>, [usize; 4]) {
    let mut ids = std::collections::BTreeSet::from_iter(profile.templates.keys().copied());
    if let Some(b) = base {
        ids.extend(b.templates.keys().copied())
    }
    let mut stats = [0; 4];
    let mut rows = Vec::new();
    for id in ids {
        let flag = change(profile, base, id);
        if let Some(i) = CHANGES.iter().position(|c| *c == flag) {
            stats[i] += 1;
            rows.push((i, id))
        }
    }
    rows.sort_unstable();
    (rows.into_iter().map(|(_, id)| id).collect(), stats)
}
use std::path::PathBuf;
use xlog::{Profile, Project, Report};

impl Console {
    pub(in crate::desktop) fn open_toolbox(&mut self, cx: &mut Context<Self>) {
        if self
            .toolbox
            .is_some_and(|h| h.update(cx, |_, w, _| w.activate_window()).is_ok())
        {
            return;
        }
        let owner = cx.weak_entity();
        let log = self.log().entity_id();
        let name = self.tab().target();
        let creating = graphics_startup::hold();

        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1000.), px(724.)),
                    cx,
                ))),
                window_min_size: Some(size(px(780.), px(540.))),
                ..Default::default()
            },
            cx,
            move |w, cx| {
                graphics_startup::opened(creating, w);
                w.set_window_title(&format!("Trice 工具箱 · xSerial {VERSION}"));
                let handle = w.window_handle();
                let weak = owner.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |s, cx| {
                        s.toolbox = Some(handle);
                        cx.notify();
                    });
                });
                cx.new(|cx| Toolbox::new(w, cx, owner, log, name))
            },
        )
        .detach_and_log_err(cx)
    }
}

#[derive(Clone, PartialEq)]
struct Target {
    name: String,
    kind: &'static str,
    epoch: u64,
    manual: Option<String>,
    received: Option<String>,
    changed: bool,
    connected: bool,
}
impl Target {
    fn from(t: &Tab, cx: &App) -> Self {
        Self {
            name: t.target(),
            kind: match t.serial.kind {
                Kind::Demo => "模拟",
                Kind::Physical => "串口",
                Kind::Pair => "虚拟对连",
                Kind::Network => "网络",
            },
            epoch: t.trice.generation,
            manual: t.trice.manual.as_ref().map(|p| p.build.clone()),
            received: t.trice.received.clone(),
            changed: t.trice.changed,
            connected: t.log.read(cx).sim().connected,
        }
    }
}
struct Toolbox {
    owner: WeakEntity<Console>,
    log: EntityId,
    name: String,
    target: Option<Target>,
    confirm: Option<(EntityId, Target, String)>,

    inputs: [Entity<InputState>; 3],
    search: Entity<InputState>,
    page: usize,
    ide: usize,
    busy: bool,
    error: bool,
    note: String,
    ready: Option<(Project, String)>,
    preview_only: bool,
    profile: Option<Arc<Profile>>,
    base: Option<Arc<Profile>>,
    versions: Vec<(String, String)>,
    scan: Option<Scan>,
    control: Option<Arc<xlog::BuildControl>>,
    cancelling: bool,
    checked: Option<String>,
    example: bool,
    choice: usize,
    levels: Vec<(String, usize)>,
    stats: [usize; 4],
    selected: Option<u16>,
    details: bool,
    focus: FocusHandle,
    diff: bool,
    rows: Arc<Vec<u16>>,
    scroll: UniformListScrollHandle,
}
enum Outcome {
    Build(Report, Project),
    Loaded(Arc<Profile>, bool),
    Imported(Arc<Profile>, bool),
    Versions,
    Checked(String),
}
impl Toolbox {
    fn new(
        w: &mut Window,
        cx: &mut Context<Self>,
        owner: WeakEntity<Console>,
        log: EntityId,
        name: String,
    ) -> Self {
        let inputs = [
            "选择含 Trice 调用的 C/C++ 目录",
            "选择独立输出目录",
            "官方 Trice 2.0.0 可执行文件",
        ]
        .map(|hint| cx.new(|cx| InputState::new(w, cx).placeholder(hint)));
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("查 ID、等级、模板、文件"));
        for input in &inputs {
            cx.subscribe(input, |s, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    s.ready = None;
                    s.checked = None;
                    s.confirm = None;
                    if s.scan.take().is_some() {
                        s.note = "工程配置已更改 · 请重新扫描".into();
                        s.error = false;
                    }
                    if s.preview_only {
                        s.profile = None;
                        s.base = None;
                        s.rows = Arc::default();
                        s.preview_only = false;
                        s.diff = false;
                    }
                    cx.notify()
                }
            })
            .detach()
        }
        cx.subscribe(&search, |s, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                s.filter(cx)
            }
        })
        .detach();
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |s, cx| {
                if s.busy {
                    s.note = "正在处理，请等待任务结束再关闭".into();
                    cx.notify();
                }
                !s.busy
            })
            .unwrap_or(true)
        });
        if let Some(console) = owner.upgrade() {
            cx.observe_in(&console, w, |s, console, w, cx| {
                let app = console.read(cx);
                let jump = app.trice_jump.is_some();
                let next = app
                    .tabs
                    .iter()
                    .find(|t| t.log.entity_id() == s.log && t.target() == s.name)
                    .map(|t| Target::from(t, cx));
                if s.target != next {
                    s.target = next;
                    s.confirm = None;
                    cx.notify();
                }
                if !s.busy && jump {
                    s.take_jump(w, cx);
                }
            })
            .detach();
        }
        let mut s = Self {
            owner,
            log,
            name,
            target: None,
            confirm: None,

            inputs,
            search,
            page: 0,
            ide: 0,
            busy: false,
            error: false,
            note: String::new(),
            ready: None,
            preview_only: false,
            profile: None,
            base: None,
            versions: Vec::new(),
            scan: None,
            control: None,
            cancelling: false,
            checked: None,
            example: false,
            choice: 0,
            levels: Vec::new(),
            stats: [0; 4],
            selected: None,
            details: true,
            focus: cx.focus_handle(),
            diff: false,
            rows: Arc::default(),
            scroll: Default::default(),
        };
        if let Ok(exe) = std::env::current_exe() {
            s.set(2, exe.with_file_name("trice.exe"), w, cx);
            if std::env::args_os().any(|x| x == "--trice-sample") {
                s.set(0, exe.with_file_name("TriceDemo"), w, cx);
                s.set(1, exe.with_file_name("TriceOutput"), w, cx);
            }
        }
        s.focus.focus(w, cx);
        s.task("正在读取版本…", || Ok(Outcome::Versions), cx);
        s
    }
    fn set(&self, i: usize, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        self.inputs[i].update(cx, |f, cx| {
            f.set_value(path.to_string_lossy().into_owned(), w, cx)
        })
    }
    fn project(&self, cx: &App) -> Project {
        let [source, output, tool] = self
            .inputs
            .each_ref()
            .map(|f| PathBuf::from(f.read(cx).value().trim().trim_matches('"')));
        Project {
            source,
            output,
            tool,
        }
    }
    fn pick(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: matches!(i, 2 | 3),
            directories: !matches!(i, 2 | 3),
            multiple: false,
            prompt: Some(
                [
                    "选择源码目录",
                    "选择输出目录",
                    "选择可信的 trice.exe",
                    "选择 til.json、li.json、manifest.json 或 XLOG",
                    "选择已生成工程的输出目录（包含 current）",
                ][i]
                    .into(),
            ),
        });
        self.busy = true;
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let path = dialog.await;
            let restored = if i == 4
                && let Ok(Ok(Some(files))) = &path
                && let [dir] = files.as_slice()
            {
                let dir = dir.clone();
                Some(
                    cx.background_spawn(async move { Project::reopen(&dir) })
                        .await,
                )
            } else {
                None
            };
            let _ = weak.update_in(cx, |s, w, cx| {
                s.busy = false;
                match path {
                    Ok(Ok(Some(files))) if files.len() == 1 => {
                        let path = files[0].clone();
                        if i == 4 {
                            match restored {
                                Some(Ok((src, p))) => {
                                    s.set(0, src, w, cx);
                                    s.set(1, path, w, cx);
                                    s.scan = None;
                                    s.checked = None;
                                    s.confirm = None;
                                    s.choice = 0;
                                    s.profile = Some(p);
                                    s.base = None;
                                    s.diff = false;
                                    s.preview_only = false;
                                    s.ready = None;
                                    s.note =
                                        "已恢复工程路径和上次字典 · 请核对本机 Trice 工具".into();
                                    s.error = false;
                                    s.filter(cx);
                                }
                                _ => {
                                    s.error = true;
                                    s.note = "未找到有效工程，请选择包含 current 的输出目录".into()
                                }
                            }
                        } else if i == 3 {
                            s.task(
                                "正在校验字典…",
                                move || {
                                    let (profile, standalone) = xlog::import(&path)?;
                                    Ok(Outcome::Imported(profile, standalone))
                                },
                                cx,
                            )
                        } else {
                            s.set(i, path, w, cx)
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => {
                        s.error = true;
                        s.note = "无法选择路径，请重试".into()
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn task(
        &mut self,
        label: &str,
        job: impl FnOnce() -> anyhow::Result<Outcome> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.confirm = None;
        self.error = false;
        self.note = label.into();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let (result, versions) = cx
                .background_spawn(async move { (job(), xlog::versions()) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                let building = s.control.take().is_some();
                s.cancelling = false;
                s.confirm = None;
                s.note.clear();
                match result {
                    Ok(Outcome::Build(r, project)) => {
                        s.note = format!(
                            "{} · 扫描 {} 个文件 · 修改 {} 个副本 · {} 个 ID（新增 {}）",
                            if r.published {
                                "已生成并登记"
                            } else {
                                "预览完成"
                            },
                            r.files,
                            r.changed,
                            r.profile.templates.len(),
                            r.added
                        );
                        s.ready = (!r.published).then(|| (project, r.profile.build.clone()));
                        s.preview_only = !r.published;
                        s.choice = 0;
                        s.profile = Some(r.profile.clone());
                        s.base = r.previous.clone();
                        if r.published {
                            s.checked = Some(r.profile.build.clone())
                        }
                        let published = r.published;
                        s.scan = Some(Scan::new(r));
                        s.diff = false;
                        if published {
                            let id = s
                                .scan
                                .as_ref()
                                .expect("just completed")
                                .report
                                .profile
                                .build
                                .clone();
                            let _ = s
                                .owner
                                .update(cx, |app, cx| app.dictionary_registered(&id, cx));
                        }
                    }
                    Ok(Outcome::Imported(p, standalone)) => {
                        if !standalone {
                            let _ = s
                                .owner
                                .update(cx, |app, cx| app.dictionary_registered(&p.build, cx));
                        }
                        s.choice = 0;
                        s.page = 1;
                        s.base = None;
                        s.diff = false;
                        s.preview_only = false;
                        s.note = if standalone {
                            "已导入独立字典 · 需要手动确认后应用".into()
                        } else {
                            format!(
                                "已登记 {} · 仅自动匹配相同构建，保留手动指定",
                                &p.build[..12]
                            )
                        };
                        s.profile = Some(p);
                    }
                    Ok(Outcome::Loaded(p, base)) => {
                        s.choice = 0;
                        if base {
                            s.base = Some(p);
                            s.diff = true
                        } else {
                            s.profile = Some(p);
                            if !s.diff {
                                s.base = None;
                            }
                            s.preview_only = false;
                            s.note = "正在浏览字典 · 未切换会话版本".into();
                        }
                        s.page = 1;
                    }
                    Ok(Outcome::Versions) => {}
                    Ok(Outcome::Checked(id)) => {
                        s.note = format!("生成文件校验通过 · {} · IDE 配置仍需验证", &id[..12]);
                        s.checked = Some(id);
                    }
                    Err(e) => {
                        s.error = true;
                        if building {
                            s.ready = None;
                        }
                        s.note = format!("{e:#}");
                        if s.note.starts_with("已取消") {
                            s.error = false;
                        }
                    }
                }
                match versions {
                    Ok(v) => s.versions = v,
                    Err(e) => {
                        s.error = true;
                        s.note.push_str(&format!("  版本库读取失败 · {e}"))
                    }
                }
                s.filter(cx);
                if let Some(app) = s.owner.upgrade()
                    && app.read(cx).trice_jump.is_some()
                {
                    app.update(cx, |_, cx| cx.notify());
                }
            });
        })
        .detach()
    }
    fn build(&mut self, publish: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let project = self.project(cx);
        let expected = self
            .ready
            .as_ref()
            .filter(|(p, _)| publish && *p == project)
            .map(|(_, id)| id.clone());
        if publish && expected.is_none() {
            return;
        }
        self.ready = None;
        self.scan = None;
        self.checked = None;
        if self.preview_only {
            self.profile = None;
            self.preview_only = false;
            self.base = None;
        }
        let control = Arc::new(xlog::BuildControl::default());
        self.control = Some(control.clone());
        self.task(
            if publish {
                "正在生成并登记…"
            } else {
                "正在扫描源码副本…"
            },
            move || {
                let r = project.run(publish, expected.as_deref(), &control)?;
                Ok(Outcome::Build(r, project))
            },
            cx,
        )
    }
    fn target_menu(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let owner = self.owner.clone();
        let weak = cx.weak_entity();
        let current = self.log;
        let label = self.target.as_ref().map_or_else(
            || format!("{} · 目标失效", self.name),
            |t| format!("{} · {}", t.name, t.kind),
        );
        row()
            .gap_2()
            .child(led(if self.target.as_ref().is_some_and(|t| t.connected) {
                p.good
            } else {
                p.sub
            }))
            .child(
                btn("target", label)
                    .outline()
                    .dropdown_caret(true)
                    .disabled(self.busy)
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, cx| {
                        let Some(app) = owner.upgrade() else {
                            return menu;
                        };
                        for tab in &app.read(cx).tabs {
                            let weak = weak.clone();
                            let id = tab.log.entity_id();
                            let t = Target::from(tab, cx);
                            menu = menu.item(
                                PopupMenuItem::new(format!(
                                    "{} · {} · {}",
                                    t.name,
                                    t.kind,
                                    if t.connected {
                                        "已连接"
                                    } else {
                                        "未连接"
                                    }
                                ))
                                .checked(id == current)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |s, cx| {
                                        if s.busy {
                                            return;
                                        }
                                        let fresh = s.owner.upgrade().and_then(|app| {
                                            app.read(cx)
                                                .tabs
                                                .iter()
                                                .find(|tab| {
                                                    tab.log.entity_id() == id
                                                        && tab.target() == t.name
                                                })
                                                .map(|tab| Target::from(tab, cx))
                                        });
                                        s.confirm = None;
                                        if fresh.is_none() {
                                            s.error = true;
                                            s.note = "所选会话已关闭或已改变，请重新选择".into();
                                            cx.notify();
                                            return;
                                        }
                                        s.log = id;
                                        s.name = t.name.clone();
                                        s.target = fresh;
                                        s.note = format!("目标已切换到 {} · 未更换字典", s.name);
                                        s.error = false;
                                        cx.notify()
                                    });
                                }),
                            );
                        }
                        menu
                    }),
            )
    }
    fn apply(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(target) = self.target.clone() else {
            return;
        };
        let mut choice = None;
        if manual {
            let Some(p) = self.profile.clone().filter(|_| !self.preview_only) else {
                return;
            };
            let stamp = (self.log, target.clone(), p.build.clone());
            if self.confirm.as_ref() != Some(&stamp) {
                self.confirm = Some(stamp);
                cx.notify();
                return;
            }
            choice = Some(p);
        }
        self.confirm = None;
        let id = self.log;
        let result = self
            .owner
            .update(cx, move |s, cx| {
                let t = s
                    .tabs
                    .iter_mut()
                    .find(|t| t.log.entity_id() == id)
                    .ok_or_else(|| anyhow::anyhow!("目标会话已关闭"))?;
                anyhow::ensure!(
                    Target::from(t, cx) == target,
                    "目标状态已变化，请重新选择会话"
                );
                t.trice.select(choice)?;
                cx.notify();
                Ok::<_, anyhow::Error>(())
            })
            .and_then(|r| r);
        self.error = result.is_err();
        self.note = match result {
            Ok(()) => format!(
                "{} · {}",
                self.name,
                if manual {
                    "已指定字典"
                } else {
                    "已启用自动匹配"
                }
            ),
            Err(e) => e.to_string(),
        };
        cx.notify()
    }
}
fn change(p: &Profile, base: Option<&Profile>, id: u16) -> &'static str {
    let Some(b) = base else { return "新增" };
    match (p.templates.get(&id), b.templates.get(&id)) {
        (Some(_), None) => "新增",
        (None, Some(_)) => "移除",
        (a, before) if a != before => "变更",
        _ if p.locations.get(&id) != b.locations.get(&id) => "位置",
        _ => "",
    }
}
impl Toolbox {
    fn form(&self, p: Palette, w: &Window, cx: &Context<Self>) -> Div {
        let compact = w.viewport_size().height < px(640.);
        let mut top = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .px_5()
            .gap_2()
            .py_2()
            .child(
                row().h_8().child(title("工程配置")).child(spacer()).child(
                    btn("restore", "打开已有工程…")
                        .icon(icon(I::FolderOpen))
                        .text_color(p.accent)
                        .disabled(self.busy)
                        .tooltip("选择包含 current 的输出目录")
                        .on_click(cx.listener(|s, _, w, cx| s.pick(4, w, cx))),
                ),
            );
        for (i, name) in ["源码目录", "输出目录", "Trice CLI"]
            .into_iter()
            .enumerate()
        {
            top = top.child(
                row()
                    .h_8()
                    .gap_3()
                    .child(label(name, p).w(px(75.)))
                    .when(i == 2 && self.scan.is_some(), |r| {
                        r.child(div().text_color(p.good).child("✓ 已运行"))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(widgets::input(&self.inputs[i]).disabled(self.busy)),
                    )
                    .child(
                        btn(("path", i), if i == 2 { "更换…" } else { "浏览…" })
                            .icon(icon(I::FolderOpen))
                            .outline()
                            .w_20()
                            .disabled(self.busy)
                            .on_click(cx.listener(move |s, _, w, cx| s.pick(i, w, cx))),
                    ),
            );
        }
        let ready = self.ready.is_some();
        top = top.child(
            row()
                .h_10()
                .gap_2()
                .child(
                    label(
                        "扫描运行所选工具，仅修改副本。请使用可信的 Trice 2.0.0。",
                        p,
                    )
                    .text_size(px(12.))
                    .min_w_0()
                    .truncate(),
                )
                .child(spacer())
                .child(
                    Button::new("preview")
                        .small()
                        .icon(icon(I::RefreshCw))
                        .label(if self.scan.is_some() {
                            "重新扫描"
                        } else {
                            "扫描并预览"
                        })
                        .when_else(ready, |b| b.outline(), |b| b.primary())
                        .disabled(self.busy)
                        .on_click(cx.listener(|s, _, _, cx| s.build(false, cx))),
                )
                .child(
                    crate::desktop::ui::widgets::action("publish")
                        .small()
                        .label("生成 ID 和字典")
                        .when(ready, |b| b.primary())
                        .disabled(!ready || self.busy)
                        .tooltip("生成并登记，保留已有手动字典和暂停状态")
                        .on_click(cx.listener(|s, _, _, cx| s.build(true, cx))),
                ),
        );
        let root = div().flex().flex_col().flex_1().min_h_0().child(top);
        let Some(scan) = &self.scan else {
            return root.child(
                div()
                    .border_t_1()
                    .border_color(p.edge)
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(label(
                        if self.control.is_some() {
                            "正在处理源码副本…"
                        } else {
                            "选择含 Trice 调用的源码目录和独立输出目录，扫描后在此核对 ID 变化。"
                        },
                        p,
                    )),
            );
        };
        let r = &scan.report;
        let ids = if scan.only_changes {
            scan.changed.clone()
        } else {
            scan.all.clone()
        };
        let [new, location, modified, removed] = scan.stats;
        let count = ids.len();
        root.child(
            band(p, if compact { 34. } else { 44. })
                .bg(p.bg)
                .border_t_1()
                .child(title("扫描预览"))
                .child(label(format!("已扫描 {} 个文件", r.files), p))
                .when_some(r.previous.as_ref(), |d, b| {
                    d.child(sep(p))
                        .child(label(format!("基准  {}", &b.build[..12]), p))
                })
                .child(spacer())
                .child(
                    btn("review", "查看完整字典")
                        .text_color(p.accent)
                        .icon(icon(I::ListFilter))
                        .on_click(cx.listener(|s, _, w, cx| {
                            if let Some(a) = &s.scan {
                                s.profile = Some(a.report.profile.clone());
                                s.base = a.report.previous.clone();
                                s.preview_only = !a.report.published;
                                s.diff = false;
                                s.page = 1;
                                s.reset_browser(w, cx);
                            }
                        })),
                ),
        )
        .child(
            band(p, 36.)
                .bg(p.bg)
                .child(format!("字典共 {} 个 ID", r.profile.templates.len()))
                .child(sep(p))
                .child(div().text_color(p.good).child(format!("新增  {new}")))
                .child(
                    div()
                        .ml_3()
                        .text_color(p.blue)
                        .child(format!("位置变化  {location}")),
                )
                .child(label(format!("模板变更  {modified}     移除  {removed}"), p).ml_3())
                .child(spacer())
                .child(
                    mark(btn("scan-diff", "仅看差异"), scan.only_changes, p).on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(a) = s.scan.as_mut() {
                                a.only_changes = !a.only_changes;
                                a.scroll = Default::default();
                                cx.notify()
                            }
                        },
                    )),
                ),
        )
        .child(self.table(p, w, cx, Some((scan, ids))))
        .when(!compact, |d| {
            d.child(
                band(p, 34.)
                    .bg(p.bg)
                    .text_size(px(12.))
                    .text_color(p.sub)
                    .child(format!("显示 {count} / {} 条 · 变更项优先", scan.all.len()))
                    .child(spacer())
                    .child("字典包含历史保留的 ID"),
            )
        })
    }
}

impl Render for Toolbox {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let pr = self.project(cx);
        let project = pr
            .source
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("选择工程");
        let mut head = band(p, 46.)
            .child(
                btn("project", project.chars().take(16).collect::<String>())
                    .icon(icon(I::FolderOpen))
                    .tooltip("打开已有工程 · 选择上次输出目录")
                    .disabled(self.busy)
                    .on_click(cx.listener(|s, _, w, cx| s.pick(4, w, cx))),
            )
            .child(sep(p));
        for (i, title) in ["工程与生成", "字典与 ID", "编译集成"]
            .into_iter()
            .enumerate()
        {
            head = head.child(mark(btn(("page", i), title), self.page == i, p).on_click(
                cx.listener(move |s, _, w, cx| {
                    s.confirm = None;
                    if s.page != i && !s.error && !s.busy {
                        s.note.clear()
                    }
                    s.page = i;
                    s.focus.focus(w, cx);
                    cx.notify()
                }),
            ));
        }
        head = head
            .child(spacer())
            .when(w.viewport_size().width >= px(890.), |r| {
                r.child(label("目标会话", p).text_size(px(12.)))
            })
            .child(self.target_menu(p, cx));
        let transition = fade::begin_page_fade("toolbox-page-fade", self.page, 140, w, cx);
        let render_page = |page, w: &mut Window| match page {
            0 => self.form(p, w, cx),
            1 => self.browser(p, w, cx),
            _ => self.integration(p, cx),
        };
        let body = if let Some(transition) = transition {
            let outgoing = transition.previous.map(|prev| render_page(prev, w));
            let current = render_page(self.page, w);
            fade::compose_page_fade(current, outgoing, transition)
        } else {
            render_page(self.page, w).into_any_element()
        };
        let searching = self.search.read(cx).focus_handle(cx).is_focused(w);
        let search_entity = self.search.clone();
        let composer = type_search::composer_element(
            self.search.clone(),
            self.page == 1 && !self.busy && self.confirm.is_none() && !searching,
            move |w, cx| {
                search_entity.update(cx, |state, cx| state.focus(w, cx));
            },
        );
        let msg = if self.note.is_empty() {
            format!(
                "{} 个已登记版本    ·    Ctrl+F 搜索 ID",
                self.versions.len()
            )
        } else {
            self.note.clone()
        };
        let hint = msg.clone();
        let foot = band(p, 36.)
            .border_t_1()
            .text_size(px(12.))
            .child(
                div()
                    .id("status")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if self.error { p.bad } else { p.sub })
                    .child(msg.clone())
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    }),
            )
            .when(self.error, |r| {
                r.child(
                    tool("copy-error", I::Copy, "复制完整错误")
                        .on_click(cx.listener(move |_, _, _, cx| copy(msg.clone(), cx))),
                )
            })
            .when(self.control.is_some(), |r| {
                r.child(
                    btn("cancel", "取消")
                        .disabled(self.cancelling)
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(c) = &s.control {
                                s.cancelling = true;
                                s.note = if c.cancel() {
                                    "正在取消，请稍候…"
                                } else {
                                    "正在完成发布，暂不能取消"
                                }
                                .into();
                                cx.notify()
                            }
                        })),
                )
            })
            .when(
                !self.busy && !self.error && self.page == 1 && w.viewport_size().width >= px(895.),
                |r| r.child(label("↑ ↓ 选择     Ctrl+C 复制     Esc 收起详情", p)),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.ink)
            .font(settings::current().face(false))
            .text_size(px(settings::current().size()))
            .line_height(px((settings::current().size() * 1.45).round()))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .children(composer)
            .child(menus::host(w,cx))
            .child(head)
            .child(div().flex_1().min_h_0().w_full().flex().child(body))
            .child(foot)
    }
}
