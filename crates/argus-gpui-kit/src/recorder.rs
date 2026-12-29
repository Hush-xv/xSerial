//! Key chord recording. Native registration and layout mapping stay in the host.
use crate::controls::Controls;
use gpui_kit::*;
pub trait KeyMap: Default {
    fn code(key: &str) -> Option<(String, bool)>;
    fn label(code: &str) -> Option<String>;
    fn store(mods: Mods, code: &str) -> String;
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}
impl Mods {
    fn any(&self) -> bool {
        self.ctrl || self.alt || self.shift || self.win
    }
}
/// Why nothing was committed, or what the keys did not do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hint {
    NoKey,
    Order,
    LockKey,
    MultipleKeys,
    Unsupported(String),
}

/// A key of the chord being recorded, as shown while recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChordKey {
    Modifier(&'static str),
    Lock,
    Key(String),
}

#[derive(Clone, Default, Debug)]
pub struct Recording<M> {
    pub map: std::marker::PhantomData<M>,
    /// Modifiers down now.
    pub mods: Mods,
    /// Ordinary keys down now, by GPUI key name.
    pub keys: Vec<String>,
    /// Every key pressed since the keys were last all up, in order.
    pub chord: Vec<ChordKey>,
    /// The main key and the combination it makes, until it comes up.
    pub pending: Option<(String, String, Mods)>,
    /// A modifier went down after the main key.
    pub order: bool,
    pub hint: Option<Hint>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    Cancel,
    Disable,
    Commit(String),
}
impl<M: KeyMap> Recording<M> {
    /// The modifiers changed (GPUI reports them apart from other keys).
    pub fn modifiers(&mut self, mods: Mods, capslock_changed: bool) -> Effect {
        if capslock_changed {
            if self.mods == Mods::default() && self.keys.is_empty() {
                self.chord.clear();
                self.order = false;
            }
            if !self.chord.contains(&ChordKey::Lock) {
                self.chord.push(ChordKey::Lock);
            }
            self.hint = Some(Hint::LockKey);
            return Effect::None;
        }
        let before = self.mods;
        if !before.any() && self.keys.is_empty() && mods.any() {
            self.chord.clear();
            self.order = false;
            self.hint = None;
        }
        for (was, now, name) in [
            (before.ctrl, mods.ctrl, "Ctrl"),
            (before.alt, mods.alt, "Alt"),
            (before.shift, mods.shift, "Shift"),
            (before.win, mods.win, "Win"),
        ] {
            if now && !was {
                if !self.chord.contains(&ChordKey::Modifier(name)) {
                    self.chord.push(ChordKey::Modifier(name));
                }
                // A modifier the main key went down without: pressed too late.
                if let Some((_, _, held)) = &self.pending {
                    let had = match name {
                        "Ctrl" => held.ctrl,
                        "Alt" => held.alt,
                        "Shift" => held.shift,
                        _ => held.win,
                    };
                    if !had {
                        self.order = true;
                    }
                }
            }
        }
        self.mods = mods;
        self.settle()
    }

    /// A key other than a modifier went down.
    pub fn key_down(&mut self, key: &str, mods: Mods, repeat: bool) -> Effect {
        if repeat {
            return Effect::None;
        }
        if !self.mods.any() && self.keys.is_empty() {
            self.chord.clear();
            self.order = false;
            self.hint = None;
        }
        self.mods = Mods {
            shift: self.mods.shift || mods.shift,
            ..mods
        };
        // Tab and Shift+Tab move the focus on, out of the recording.
        if key.eq_ignore_ascii_case("tab") && !mods.ctrl && !mods.alt && !mods.win {
            *self = Recording::default();
            return Effect::Cancel;
        }
        if !mods.any() && self.keys.is_empty() {
            if key.eq_ignore_ascii_case("escape") {
                *self = Recording::default();
                return Effect::Cancel;
            }
            if key.eq_ignore_ascii_case("backspace") {
                *self = Recording::default();
                return Effect::Disable;
            }
        }
        let mapped = M::code(key);
        let identity = mapped.as_ref().map_or(key, |(code, _)| code.as_str());
        let others = self.keys.iter().any(|k| k != identity);
        if !self.keys.iter().any(|k| k == identity) {
            self.keys.push(identity.to_owned());
        }
        let label = mapped
            .as_ref()
            .and_then(|(code, _)| M::label(code))
            .unwrap_or_else(|| key.to_uppercase());
        let entry = ChordKey::Key(label.clone());
        if !self.chord.contains(&entry) {
            self.chord.push(entry);
        }
        // Another ordinary key still down: a hotkey is modifiers and one key.
        if others {
            self.pending = None;
            self.hint = Some(Hint::MultipleKeys);
            return Effect::None;
        }
        let Some((code, shifted)) = mapped else {
            self.pending = None;
            self.hint = Some(Hint::Unsupported(label));
            return Effect::None;
        };
        let held = Mods {
            shift: mods.shift || shifted,
            ..mods
        };
        self.pending = Some((code.clone(), M::store(held, &code), held));
        self.order = false;
        self.hint = None;
        Effect::None
    }

    /// A key other than a modifier came up.
    pub fn key_up(&mut self, key: &str) -> Effect {
        let mapped = M::code(key);
        let key = mapped.as_ref().map_or(key, |(code, _)| code.as_str());
        self.keys.retain(|k| k != key);
        if let Some((pending, hotkey, _)) = self.pending.clone()
            && pending == key
        {
            self.pending = None;
            if self.order {
                self.hint = Some(Hint::Order);
                return Effect::None;
            }
            return Effect::Commit(hotkey);
        }
        self.settle()
    }

    /// Everything up and no main key: modifiers alone (CapsLock aside).
    fn settle(&mut self) -> Effect {
        let only_modifiers = self
            .chord
            .iter()
            .any(|k| matches!(k, ChordKey::Modifier(_)))
            && !self.chord.iter().any(|k| matches!(k, ChordKey::Key(_)));
        if !self.mods.any()
            && self.keys.is_empty()
            && only_modifiers
            && matches!(self.hint, None | Some(Hint::LockKey))
        {
            self.hint = Some(Hint::NoKey);
        }
        Effect::None
    }

    /// Modifiers are held without an ordinary key (Shift alone aside): the
    /// main key may be one that Windows or another program takes first.
    pub fn waiting_for_key(&self) -> bool {
        self.pending.is_none()
            && self.keys.is_empty()
            && (self.mods.ctrl || self.mods.alt || self.mods.win)
    }
}
impl<M> Recording<M> {
    pub fn keycaps(
        &self,
        style: Controls,
        face: Hsla,
        prompt: String,
        lock_label: &str,
    ) -> AnyElement {
        let p = style.colors;
        if self.chord.is_empty() {
            div()
                .px(px(8.))
                .py(px(2.))
                .border_1()
                .border_b_2()
                .border_dashed()
                .border_color(p.stroke_strong)
                .rounded(px(4.))
                .bg(face)
                .text_color(p.muted)
                .child(prompt)
                .into_any_element()
        } else {
            let parts = self
                .chord
                .iter()
                .map(|key| match key {
                    ChordKey::Modifier(name) => (*name).to_owned(),
                    ChordKey::Lock => lock_label.to_owned(),
                    ChordKey::Key(name) => name.clone(),
                })
                .collect::<Vec<_>>();
            crate::placement::physical(style.keycaps(&parts, false, 0.)).into_any_element()
        }
    }
}
