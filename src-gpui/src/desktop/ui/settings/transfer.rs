//! Reasonix frontend/pages/components/color_picker.rs and pages/settings/transfer.rs.
//! Transfer only portable settings. Imported data stays in the draft until Apply.
use super::*;
pub(super) fn rgba_from_rgb([r, g, b]: [u8; 3]) -> Hsla {
    gpui_kit::gpui::rgba((u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | 0xFF)
        .into()
}

pub(super) fn format_hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub(super) fn rgb_to_hsv([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let rf = f32::from(r) / 255.;
    let gf = f32::from(g) / 255.;
    let bf = f32::from(b) / 255.;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let hue = if delta <= 1e-6 {
        0.
    } else if (max - rf).abs() <= 1e-6 {
        60. * (((gf - bf) / delta).rem_euclid(6.))
    } else if (max - gf).abs() <= 1e-6 {
        60. * ((bf - rf) / delta + 2.)
    } else {
        60. * ((rf - gf) / delta + 4.)
    };
    let sat = if max <= 1e-6 { 0. } else { delta / max };
    (hue, sat, max)
}

pub(super) fn hsv_to_rgb(hue: f32, sat: f32, val: f32) -> [u8; 3] {
    let h = hue.rem_euclid(360.);
    let s = sat.clamp(0., 1.);
    let v = val.clamp(0., 1.);
    let c = v * s;
    let x = c * (1. - ((h / 60.) % 2. - 1.).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60. {
        (c, x, 0.)
    } else if h < 120. {
        (x, c, 0.)
    } else if h < 180. {
        (0., c, x)
    } else if h < 240. {
        (0., x, c)
    } else if h < 300. {
        (x, 0., c)
    } else {
        (c, 0., x)
    };
    [
        ((r1 + m) * 255.).round().clamp(0., 255.) as u8,
        ((g1 + m) * 255.).round().clamp(0., 255.) as u8,
        ((b1 + m) * 255.).round().clamp(0., 255.) as u8,
    ]
}

pub(in crate::desktop) fn swatch_color(i: usize, fallback: Hsla) -> Hsla {
    CURRENT.with_borrow(|d| d.colors[i].map(rgba_from_rgb).unwrap_or(fallback))
}
pub(in crate::desktop) fn swatch_colors<const N: usize>(fallback: [Hsla; N]) -> [Hsla; N] {
    std::array::from_fn(|i| swatch_color(i, fallback[i]))
}

pub(in crate::desktop) fn defaults(dark: bool) -> [u32; 8] {
    if !dark {
        [
            0x135c99_u32,
            0x994400,
            0x137637,
            0xbf2641,
            0x7043ba,
            0x897000,
            0x925839,
            0x515963,
        ]
    } else {
        [
            0x53a9fd_u32,
            0xffb45b,
            0x58c667,
            0xff6d7f,
            0xaf92fb,
            0xe8d836,
            0xc79579,
            0xd4d4d4,
        ]
    }
}

impl Settings {
    pub(super) fn color_preview(&self, p: Palette, cx: &Context<Self>) -> Div {
        let base = defaults(p.dark);
        let colors = std::array::from_fn::<_, 8, _>(|i| {
            self.draft.colors[i].unwrap_or_else(|| {
                let [_, r, g, b] = base[i].to_be_bytes();
                [r, g, b]
            })
        });
        let mut bar = row().gap_1();
        for (i, color) in colors.iter().copied().enumerate() {
            bar = bar.child(
                div()
                    .id(("swatch", i))
                    .size(px(24.))
                    .rounded_md()
                    .border_2()
                    .border_color(if self.swatch == i { p.ink } else { p.edge })
                    .bg(rgba_from_rgb(color))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(format!("通道 {} {}", i + 1, format_hex(color)))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.swatch = i;
                        s.hsv.select(color);
                        s.hex
                            .update(cx, |v, cx| v.set_value(format_hex(color), w, cx));
                        cx.notify()
                    })),
            );
        }
        let selected = colors[self.swatch];
        div().flex().flex_col().gap_2()
            .child(bar.child(mono(format_hex(selected))))
            .child(self.hsv_fields(p, selected, cx))
    }
    pub(super) fn swatches(&self, p: Palette, w: &Window, cx: &Context<Self>) -> Div {
        div()
            .ml(px(36.))
            .mt_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.preview.clone().cached(hsv::preview_style(w)))
            .child(
                row()
                    .gap_2()
                    .child(div().w(px(124.)).child(widgets::text_box(
                        &self.hex,
                        widgets::input(&self.hex),
                        p,
                        false,
                        w,
                        cx,
                    )))
                    .child(
                        btn("use-hex", "使用颜色").on_click(cx.listener(|s, _, _, cx| {
                            let text = s.hex.read(cx).value();
                            let raw = text.trim();
                            let code = raw.strip_prefix('#').unwrap_or(raw);
                            if code.len() == 6
                                && code.bytes().all(|b| b.is_ascii_hexdigit())
                                && let Ok(value) = u32::from_str_radix(code, 16)
                            {
                                let [_, r, g, b] = value.to_be_bytes();
                                s.draft.colors[s.swatch] = Some([r, g, b]);
                                s.hsv.select([r, g, b]);
                                s.note = "";
                            } else {
                                s.note = "请输入六位 HEX 颜色";
                            }
                            cx.notify()
                        })),
                    ),
            )
    }
    pub(super) fn transfer(&mut self, import: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.backup.busy || self.backup.pending() || !self.backup.mask.contains(&true) {
            return;
        }
        if import {
            self.backup.busy = true;
            let pick = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("导入 xSerial 设置".into()),
            });
            let original = self.draft.clone();
            cx.spawn_in(w, async move |weak, cx| {
                let data = match pick.await {
                    Ok(Ok(None)) => {
                        let _ = weak.update(cx, |s, cx| {
                            s.backup.busy = false;
                            cx.notify()
                        });
                        return;
                    }
                    Ok(Ok(Some(paths))) if paths.len() == 1 => {
                        cx.background_spawn(async move {
                            use std::io::Read;
                            let mut buf = Vec::new();
                            std::fs::File::open(&paths[0])
                                .ok()?
                                .take(backup::LIMIT as u64 + 1)
                                .read_to_end(&mut buf)
                                .ok()?;
                            (buf.len() <= backup::LIMIT).then_some(buf)
                        })
                        .await
                    }
                    _ => None,
                };
                let _ = weak.update_in(cx, |s, w, cx| {
                    s.backup.busy = false;
                    if s.draft != original || s.closing {
                        s.note = "草稿已更改，请重新导入";
                    } else if let Some(data) = data {
                        let d = match s.stage(&data, cx) {
                            Ok(d) => d,
                            Err(message) => {
                                s.note = message;
                                cx.notify();
                                return;
                            }
                        };
                        let autorun=s.draft.desktop.autorun;
                        s.draft = d;
                        s.draft.desktop.autorun=autorun;
                        s.hex.update(cx, |v, cx| v.set_value("", w, cx));
                        s.sync_numbers(w, cx);
                        s.note = if s.draft.enter_send != original.enter_send {
                            "已导入草稿，发送快捷键有变化，请核对"
                        } else {
                            "已导入草稿，应用后生效"
                        };
                    } else {
                        s.note = "导入失败，请检查设置文件";
                    }
                    cx.notify();
                });
            })
            .detach();
        } else {
            let data = match self.encode(cx) {
                Ok(d) => d,
                Err(message) => {
                    self.note = message;
                    cx.notify();
                    return;
                }
            };
            if !self.draft.valid() || data.len() > backup::LIMIT {
                self.note = "导出失败，请检查设置";
                cx.notify();
                return;
            }
            self.backup.busy = true;
            let pick =
                cx.prompt_for_new_path(std::path::Path::new("."), Some("xserial-settings.json"));
            cx.spawn(async move |weak, cx| {
                let ok = match pick.await {
                    Ok(Ok(None)) => {
                        let _ = weak.update(cx, |s, cx| {
                            s.backup.busy = false;
                            cx.notify()
                        });
                        return;
                    }
                    Ok(Ok(Some(path))) => {
                        cx.background_spawn(async move { atomic_save(&path, &data).is_ok() })
                            .await
                    }
                    _ => false,
                };
                let _ = weak.update(cx, |s, cx| {
                    s.backup.busy = false;
                    s.note = if ok {
                        "已导出设置"
                    } else {
                        "导出失败，请检查写入权限"
                    };
                    cx.notify()
                });
            })
            .detach();
        }
    }
}
