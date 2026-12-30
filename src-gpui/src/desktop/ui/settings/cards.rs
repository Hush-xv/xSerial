//! Port of Reasonix-Desktop frontend/pages/settings/cards.rs, with xSerial bindings.
use super::*;
use gpui_kit::component::switch::Switch;
use performance::{Motion, Rate};
impl Palette {
    // Reasonix light card surfaces, scoped to the system theme in Settings.
    pub(super) fn settings(cx: &App) -> Self {
        let mut p = Self::get(cx);
        if !p.dark && theme::active() == "system" {
            p.panel = rgb(0xf3f3f3).into();
            p.bg = rgb(0xf9f9f9).into();
            p.edge = rgb(0xe7e7e7).into();
            p.stroke = rgb(0xdadada).into();
            p.accent = rgb(0x795737).into();
            p.selected = rgb(0xececec).into();
            p.row_selected = p.selected;
        }
        p
    }
}
fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (a, b) = (Rgba::from(from), Rgba::from(to));
    let t = t.clamp(0., 1.);
    let alpha = a.a + (b.a - a.a) * t;
    if alpha <= 0. {
        return Hsla::transparent_black();
    }
    let channel = |x: f32, y: f32| (x * a.a + (y * b.a - x * a.a) * t) / alpha;
    Rgba {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: alpha,
    }
    .into()
}
impl Settings {
    /// A located card's border and fill: eased
    /// from the accent and from 12 % accent back to the card's own.
    fn located_colors(p: Palette, tint: f32) -> (Hsla, Hsla) {
        if tint <= 0. {
            return (p.edge, p.bg);
        }
        (
            mix(p.edge, p.accent, tint),
            mix(p.bg, mix(p.bg, p.accent, 0.12), tint),
        )
    }

