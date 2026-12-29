//! Enumerate local fonts with DirectWrite WWS families (`IDWriteFactory3`),
//! adapted from Reasonix-Desktop `system_fonts.rs`.
//! DirectWrite handles never leave the worker.
pub(super) struct Family {
    pub name: String,
    pub shown: String,
    pub mono: bool,
    search: String,
}

pub(super) fn fold(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Family {
    pub fn matches(&self, query: &str) -> bool {
        self.search.contains(query)
    }
}

#[cfg(windows)]
mod local {
    use super::*;
    use windows::{
        Win32::Graphics::DirectWrite::*,
        core::{BOOL, HSTRING, Interface, Result},
    };

    const LATIN_SAMPLE: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

    /// The system font collection (weight-width-slope families, matching GPUI).
    fn system_collection(fresh: bool) -> Result<IDWriteFontCollection1> {
        // SAFETY: DirectWrite owns the collection. The out parameter lives through the call.
        unsafe {
            let factory: IDWriteFactory3 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut collection = None;
            factory.GetSystemFontCollection(false, &mut collection, fresh)?;
            collection.ok_or_else(windows::core::Error::empty)
        }
    }

    fn regular(family: &IDWriteFontFamily1) -> Option<IDWriteFont> {
        unsafe {
            family.GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )
        }
        .ok()
    }

    fn has_all(font: &IDWriteFont, text: &str) -> bool {
        text.chars()
            .all(|c| unsafe { font.HasCharacter(c as u32) }.is_ok_and(|has| has.as_bool()))
    }

    /// Neither a symbol font (Wingdings, Marlett) nor one without Basic Latin
    /// letters and digits (icon fonts that map private-use characters, fonts
    /// for a single non-Latin script).
    fn usable(font: &IDWriteFont) -> bool {
        !unsafe { font.IsSymbolFont() }.as_bool() && has_all(font, LATIN_SAMPLE)
    }

    /// Declared fixed-pitch, or its narrow and wide Latin letters and a digit
    /// have one design-unit advance: CJK + Latin programming fonts are not
    /// always declared fixed-pitch yet align ASCII/HEX in columns.
    fn monospaced(font: &IDWriteFont) -> bool {
        if font
            .cast::<IDWriteFont1>()
            .is_ok_and(|f| unsafe { f.IsMonospacedFont() }.as_bool())
        {
            return true;
        }
        let Ok(face) = (unsafe { font.CreateFontFace() }) else {
            return false;
        };
        let codepoints = ['i', 'M', '0', 'W'].map(|c| c as u32);
        let mut glyphs = [0u16; 4];
        let mut metrics = [DWRITE_GLYPH_METRICS::default(); 4];
        // SAFETY: both output arrays have exactly 4 entries matching `codepoints`.
        unsafe {
            face.GetGlyphIndices(codepoints.as_ptr(), 4, glyphs.as_mut_ptr())
                .and_then(|()| {
                    face.GetDesignGlyphMetrics(glyphs.as_ptr(), 4, metrics.as_mut_ptr(), false)
                })
        }
        .is_ok()
            && glyphs.iter().all(|glyph| *glyph != 0)
            && metrics[0].advanceWidth != 0
            && metrics
                .iter()
                .all(|m| m.advanceWidth == metrics[0].advanceWidth)
    }

    fn entry(family: IDWriteFontFamily1) -> Result<Option<Family>> {
        let Some(font) = regular(&family) else {
            return Ok(None);
        };
        if !usable(&font) {
            return Ok(None);
        }
        // SAFETY: indices are bounded by GetCount and buffers include the trailing NUL.
        unsafe {
            let names = family.GetFamilyNames()?;
            let mut first = String::new();
            let mut name = None;
            let mut shown = None;
            let mut search = String::new();
            for i in 0..names.GetCount() {
                let mut locale = [0u16; 86];
                names.GetLocaleName(i, &mut locale)?;
                let lang = String::from_utf16_lossy(&locale).to_ascii_lowercase();
                let len = names.GetStringLength(i)? as usize;
                if !(1..=255).contains(&len) {
                    continue;
                }
                let mut buf = vec![0; len + 1];
                names.GetString(i, &mut buf)?;
                let text = String::from_utf16_lossy(&buf[..len]);
                if text.trim().is_empty() {
                    continue;
                }
                if first.is_empty() {
                    first = text.clone();
                }
                search.push_str(&fold(&text));
                search.push('\n');
                if lang.starts_with("en-us") {
                    name = Some(text);
                } else if lang.starts_with("zh-cn") || (lang.starts_with("zh") && shown.is_none()) {
                    shown = Some(text);
                }
            }
            let name = name.unwrap_or(first);
            if name.is_empty() || name.starts_with('@') {
                return Ok(None);
            }
            Ok(Some(Family {
                shown: shown.unwrap_or_else(|| name.clone()),
                name,
                search,
                mono: monospaced(&font),
            }))
        }
    }

    pub fn list() -> Vec<Family> {
        let Ok(fonts) = system_collection(true) else {
            return vec![];
        };
        // SAFETY: the family indices come from this immutable collection.
        let mut rows: Vec<_> = unsafe {
            (0..fonts.GetFontFamilyCount())
                .filter_map(|i| entry(fonts.GetFontFamily(i).ok()?).ok().flatten())
        }
        .collect();
        rows.sort_by_cached_key(|f| fold(&f.name));
        rows.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
        rows
    }

    pub fn available(name: &str, fixed: bool) -> bool {
        let Ok(fonts) = system_collection(false) else {
            return false;
        };
        let mut index = 0;
        let mut found = BOOL::default();
        // SAFETY: DirectWrite copies neither the name nor output pointers beyond this call.
        if unsafe { fonts.FindFamilyName(&HSTRING::from(name), &mut index, &mut found) }.is_err()
            || !found.as_bool()
        {
            return false;
        }
        let Ok(family) = (unsafe { fonts.GetFontFamily(index) }) else {
            return false;
        };
        regular(&family).is_some_and(|font| usable(&font) && (!fixed || monospaced(&font)))
    }

    #[cfg(test)]
    mod tests {
        use super::{available, list};

        #[test]
        fn system_families_filter_symbols_and_detect_monospace() {
            let families = list();
            let find = |name: &str| families.iter().find(|f| f.name == name);
            let segoe = find("Segoe UI").expect("Segoe UI is installed");
            assert!(!segoe.mono);
            let consolas = find("Consolas").expect("Consolas is installed");
            assert!(consolas.mono);
            for symbols in ["Wingdings", "Marlett", "Segoe MDL2 Assets"] {
                assert!(find(symbols).is_none(), "{symbols} should be filtered out");
                assert!(!available(symbols, false), "{symbols} should not be usable");
            }
            assert!(available("Segoe UI", false));
            assert!(available("segoe ui", false));
            assert!(!available("Segoe UI", true));
            assert!(available("Consolas", true));
            assert!(!available("Contoso Sans", false));
        }
    }
}

#[cfg(windows)]
pub(super) use local::{available, list};
#[cfg(not(windows))]
pub(super) fn list() -> Vec<Family> {
    vec![]
}
#[cfg(not(windows))]
pub(super) fn available(_: &str, _: bool) -> bool {
    true
}
