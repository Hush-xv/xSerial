use super::*;

#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in crate::desktop) enum Motion {
    #[default]
    System,
    On,
    Off,
}
#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Rate {
    Auto,
    Fps15,
    Fps30,
    #[default]
    Fps60,
}
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(in crate::desktop) struct Performance {
    pub(super) motion: Motion,
    pub(in crate::desktop) window_motion: Motion,
    pub(in crate::desktop) fade: bool,
    pub(in crate::desktop) charts: u8,
    pub(in crate::desktop) background: u8,
    pub(in crate::desktop) release: u8,
    pub(in crate::desktop) software: bool,
    pub(in crate::desktop) adapter: Option<(u32, u32, Option<u32>, Option<(u32, u32, u32)>)>,
    pub(super) rate: Rate,
    pub(super) saving: bool,
}
impl Default for Performance {
    fn default() -> Self {
        Self {
            motion: Motion::System,
            window_motion: Motion::System,
            fade: false,
            charts: 2,
            background: 0,
            release: 0,
            software: false,
            adapter: None,
            rate: Rate::Fps60,
            saving: true,
        }
    }
}
pub(super) const RATES: [&str; 4] = ["自动", "节能 · 15 FPS", "常规 · 30 FPS", "均衡 · 60 FPS"];

fn group(p: Palette) -> Div {
    div()
        .border_1()
        .border_color(p.edge)
        .rounded_md()
        .overflow_hidden()
}
#[cfg(windows)]
fn system_motion() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut enabled = 0i32;
    // SPI_GETCLIENTAREAANIMATION writes a Win32 BOOL to the caller's buffer.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::from_mut(&mut enabled).cast()),
            Default::default(),
        )
    }
    .is_ok()
        && enabled != 0
}
#[cfg(not(windows))]
fn system_motion() -> bool {
    true
}

pub(in crate::desktop) fn motion_enabled() -> bool {
    optics_motion() && !CURRENT.with_borrow(|a| {
        (a.theme >= 3 || a.optics.host_effects) && a.optics.mode > 0 && a.optics.reduce_host
    })
}
pub(in crate::desktop) fn optics_motion() -> bool {
    enabled(CURRENT.with_borrow(|a| a.performance.motion))
}
pub(in crate::desktop) fn windows_motion() -> bool {
    enabled(super::performance().window_motion)
}
fn enabled(pref: Motion) -> bool {
    match pref {
        Motion::Off => false,
        Motion::On => true,
        Motion::System => {
            thread_local! {static SYSTEM:std::cell::Cell<Option<(Instant,bool)>>=const{std::cell::Cell::new(None)};}
            SYSTEM.with(|v| match v.get() {
                Some((at, value)) if at.elapsed() < Duration::from_secs(1) => value,
                _ => {
                    let enabled = system_motion();
                    v.set(Some((Instant::now(), enabled)));
                    enabled
                }
            })
        }
    }
}

impl Performance {
    // Scrolling continues between packets, even after the last transfer.
    pub(in crate::desktop) fn rate_chart_fps(&self, active: bool) -> u32 {
        let fps = [15, 30, 60, 120][self.charts as usize];
        if self.saving && !active {
            fps.min(self.background_fps())
        } else {
            fps
        }
    }
    fn background_fps(&self) -> u32 {
        [15, 10, 5, 2, 1][self.background as usize]
    }

    pub(in crate::desktop) fn fps(&self, active: bool, bytes: usize) -> u32 {
        if self.saving && !active {
            return self.background_fps();
        }
        match self.rate {
            Rate::Auto if bytes >= 16384 => 60,
            Rate::Auto if bytes >= 1024 => 30,
            Rate::Auto | Rate::Fps15 => 15,
            Rate::Fps30 => 30,
            Rate::Fps60 => 60,
        }
    }
}