    /// A located card's 1 px accent ring just outside its border (the
    /// keyframe's `box-shadow: 0 0 0 1px`), fading with it. Absolute inside
    /// the card: a GPUI shadow would tint the translucent card under it.
    fn located_ring(p: Palette, tint: f32) -> Option<AnyElement> {
        (tint > 0.).then(|| {
            div()
                .absolute()
                .top(px(-2.))
                .left(px(-2.))
                .right(px(-2.))
                .bottom(px(-2.))
                .rounded(px(7.))
                .border_1()
                .border_color(p.accent.opacity(tint))
                .into_any_element()
        })
    }
    fn setting_frame(
        p: Palette,
        id: usize,
        tint: f32,
        glyph: AnyElement,
        title: &'static str,
        desc: Option<AnyElement>,
        error: Option<AnyElement>,
        controls: Vec<AnyElement>,
        below: Option<AnyElement>,
    ) -> AnyElement {
        let (border, fill) = Self::located_colors(p, tint);
        let description = div()
            .min_w_0()
            .flex_grow(1.)
            .flex_basis(px(176.))
            .flex()
            .items_center()
            .gap(px(16.))
            // A card is at least 68 high: this less its padding and border.
            .min_h(px(42.))
            .child(
                div()
                    .w(px(20.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().child(title))
                    .when_some(desc, |d, desc| {
                        d.child(
                            div()
                                .mt(px(2.))
                                .text_size(widgets::font_size(12.))
                                .text_color(p.sub)
                                .child(desc),
                        )
                    })
                    .when_some(error, |d, error| {
                        d.child(
                            div()
                                .mt(px(4.))
                                .text_size(widgets::font_size(12.))
                                .text_color(p.bad)
                                .child(error),
                        )
                    }),
            );
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(16.))
            .gap_y(px(8.))
            .child(description)
            .when(!controls.is_empty(), |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("setting-{id}-controls")))
                        .max_w_full()
                        .overflow_x_scroll()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .children(controls),
                )
            });
        div()
            .id(SharedString::from(format!("setting-{id}")))
            .relative()
            .flex_shrink_0()
            .whitespace_normal()
            .flex()
            .flex_col()
            .px(px(16.))
            .py(px(12.))
            .border_1()
            .border_color(border)
            .rounded(px(6.))
            .bg(fill)
            .when(
                theme::prism_enabled()
                    && current().optics.mode != 0
                    && current().optics.material == 0,
                |d| d.relative().child(p.prism_edge(px(6.), 0.55)),
            )
            .children(Self::located_ring(p, tint))
            .child(header)
            .children(below)
            .into_any_element()
    }
    fn theme_control(&self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = Palette::settings(cx);
        let opts = prism::effective(self.draft.optics);

        let mode_slot = match self.draft.theme {
            1 | 3 | 4 => 1,
            2 | 5 | 6 => 2,
            _ => 0,
        };
        let show_dark = match mode_slot {
            1 => false,
            2 => true,
            _ => ThemeMode::from(w.appearance()) == ThemeMode::Dark,
        };

        // Top 3-way segmented selector with smooth sliding pill: 跟随系统 | 浅色 | 深色
        let mut classic = motion::track(
            div()
                .flex()
                .items_center()
                .self_start()
                .gap(px(2.))
                .p(px(3.))
                .rounded(px(8.))
                .border_1()
                .border_color(p.edge)
                .bg(p.bg.opacity(if p.dark { 0.65 } else { 0.85 })),
            "pref-theme-mode-mark",
            mode_slot,
            motion::Mark::Segment,
            p,
        );
        for index in 0..3 {
            let active = mode_slot == index;
            let seg = gpui_kit::base::Button::new(("pref-theme-mode", index))
                .h(px(28.))
                .px(px(14.))
                .rounded(px(6.))
                .text_size(widgets::font_size(12.5))
                .text_color(if active { p.ink } else { p.sub })
                .when(active, |b| b.font_weight(FontWeight::MEDIUM))
                .when(!active, |b| {
                    b.hover(move |s| s.bg(p.hover.opacity(0.65)).text_color(p.ink))
                })
                .child(tr(THEMES[index]))
                .on_click(cx.listener(move |s, _, _, cx| {
                    let target = match index {
                        0 => 0,
                        1 if matches!(s.draft.theme, 1 | 3 | 4) => s.draft.theme,
                        1 => 1,
                        2 if matches!(s.draft.theme, 2 | 5 | 6) => s.draft.theme,
                        _ => 2,
                    };
                    s.draft.theme = target;
                    s.note = "";
                    cx.notify()
                }));
            classic = classic.child(seg);
        }

        // Light or dark theme preview cards matched to the active mode segment.
        let previews: [(usize, &'static str, bool, bool, &'static str); 3] = if show_dark {
            [
                (2, "dark", true, false, "经典深色"),
                (5, "obsidian", true, true, "黑曜深"),
                (6, "warm", true, true, "暖碳深"),
            ]
        } else {
            [
                (1, "light", false, false, "经典浅色"),
                (3, "crystal", false, true, "琉璃浅"),
                (4, "alabaster", false, true, "暖白"),
            ]
        };
        let mut grid = div().flex().flex_wrap().gap(px(10.));
        for (index, preset, dark, is_prism, caption_label) in previews {
            let active = self.draft.theme == index;
            let card_p = Palette::build(preset, dark);
            let (base, paper, ink, accent) = if is_prism {
                prism::preview_colors(preset, opts)
            } else {
                (card_p.bg, card_p.panel, card_p.ink, card_p.accent)
            };
            let preview = (opts.mode != 0 && (is_prism || opts.host_effects)).then(|| {
                let theme = if is_prism {
                    preset
                } else if dark {
                    "host-dark"
                } else {
                    "host-light"
                };
                prism::Scene::swatch(theme, opts, cx.entity_id(), w, cx)
            });
            let has_preview = preview.is_some();

            let mini_sidebar = div()
                .w(px(40.))
                .h_full()
                .bg(card_p.panel)
                .border_r_1()
                .border_color(card_p.edge)
                .p(px(7.))
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .w(px(12.))
                        .h(px(3.))
                        .rounded_full()
                        .bg(ink.opacity(0.28)),
                )
                .child(div().w(px(22.)).h(px(3.5)).rounded_full().bg(accent))
                .child(
                    div()
                        .w(px(16.))
                        .h(px(3.))
                        .rounded_full()
                        .bg(ink.opacity(0.22)),
                );

            let mini_workspace = div()
                .relative()
                .flex_1()
                .h_full()
                .bg(base)
                .overflow_hidden()
                .when_some(preview, |d, image| {
                    d.child(gpui_kit::gpui::img(image).absolute().inset_0().size_full())
                })
                .child(
                    div()
                        .relative()
                        .size_full()
                        .p(px(8.))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .child(
                            div().w_full().flex().justify_end().child(
                                div()
                                    .w(px(34.))
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(accent.opacity(if dark { 0.48 } else { 0.38 })),
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .w(px(56.))
                                        .h(px(3.))
                                        .rounded_full()
                                        .bg(ink.opacity(0.32)),
                                )
                                .child(
                                    div()
                                        .w(px(76.))
                                        .h(px(3.))
                                        .rounded_full()
                                        .bg(ink.opacity(0.20)),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(16.))
                                .px(px(5.))
                                .rounded_full()
                                .when(!has_preview, |d| {
                                    d.border_1()
                                        .border_color(card_p.edge)
                                        .bg(paper.opacity(if dark { 0.84 } else { 0.94 }))
                                })
                                .flex()
                                .items_center()
                                .justify_end()
                                .child(
                                    div()
                                        .w(px(5.))
                                        .h(px(5.))
                                        .rounded_full()
                                        .bg(accent.opacity(0.9)),
                                ),
                        ),
                );

            let caption = div()
                .w_full()
                .h(px(34.))
                .px(px(10.))
                .bg(card_p.bg)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(widgets::font_size(12.5))
                        .text_color(if active { accent } else { card_p.ink })
                        .when(active, |d| d.font_weight(FontWeight::MEDIUM))
                        .child(icon(if dark { I::Moon } else { I::Sun }))
                        .child(tr(caption_label)),
                )
                .when(active, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .text_color(accent)
                            .child(icon(I::CircleCheck)),
                    )
                });

            let card = gpui_kit::base::Button::new(("pref-theme", index))
                .w(px(184.))
                .rounded(px(10.))
                .overflow_hidden()
                .flex()
                .flex_col()
                .p_0()
                .when_else(
                    active,
                    |b| b.border_2().border_color(accent),
                    |b| {
                        b.border_1()
                            .border_color(p.edge)
                            .hover(move |s| s.border_color(accent.opacity(0.65)))
                    },
                )
                .accessibility_label(tr(caption_label))
                .child(
                    div()
                        .w_full()
                        .h(px(78.))
                        .flex()
                        .overflow_hidden()
                        .child(mini_sidebar)
                        .child(mini_workspace),
                )
                .child(caption)
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.draft.theme = index;
                    s.note = "";
                    cx.notify()
                }));
            grid = grid.child(card);
        }

        div()
            .mt(px(12.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(classic)
            .child(grid)
    }
    pub(super) fn setting_card(
        &self,
        id: usize,
        p: Palette,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let d = &self.draft;
        let prefs = d.performance;
        let mut below = None;
        let mut error = None;
        if matches!(id, 2 | 4) && d.unavailable(id == 4) {
            error = Some(
                format!(
                    "字体不可用，正在使用 {}。可重新选择或恢复默认。",
                    d.family(id == 4)
                )
                .into_any_element(),
            );
        }
        let (symbol, hint, control) = match id {
            24 => (
                I::Monitor,
                tr("显示、隐藏、最小化与还原时淡入淡出。"),
                self.select(
                    "pref-window_motion",
                    ["跟随系统", "开启", "关闭"]
                        .map(|s| tr(s).to_owned())
                        .to_vec(),
                    d.performance.window_motion as usize,
                    |d, i| {
                        d.performance.window_motion = [Motion::System, Motion::On, Motion::Off][i]
                    },
                    cx,
                )
                .into_any_element(),
            ),
            25 => (
                I::Sparkles,
                tr("从托盘恢复时使用窗口过渡动画。"),
                self.toggle(25, "pref-fade", d.performance.fade, p, cx, |d, v| {
                    d.performance.fade = v
                }),
            ),
            26 => (
                I::Activity,
                tr("通信速率曲线的刷新上限，受显示器刷新率限制。"),
                self.select(
                    "pref-charts",
                    [
                        "节能 · 15 FPS",
                        "常规 · 30 FPS",
                        "均衡 · 60 FPS",
                        "流畅 · 120 FPS",
                    ]
                    .map(|s| tr(s).to_owned())
                    .to_vec(),
                    d.performance.charts as usize,
                    |d, i| d.performance.charts = i as u8,
                    cx,
                )
                .into_any_element(),
            ),
            27 => (
                I::Battery,
                tr("后台节能开启时生效，不改变串口收发。"),
                self.select(
                    "pref-background",
                    ["67 ms", "100 ms", "200 ms", "500 ms", "1 s"]
                        .map(|s| tr(s).to_owned())
                        .to_vec(),
                    d.performance.background as usize,
                    |d, i| d.performance.background = i as u8,
                    cx,
                )
                .into_any_element(),
            ),
            28 => (
                I::ScrollText,
                tr("只释放可重建的曲线贴图，不清除采集数据。"),
                self.select(
                    "pref-release",
                    ["从不", "1 分钟", "5 分钟", "15 分钟"]
                        .map(|s| tr(s).to_owned())
                        .to_vec(),
                    d.performance.release as usize,
                    |d, i| d.performance.release = i as u8,
                    cx,
                )
                .into_any_element(),
            ),
            29 => (
                I::Monitor,
                tr("关闭时使用 CPU 软件渲染。重启生效。"),
                self.toggle(
                    29,
                    "pref-software",
                    !d.performance.software,
                    p,
                    cx,
                    |d, v| d.performance.software = !v,
                ),
            ),
            30 => (
                I::Monitor,
                tr("不可用时自动回退。重启生效。"),
                self.gpu_choice(cx),
            ),
            31 => (
                I::Monitor,
                tr("恢复上次面板与会话布局，不自动连接或恢复发送。"),
                self.toggle(31, "pref-workspace", d.desktop.workspace, p, cx, |d, v| {
                    d.desktop.workspace = v
                }),
            ),
            32 => (
                I::Monitor,
                tr("启动时恢复上次的大小和位置。"),
                self.toggle(32, "pref-position", d.desktop.position, p, cx, |d, v| {
                    d.desktop.position = v
                }),
            ),
            33 => (
                I::Monitor,
                tr("启动时选择默认视图。"),
                self.select(
                    "pref-start",
                    ["默认", "串口会话", "模拟会话", "通信监视器", "Trice 设置"]
                        .map(|s| tr(s).to_owned())
                        .to_vec(),
                    d.desktop.start as usize,
                    |d, i| d.desktop.start = i as u8,
                    cx,
                )
                .into_any_element(),
            ),
            34 => (
                I::Monitor,
                tr("关闭主窗口时继续运行。右键托盘图标可退出。"),
                self.toggle(34, "pref-tray", d.desktop.tray, p, cx, |d, v| {
                    d.desktop.tray = v
                }),
            ),
            35 => (
                I::Monitor,
                tr("当前用户登录 Windows 时启动，不自动连接。"),
                self.toggle(35, "pref-autorun", d.desktop.autorun, p, cx, |d, v| {
                    d.desktop.autorun = v
                }),
            ),
            36 => (
                I::Activity,
                tr("用于通信速率显示。"),
                self.select(
                    "pref-bits",
                    ["B/s", "bit/s"].map(|s| tr(s).to_owned()).to_vec(),
                    d.desktop.bits as usize,
                    |d, i| d.desktop.bits = i == 1,
                    cx,
                )
                .into_any_element(),
            ),
            37 => (
                I::ScrollText,
                tr("只改变显示，不改变缓存容量。"),
                self.select(
                    "pref-decimal",
                    ["KiB / MiB", "KB / MB"].map(|s| tr(s).to_owned()).to_vec(),
                    d.desktop.decimal as usize,
                    |d, i| d.desktop.decimal = i == 1,
                    cx,
                )
                .into_any_element(),
            ),
            38 => (
                I::Type,
                tr("跟随系统或指定语言。"),
                self.select(
                    "pref-language",
                    ["跟随系统", "简体中文", "English"]
                        .map(|s| tr(s).to_owned())
                        .to_vec(),
                    d.desktop.language as usize,
                    |d, i| d.desktop.language = i as u8,
                    cx,
                )
                .into_any_element(),
            ),
            39 => (
                I::ScrollText,
                tr("只清理发送历史，保留指令库、日志和采集文件。"),
                self.history_button(cx),
            ),
            40 => (
                I::Download,
                update_hint(d.desktop),
                self.toggle(40, "pref-check", d.desktop.check, p, cx, |d, v| {
                    d.desktop.check = v
                }),
            ),
            41 => (
                I::Download,
                tr("选择接收的版本范围。"),
                self.select(
                    "pref-beta",
                    ["稳定版", "测试版"].map(|s| tr(s).to_owned()).to_vec(),
                    d.desktop.beta as usize,
                    |d, i| d.desktop.beta = i == 1,
                    cx,
                )
                .into_any_element(),
            ),
            42 => {
                use super::super::update::{UpdateStatus, format_last_checked, snapshot};
                let snap = snapshot();
                let checked_suffix = snap.last_checked_ms.map(|ms| {
                    let age = format_last_checked(ms, english());
                    if english() {
                        format!("Last checked: {age}")
                    } else {
                        format!("上次检查：{age}")
                    }
                });
                let (hint_text, btn_label, busy, link_btn) = match &snap.status {
                    UpdateStatus::Idle => {
                        if let Some(checked) = checked_suffix {
                            below = Some(
                                div()
                                    .text_sm()
                                    .text_color(p.sub)
                                    .child(checked)
                                    .into_any_element(),
                            );
                        }
                        (
                            "立即检查 GitHub Releases 新版本（不会自动下载或安装）。",
                            tr("检查更新"),
                            false,
                            None,
                        )
                    }
                    UpdateStatus::Checking => (
                        "正在连接 GitHub Releases 检查新版本…",
                        tr("检查中…"),
                        true,
                        None,
                    ),
                    UpdateStatus::UpToDate { latest, url } => {
                        let extra = checked_suffix
                            .map(|c| format!(" · {c}"))
                            .unwrap_or_default();
                        below = Some(
                            div()
                                .text_sm()
                                .text_color(p.good)
                                .child(format!("当前已是最新版本（远端最新：{latest}）{extra}"))
                                .into_any_element(),
                        );
                        (
                            "已完成 GitHub Releases 检查。",
                            tr("重新检查"),
                            false,
                            Some((tr("发布页"), url.clone(), false)),
                        )
                    }
                    UpdateStatus::Available(info) => {
                        let date_suffix = if info.published_date.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", info.published_date)
                        };
                        let extra = checked_suffix
                            .map(|c| format!(" · {c}"))
                            .unwrap_or_default();
                        below = Some(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.accent)
                                        .child(format!(
                                            "发现新版本 {} · {}{}{}",
                                            info.version, info.title, date_suffix, extra
                                        )),
                                )
                                .when(!info.notes_preview.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_sm()
                                            .text_color(p.sub)
                                            .whitespace_normal()
                                            .child(info.notes_preview.clone()),
                                    )
                                })
                                .into_any_element(),
                        );
                        (
                            "发现可下载的新版本，点击「前往下载」将在浏览器打开 GitHub 发布页。",
                            tr("重新检查"),
                            false,
                            Some((tr("前往下载"), info.url.clone(), true)),
                        )
                    }
                    UpdateStatus::NoRelease { url } => {
                        let extra = checked_suffix
                            .map(|c| format!(" · {c}"))
                            .unwrap_or_default();
                        below = Some(
                            div()
                                .text_sm()
                                .text_color(p.sub)
                                .child(format!(
                                    "仓库暂未发布正式 Release，发布后即可检测到新版本。{extra}"
                                ))
                                .into_any_element(),
                        );
                        (
                            "已连接 GitHub Releases。",
                            tr("重新检查"),
                            false,
                            Some((tr("发布页"), url.clone(), false)),
                        )
                    }
                    UpdateStatus::Failed(msg) => {
                        error = Some(msg.clone().into_any_element());
                        (
                            "检查更新失败，可重试或直接打开 GitHub 发布页。",
                            tr("重试"),
                            false,
                            Some((
                                tr("发布页"),
                                super::super::update::RELEASES_PAGE.to_owned(),
                                false,
                            )),
                        )
                    }
                };
                let mut actions = row().gap_2().child(mono(VERSION).text_color(p.sub));
                if let Some((lbl, url, highlight)) = link_btn {
                    let safe = super::super::update::safe_release_url(&url);
                    let copy_url = safe.clone();
                    actions = actions.child(
                        widgets::plain("pref-copy-release", p)
                            .label(tr("复制链接"))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                                s.note = "已复制发布页链接";
                                cx.notify();
                            })),
                    );
                    let open_btn = if highlight {
                        btn("pref-open-release", lbl).primary()
                    } else {
                        widgets::plain("pref-open-release", p).label(lbl)
                    };
                    actions = actions.child(open_btn.on_click(cx.listener(move |s, _, _, cx| {
                        s.open_release_page(safe.clone(), cx);
                    })));
                }
                actions = actions.child(
                    widgets::plain("pref-check-now", p)
                        .label(btn_label)
                        .disabled(busy)
                        .on_click(cx.listener(|s, _, _, cx| s.check_for_updates(cx))),
                );
                (I::RefreshCw, hint_text, actions.into_any_element())
            }
            19..=23 => {
                let (hint, header, body) = self.optics_card(id, p, w, cx);
                below = Some(body);
                (I::Sparkles, hint, header)
            }
            0 => {
                below = Some(self.theme_control(w, cx).into_any_element());
                (I::Contrast, "", div().into_any_element())
            }
            1 => (
                I::ZoomIn,
                tr("整体调整文字、图标与控件，范围 80%–150%。"),
                self.number(0, w, cx).into_any_element(),
            ),
            2 => (
                I::Type,
                tr("用于菜单、面板和工具栏。"),
                self.font_button(false, cx).into_any_element(),
            ),
            3 => (
                I::CaseSensitive,
                tr("基础字号 12–15 px，缩放前生效。"),
                self.number(1, w, cx).into_any_element(),
            ),
            4 => (
                I::Code,
                tr("用于实时日志、HEX 与离线日志。"),
                self.font_button(true, cx).into_any_element(),
            ),
            5 => (
                I::CaseSensitive,
                tr("字号 12–18 px，行高与折行同步调整。"),
                self.number(2, w, cx).into_any_element(),
            ),
            6 => (
                I::Sparkles,
                tr("控制页面切换、导航标记和面板过渡。"),
                self.select(
                    "motion",
                    ["跟随系统", "开启", "关闭"]
                        .map(|v| tr(v).to_owned())
                        .to_vec(),
                    prefs.motion as usize,
                    |d, i| d.performance.motion = [Motion::System, Motion::On, Motion::Off][i],
                    cx,
                )
                .into_any_element(),
            ),
            7 => (
                I::Activity,
                tr("自动模式按数据积压调整，最高 60 FPS。收发周期保持不变。"),
                self.select(
                    "refresh",
                    performance::RATES.map(|v| tr(v).to_owned()).to_vec(),
                    prefs.rate as usize,
                    |d, i| {
                        d.performance.rate = [Rate::Auto, Rate::Fps15, Rate::Fps30, Rate::Fps60][i]
                    },
                    cx,
                )
                .into_any_element(),
            ),
            8 => (
                I::Battery,
                tr("失焦时使用下方的后台刷新间隔。"),
                row()
                    .gap_2()
                    .child(if prefs.saving { tr("开") } else { tr("关") })
                    .child(
                        Switch::new("saving")
                            .checked(prefs.saving)
                            .color(p.accent)
                            .accessibility_label("后台节能")
                            .on_change(cx.listener(|s, v: &bool, _, cx| {
                                s.draft.performance.saving = *v;
                                s.note = "";
                                cx.notify()
                            })),
                    )
                    .into_any_element(),
            ),
            9 => {
                let searching = !self.query.read(cx).value().trim().is_empty();
                (
                    I::Monitor,
                    tr("查看渲染设备、加速模式与当前会话的刷新统计。"),
                    btn(
                        "diagnostic-fold",
                        if self.details || searching {
                            tr("收起诊断")
                        } else {
                            tr("查看诊断")
                        },
                    )
                    .outline()
                    .disabled(searching)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.details = !s.details;
                        cx.notify()
                    }))
                    .into_any_element(),
                )
            }
            10..=13 => {
                let i = id - 10;
                if d.keys[i] != 0 && d.keys.iter().filter(|&&key| key == d.keys[i]).count() > 1 {
                    error = Some("快捷键重复，请重新录入".into_any_element());
                }
                if id == 13 {
                    below=Some(row().mt_2().pl(px(36.)).gap_2().child(div().flex_1().min_w_0().whitespace_normal().text_size(widgets::font_size(12.)).text_color(p.sub).child("支持 F6–F9、Ctrl / Shift 加 F6–F9 或 Ctrl+Alt 加字母。Delete 解绑，Esc 取消。")).child(btn("reset-keys",tr("恢复默认快捷键")).on_click(cx.listener(|s,_,_,cx|{s.capture=None;s.draft.keys=default_keys();s.note="";cx.notify()}))).into_any_element());
                }
                (
                    I::Keyboard,
                    "仅实时工作区",
                    self.key_button(i, w, cx).into_any_element(),
                )
            }
            14 => {
                below = Some(
                    div()
                        .mt_2()
                        .ml(px(36.))
                        .font(d.face(true))
                        .text_size(px(d.log_size()))
                        .line_height(px(d.log_height()))
                        .children(
                            [
                                ("09:12:59.162", false, "Temperature=25.36"),
                                ("09:12:59.168", true, "AT+INFO"),
                                ("09:12:59.175", false, "55 AA 01 02 FF"),
                                ("09:12:59.182", false, "[INFO] 设备就绪"),
                            ]
                            .map(|(at, tx, msg)| {
                                row()
                                    .gap_2()
                                    .h(px(d.log_height()))
                                    .child(div().text_color(p.sub).child(at))
                                    .child(
                                        div()
                                            .text_color(if tx { p.tx } else { p.rx })
                                            .child(if tx { "↑ TX" } else { "↓ RX" }),
                                    )
                                    .child(div().min_w_0().truncate().child(msg))
                            }),
                        )
                        .into_any_element(),
                );
                (
                    I::List,
                    tr("实时与离线日志的行距。"),
                    self.select(
                        "log-spacing",
                        [tr("标准"), tr("紧凑"), tr("宽松")]
                            .map(String::from)
                            .to_vec(),
                        d.spacing.unwrap_or_default(),
                        |d, i| d.spacing = (i != 0).then_some(i),
                        cx,
                    )
                    .into_any_element(),
                )
            }
            15 => (
                I::Send,
                tr("选择 Enter 发送时，使用 Shift+Enter 换行。"),
                self.select(
                    "send-key",
                    ["Ctrl+Enter", "Enter"].map(String::from).to_vec(),
                    usize::from(d.enter_send),
                    |d, i| d.enter_send = i == 1,
                    cx,
                )
                .into_any_element(),
            ),
            17 => {
                below = Some(self.swatches(p, w, cx).into_any_element());
                (
                    I::Palette,
                    tr("选择色块后输入 HEX 或选择色调，前五色也用于关键词高亮"),
                    btn("reset-color", "还原此色")
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.hex.update(cx, |v, cx| v.set_value("", w, cx));
                            s.draft.colors[s.swatch] = None;
                            cx.notify()
                        }))
                        .into_any_element(),
                )
            }
            18 => {
                below = Some(self.groups(p, cx).into_any_element());
                let locked =
                    self.backup.busy || self.backup.pending() || !self.backup.mask.contains(&true);
                (
                    I::Download,
                    tr("选择导入或导出的分组"),
                    row()
                        .gap_2()
                        .child(
                            btn("import-settings", tr("导入…"))
                                .disabled(locked)
                                .on_click(cx.listener(|s, _, w, cx| s.transfer(true, w, cx))),
                        )
                        .child(
                            btn("export-settings", tr("导出…"))
                                .disabled(locked)
                                .on_click(cx.listener(|s, _, w, cx| s.transfer(false, w, cx))),
                        )
                        .into_any_element(),
                )
            }
            _ => {
                below = Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_sm()
                        .text_color(p.sub)
                        .child("Obsidian Prism © 2026 RMvdesi · https://github.com/RMvdesi/obsidian-prism")
                        .child("Codex Prism · XiGuaOhh · https://github.com/XiGuaOhh/codex-prism")
                        .into_any_element(),
                );
                (
                    I::Terminal,
                    tr("串口调试助手 · Rust / GPUI Kit · Reasonix Desktop"),
                    mono(VERSION).into_any_element(),
                )
            }
        };
        let hint = tr(hint);
        let title = label(id);
        let mut controls = if id == 0 { Vec::new() } else { vec![control] };
        if !matches!(id, 0 | 6..=9 | 16..=42) {
            controls.push(
                widgets::plain(("restore-option", id), p)
                    .label(tr("恢复默认"))
                    .accessibility_label(format!("恢复{title}默认值"))
                    .on_click(cx.listener(move |s, _, w, cx| s.reset_field(id, w, cx)))
                    .into_any_element(),
            );
        }
        let tint = if self.query.read(cx).focus_handle(cx).is_focused(w)
            && !self.query.read(cx).value().is_empty()
            && self.matches.get(self.result) == Some(&id)
        {
            0.65
        } else if let Some((_, at)) = self.located.filter(|(target, _)| *target == id) {
            let t = (at.elapsed().as_secs_f32() / 1.8).min(1.);
            if t < 1. {
                w.request_animation_frame();
            }
            if motion::enabled(cx) {
                1. - theme::ease_out(t)
            } else if t < 1. {
                1.
            } else {
                0.
            }
        } else {
            0.
        };
        Self::setting_frame(
            p,
            id,
            tint,
            Icon::new(symbol).size(px(20.)).into_any_element(),
            title,
            (!hint.is_empty()).then(|| hint.into_any_element()),
            error,
            controls,
            below,
        )
    }
}
