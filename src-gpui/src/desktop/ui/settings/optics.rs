//! Draft-only controls. Decode media before changing the active wallpaper.
use super::*;
use gpui_kit::component::switch::Switch;
struct MemberDrag(usize);

fn reorder_member(a: &mut prism::Optics, member: usize, to: usize) {
    let mut ids = a.team();
    let Some(from) = ids.iter().position(|id| *id == member) else {
        return;
    };
    if from == to || ids.get(to).copied().unwrap_or(0) == 0 {
        return;
    }
    if from < to {
        ids[from..=to].rotate_left(1)
    } else {
        ids[to..=from].rotate_right(1)
    }
    a.companion = ids[0];
    a.lineup.copy_from_slice(&ids[1..]);
    a.party = 3;
}
#[derive(Default)]
pub(super) struct Demo {
    pub(super) scene: std::cell::RefCell<Option<prism::Scene>>,
    stage_open: bool,
    act: usize,
    inspect: prism_core::companion::Inspector,
    gallery: usize,
    confirm: Option<u64>,
    drag: Option<(Bounds<Pixels>, u8, u8, fn(&mut prism::Optics, u8))>,
    epoch: u64,
    job: usize,
    result: usize,
    running: bool,
}
impl Demo {
    fn task(&self) -> prism::Task {
        let mut task = prism::Task::default();
        task.0[self.job] = (self.epoch, self.running, !self.running && self.result == 0);
        task.1[self.job] = self.result == 1;
        task
    }
}
impl Settings {
    pub(super) fn track_optics(&self, root: Div, cx: &Context<Self>) -> Div {
        root.on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
            if s.prism_demo.drag.is_some() {
                if e.pressed_button == Some(MouseButton::Left) && !s.closing && !s.picker.open {
                    s.slide(e.position.x, cx);
                } else {
                    s.prism_demo.drag = None
                }
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|s, _, _, _| s.prism_demo.drag = None),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|s, _, _, _| s.prism_demo.drag = None),
        )
    }
    fn slide(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if let Some((b, min, max, set)) = self.prism_demo.drag {
            let t = ((x - b.origin.x) / b.size.width.max(px(1.))).clamp(0., 1.);
            let before = self.draft.optics;
            set(
                &mut self.draft.optics,
                min + (t * f32::from(max - min)).round() as u8,
            );
            if before != self.draft.optics {
                self.note = "";
                cx.notify()
            }
            cx.stop_propagation()
        }
    }
    fn slider(
        &self,
        id: &'static str,
        v: u8,
        min: u8,
        max: u8,
        p: Palette,
        set: fn(&mut prism::Optics, u8),
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let pos = f32::from(v.saturating_sub(min)) / f32::from(max - min);
        let bounds = Rc::new(std::cell::Cell::new(None));
        let measure = bounds.clone();
        div()
            .id(id)
            .relative()
            .w(px(106.))
            .h(px(24.))
            .cursor_pointer()
            .child(
                canvas(move |b, _, _| measure.set(Some(b)), |_, _, _, _| ())
                    .absolute()
                    .inset_0(),
            )
            .child(
                div()
                    .absolute()
                    .top(px(10.))
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(p.edge)
                    .child(div().rounded_full().h_full().w(relative(pos)).bg(p.accent)),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(pos))
                    .ml(px(-6.))
                    .top(px(6.))
                    .size(px(12.))
                    .rounded_full()
                    .bg(p.accent),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if let Some(b) = bounds.get() {
                        s.prism_demo.drag = Some((b, min, max, set));
                        s.slide(e.position.x, cx);
                    }
                }),
            )
    }
}
pub(super) fn preview_preset(draft: &Appearance, w: &Window) -> &'static str {
    let dark = ThemeMode::from(w.appearance()) == ThemeMode::Dark;
    let theme = draft.optics.theme(draft.theme, dark);
    match theme {
        0 if dark => "host-dark",
        2 => "host-dark",
        0 | 1 => "host-light",
        _ => preset_id(theme),
    }
}
type WallPreviews =
    std::collections::HashMap<u64, Option<std::sync::Arc<gpui_kit::gpui::RenderImage>>>;

