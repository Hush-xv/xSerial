//! Application-local subset of frontend/pages/settings/hotkey.rs.
//! Values 0..=4 retain the V8.0 JSON assignments. Never capture editing keys.
use super::*;
pub(super) fn valid(i: usize) -> bool {
    i <= 16 || (32..58).contains(&i)
}
pub(in crate::desktop) fn key_name(i: usize) -> String {
    match i {
        0..=4 => KEYS[i].into(),
        5..=16 => format!(
            "{}{}",
            ["", "Ctrl+", "Shift+", "Ctrl+Shift+"][(i - 1) / 4],
            KEYS[(i - 1) % 4 + 1]
        ),
        32..=57 => format!("Ctrl+Alt+{}", (b'A' + (i - 32) as u8) as char),
        _ => String::new(),
    }
}
pub(in crate::desktop) fn binding(e: &KeyDownEvent) -> Option<usize> {
    let m = e.keystroke.modifiers;
    let key = e.keystroke.key.as_str();
    if m.platform || m.function {
        return None;
    }
    if m.alt {
        let c = *key.as_bytes().first()?;
        return (m.control && !m.shift && key.len() == 1 && c.is_ascii_alphabetic())
            .then(|| 32 + (c.to_ascii_lowercase() - b'a') as usize);
    }
    KEYS[1..]
        .iter()
        .position(|v| v.eq_ignore_ascii_case(key))
        .map(|i| 1 + i + 4 * usize::from(m.control) + 8 * usize::from(m.shift))
}
impl Settings {
    pub(super) fn key_button(&self, i: usize, _: &Window, cx: &Context<Self>) -> Button {
        let active = self.capture == Some(i);
        btn(
            ("capture-key", i),
            if active {
                "按下快捷键…".into()
            } else {
                key_name(self.draft.keys[i])
            },
        )
        .w(widgets::font_size(196.))
        .outline()
        .selected(active)
        .relative()
        .when(active, |b| {
            b.child(widgets::focus_ring(Palette::settings(cx).accent, px(1.)))
        })
        .on_click(cx.listener(move |s, _, w, cx| {
            s.capture = (!active).then_some(i);
            s.note = "";
            s.focus.focus(w, cx);
            cx.notify()
        }))
    }
    pub(super) fn settings_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = e.keystroke.key.as_str();
        if self.closing {
            if !e.is_held {
                match key {
                    "tab" | "left" | "right" => {
                        let back = key == "left" || key == "tab" && e.keystroke.modifiers.shift;
                        self.close_choice = (self.close_choice + if back { 2 } else { 1 }) % 3;
                        if self.close_choice == 1 && !keys_valid(self.draft.keys) {
                            self.close_choice = if back { 0 } else { 2 }
                        }
                    }
                    "escape" => self.closing = false,
                    "enter" | "space" if e.keystroke.modifiers == Modifiers::default() => {
                        match self.close_choice {
                            1 => self.apply(w, cx),
                            2 => w.remove_window(),
                            _ => self.closing = false,
                        }
                    }
                    _ => {}
                }
                cx.notify()
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.picker.open {
            self.picker_key(e, w, cx);
            return;
        }
        if w.context_stack()
            .iter()
            .any(|v| v.contains("ParameterSelect") || v.contains("PopupMenu"))
        {
            return;
        }
        if self.query.read(cx).is_composing() {
            return;
        }
        if let Some(i) = self.capture {
            if !e.is_held {
                if key == "escape" {
                    self.capture = None;
                    self.note = "";
                } else if let Some(code) = if matches!(key, "delete" | "backspace") {
                    Some(0)
                } else {
                    binding(e)
                } {
                    self.draft.keys[i] = code;
                    self.capture = None;
                    self.note = "";
                } else {
                    self.note = "不支持此组合，请重新输入";
                }
                cx.notify()
            }
        } else if key == "f"
            && e.keystroke.modifiers
                == (Modifiers {
                    control: true,
                    ..Default::default()
                })
        {
            self.query.read(cx).focus_handle(cx).focus(w, cx);
        } else if !self.query.read(cx).value().is_empty()
            && self.query.read(cx).focus_handle(cx).is_focused(w)
        {
            match key {
                "escape" => self.clear_query(w, cx),
                "down" => self.result = (self.result + 1).min(self.matches.len().saturating_sub(1)),
                "up" => self.result = self.result.saturating_sub(1),
                "enter" => {
                    if let Some(&id) = self.matches.get(self.result) {
                        self.locate(id, w, cx)
                    }
                }
                _ => return,
            }
            if matches!(key, "up" | "down") {
                self.rail.reveal = self.matches.get(self.result).copied();
            }
            cx.notify()
        } else if key == "escape" {
            self.request_close(w, cx)
        } else {
            return;
        }
        cx.stop_propagation();
        w.prevent_default();
    }
}
