use super::*;
pub fn valid(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Maps an official Trice tag weight (`0..=999`) to its log level string,
/// matching `trice.exe v2.0.0 -utag <name>:<weight>`.
pub fn level_for_weight(weight: u16) -> &'static str {
    match weight {
        0..=99 => "VERBOSE",
        100..=299 => "TRACE",
        300..=499 => "DEBUG",
        500..=599 => "INFO",
        600..=699 => "WARNING",
        700..=799 => "ERROR",
        800..=899 => "CRITICAL",
        _ => "FATAL",
    }
}

/// Custom tag registrations (`-utag`) and macro alias overrides (`-alias` / `-salias`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagRules {
    /// Lowercase prefix or built-in tag name -> `(CANONICAL_TAG, LEVEL)`.
    pub tags: BTreeMap<String, (String, String)>,
    /// Exact C macro alias name -> `(CANONICAL_TAG, LEVEL)`.
    pub aliases: BTreeMap<String, (String, String)>,
}

impl TagRules {
    /// Registers a custom tag or overrides a built-in tag's level via official weight (`0..=999`).
    /// When `weight` is `None`, defaults to `500` (`INFO`) for new tags.
    pub fn register_tag(&mut self, name: &str, weight: Option<u16>) -> Result<()> {
        let trimmed = name.trim();
        ensure!(
            !trimmed.is_empty() && trimmed.len() <= 32 && !trimmed.contains(':'),
            "无效标签名 {name}"
        );
        if let Some(w) = weight {
            ensure!(w <= 999, "标签权重超出 0..=999");
        }
        let lower = trimmed.to_ascii_lowercase();
        let canonical = crate::format::builtin_tag_name(&lower)
            .map(str::to_owned)
            .unwrap_or_else(|| trimmed.to_ascii_uppercase());
        let level = match weight {
            Some(w) => level_for_weight(w).to_owned(),
            None => crate::format::builtin_tag_level(&lower)
                .unwrap_or("INFO")
                .to_owned(),
        };
        // Register canonical name (and alias prefix if built-in alias such as `msg`).
        self.tags
            .insert(canonical.to_ascii_lowercase(), (canonical.clone(), level.clone()));
        self.tags.insert(lower, (canonical, level));
        Ok(())
    }

    /// Registers an explicit macro alias tag override (`-alias Name:Tag` / `-salias Name:Tag`).
    /// Unknown tags are automatically registered at default `INFO` level, matching official CLI.
    pub fn register_alias(&mut self, alias: &str, tag: &str) -> Result<()> {
        let alias = alias.trim();
        ensure!(
            !alias.is_empty()
                && !alias.to_ascii_lowercase().starts_with("trice")
                && alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
            "无效别名 {alias}"
        );
        let lower = tag.trim().to_ascii_lowercase();
        ensure!(!lower.is_empty() && lower.len() <= 32, "无效别名标签 {tag}");
        let entry = if let Some(existing) = self.tags.get(&lower) {
            existing.clone()
        } else if let Some((canon, lvl)) = crate::format::builtin_tag(&lower) {
            (canon.to_owned(), lvl.to_owned())
        } else {
            self.register_tag(tag, None)?;
            self.tags.get(&lower).expect("just registered").clone()
        };
        self.aliases.insert(alias.to_owned(), entry);
        Ok(())
    }
}

#[derive(Deserialize, PartialEq)]
pub struct Template {
    #[serde(rename = "Strg")]
    pub text: String,
    #[serde(rename = "Type")]
    pub kind: String,
    #[serde(skip)]
    pub(crate) compiled: crate::format::Compiled,
}
#[derive(Deserialize, PartialEq)]
pub struct Location {
    #[serde(rename = "File")]
    pub file: String,
    #[serde(rename = "Line")]
    pub line: u32,
}

pub struct Dictionary {
    pub options: Options,
    entries: Entries,
}
pub struct Entries {
    pub build: String,
    pub templates: BTreeMap<u16, Template>,
    pub locations: BTreeMap<u16, Location>,
}
impl std::ops::Deref for Dictionary {
    type Target = Entries;
    fn deref(&self) -> &Entries {
        &self.entries
    }
}
impl Dictionary {
    pub fn parse(build: String, til: &[u8], li: &[u8]) -> Result<Self> {
        Self::configured(build, til, li, Options::default())
    }
    pub fn configured(build: String, til: &[u8], li: &[u8], options: Options) -> Result<Self> {
        Self::configured_with_rules(build, til, li, options, None)
    }
    /// Parses a dictionary with optional custom tag (`-utag`) and alias (`-alias`) rules.
    pub fn configured_with_rules(
        build: String,
        til: &[u8],
        li: &[u8],
        options: Options,
        rules: Option<&TagRules>,
    ) -> Result<Self> {
        ensure!(
            til.len() <= 4 * 1024 * 1024 && li.len() <= 4 * 1024 * 1024,
            "字典超过 4 MiB"
        );
        let mut templates: BTreeMap<u16, Template> = ids(til)?;
        let mut locations: BTreeMap<u16, Location> = ids(li)?;
        for (id, t) in &templates {
            ensure!(
                (0..=16383).contains(id),
                "til.json · ID {id} 超出 14 位有效范围"
            );
            ensure!(
                !t.kind.trim().is_empty() && !t.kind.chars().any(char::is_control),
                "til.json · ID {id} 的 Type 为空或含控制字符"
            );
        }
        locations.retain(|id, _| templates.contains_key(id));
        ensure!(
            !templates.is_empty()
                && templates
                    .values()
                    .all(|t| t.text.len() <= 60 * 1024 && t.kind.len() <= 48)
                && locations.iter().all(|(_, l)| l.file.len() <= 1024),
            "字典为空或条目超限"
        );
        // Keep unsupported IDs inspectable without disabling unrelated records.
        for t in templates.values_mut() {
            t.compiled = crate::format::Compiled::new_with_rules(&t.kind, &t.text, options, rules);
        }
        Ok(Self {
            options,
            entries: Entries {
                build,
                templates,
                locations,
            },
        })
    }
}
// JSON maps normally keep the last duplicate key. Never silently change an ID.
fn ids<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<BTreeMap<u16, T>> {
    struct Unique<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Unique<T> {
        type Value = BTreeMap<u16, T>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("Trice ID 对象")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut rows = BTreeMap::new();
            while let Some((id, value)) = map.next_entry::<u16, T>()? {
                if rows.insert(id, value).is_some() {
                    return Err(serde::de::Error::custom(format!("重复 ID {id}")));
                }
            }
            Ok(rows)
        }
    }
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let rows =
        serde::Deserializer::deserialize_map(&mut deserializer, Unique(std::marker::PhantomData))?;
    deserializer.end()?;
    Ok(rows)
}