// Keep the one-second updates local to the mounted, visible diagnostic view.
struct Diagnostics {
    owner: WeakEntity<Console>,
    settings: WeakEntity<Settings>,
    viewport: ScrollHandle,
    timer: Option<Task<()>>,
}
pub(super) fn graphics_body(
    settings: WeakEntity<Settings>,
    owner: WeakEntity<Console>,
    viewport: ScrollHandle,
    w: &mut Window,
    cx: &mut App,
) -> AnyElement {
    w.use_keyed_state("graphics-body", cx, |_, _| Diagnostics {
        owner,
        settings,
        viewport,
        timer: None,
    })
    .into_any_element()
}
impl Render for Diagnostics {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = self.viewport.clone();
        let weak = cx.weak_entity();
        let active = w.is_window_active();
        div()
            .w_full()
            .child(self.graphics_body(Palette::settings(cx), cx))
            .on_children_prepainted(move |children, _, cx| {
                let frame = viewport.bounds();
                let visible = active
                    && children
                        .first()
                        .is_some_and(|b| b.bottom() > frame.top() && b.top() < frame.bottom());
                if weak.read_with(cx, |s, _| s.timer.is_some()).ok() == Some(visible) {
                    return;
                }
                let weak = weak.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |s, cx| {
                        s.timer = visible.then(|| {
                            cx.spawn(async move |weak, cx| {
                                loop {
                                    cx.background_executor().timer(Duration::from_secs(1)).await;
                                    if weak.update(cx, |_, cx| cx.notify()).is_err() {
                                        break;
                                    }
                                }
                            })
                        });
                        if visible {
                            cx.notify()
                        }
                    });
                });
            })
    }
}
impl Diagnostics {
    fn diagnostics(&self, cx: &App) -> Vec<(&'static str, String)> {
        let Some(owner) = self.owner.upgrade() else {
            return vec![("主窗口", "已关闭".into())];
        };
        let app = owner.read(cx);
        let tab = app.tab();
        let sim = tab.log.read(cx).sim();
        let gpu = app.graphics.as_ref();
        let mode = match gpu {
            Some(g) if g.is_software_emulated => "软件渲染",
            Some(_) => "硬件加速",
            None => "无法读取",
        };
        let prefs = current().performance;
        let updates = tab
            .refresh
            .recent
            .iter()
            .filter(|at| at.elapsed() < Duration::from_secs(1))
            .count();
        let status = if !app.visible || app.offline.visible {
            "后台 · 暂停绘制".into()
        } else if !sim.live() {
            "暂停显示".into()
        } else if updates == 0 {
            "按需刷新".into()
        } else {
            format!("{updates} 次 / 秒")
        };
        let mut lines = vec![
            (
                "渲染后端",
                if cfg!(windows) {
                    "Direct3D 11"
                } else {
                    "系统默认"
                }
                .into(),
            ),
            ("渲染方式", mode.into()),
            (
                "实际渲染设备",
                gpu.map_or_else(|| "未知".into(), |g| g.device_name.clone()),
            ),
            (
                "驱动版本",
                gpu.map_or_else(|| "未知".into(), |g| g.driver_info.clone()),
            ),
            ("日志刷新上限", RATES[prefs.rate as usize].into()),
            ("数据刷新请求", status),
            (
                "日志缓存",
                format!("{} / {} B", count(sim.stored), count(simulation::LIMIT)),
            ),
            ("缓存记录", format!("{} 行", count(sim.row_count()))),
            ("缓存已淘汰", format!("{} B", count(sim.evicted))),
        ];
        if graphics_startup::recovering() {
            lines.insert(
                4,
                ("启动保护", "上次启动异常 · 本次已临时使用软件渲染".into()),
            );
        }
        if prefs.saving && !app.active_window && app.visible {
            let at = if graphics_startup::recovering() { 6 } else { 5 };
            lines.insert(
                at,
                (
                    "后台节能",
                    format!("已生效 · 上限 {} FPS", prefs.background_fps()),
                ),
            );
        }
        lines
    }
    fn graphics_body(&self, p: Palette, cx: &Context<Self>) -> Div {
        let lines = self.diagnostics(cx);
        let section = |items: &[(&'static str, String)]| {
            group(p).children(items.iter().map(|(key, value)| {
                row()
                    .min_h(px(38.))
                    .px_3()
                    .bg(p.bg)
                    .border_b_1()
                    .border_color(p.edge)
                    .child(div().text_color(p.sub).child(*key))
                    .child(spacer())
                    .child(
                        div()
                            .id(SharedString::from(format!("value-{key}")))
                            .min_w_0()
                            .truncate()
                            .child(value.clone())
                            .tooltip({
                                let tip = value.clone();
                                move |w, cx| widgets::tooltip(tip.clone(), w, cx)
                            }),
                    )
            }))
        };
        let split = (if graphics_startup::recovering() { 5 } else { 4 }).min(lines.len());
        let text = lines
            .iter()
            .map(|(k, v)| format!("{k}  {v}"))
            .collect::<Vec<_>>()
            .join("\r\n");
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(section(&lines[..split]))
            .child(
                row()
                    .mt_4()
                    .mb_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("当前串口会话"),
                    )
                    .child(spacer())
                    .child(btn("copy-render", "复制诊断信息").on_click(cx.listener(
                        move |s, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            let _ = s.settings.update(cx, |settings, cx| {
                                settings.note = "诊断已复制";
                                cx.notify()
                            });
                        },
                    ))),
            )
            .child(section(&lines[split..]))
            .child(
                div()
                    .mt_3()
                    .text_size(px(12.))
                    .text_color(p.sub)
                    .child("统计最近一秒合并后的数据刷新请求。实际呈现帧率由系统和显示器决定。"),
            )
    }
}