impl Settings {
    fn play_demo(&mut self, job: usize, result: usize, cx: &mut Context<Self>) {
        self.prism_demo.job = job;
        self.prism_demo.epoch += 1;
        self.prism_demo.result = result;
        self.prism_demo.inspect = Default::default();
        self.prism_demo.running = true;
        let epoch = self.prism_demo.epoch;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2900))
                .await;
            let _ = weak.update(cx, |s, cx| {
                if s.prism_demo.epoch == epoch {
                    s.prism_demo.running = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    // Decode the gallery serially and only while its settings view is mounted.
    // Keep small posters separate from the two-entry full-size playback cache.
    fn thumbnails(&self, w: &mut Window, cx: &mut Context<Self>) -> Entity<WallPreviews> {
        let state = w.use_keyed_state("prism-gallery-posters", cx, |_, cx| {
            cx.on_release(|s: &mut WallPreviews, cx| {
                for img in s.drain().filter_map(|(_, img)| img) {
                    cx.drop_image(img, None);
                }
            })
            .detach();
            WallPreviews::new()
        });
        let mut missing = Vec::new();
        if !state.read(cx).contains_key(&0) {
            missing.push((0, None));
        }
        for (key, path) in self.draft.gallery.iter() {
            if !state.read(cx).contains_key(key) {
                missing.push((*key, Some(path.clone())));
            }
        }
        if !missing.is_empty() {
            state.update(cx, |s, _| {
                for (key, _) in &missing {
                    s.insert(*key, None);
                }
            });
            let cache = state.downgrade();
            cx.spawn(async move |weak, cx| {
                for (key, path) in missing {
                    let poster = cx
                        .background_spawn(async move {
                            let mut pixels = if let Some(path) = path {
                                let (id, film) = prism::import(&path).ok()?;
                                if key != id {
                                    return None;
                                }
                                film.small_poster()
                            } else {
                                if !prism::load_spectrum() {
                                    return None;
                                }
                                (*prism::thumbnail(7, 0)?).clone()
                            };
                            for px in pixels.pixels_mut() {
                                px.0.swap(0, 2);
                            }
                            Some(pixels)
                        })
                        .await;
                    if cache
                        .update(cx, |s, cx| {
                            if let Some(image) = poster {
                                let texture =
                                    gpui_kit::gpui::RenderImage::new(vec![image::Frame::new(
                                        image,
                                    )]);
                                s.insert(key, Some(std::sync::Arc::new(texture)));
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                    if weak.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        state
    }

    pub(super) fn optics_card(
        &self,
        id: usize,
        p: Palette,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> (&'static str, AnyElement, AnyElement) {
        let o = self.draft.optics;
        let still = !o.moving() || cx.reduce_motion() || !optics_motion();
        let mut body = div().w_full().flex().flex_col().gap_2().pt_2();
        macro_rules! line {
            ($label:expr,$control:expr) => {
                body = body.child(
                    row()
                        .w_full()
                        .justify_between()
                        .flex_wrap()
                        .child($label)
                        .child($control),
                )
            };
        }
        macro_rules! pick {
            ($field:ident,$label:literal,$values:expr) => {
                line!(
                    tr($label),
                    self.select(
                        concat!("prism-", stringify!($field)),
                        $values.into_iter().map(|v| tr(v).to_string()).collect(),
                        o.$field,
                        |d, i| d.optics.$field = i,
                        cx
                    )
                )
            };
        }
        macro_rules! switch {
            ($field:ident,$label:literal) => {
                line!(
                    tr($label),
                    Switch::new(concat!("prism-", stringify!($field)))
                        .checked(o.$field)
                        .color(p.accent)
                        .accessibility_label(tr($label))
                        .on_change(cx.listener(|s, v: &bool, _, cx| {
                            s.draft.optics.$field = *v;
                            if stringify!($field) == "winter"
                                && s.draft.optics.winter
                                && !s.draft.optics.coats.contains(&true)
                            {
                                s.draft.optics.coats = [true; 4];
                            }
                            s.note = "";
                            cx.notify()
                        }))
                )
            };
        }
        macro_rules! amount {
            ($field:ident,$label:literal,$values:expr,$unit:literal) => {{
                let steps = $values;
                let (min, max) = (steps[0], steps[steps.len() - 1]);
                let id = concat!("prism-", stringify!($field));
                let mut presets = steps.to_vec();
                if !presets.contains(&o.$field) {
                    presets.push(o.$field);
                    presets.sort_unstable();
                }
                let index = presets.iter().position(|&n| n == o.$field).unwrap();
                let step = |more: bool| {
                    widgets::plain((id, usize::from(more)), p)
                        .label(if more { "＋" } else { "−" })
                        .accessibility_label(format!(
                            "{}{}",
                            if more { "增加" } else { "减少" },
                            $label
                        ))
                        .tooltip(if more { "增加 1" } else { "减少 1" })
                        .disabled(if more {
                            o.$field >= max
                        } else {
                            o.$field <= min
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let v = &mut s.draft.optics.$field;
                            *v = if more {
                                v.saturating_add(1).min(max)
                            } else {
                                v.saturating_sub(1).max(min)
                            };
                            s.note = "";
                            cx.notify();
                        }))
                };
                let values = presets.iter().map(|n| format!("{n}{}", $unit)).collect();
                let mut choices = [0u8; 12];
                choices[..presets.len()].copy_from_slice(&presets);
                line!(
                    tr($label),
                    row()
                        .gap_1()
                        .child(self.slider(
                            concat!("adjust-", stringify!($field)),
                            o.$field,
                            min,
                            max,
                            p,
                            |d, v| d.$field = v,
                            cx
                        ))
                        .child(step(false))
                        .child(self.select(
                            id,
                            values,
                            index,
                            move |d, i| d.optics.$field = choices[i],
                            cx
                        ))
                        .child(step(true))
                );
            }};
        }
        let hint = match id {
            19 => {
                if self.draft.theme < 3 {
                    switch!(host_effects, "普通主题叠加 Prism 光效");
                }
                let prism_active = self.draft.theme >= 3 || o.host_effects;
                if prism_active {
                    pick!(
                        mode,
                        "光效模式",
                        ["关闭", "轻量 · 保留壁纸和伙伴", "完整 · 交互"]
                    );
                }
                if prism_active && o.mode > 0 {
                    line!(
                        tr("强调色"),
                        self.select(
                            "prism-tone",
                            ["跟随主题或壁纸", "钴蓝", "鸢尾", "琥珀", "中性"]
                                .into_iter()
                                .map(|v| tr(v).to_string())
                                .collect(),
                            o.tone,
                            |d, i| {
                                d.optics.tone = i;
                                d.optics.tint = i == 0;
                            },
                            cx
                        )
                    );
                    pick!(material, "材质", ["玻璃", "柔和", "素面"]);
                    #[cfg(windows)]
                    switch!(system_transparency, "跟随系统透明效果");
                    pick!(corner, "圆角", ["小", "标准", "大"]);
                    pick!(title, "标题栏", ["实色", "磨砂", "通透", "沉浸"]);
                    amount!(panel, "面板底色", [0, 20, 40, 56, 76, 90, 100], "%");
                    amount!(log_mask, "日志底色", [78, 82, 86, 90, 95, 100], "%");
                    let preset = preview_preset(&self.draft, w);
                    let (base, paper, ink, accent) =
                        prism::preview_colors(preset, prism::effective(o));
                    let scene =
                        prism::Scene::preview(prism::effective(o), preset, cx.entity_id(), w, cx);
                    self.prism_demo.scene.replace(Some(scene.clone()));
                    let o = prism::effective(o);
                    let opacity = |value: u8| {
                        if o.material == 2 {
                            1.
                        } else {
                            let a = value as f32 / 100.;
                            if o.material == 1 {
                                a + (1. - a) * 0.48
                            } else {
                                a
                            }
                        }
                    };
                    let pane = |label: &'static str, background: Hsla| {
                        div()
                            .bg(background)
                            .px_2()
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .text_color(ink)
                            .child(label)
                    };

                    body = body.child(
                        div()
                            .w_full()
                            .relative()
                            .h(px(112.))
                            .rounded_lg()
                            .overflow_hidden()
                            .child(scene.view())
                            .child(
                                row()
                                    .absolute()
                                    .inset_0()
                                    .p_2()
                                    .gap_2()
                                    .child(
                                        pane(tr("串口设置"), paper.opacity(opacity(o.panel)))
                                            .h_full()
                                            .rounded_md()
                                            .w(px(92.)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .h_full()
                                            .gap_1()
                                            .overflow_hidden()
                                            .child(
                                                pane(
                                                    "RX    50 72 69 73 6D",
                                                    base.opacity(opacity(o.log_mask)),
                                                )
                                                .font(self.draft.face(true))
                                                .rounded_md()
                                                .flex_1(),
                                            )
                                            .child(
                                                pane(
                                                    "输入发送内容…",
                                                    paper.opacity(1. - o.transmission()),
                                                )
                                                .h(px(32.))
                                                .rounded(px(o.radius().min(12.)))
                                                .border_1()
                                                .border_color(accent.opacity(0.55)),
                                            ),
                                    ),
                            ),
                    );
                }
                if !prism_active {
                    "在「外观与阅读」选择 Prism 主题，或开启“普通主题叠加 Prism 光效”后可调整材质与底色。"
                } else if o.mode == 0 {
                    "光效模式已关闭，切换为“轻量”或“完整”后可调整材质、圆角与底色。"
                } else {
                    "在「外观与阅读」切换 Prism 主题后预览，应用后更新主窗口。"
                }
            }
            20 => {
                switch!(ambient, "环境光");
                amount!(intensity, "光效强度", [0, 20, 40, 60, 78, 90, 100], "%");
                pick!(ripple, "空白区字符波纹", ["关闭", "轻柔", "鲜明"]);
                if o.ripple > 0 {
                    switch!(ripple_on_log, "有日志时保持字符波纹");
                }
                pick!(alphabet, "字符集", ["混合", "十六进制", "二进制"]);
                if o.ripple > 0 && o.ripple_on_log {
                    if english() {
                        "Only faint characters appear behind text logs. HEX stays clear."
                    } else {
                        "文本日志仅保留淡化字符，隐藏伙伴和遮罩。HEX 不显示波纹。"
                    }
                } else {
                    "仅在空白文本区显示字符，移入或点击产生波纹。"
                }
            }
            21 => {
                switch!(liquid_glass, "液态玻璃");
                if o.material != 2 && prism::effective(o).material == 2 {
                    body = body.child(div().text_sm().text_color(p.sub).child(if english() {
                        "Windows transparency is off. The input stays opaque. Rim lighting and task flow use their own switches."
                    } else {
                        "Windows 已关闭透明效果，发送框保持不透明。棱镜边光和任务流光可单独开关。"
                    }));
                }
                let refracting = o.liquid_glass && o.mode == 2 && prism::effective(o).material == 0;
                if refracting {
                    amount!(glass, "折射强度", [0, 20, 40, 58, 75, 90, 100], "%");
                    if o.glass > 0 {
                        switch!(linked_glass, "发送框透光随面板和折射强度变化");
                    }
                }
                if !refracting
                    || o.glass == 0
                    || !o.linked_glass
                    || o.material != 0
                    || !o.liquid_glass
                    || o.mode != 2
                {
                    amount!(editor_opacity, "发送框底色", [65, 72, 82, 90, 95, 100], "%");
                }
                switch!(rim, "棱镜边光");
                if refracting && o.glass > 0 {
                    switch!(highlight, "指针高光");
                }
                switch!(flow, "任务流光");
                switch!(task_island, "标题栏任务进度");
                switch!(caret, "平滑光标");
                pick!(
                    code_font,
                    "发送框字体",
                    [
                        "跟随界面",
                        "跟随日志",
                        "Cascadia Mono",
                        "Consolas",
                        "JetBrains Mono",
                        "Fira Code",
                        "本机字体"
                    ]
                );
                if o.code_font == 6 {
                    line!(tr("本机字体"), self.font_target(false, true, cx));
                }
                let mut demos = row().flex_wrap().gap_1().child(tr("本地演示"));
                for (i, label) in ["完成", "停止", "失败"].into_iter().enumerate() {
                    demos = demos.child(
                        widgets::plain(("prism-demo", i), p)
                            .label(tr(label))
                            .disabled(
                                o.mode == 0 || !(o.mode == 2 && !still && o.flow || o.task_island),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| s.play_demo(0, i, cx))),
                    );
                }
                for (job, label) in [
                    (
                        3,
                        if english() {
                            "Recording"
                        } else {
                            "日志录制"
                        },
                    ),
                    (
                        4,
                        if english() {
                            "Auto send"
                        } else {
                            "定时发送"
                        },
                    ),
                ] {
                    demos = demos.child(
                        widgets::plain(("prism-demo", job), p)
                            .label(label)
                            .disabled(
                                o.mode == 0 || !(o.mode == 2 && !still && o.flow || o.task_island),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| s.play_demo(job, 1, cx))),
                    );
                }
                body = body.child(demos);
                let task = self.prism_demo.task();
                let opts = prism::effective(o);
                let preset = preview_preset(&self.draft, w);
                let (chip, _) =
                    prism::feedback::indicator(cx.entity_id(), task, opts, true, 0, w, cx);
                let (_, _, ink, _) = prism::preview_colors(preset, opts);
                if opts.mode != 0 {
                    let shared = self.prism_demo.scene.borrow().clone();
                    let scene = shared.clone().unwrap_or_else(|| {
                        prism::Scene::preview(opts, preset, cx.entity_id(), w, cx)
                    });
                    body = body.child(
                        row()
                            .relative()
                            .w_full()
                            .h(px(48.))
                            .rounded(px(opts.radius()))
                            .overflow_hidden()
                            .when(shared.is_none(), |d| d.child(scene.view()))
                            .child(prism::surface(
                                prism::Zone::Editor,
                                opts,
                                preset,
                                cx.entity_id(),
                                task,
                                None,
                                Some(&scene),
                                w,
                                cx,
                            ))
                            .child(
                                row()
                                    .relative()
                                    .px_3()
                                    .flex_1()
                                    .h_full()
                                    .text_color(ink)
                                    .font(self.draft.code_face())
                                    .child(tr("发送框预览   AT+INFO  0x7E"))
                                    .when(opts.task_island, |d| {
                                        d.child(prism::feedback::slot(chip))
                                    }),
                            ),
                    );
                }
                "演示仅更新预览，不会发送数据。"
            }
            22 => {
                let local = prism::WALLS.len();
                let thumbs = self.thumbnails(w, cx);
                line!(
                    tr("显示壁纸"),
                    Switch::new("prism-wall_enabled")
                        .checked(o.wallpaper != 0 && o.wall_enabled)
                        .disabled(self.backup.busy || o.wallpaper == 0)
                        .color(p.accent)
                        .accessibility_label(tr("显示壁纸"))
                        .on_change(cx.listener(move |s, enabled: &bool, w, cx| {
                            s.note = "";
                            if *enabled
                                && o.wallpaper == local
                                && !prism::contains(o.media_key)
                                && let Some((_, path)) =
                                    s.draft.gallery.iter().find(|(k, _)| *k == o.media_key)
                            {
                                // Commit the switch with the decoded file, so failure keeps it off.
                                s.choose_media(Some(path.clone()), w, cx);
                            } else {
                                s.draft.optics.wall_enabled = *enabled;
                            }
                            cx.notify();
                        }))
                );
                let mut tabs = row().gap_1();
                let page = self.prism_demo.gallery;
                for (i, name) in ["精选", "本地", "收藏", "最近使用"].into_iter().enumerate()
                {
                    tabs = tabs.child(
                        widgets::plain(("wall-tab", i), p)
                            .label(tr(name))
                            .disabled(page == i)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.prism_demo.gallery = i;
                                s.prism_demo.confirm = None;
                                cx.notify()
                            })),
                    );
                }
                body = body.child(tabs);

                let favorite = |index: usize, key: u64, id: usize| {
                    let entry = (index, key);
                    let saved = self.draft.saved_walls.contains(&entry);
                    widgets::plain(("prism-star", id), p)
                        .label(if saved { "★" } else { "☆" })
                        .accessibility_label(if saved {
                            tr("取消收藏")
                        } else {
                            tr("收藏")
                        })
                        .tooltip(if saved {
                            tr("取消收藏")
                        } else {
                            tr("收藏")
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.toggle_favorite(entry);
                            cx.stop_propagation();
                            cx.notify()
                        }))
                };
                let mut tiles = row().w_full().gap_2().flex_wrap();
                if page == 0 {
                    for index in 1usize..=6 {
                        let selected = o.wall_enabled && o.wallpaper == index;
                        let thumb = prism::scene_tile(index);
                        tiles = tiles.child(
                            div()
                                .id(("scene-tile", index))
                                .flex_1()
                                .min_w(px(78.))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .rounded_md()
                                .p_1()
                                .border_1()
                                .border_color(if selected { p.accent } else { p.edge })
                                .when(selected, |d| d.bg(p.accent.opacity(0.10)))
                                .cursor_pointer()
                                .hover(move |d| d.bg(p.hover_strong))
                                .child(
                                    gpui_kit::gpui::img(thumb)
                                        .w_full()
                                        .h(px(51.))
                                        .rounded_sm()
                                        .object_fit(gpui_kit::gpui::ObjectFit::Cover),
                                )
                                .child(
                                    row()
                                        .w_full()
                                        .justify_between()
                                        .text_size(px(12.))
                                        .text_color(if selected { p.accent } else { p.ink })
                                        .child(tr(prism::WALLS[index]))
                                        .child(favorite(index, 0, index)),
                                )
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if !s.backup.busy {
                                        s.draft.optics.wall_enabled = true;
                                        s.draft.optics.wallpaper = index;
                                        s.draft.optics.media_key = 0;
                                        s.note = "";
                                        cx.notify()
                                    }
                                })),
                        );
                    }
                    body = body.child(tiles);
                    let poster = thumbs.read(cx).get(&0).cloned().flatten();
                    body = body.child(
                        row()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .id("spectrum-poster")
                                    .w(px(104.))
                                    .h(px(54.))
                                    .rounded_md()
                                    .overflow_hidden()
                                    .bg(p.panel)
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(if o.wall_enabled && o.wallpaper == 7 {
                                        p.accent
                                    } else {
                                        p.edge
                                    })
                                    .when_some(poster.clone(), |d, img| {
                                        d.child(
                                            gpui_kit::gpui::img(img)
                                                .size_full()
                                                .object_fit(gpui_kit::gpui::ObjectFit::Cover),
                                        )
                                    })
                                    .when(poster.is_none(), |d| d.child(tr("极光流光")))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.draft.optics.wall_enabled = true;
                                        s.draft.optics.wallpaper = 7;
                                        s.draft.optics.media_key = 0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                widgets::plain("choose-spectrum", p)
                                    .label(if o.wall_enabled && o.wallpaper == 7 {
                                        tr("✓ 极光流光")
                                    } else {
                                        tr("极光流光")
                                    })
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.draft.optics.wall_enabled = true;
                                        s.draft.optics.wallpaper = 7;
                                        s.draft.optics.media_key = 0;
                                        cx.notify();
                                    })),
                            )
                            .child(div().text_color(p.sub).text_size(px(12.)).child(
                                if poster.is_some() && o.spectrum_video {
                                    tr("本机双码流 · 12 秒循环")
                                } else {
                                    tr("轻量流光")
                                },
                            )),
                    );
                    switch!(spectrum_video, "优先使用本机 Prism 极光视频");
                    let mut names = prism::WALLS.map(|name| tr(name).to_string()).to_vec();
                    if o.wallpaper == local {
                        names.push(
                            if english() {
                                "Local wallpaper"
                            } else {
                                "本地壁纸"
                            }
                            .into(),
                        )
                    }
                    line!(
                        tr("场景"),
                        self.select(
                            "prism-wall",
                            names,
                            o.wallpaper,
                            move |d, i| {
                                d.optics.wall_enabled = i != 0;
                                d.optics.wallpaper = i;
                                if i != local {
                                    d.optics.media_key = 0
                                }
                            },
                            cx
                        )
                    );
                }
                {
                    line!(
                        tr("本地图片、GIF 或视频"),
                        btn(
                            "prism-import",
                            if self.backup.busy {
                                tr("读取中…")
                            } else {
                                tr("导入…")
                            }
                        )
                        .disabled(self.backup.busy)
                        .on_click(cx.listener(|s, _, w, cx| s.choose_media(None, w, cx)))
                    );
                }
                let current = (o.wallpaper, o.media_key);
                if o.wall_enabled && current.0 != 0 {
                    let saved = self.draft.saved_walls.contains(&current);
                    line!(
                        tr("当前壁纸"),
                        widgets::plain("wall-favorite", p)
                            .label(if saved {
                                tr("取消收藏")
                            } else {
                                tr("收藏")
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.toggle_favorite(current);
                                cx.notify();
                            }))
                    );
                }
                for (section, title, list) in [
                    ("saved-wall", "收藏", &self.draft.saved_walls),
                    ("recent-wall", "最近使用", &self.draft.recent_walls),
                ] {
                    if page != if section == "saved-wall" { 2 } else { 3 } {
                        continue;
                    }
                    if list.is_empty() {
                        let hint = match (page, english()) {
                            (2, true) => "Save a wallpaper to see it here.",
                            (2, false) => "在缩略图旁点击收藏，即可在这里查看。",
                            (_, true) => "Applied wallpapers appear here.",
                            _ => "应用过的壁纸会显示在这里。",
                        };
                        body = body.child(div().text_color(p.sub).child(hint));
                        continue;
                    }
                    body = body.child(div().text_color(p.sub).child(tr(title)));
                    let mut group = row().w_full().flex_wrap().gap_1();
                    for (i, &(index, key)) in list.iter().enumerate() {
                        let path = self
                            .draft
                            .gallery
                            .iter()
                            .find(|e| e.0 == key && index == local)
                            .map(|e| e.1.clone());
                        let label = if let Some(path) = &path {
                            path.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .chars()
                                .take(22)
                                .collect::<String>()
                        } else if let Some(name) = prism::WALLS.get(index) {
                            tr(name).to_string()
                        } else {
                            continue;
                        };
                        let thumb = if (1..=6).contains(&index) {
                            Some(prism::scene_tile(index))
                        } else {
                            thumbs.read(cx).get(&key).cloned().flatten()
                        };
                        group = group.child(
                            widgets::plain((section, i), p)
                                .h(px(48.))
                                .when_some(thumb, |button, image| {
                                    button.child(
                                        gpui_kit::gpui::img(image)
                                            .w(px(68.))
                                            .h(px(38.))
                                            .rounded_md()
                                            .object_fit(gpui_kit::gpui::ObjectFit::Cover),
                                    )
                                })
                                .label(label)
                                .disabled(
                                    self.backup.busy || o.wall_enabled && (index, key) == current,
                                )
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if path.is_some() {
                                        s.choose_media(path.clone(), w, cx);
                                    } else {
                                        s.draft.optics.wall_enabled = true;
                                        s.draft.optics.wallpaper = index;
                                        s.draft.optics.media_key = 0;
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    body = body.child(group);
                }
                if page == 1 {
                    for (i, (key, path)) in self.draft.gallery.iter().enumerate() {
                        let path = path.clone();
                        let key = *key;
                        let name = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .chars()
                            .take(28)
                            .collect::<String>();
                        let name = if o.wall_enabled && key == o.media_key {
                            format!("✓ {name}")
                        } else {
                            name
                        };
                        line!(
                            row()
                                .gap_2()
                                .when_some(
                                    thumbs.read(cx).get(&key).cloned().flatten(),
                                    |d, image| d.child(
                                        gpui_kit::gpui::img(image)
                                            .w(px(68.))
                                            .h(px(38.))
                                            .rounded_md()
                                            .object_fit(gpui_kit::gpui::ObjectFit::Cover)
                                    )
                                )
                                .child(
                                    widgets::plain(("prism-load", i), p)
                                        .label(name)
                                        .disabled(self.backup.busy)
                                        .on_click(cx.listener(move |s, _, w, cx| s.choose_media(
                                            Some(path.clone()),
                                            w,
                                            cx
                                        )))
                                )
                                .child(favorite(local, key, local + i)),
                            widgets::plain(("prism-forget", i), p)
                                .label(if self.prism_demo.confirm == Some(key) {
                                    tr("确认移除")
                                } else {
                                    tr("移除")
                                })
                                .tooltip(tr("仅从列表移除，保留本地文件"))
                                .disabled(self.backup.busy)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if s.prism_demo.confirm != Some(key) {
                                        s.prism_demo.confirm = Some(key);
                                        cx.notify();
                                        return;
                                    }
                                    s.prism_demo.confirm = None;
                                    Rc::make_mut(&mut s.draft.gallery).retain(|e| e.0 != key);
                                    s.draft.prune_walls();
                                    if s.draft.optics.media_key == key {
                                        s.draft.optics.media_key = 0;
                                        s.draft.optics.wallpaper = 0;
                                    }
                                    cx.notify();
                                }))
                        );
                    }
                }
                line!(
                    tr("自动取色"),
                    Switch::new("prism-tint")
                        .checked(o.tint && o.tone == 0)
                        .color(p.accent)
                        .accessibility_label(tr("自动取色"))
                        .on_change(cx.listener(|s, v: &bool, _, cx| {
                            s.draft.optics.tint = *v;
                            if *v {
                                s.draft.optics.tone = 0;
                            }
                            s.note = "";
                            cx.notify();
                        }))
                );
                pick!(fit, "图片适配", ["填充", "完整显示"]);
                pick!(
                    position,
                    "壁纸位置",
                    ["居中", "靠左", "靠右", "靠上", "靠下"]
                );
                amount!(shade, "遮罩", [0, 15, 28, 40, 55, 70, 90], "%");
                amount!(blur, "壁纸柔化", [0, 1, 3, 6, 12, 18, 24], " px");
                "导入时保存本地副本，移除仅清除列表项。动图和视频静音循环播放。"
            }
            _ => {
                line!(
                    tr("像素伙伴"),
                    self.select(
                        "prism-companion",
                        ["关闭", "猫", "螃蟹", "鲸", "小龙"]
                            .into_iter()
                            .map(|v| tr(v).to_string())
                            .collect(),
                        o.companion,
                        |d, k| {
                            if k != 0
                                && let Some(n) = d.optics.lineup.iter_mut().find(|v| **v == k)
                            {
                                *n = d.optics.companion;
                            }
                            d.optics.companion = k;
                        },
                        cx
                    )
                );
                if o.companion == 0 {
                    switch!(minis, "迷你蟹");
                }
                if o.companion != 0 {
                    let mut team = row().gap_1();
                    for k in 1..=4 {
                        let name = tr(["", "猫", "螃蟹", "鲸", "小龙"][k]);
                        let badge = prism::feedback::badge(k, o.wears(k), p);
                        team = team.child(
                            widgets::plain(("prism-leader", k), p)
                                .child(gpui_kit::gpui::img(badge).size(px(20.)))
                                .label(name)
                                .disabled(k == o.companion)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    let a = &mut s.draft.optics;
                                    if let Some(n) = a.lineup.iter_mut().find(|v| **v == k) {
                                        *n = a.companion;
                                    }
                                    a.companion = k;
                                    cx.notify();
                                })),
                        );
                    }
                    body = body.child(team);
                    pick!(party, "伙伴编队", ["单独", "搭档", "全员", "自由编队"]);
                    if o.team()[1] != 0 {
                        let mut strip = row().gap_2().child(if english() {
                            "Click to lead · Drag or use ← →"
                        } else {
                            "点击置顶 · 拖动或按 ← → 排序"
                        });
                        for (slot, k) in o.team().into_iter().take_while(|&k| k != 0).enumerate() {
                            let name = tr(["", "猫", "螃蟹", "鲸", "小龙"][k]).to_string();
                            let caption = name.clone();
                            strip = strip.child(
                                row()
                                    .id(("pet-order", k))
                                    .focusable()
                                    .tab_stop(true)
                                    .tab_index(slot as isize)
                                    .border_1()
                                    .border_color(p.edge)
                                    .focus(|style| style.border_color(p.accent))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        reorder_member(&mut s.draft.optics, k, 0);
                                        cx.notify();
                                    }))
                                    .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                                        let to = match e.keystroke.key.as_str() {
                                            "left" => slot.saturating_sub(1),
                                            "right" => slot + 1,
                                            "enter" | "space" => 0,
                                            _ => return,
                                        };
                                        reorder_member(&mut s.draft.optics, k, to);
                                        cx.notify();
                                        cx.stop_propagation();
                                        w.prevent_default();
                                    }))
                                    .rounded_md()
                                    .px_2()
                                    .h_8()
                                    .gap_1()
                                    .cursor_pointer()
                                    .bg(p.bg)
                                    .drag_over::<MemberDrag>(move |d, _, _, _| d.bg(p.selected))
                                    .on_drag(MemberDrag(k), move |_, _, _, cx| {
                                        cx.new(|_| TabPreview(caption.clone()))
                                    })
                                    .on_drop(cx.listener(move |s, drag: &MemberDrag, _, cx| {
                                        reorder_member(&mut s.draft.optics, drag.0, slot);
                                        cx.notify();
                                    }))
                                    .child(
                                        gpui_kit::gpui::img(prism::feedback::badge(
                                            k,
                                            o.wears(k),
                                            p,
                                        ))
                                        .size(px(20.)),
                                    )
                                    .child(name),
                            );
                        }
                        body = body.child(strip);
                    }
                    if o.party == 3 {
                        for (i, id) in ["prism-friend1", "prism-friend2", "prism-friend3"]
                            .into_iter()
                            .enumerate()
                        {
                            line!(
                                format!("{} {}", if english() { "Member" } else { "队员" }, i + 1),
                                self.select(
                                    id,
                                    ["空位", "猫", "螃蟹", "鲸", "小龙"]
                                        .into_iter()
                                        .map(|v| tr(v).to_string())
                                        .collect(),
                                    o.lineup[i],
                                    move |d, k| {
                                        if k != 0 && k == d.optics.companion {
                                            return;
                                        }
                                        if k != 0
                                            && let Some(j) =
                                                d.optics.lineup.iter().position(|&v| v == k)
                                        {
                                            d.optics.lineup.swap(i, j);
                                        } else {
                                            d.optics.lineup[i] = k;
                                        }
                                    },
                                    cx
                                )
                            );
                        }
                    }
                    pick!(pet_size, "伙伴尺寸", ["小", "中", "大"]);
                    switch!(pet_sleep, "空闲打盹");
                    switch!(pet_react, "响应任务状态");
                    switch!(pet_workbench, "伙伴工作台");
                    switch!(winter, "冬装");
                    switch!(minis, "迷你蟹");
                    switch!(snow, "打字落雪");
                    pick!(
                        ornament,
                        "舞台摆件",
                        [
                            "关闭",
                            "昼夜自动",
                            "台灯",
                            "灯笼",
                            "蜡烛",
                            "篝火",
                            "水晶",
                            "星光瓶",
                            "仙人掌",
                            "沙漏",
                            "咖啡",
                            "书堆",
                            "黑胶"
                        ]
                    );
                    let open = self.prism_demo.stage_open;
                    line!(
                        tr("伙伴互动"),
                        widgets::plain("prism-stage", p)
                            .label(if open {
                                tr("收起舞台")
                            } else {
                                tr("展开舞台和图鉴")
                            })
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.prism_demo.stage_open = !s.prism_demo.stage_open;
                                cx.notify();
                            }))
                    );
                    if open {
                        use prism::bond::Event;
                        let stage = prism::Scene::stage(
                            prism::effective(o),
                            preview_preset(&self.draft, w),
                            cx.entity_id(),
                            self.prism_demo.task(),
                            w,
                            cx,
                        );
                        body = body.child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(154.))
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|_, _, _, cx| cx.notify()),
                                )
                                .rounded_lg()
                                .overflow_hidden()
                                .bg(p.panel)
                                .child(stage.view()),
                        );
                        let mut previews = row().w_full().flex_wrap().gap_1().child(tr("任务反应"));
                        for (i, label) in ["完成", "停止", "失败"].into_iter().enumerate() {
                            previews = previews.child(
                                widgets::plain(("pet-preview", i), p)
                                    .label(tr(label))
                                    .disabled(still || !o.pet_react)
                                    .on_click(
                                        cx.listener(move |s, _, _, cx| s.play_demo(0, i, cx)),
                                    ),
                            );
                        }
                        if o.pet_workbench {
                            let labels = if english() {
                                ["Desk", "Approval", "Lab", "Recording", "Auto send"]
                            } else {
                                ["工作桌", "待确认", "实验台", "日志录制", "定时发送"]
                            };
                            for (i, label) in labels.into_iter().enumerate() {
                                previews = previews.child(
                                    widgets::plain(("pet-bench", i), p)
                                        .label(label)
                                        .disabled(still || self.prism_demo.running)
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            s.play_demo(i, usize::from(i >= 3), cx)
                                        })),
                                );
                            }
                        }
                        for (i, label) in (if english() {
                            ["Typing", "Cheer", "Oops"]
                        } else {
                            ["打字", "欢呼", "出错"]
                        })
                        .into_iter()
                        .enumerate()
                        {
                            let stage = stage.clone();
                            previews = previews.child(
                                widgets::plain(("pet-pose", i), p)
                                    .label(label)
                                    .disabled(still || !o.pet_react || self.prism_demo.running)
                                    .on_click(cx.listener(move |_, _, w, cx| {
                                        stage.preview_pose(i + 1, w, cx)
                                    })),
                            );
                        }
                        body = body.child(previews);
                        // Local previews only. Do not parse commands from serial text or reward demos.
                        use prism_core::companion::Act;
                        const CLIPS: &[(Act, &str, &str, &str)] = &[
                            (Act::Plan, "slashPlan", "做计划", "Plan"),
                            (Act::Goal, "slashGoal", "目标", "Goal"),
                            (Act::Boost, "slashBoost", "加速", "Boost"),
                            (Act::Team, "slashTeam", "组队", "Team"),
                            (Act::Browser, "slashBrowser", "冲浪", "Surf"),
                            (Act::Compact, "slashCompact", "压缩", "Compact"),
                            (Act::Schedule, "slashSchedule", "日程", "Schedule"),
                            (Act::Grill, "slashGrill", "盘问", "Interrogate"),
                            (Act::LearnBook, "slashLearnBook", "读书", "Study"),
                            (Act::LearnBulb, "slashLearnBulb", "灵感", "Idea"),
                            (Act::Fire, "onFire", "着火", "Fire"),
                            (Act::Cheers, "cheerSticks", "应援", "Cheer"),
                            (Act::Dance, "rickroll", "跳舞", "Dance"),
                            (Act::Siren, "siren", "警灯", "Siren"),
                            (Act::Peek, "peek", "探头", "Peek"),
                            (Act::Carry, "carry", "搬运", "Carry"),
                            (Act::Flat, "flat", "趴下", "Flat"),
                            (Act::Worry, "worry", "担心", "Worry"),
                            (Act::Plant, "plant", "种花", "Plant"),
                            (Act::Letter, "letter", "来信", "Letter"),
                            (Act::Butterfly, "butterfly", "蝴蝶", "Butterfly"),
                            (Act::Spin, "spinHop", "转圈", "Spin"),
                            (Act::Read, "readAlong", "共读", "Read"),
                            (Act::Nod, "lookNod", "点头", "Nod"),
                            (Act::Idle, "idle", "待机", "Idle"),
                            (Act::Walk, "walk", "散步", "Walk"),
                            (Act::Gaze, "gaze", "注视", "Gaze"),
                            (Act::Loaf, "loaf", "趴窝", "Loaf"),
                            (Act::Sleep, "sleep", "睡觉", "Sleep"),
                            (Act::NightSip, "nightSip", "夜饮", "Nightcap"),
                            (Act::Happy, "happy", "开心", "Happy"),
                            (Act::Groom, "groom", "梳毛", "Groom"),
                            (Act::Flame, "dragonFlame", "喷火", "Flame"),
                            (Act::Spout, "whaleSpout", "喷水", "Spout"),
                            (Act::Jiggle, "jiggle", "摇晃", "Jiggle"),
                            (Act::Tilt, "tilt", "歪头", "Tilt"),
                            (Act::Wow, "wow", "惊讶", "Wow"),
                            (Act::Sulk, "sulk", "闹脾气", "Sulk"),
                            (Act::Petting, "pet", "抚摸", "Pet"),
                            (Act::Coffee, "feedCoffee", "咖啡", "Coffee"),
                            (Act::Donut, "feedDonut", "甜甜圈", "Donut"),
                            (Act::Dangle, "dangle", "悬空", "Dangle"),
                            (Act::Balance, "balance", "平衡", "Balance"),
                            (Act::Squash, "squash", "承重", "Squash"),
                            (Act::Angry, "angry", "生气", "Angry"),
                            (Act::Polish, "polish", "擦杯", "Polish"),
                            (Act::Eat, "eat", "吃饭", "Eat"),
                            (Act::Fish, "eatFish", "吃鱼", "Fish"),
                            (Act::ChaseDot, "chaseDot", "追光", "Chase"),
                            (Act::Stretch, "stretch", "伸展", "Stretch"),
                            (Act::CatStretch, "catStretch", "猫伸懒腰", "Cat stretch"),
                            (Act::Yawn, "yawn", "哈欠", "Yawn"),
                            (Act::YawnStretch, "yawnStretch", "哈欠伸展", "Yawn stretch"),
                            (Act::Wave, "wave", "挥手", "Wave"),
                            (Act::Chat, "chatGreet", "问候", "Greet"),
                            (Act::Salute, "salute", "敬礼", "Salute"),
                            (Act::TaskDesk, "taskDesk", "工作桌", "Desk"),
                            (Act::TaskLab, "taskLab", "实验台", "Lab"),
                            (Act::TaskPermit, "taskPermit", "确认", "Approval"),
                            (Act::TaskKeys, "taskKeys", "键盘", "Typing"),
                            (Act::TaskOops, "taskOops", "出错", "Oops"),
                            (Act::Write, "write", "写字", "Write"),
                        ];
                        let len = CLIPS.len();
                        let index = self.prism_demo.act % len;
                        let (_, key, zh, en) = CLIPS[index];
                        let mut strip = row().w_full().flex_wrap().gap_1().child(if english() {
                            "Preview"
                        } else {
                            "动作预览"
                        });
                        for (i, label) in ["‹", if english() { en } else { zh }, "›"]
                            .into_iter()
                            .enumerate()
                        {
                            let stage = stage.clone();
                            strip = strip.child(
                                widgets::plain(("prism-clip", i), p)
                                    .label(label)
                                    .when(i == 1, |b| b.w(widgets::font_size(124.)))
                                    .disabled(still || self.prism_demo.running)
                                    .tooltip(if english() {
                                        ["Previous", "Replay", "Next"][i]
                                    } else {
                                        ["上一个动作", "重播动作", "下一个动作"][i]
                                    })
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.prism_demo.act = (index + len + i - 1) % len;
                                        s.prism_demo.inspect = Default::default();
                                        stage.preview_act(
                                            CLIPS[s.prism_demo.act].0,
                                            s.prism_demo.inspect,
                                            w,
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                            );
                        }
                        body = body.child(
                            strip.child(
                                div()
                                    .text_color(p.sub)
                                    .child(format!("{} / {len}   {key}", index + 1)),
                            ),
                        );
                        let mut commands = row().w_full().flex_wrap().gap_1();
                        for (i, (name, event)) in [
                            ("摸摸", Event::Tap),
                            ("甜甜圈", Event::Donut),
                            ("咖啡", Event::Coffee),
                            ("叠叠乐", Event::Stack),
                            ("抛高高", Event::Toss),
                            ("小剧场", Event::Theater),
                            ("做计划", Event::Plan),
                            ("换班", Event::Handoff),
                            ("打个盹", Event::Nap),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let stage = stage.clone();
                            let needs_pair =
                                matches!(event, Event::Stack | Event::Handoff) && o.team()[1] == 0;
                            commands = commands.child(
                                widgets::plain(("prism-action", i), p)
                                    .label(tr(name))
                                    .disabled(still || needs_pair)
                                    .tooltip(if needs_pair {
                                        tr("需要两只以上伙伴")
                                    } else {
                                        tr(name)
                                    })
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.prism_demo.inspect = Default::default();
                                        stage.perform(event, w, cx);
                                        cx.notify();
                                    })),
                            );
                        }
                        body = body
                            .child(commands)
                            .child({
                                let inspect = self.prism_demo.inspect;
                                let mut controls = row().w_full().flex_wrap().gap_1();
                                let labels = if english() {
                                    [
                                        "−1", "Frame +1", "Mirror", "Ruler", "Width", "Height",
                                        "Symbol", "Reset",
                                    ]
                                } else {
                                    [
                                        "上一帧",
                                        "下一帧",
                                        "镜像",
                                        "标尺",
                                        "宽度",
                                        "高度",
                                        "符号",
                                        "复位",
                                    ]
                                };
                                for (i, label) in labels.into_iter().enumerate() {
                                    let stage = stage.clone();
                                    controls = controls.child(
                                        widgets::plain(("prism-inspect", i), p)
                                            .label(label)
                                            .disabled(still || self.prism_demo.running)
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                let view = &mut s.prism_demo.inspect;
                                                let n = view.tick.unwrap_or(0);
                                                view.tick = Some(n);
                                                match i {
                                                    0 => view.tick = Some(n.saturating_sub(1)),
                                                    1 => view.tick = Some((n + 1) % 100),
                                                    2 => view.mirror = !view.mirror,
                                                    3 => view.ruler = !view.ruler,
                                                    4 => {
                                                        view.width = if view.width == 2 {
                                                            -2
                                                        } else {
                                                            view.width + 1
                                                        }
                                                    }
                                                    5 => {
                                                        view.height = if view.height == 2 {
                                                            -2
                                                        } else {
                                                            view.height + 1
                                                        }
                                                    }
                                                    6 => view.symbol = (view.symbol + 1) % 7,
                                                    _ => *view = Default::default(),
                                                }
                                                stage.preview_act(CLIPS[index].0, *view, w, cx);
                                                cx.notify();
                                            })),
                                    );
                                }
                                if let Some(n) = inspect.tick {
                                    controls =
                                        controls.child(div().text_color(p.sub).child(format!(
                                            "{} ms   Δ {:+} × {:+}",
                                            n * 100,
                                            inspect.width,
                                            inspect.height
                                        )));
                                }
                                controls
                            })
                            .child(div().text_sm().text_color(p.sub).child(tr(
                                "轻触、长按或拖动伙伴。互动进度即时保存，外观设置需点击应用。",
                            )))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.ink)
                                    .child(prism::bond::catalog(p)),
                            );
                    }
                    for id in o.team().into_iter().filter(|v| *v != 0) {
                        if open && o.winter {
                            let label = tr(["", "猫冬装", "螃蟹冬装", "鲸冬装", "小龙冬装"][id]);
                            line!(
                                label,
                                Switch::new(("prism-coat", id))
                                    .checked(o.coats[id - 1])
                                    .color(p.accent)
                                    .accessibility_label(label)
                                    .on_change(cx.listener(move |s, v: &bool, _, cx| {
                                        s.draft.optics.coats[id - 1] = *v;
                                        s.draft.optics.winter =
                                            s.draft.optics.coats.contains(&true);
                                        s.note = "";
                                        cx.notify();
                                    }))
                            );
                        }
                        line!(
                            tr(["", "猫", "螃蟹", "鲸", "小龙"][id]),
                            div()
                                .flex()
                                .flex_col()
                                .text_color(p.sub)
                                .child(prism::bond::label(id))
                                .child(
                                    div().w_full().h(px(3.)).rounded_full().bg(p.edge).child(
                                        div()
                                            .rounded_full()
                                            .h_full()
                                            .bg(p.accent)
                                            .w(relative(prism::bond::progress(id)))
                                    )
                                )
                        );
                    }
                }
                pick!(pace, "光效动画", ["静止", "均衡", "流畅", "轻微"]);
                switch!(high_refresh, "高刷新率光效");
                switch!(adaptive, "负载自适应");
                switch!(input_priority, "输入优先");
                switch!(freeze_scroll, "滚动时冻结背景");
                switch!(smart_video, "阅读时降低壁纸帧率");
                switch!(on_demand, "空闲时暂停背景");
                switch!(reduce_host, "简化界面过渡，保留 Prism 动效");
                switch!(blur_saver, "切换窗口时暂停光效");
                switch!(pause_video, "失焦时暂停视频");
                switch!(deep_sleep, "最小化时释放光效资源");
                "允许后台播放需同时关闭两个失焦暂停开关。伙伴只在空白区活动。"
            }
        };
        let header = widgets::plain(("prism-reset", id), p)
            .label(tr("恢复默认"))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.draft.optics.copy_group(Default::default(), id);
                match id {
                    19 => s.draft.optics.tint = true,
                    21 => s.draft.code_family = "".into(),
                    22 => s.draft.optics.tone = 0,
                    _ => {}
                }
                s.note = "";
                cx.notify()
            }));
        (tr(hint), header.into_any_element(), body.into_any_element())
    }

    fn toggle_favorite(&mut self, entry: (usize, u64)) {
        let list = Rc::make_mut(&mut self.draft.saved_walls);
        if list.contains(&entry) {
            list.retain(|e| *e != entry)
        } else {
            list.insert(0, entry);
        }
    }
    fn choose_media(
        &mut self,
        path: Option<std::path::PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.backup.busy {
            return;
        }
        self.backup.busy = true;
        let before = self.draft.clone();
        let fresh = path.is_none();
        let pick = fresh.then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(
                    if english() {
                        "Choose wallpaper"
                    } else {
                        "选择本地壁纸"
                    }
                    .into(),
                ),
            })
        });
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let selected = match pick {
                Some(pick) => match pick.await {
                    Ok(Ok(list)) => Ok(list.and_then(|v| v.into_iter().next())),
                    _ => Err("打开文件选择器失败"),
                },
                None => Ok(path),
            };
            let result = match selected {
                Ok(Some(path)) => {
                    cx.background_spawn(async move {
                        if fresh {
                            prism::keep_local(&path).map(Some)
                        } else {
                            prism::import(&path).map(|(key, film)| Some((path, key, film)))
                        }
                    })
                    .await
                }
                Ok(None) => Ok(None),
                Err(e) => Err(e),
            };
            let _ = weak.update(cx, |s, cx| {
                s.backup.busy = false;
                s.note = match result {
                    Ok(None) => "",
                    Err(e) => e,
                    Ok(Some(_)) if s.closing || s.draft != before => "设置已变化，请重新选择壁纸",
                    Ok(Some((path, key, film))) => {
                        prism::register(key, film);
                        let list = Rc::make_mut(&mut s.draft.gallery);
                        list.retain(|(k, p)| *k != key && p != &path);
                        list.insert(0, (key, path));
                        list.truncate(16);
                        s.draft.prune_walls();
                        s.draft.optics.wall_enabled = true;
                        s.draft.optics.media_key = key;
                        s.draft.optics.wallpaper = prism::WALLS.len();
                        if fresh {
                            prism::bond::reward(
                                s.draft.optics.team(),
                                prism::bond::Event::Wallpaper,
                                cx,
                            );
                        }
                        "已加载壁纸，点击应用保存"
                    }
                };
                cx.notify();
            });
        })
        .detach()
    }
}
impl Console {
    pub(in crate::desktop) fn restore_prism(&self, cx: &mut Context<Self>) {
        let a = current();
        if prism::effective(a.optics).wallpaper != prism::WALLS.len()
            || prism::contains(a.optics.media_key)
        {
            return;
        }
        let Some((key, path)) = a
            .gallery
            .iter()
            .find(|v| v.0 == a.optics.media_key)
            .cloned()
        else {
            return;
        };
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move { prism::import(&path) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                let o = prism::effective(current().optics);
                if o.wallpaper != prism::WALLS.len() || o.media_key != key {
                    return;
                }
                if let Ok((id, film)) = result
                    && key == id
                {
                    prism::register(key, film);
                    Palette::apply(s.theme_choice, cx.theme().mode, None, cx);
                } else {
                    s.note = if english() {
                        "Wallpaper unavailable or changed. Using theme background."
                    } else {
                        "壁纸丢失或已变化，已回到主题背景"
                    }
                    .into();
                }
                cx.notify();
            });
        })
        .detach()
    }
}

impl Appearance {
    fn prune_walls(&mut self) {
        let gallery = &self.gallery;
        for list in [&mut self.saved_walls, &mut self.recent_walls] {
            Rc::make_mut(list).retain(|&(index, key)| {
                index != prism::WALLS.len() || gallery.iter().any(|v| v.0 == key)
            });
        }
    }
}
