//! Unified Trice project dictionary manager shared by Way A (manual project
//! registration + file watching) and Way B (build-time CLI auto-registration).
use super::{Profile, dictionary};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

const REGISTRY_FILE: &str = "projects.json";
const LOCK_FILE: &str = ".projects.lock";
const MAX_PROJECTS: usize = 64;

/// A decoder generation can contain several simultaneous project lookups.
/// Only the latest explicit selection can commit within that generation.
#[derive(Default)]
pub(in crate::desktop) struct Selection {
    serial: u64,
    pending: bool,
}

impl Selection {
    pub(in crate::desktop) fn begin(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.pending = true;
        self.serial
    }

    pub(in crate::desktop) fn finish(&mut self, ticket: u64) -> bool {
        ticket == self.serial && std::mem::take(&mut self.pending)
    }

    pub(in crate::desktop) fn idle_ticket(&self) -> Option<u64> {
        (!self.pending).then_some(self.serial)
    }
}

fn default_true() -> bool {
    true
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::desktop) enum SourceKind {
    #[default]
    Manual,
    BuildAuto,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::desktop) struct ProjectEntry {
    pub name: String,
    pub til_path: PathBuf,
    #[serde(default)]
    pub li_path: Option<PathBuf>,
    #[serde(default)]
    pub source_root: Option<PathBuf>,
    #[serde(default = "default_true")]
    pub auto_load: bool,
    #[serde(default = "default_true")]
    pub watch: bool,
    #[serde(default)]
    pub source: SourceKind,
    #[serde(default)]
    pub last_build_sha: Option<String>,
    #[serde(default)]
    pub last_registered_ms: u64,
}

impl ProjectEntry {
    pub(in crate::desktop) fn edited(
        original: Option<&Self>,
        name: String,
        til_path: PathBuf,
        source_root: Option<PathBuf>,
        auto_load: bool,
        watch: bool,
    ) -> Self {
        let same = original.filter(|p| p.til_path == til_path);
        Self {
            name,
            til_path,
            li_path: same.and_then(|p| p.li_path.clone()),
            source_root,
            auto_load,
            watch,
            source: same.map_or(SourceKind::Manual, |p| p.source),
            // Only build registration can attest to a new digest.
            last_build_sha: same.and_then(|p| p.last_build_sha.clone()),
            last_registered_ms: same.map_or(0, |p| p.last_registered_ms),
        }
    }

    pub(in crate::desktop) fn resolved_li_path(&self) -> Option<PathBuf> {
        if let Some(p) = &self.li_path
            && p.is_file()
        {
            return Some(p.clone());
        }
        let sibling = self.til_path.parent()?.join("li.json");
        sibling.is_file().then_some(sibling)
    }

    pub(in crate::desktop) fn stamp(&self) -> FilePairStamp {
        FilePairStamp {
            til: file_stamp(&self.til_path),
            li: self.resolved_li_path().as_deref().map(file_stamp).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::desktop) struct Registry {
    #[serde(default)]
    pub active: Option<String>,
    #[serde(default)]
    pub editor: super::source_jump::EditorConfig,
    #[serde(default)]
    pub trigger: super::trigger::TriggerConfig,
    #[serde(default)]
    pub projects: Vec<ProjectEntry>,
}

impl Registry {
    pub(in crate::desktop) fn get(&self, name: &str) -> Option<&ProjectEntry> {
        self.projects
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    pub(in crate::desktop) fn get_mut(&mut self, name: &str) -> Option<&mut ProjectEntry> {
        self.projects
            .iter_mut()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    pub(in crate::desktop) fn upsert(&mut self, entry: ProjectEntry) -> Result<()> {
        validate_name(&entry.name)?;
        if let Some(existing) = self.get_mut(&entry.name) {
            *existing = entry;
            return Ok(());
        }
        ensure!(
            self.projects.len() < MAX_PROJECTS,
            "最多登记 {MAX_PROJECTS} 个工程，请先移除不用的工程"
        );
        self.projects.push(entry);
        Ok(())
    }

    /// Compare just the edited entry. Independent registrations may have arrived
    /// while the dialog was open or while the dictionary was being validated.
    pub(in crate::desktop) fn commit_edit(
        &mut self,
        original: Option<&ProjectEntry>,
        entry: ProjectEntry,
    ) -> Result<()> {
        if let Some(old) = original {
            ensure!(
                self.get(&old.name) == Some(old),
                "工程已被其他窗口或编译任务更改，请重新打开"
            );
        }
        ensure!(
            self.get(&entry.name).is_none_or(|existing| Some(existing) == original),
            "目标工程已存在，请更换名称"
        );
        validate_name(&entry.name)?;
        let name = entry.name.clone();
        if let Some(old) = original {
            *self.get_mut(&old.name).context("工程已移除")? = entry;
        } else {
            self.upsert(entry)?;
        }
        self.active = Some(name);
        Ok(())
    }

    pub(in crate::desktop) fn remove(&mut self, name: &str) -> bool {
        let before = self.projects.len();
        self.projects
            .retain(|p| !p.name.eq_ignore_ascii_case(name));
        if self
            .active
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case(name))
        {
            self.active = None;
        }
        self.projects.len() != before
    }

    /// Picks the default auto-load project when a session has no dictionary yet.
    pub(in crate::desktop) fn default_auto_project(&self) -> Option<&ProjectEntry> {
        if let Some(active) = self.active.as_deref()
            && let Some(entry) = self.get(active)
            && entry.auto_load
        {
            return Some(entry);
        }
        self.projects.iter().find(|p| p.auto_load)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct FileStamp {
    pub exists: bool,
    pub len: u64,
    pub modified_ns: u128,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct FilePairStamp {
    pub til: FileStamp,
    pub li: FileStamp,
}

pub(in crate::desktop) fn file_stamp(path: &Path) -> FileStamp {
    let Ok(md) = fs::metadata(path) else {
        return FileStamp::default();
    };
    let modified_ns = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    FileStamp {
        exists: md.is_file(),
        len: md.len(),
        modified_ns,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum ConflictKind {
    Modified,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct IdConflict {
    pub id: u16,
    pub kind: ConflictKind,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct DictDiff {
    pub added: Vec<(u16, String)>,
    pub conflicts: Vec<IdConflict>,
    pub location_only: usize,
}

impl DictDiff {
    pub(in crate::desktop) fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty()
    }

    pub(in crate::desktop) fn modified_count(&self) -> usize {
        self.conflicts
            .iter()
            .filter(|c| c.kind == ConflictKind::Modified)
            .count()
    }

    pub(in crate::desktop) fn removed_count(&self) -> usize {
        self.conflicts
            .iter()
            .filter(|c| c.kind == ConflictKind::Removed)
            .count()
    }
}

/// Loaded project dictionary snapshot paired with its content digest and file stamps.
#[derive(Clone)]
pub(in crate::desktop) struct LoadedProject {
    pub name: String,
    pub profile: Arc<Profile>,
    pub content_sha: String,
    pub stamp: FilePairStamp,
    pub verified_manifest: bool,
    pub source: SourceKind,
    pub build_verified: bool,
    /// Registration observed at read time, distinct from the digest of the files on disk.
    pub registration: Arc<ProjectEntry>,
}

/// Pending incompatible dictionary update waiting for explicit user review.
#[derive(Clone)]
pub(in crate::desktop) struct PendingConflict {
    pub project_name: String,
    pub candidate: LoadedProject,
    pub diff: DictDiff,
}

const MAX_REGISTRY_BYTES: u64 = 256 * 1024;

pub(in crate::desktop) fn validate_name(name: &str) -> Result<()> {
    let trimmed = name.trim();
    ensure!(!trimmed.is_empty(), "请输入工程名称");
    ensure!(trimmed.chars().count() <= 48, "工程名称不能超过 48 字");
    ensure!(!trimmed.chars().any(char::is_control), "工程名称不能包含控制字符");
    ensure!(
        trimmed != "."
            && trimmed != ".."
            && !trimmed.contains("..")
            && !trimmed.chars().any(|c| matches!(
                c,
                '/' | '\\' | ':' | '"' | '%' | '!' | '^' | '&' | '|' | '$' | '#' | ';' | '`' | '<' | '>'
            )),
        "工程名称不能包含路径分隔符、.. 或命令行特殊字符"
    );
    Ok(())
}

pub(in crate::desktop) fn root_dir() -> Result<PathBuf> {
    dictionary::root()
}

pub(in crate::desktop) fn clean_user_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].trim().to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub(in crate::desktop) fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

pub(in crate::desktop) fn normalize_path(path: PathBuf) -> PathBuf {
    let canonical = path.canonicalize().unwrap_or(path);
    strip_verbatim_prefix(canonical)
}

pub(in crate::desktop) fn registry_path() -> Result<PathBuf> {
    Ok(dictionary::root()?.join(REGISTRY_FILE))
}

pub(in crate::desktop) fn registry_stamp() -> FileStamp {
    registry_path()
        .map(|p| file_stamp(&p))
        .unwrap_or_default()
}

pub(in crate::desktop) fn load_registry() -> Result<Registry> {
    let path = registry_path()?;
    load_registry_at(&path)
}

pub(in crate::desktop) fn load_registry_at(path: &Path) -> Result<Registry> {
    use std::io::Read;
    if !path.try_exists()? {
        return Ok(Registry::default());
    }
    let file = fs::File::open(path).with_context(|| format!("无法读取 {}", path.display()))?;
    let mut data = Vec::new();
    file.take(MAX_REGISTRY_BYTES + 1)
        .read_to_end(&mut data)
        .with_context(|| format!("无法读取 {}", path.display()))?;
    ensure!(
        (data.len() as u64) <= MAX_REGISTRY_BYTES,
        "工程字典清单超过 256 KiB 上限"
    );
    if data.is_empty() {
        return Ok(Registry::default());
    }
    serde_json::from_slice(&data).context("工程字典清单格式损坏")
}

/// Atomically loads, mutates, and persists the project registry under `.projects.lock`
/// so concurrent `xserial-trice register` or multi-window updates are never overwritten.
pub(in crate::desktop) fn update_registry(
    mutate: impl FnOnce(&mut Registry) -> Result<()>,
) -> Result<Registry> {
    let path = registry_path()?;
    update_registry_at(&path, mutate)
}

pub(in crate::desktop) fn update_registry_at(
    path: &Path,
    mutate: impl FnOnce(&mut Registry) -> Result<()>,
) -> Result<Registry> {
    let dir = path.parent().context("无效工程字典目录")?;
    fs::create_dir_all(dir)?;
    let _lock = acquire_lock(dir)?;
    let mut reg = load_registry_at(path)?;
    mutate(&mut reg)?;
    write_registry_locked(path, &reg)?;
    Ok(reg)
}

// Only called while .projects.lock is held. Never write a registry our reader rejects.
fn write_registry_locked(path: &Path, reg: &Registry) -> Result<()> {
    let data = serde_json::to_vec_pretty(reg)?;
    ensure!(
        data.len() as u64 <= MAX_REGISTRY_BYTES,
        "工程字典清单超过 256 KiB 上限"
    );
    super::super::atomic_save(path, &data)?;
    Ok(())
}

fn acquire_lock(dir: &Path) -> Result<fs::File> {
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))?;
    // Short bounded spin (240 ms) so concurrent Way B build hooks serialize cleanly
    // without stalling the UI thread.
    for _ in 0..16 {
        if lock.try_lock().is_ok() {
            return Ok(lock);
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    bail!("工程字典清单正被其他进程写入，请稍后重试")
}

/// Computes a deterministic content digest of `(til.json, li.json)`.
pub(in crate::desktop) fn content_digest(til: &[u8], li: &[u8]) -> String {
    let combined = format!("{}:{}", dictionary::hash(til), dictionary::hash(li));
    dictionary::hash(combined.as_bytes())
}

/// Loads and validates a project's `til.json` (plus optional/sibling `li.json`
/// and `manifest.json`) without mutating the registry.
pub(in crate::desktop) fn load_project_profile(entry: &ProjectEntry) -> Result<LoadedProject> {
    let stamp = entry.stamp();
    ensure!(
        entry.til_path.is_file(),
        "找不到字典文件 {}",
        entry.til_path.display()
    );
    let til = dictionary::read_part(&entry.til_path)?;
    let li = match entry.resolved_li_path() {
        Some(li_path) => dictionary::read_part(&li_path)?,
        None => b"{}".to_vec(),
    };
    let content_sha = content_digest(&til, &li);

    // If a validated manifest.json sits beside til.json and matches, prefer it
    // so build-ID verification stays intact.
    let mut verified_manifest = false;
    let profile = if let Some(dir) = entry.til_path.parent()
        && dir.join("manifest.json").is_file()
        && let Ok(loaded) = Profile::load(dir)
        && loaded.files.get("til.json").map(Vec::as_slice) == Some(til.as_slice())
        && loaded.files.get("li.json").map(Vec::as_slice) == Some(li.as_slice())
    {
        verified_manifest = true;
        Arc::new(loaded)
    } else {
        let source = dictionary::hash(format!("xSerial project:{}", entry.name).as_bytes());
        Arc::new(Profile::from_parts(til, li, &source)?)
    };

    // Best-effort install into local cache so XLOG export/reopen always resolves.
    let _ = dictionary::install(&profile);

    let build_verified = entry.source == SourceKind::BuildAuto
        && entry.last_build_sha.as_deref() == Some(content_sha.as_str());

    Ok(LoadedProject {
        name: entry.name.clone(),
        profile,
        content_sha,
        stamp,
        verified_manifest,
        source: entry.source,
        build_verified,
        registration: Arc::new(entry.clone()),
    })
}

/// Compares `old` and `new` Trice dictionaries to classify purely incremental
/// updates vs breaking ID conflicts (type/format modified or existing ID removed).
pub(in crate::desktop) fn diff_profiles(old: &Profile, new: &Profile) -> DictDiff {
    let mut all_ids = BTreeSet::new();
    all_ids.extend(old.templates.keys().copied());
    all_ids.extend(new.templates.keys().copied());

    let mut diff = DictDiff::default();
    for id in all_ids {
        match (old.templates.get(&id), new.templates.get(&id)) {
            (None, Some(after)) => {
                diff.added
                    .push((id, format!("{}: {}", after.kind, after.text)));
            }
            (Some(before), None) => {
                diff.conflicts.push(IdConflict {
                    id,
                    kind: ConflictKind::Removed,
                    before: format!("{}: {}", before.kind, before.text),
                    after: "（已移除）".into(),
                });
            }
            (Some(before), Some(after)) => {
                if before.kind != after.kind || before.text != after.text {
                    diff.conflicts.push(IdConflict {
                        id,
                        kind: ConflictKind::Modified,
                        before: format!("{}: {}", before.kind, before.text),
                        after: format!("{}: {}", after.kind, after.text),
                    });
                } else if old.locations.get(&id) != new.locations.get(&id) {
                    diff.location_only += 1;
                }
            }
            (None, None) => {}
        }
    }
    diff
}

/// Way B build-time registration entry point (also used by `xserial-trice register`).
/// Validates `til.json`, installs into local dictionary storage, and atomically
/// updates `projects.json` preserving existing `auto_load`/`watch` flags if the
/// project was already registered.
pub(in crate::desktop) fn register_from_build(
    name: &str,
    til_path: PathBuf,
    li_path: Option<PathBuf>,
    auto_load: Option<bool>,
    watch: Option<bool>,
) -> Result<(ProjectEntry, LoadedProject)> {
    let path = registry_path()?;
    register_from_build_at(&path, name, til_path, li_path, auto_load, watch)
}

pub(in crate::desktop) fn register_from_build_at(
    reg_path: &Path,
    name: &str,
    til_path: PathBuf,
    li_path: Option<PathBuf>,
    auto_load: Option<bool>,
    watch: Option<bool>,
) -> Result<(ProjectEntry, LoadedProject)> {
    let name = name.trim();
    validate_name(name)?;
    ensure!(
        til_path.is_file(),
        "找不到字典文件 {}",
        til_path.display()
    );
    let til_path = normalize_path(til_path);
    let li_path = li_path.map(normalize_path);

    let dir = reg_path.parent().context("无效工程字典目录")?;
    fs::create_dir_all(dir)?;
    let _lock = acquire_lock(dir)?;

    let mut reg = load_registry_at(reg_path)?;

    let prev = reg.get(name).cloned();
    let mut entry = ProjectEntry {
        name: name.to_owned(),
        til_path,
        li_path,
        source_root: prev.as_ref().and_then(|p| p.source_root.clone()),
        auto_load: auto_load.unwrap_or_else(|| prev.as_ref().is_none_or(|p| p.auto_load)),
        watch: watch.unwrap_or_else(|| prev.as_ref().is_none_or(|p| p.watch)),
        source: SourceKind::BuildAuto,
        last_build_sha: None,
        last_registered_ms: now_unix_ms(),
    };
    let mut loaded = load_project_profile(&entry)?;
    entry.last_build_sha = Some(loaded.content_sha.clone());
    loaded.build_verified = true;
    loaded.registration = Arc::new(entry.clone());

    reg.upsert(entry.clone())?;
    if reg.active.is_none() && entry.auto_load {
        reg.active = Some(entry.name.clone());
    }
    write_registry_locked(reg_path, &reg)?;
    Ok((entry, loaded))
}

/// Suggests a default project name from a selected `til.json` path.
pub(in crate::desktop) fn suggest_name(til_path: &Path) -> String {
    let skip = |s: &str| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "trice" | "tools" | "tool" | "dict" | "dicts" | "build" | "output" | "out" | "gen" | "generated"
        )
    };
    for ancestor in til_path.ancestors().skip(1) {
        if let Some(name) = ancestor.file_name().and_then(|n| n.to_str())
            && !name.is_empty()
            && !skip(name)
        {
            return name.chars().take(48).collect();
        }
    }
    til_path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Trice工程")
        .chars()
        .take(48)
        .collect()
}

/// Formats a compact map of `(id -> (kind, format))` for diagnostic/test checks.
#[cfg(test)]
fn parse_inline(til: &str, li: &str) -> Arc<Profile> {
    let source = dictionary::hash(b"test-project");
    Arc::new(Profile::from_parts(til.as_bytes().to_vec(), li.as_bytes().to_vec(), &source).unwrap())
}

pub(in crate::desktop) fn format_registered_time(ms: u64) -> String {
    if ms == 0 {
        return String::new();
    }
    let now = now_unix_ms();
    if now >= ms {
        let diff_secs = (now - ms) / 1000;
        if diff_secs < 60 {
            return "刚刚".into();
        }
        if diff_secs < 3600 {
            return format!("{} 分钟前", diff_secs / 60);
        }
        if diff_secs < 86_400 {
            return format!("{} 小时前", diff_secs / 3600);
        }
    }
    let secs = (ms / 1000) as i64;
    let Ok(dt) = time::OffsetDateTime::from_unix_timestamp(secs) else {
        return String::new();
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02} UTC",
        dt.year(),
        dt.month() as u8,
        dt.day(),
        dt.hour(),
        dt.minute()
    )
}

fn validate_shell_arg(label: &str, value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && !value.chars().any(char::is_control)
            && !value.ends_with(['\\', '/'])
            && !value.chars().any(|c| matches!(
                c,
                '"' | '%' | '!' | '^' | '&' | '|' | '$' | '#' | ';' | '`' | '<' | '>'
            )),
        "{label} 包含命令行危险字符或尾部斜杠，已拒绝生成脚本命令"
    );
    Ok(())
}

pub(in crate::desktop) fn cli_register_command(entry: &ProjectEntry) -> Result<String> {
    let exe = std::env::current_exe()
        .ok()
        .map(|p| strip_verbatim_prefix(p.with_file_name("xserial-trice.exe")))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "xserial-trice.exe".into());
    let til = strip_verbatim_prefix(entry.til_path.clone());
    let til_str = til.display().to_string();
    validate_shell_arg("工具路径", &exe)?;
    validate_shell_arg("工程名称", &entry.name)?;
    validate_shell_arg("字典路径", &til_str)?;
    Ok(format!(
        "\"{exe}\" register --project \"{}\" --til \"{til_str}\"",
        entry.name
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_classifies_pure_additions_as_safe_and_modifications_as_conflicts() {
        let old = parse_inline(
            r#"{
                "100": {"Type": "TRICE32_1", "Strg": "temp=%d\n"},
                "101": {"Type": "TRICE16_1", "Strg": "volt=%u\n"}
            }"#,
            r#"{"100": {"File": "a.c", "Line": 10}}"#,
        );
        // Pure incremental addition + location move: zero conflicts!
        let added = parse_inline(
            r#"{
                "100": {"Type": "TRICE32_1", "Strg": "temp=%d\n"},
                "101": {"Type": "TRICE16_1", "Strg": "volt=%u\n"},
                "102": {"Type": "TRICE0", "Strg": "ready\n"}
            }"#,
            r#"{"100": {"File": "a.c", "Line": 25}}"#,
        );
        let d_safe = diff_profiles(&old, &added);
        assert!(!d_safe.has_conflicts());
        assert_eq!(d_safe.added.len(), 1);
        assert_eq!(d_safe.added[0].0, 102);
        assert_eq!(d_safe.location_only, 1);

        // Modified ID 100 + removed ID 101 + added ID 103: 2 conflicts!
        let conflicting = parse_inline(
            r#"{
                "100": {"Type": "TRICE32_1", "Strg": "pressure=%d\n"},
                "103": {"Type": "TRICE0", "Strg": "boot\n"}
            }"#,
            r#"{}"#,
        );
        let d_bad = diff_profiles(&old, &conflicting);
        assert!(d_bad.has_conflicts());
        assert_eq!(d_bad.conflicts.len(), 2);
        assert_eq!(d_bad.modified_count(), 1);
        assert_eq!(d_bad.removed_count(), 1);
        assert_eq!(d_bad.added.len(), 1);
        assert_eq!(d_bad.conflicts[0].id, 100);
        assert_eq!(d_bad.conflicts[0].kind, ConflictKind::Modified);
        assert_eq!(d_bad.conflicts[1].id, 101);
        assert_eq!(d_bad.conflicts[1].kind, ConflictKind::Removed);
    }

    #[test]
    fn watcher_tracks_the_same_fallback_locations_as_the_loader() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let sibling = dir.path().join("li.json");
        let explicit = dir.path().join("custom.json");
        let entry: ProjectEntry = serde_json::from_value(serde_json::json!({
            "name": "Demo", "til_path": dir.path().join("til.json"), "li_path": explicit
        })).unwrap();
        fs::write(&sibling, "{}").unwrap();
        let before = entry.stamp();
        assert_eq!(before.li, file_stamp(&sibling));
        fs::write(&sibling, "{ }").unwrap();
        assert_ne!(entry.stamp(), before);
        fs::write(&explicit, "{  }").unwrap();
        assert_eq!(entry.stamp().li, file_stamp(&explicit));
    }

    #[test]
    fn build_auto_register_roundtrips_and_preserves_manual_preferences() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let proj_dir = dir.path().join("DemoBoard").join("Tools").join("trice");
        fs::create_dir_all(&proj_dir).unwrap();
        let til = proj_dir.join("til.json");
        let li = proj_dir.join("li.json");
        fs::write(&til, r#"{"100": {"Type": "TRICE0", "Strg": "hello\n"}}"#).unwrap();
        fs::write(&li, r#"{"100": {"File": "main.c", "Line": 42}}"#).unwrap();

        let reg_path = dir.path().join("projects.json");
        assert_eq!(suggest_name(&til), "DemoBoard");

        // Way A manual add with watch=false
        let mut reg = Registry::default();
        reg.upsert(ProjectEntry {
            name: "DemoBoard".into(),
            til_path: til.clone(),
            li_path: None,
            source_root: None,
            auto_load: true,
            watch: false,
            source: SourceKind::Manual,
            last_build_sha: None,
            last_registered_ms: 0,
        })
        .unwrap();
        update_registry_at(&reg_path, |r| { *r = reg; Ok(()) }).unwrap();

        // Way B build register updates SHA & source while preserving watch=false
        let (entry, loaded) =
            register_from_build_at(&reg_path, "DemoBoard", til, None, None, None).unwrap();
        assert_eq!(entry.source, SourceKind::BuildAuto);
        assert!(!entry.watch);
        assert!(entry.auto_load);
        assert!(loaded.build_verified);
        assert_eq!(*loaded.registration, entry);
        assert_eq!(loaded.profile.templates.len(), 1);
        assert_eq!(entry.last_build_sha.as_deref(), Some(loaded.content_sha.as_str()));

        let reloaded = load_registry_at(&reg_path).unwrap();
        assert_eq!(reloaded.projects.len(), 1);
        assert_eq!(reloaded.active.as_deref(), Some("DemoBoard"));
    }

    #[test]
    fn manual_dictionary_detaches_watcher_and_rejects_late_project_update() {
        let mut live = super::super::Live::default();
        live.start();
        let original = LoadedProject {
            name: "Demo".into(),
            profile: parse_inline(r#"{"100":{"Type":"TRICE0","Strg":"before"}}"#, "{}"),
            content_sha: "old".into(),
            stamp: FilePairStamp::default(),
            verified_manifest: false,
            source: SourceKind::Manual,
            build_verified: false,
            registration: Arc::new(ProjectEntry::edited(
                None, "Demo".into(), "til.json".into(), None, true, true,
            )),
        };
        live.bind_project(original.clone()).unwrap();
        let changed = LoadedProject {
            profile: parse_inline(r#"{"100":{"Type":"TRICE0","Strg":"changed"}}"#, "{}"),
            content_sha: "new".into(),
            ..original
        };
        assert_eq!(live.apply_project_reload(changed.clone()), super::super::ProjectReload::Conflict);
        let manual = parse_inline(r#"{"101":{"Type":"TRICE0","Strg":"manual"}}"#, "{}");
        live.select(Some(manual.clone())).unwrap();
        assert!(live.project.is_none() && live.project_conflict.is_none());
        assert_eq!(live.apply_project_reload(changed), super::super::ProjectReload::Ignored);
        assert!(Arc::ptr_eq(live.active_profile().unwrap(), &manual));
    }

    #[test]
    fn truncated_half_written_til_json_fails_cleanly_without_corrupting_registry() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let til = dir.path().join("til.json");
        fs::write(&til, r#"{"100": {"Type": "TRICE0", "Strg": "half"#).unwrap();
        let entry = ProjectEntry {
            name: "BROKEN".into(),
            til_path: til,
            li_path: None,
            source_root: None,
            auto_load: true,
            watch: true,
            source: SourceKind::Manual,
            last_build_sha: None,
            last_registered_ms: 0,
        };
        assert!(load_project_profile(&entry).is_err());
    }

    #[test]
    fn live_project_reload_silently_applies_additions_and_holds_conflicts_for_user() {
        let mut live = super::super::Live::default();
        live.start();
        let p1 = LoadedProject {
            name: "DemoBoard".into(),
            profile: parse_inline(r#"{"100": {"Type": "TRICE32_1", "Strg": "v=%d\n"}}"#, "{}"),
            content_sha: "sha1".into(),
            stamp: FilePairStamp::default(),
            verified_manifest: false,
            source: SourceKind::Manual,
            build_verified: false,
            registration: Arc::new(ProjectEntry::edited(
                None, "DemoBoard".into(), "til.json".into(), None, true, true,
            )),
        };
        live.bind_project(p1.clone()).unwrap();
        assert_eq!(live.active_profile().unwrap().templates.len(), 1);
        assert!(live.project_conflict.is_none());

        // Safe incremental addition: silently applies and updates active template count to 2.
        let p2 = LoadedProject {
            profile: parse_inline(
                r#"{"100": {"Type": "TRICE32_1", "Strg": "v=%d\n"}, "101": {"Type": "TRICE0", "Strg": "ok\n"}}"#,
                "{}",
            ),
            content_sha: "sha2".into(),
            ..p1
        };
        assert_eq!(
            live.apply_project_reload(p2.clone()),
            super::super::ProjectReload::Applied
        );
        assert_eq!(live.active_profile().unwrap().templates.len(), 2);
        assert!(live.project_conflict.is_none());

        // Breaking change on ID 100: keeps p2 active and exposes 1 conflict!
        let p3 = LoadedProject {
            profile: parse_inline(
                r#"{"100": {"Type": "TRICE32_1", "Strg": "changed=%d\n"}, "101": {"Type": "TRICE0", "Strg": "ok\n"}}"#,
                "{}",
            ),
            content_sha: "sha3".into(),
            ..p2
        };
        assert_eq!(
            live.apply_project_reload(p3),
            super::super::ProjectReload::Conflict
        );
        assert_eq!(live.project.as_ref().unwrap().content_sha, "sha2");
        let conflict = live.project_conflict.as_ref().unwrap();
        assert_eq!(conflict.diff.conflicts.len(), 1);
        assert_eq!(conflict.diff.conflicts[0].id, 100);

        // Explicit user switch activates p3 and clears conflict.
        live.accept_project_conflict().unwrap();
        assert_eq!(live.project.as_ref().unwrap().content_sha, "sha3");
        assert!(live.project_conflict.is_none());
    }

    #[test]
    fn clean_user_path_and_strip_verbatim_prefix_work_for_windows_paths() {
        assert_eq!(
            clean_user_path(r#"  "C:\work\DemoBoard\Tools\trice\til.json"  "#),
            r"C:\work\DemoBoard\Tools\trice\til.json"
        );
        assert_eq!(
            clean_user_path("  'C:\\proj\\til.json' "),
            r"C:\proj\til.json"
        );
        assert_eq!(
            strip_verbatim_prefix(PathBuf::from(r"\\?\C:\work\DemoBoard\til.json")),
            PathBuf::from(r"C:\work\DemoBoard\til.json")
        );
        assert_eq!(
            strip_verbatim_prefix(PathBuf::from(r"\\?\UNC\fileserver\share\til.json")),
            PathBuf::from(r"\\fileserver\share\til.json")
        );
    }

    #[test]
    fn newest_selection_wins_and_invalidates_automatic_loads() {
        let mut state = Selection::default();
        let initial = state.idle_ticket();
        let first = state.begin();
        let second = state.begin();
        assert!(!state.finish(first));
        assert_eq!(state.idle_ticket(), None);
        assert!(state.finish(second));
        assert_ne!(state.idle_ticket(), initial);
        assert!(!state.finish(second));
    }

    #[test]
    fn stale_editor_merges_independent_build_and_rejects_conflicts_without_writing() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let path = dir.path().join(REGISTRY_FILE);
        let entry = |n: &str| ProjectEntry::edited(None, n.into(), "til.json".into(), None, true, true);
        let mut a = entry("A");
        a.source = SourceKind::BuildAuto;
        a.li_path = Some("locations/li.json".into());
        a.last_build_sha = Some("original".into());
        update_registry_at(&path, |r| r.upsert(a.clone())).unwrap();
        let edited = ProjectEntry::edited(Some(&a), "Renamed".into(), a.til_path.clone(), None, true, false);
        let changed = ProjectEntry::edited(Some(&a), "A".into(), "other.json".into(), None, true, false);
        assert_eq!(changed.source, SourceKind::Manual);
        assert!(changed.last_build_sha.is_none() && changed.li_path.is_none());
        update_registry_at(&path, |r| r.upsert(entry("B"))).unwrap();
        assert!(update_registry_at(&path, |r| r.commit_edit(Some(&a), entry("b"))).is_err());
        let saved = update_registry_at(&path, |r| r.commit_edit(Some(&a), edited.clone())).unwrap();
        assert_eq!(saved.get("B"), Some(&entry("B")));
        assert_eq!(saved.get("Renamed").unwrap().li_path, a.li_path);
        assert_eq!(saved.get("Renamed").unwrap().last_build_sha, a.last_build_sha);
        assert!(update_registry_at(&path, |r| r.commit_edit(Some(&a), a.clone())).is_err());
        assert!(update_registry_at(&path, |r| r.commit_edit(None, entry("B"))).is_err());
        assert!(update_registry_at(&path, |r| {
            r.editor.custom_command = "x".repeat(MAX_REGISTRY_BYTES as usize);
            Ok(())
        }).is_err());
        assert_eq!(load_registry_at(&path).unwrap(), saved);
    }

    #[test]
    fn update_registry_at_preserves_disk_state_and_rejects_oversized_file() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let reg_path = dir.path().join("projects.json");
        let entry = |name: &str| ProjectEntry {
            name: name.into(),
            til_path: dir.path().join(format!("{name}.json")),
            li_path: None,
            source_root: None,
            auto_load: true,
            watch: false,
            source: SourceKind::Manual,
            last_build_sha: None,
            last_registered_ms: 0,
        };
        update_registry_at(&reg_path, |r| r.upsert(entry("BoardA"))).unwrap();
        update_registry_at(&reg_path, |r| r.upsert(entry("BoardB"))).unwrap();
        let reloaded = load_registry_at(&reg_path).unwrap();
        assert_eq!(reloaded.projects.len(), 2);

        // Oversized registry (> 256 KiB) must be rejected cleanly before deserializing.
        let huge = vec![b' '; (MAX_REGISTRY_BYTES + 1) as usize];
        fs::write(&reg_path, huge).unwrap();
        assert!(load_registry_at(&reg_path).is_err());
    }

    #[test]
    fn cli_register_command_rejects_shell_metacharacters_and_trailing_slashes() {
        let clean = ProjectEntry {
            name: "DemoBoard".into(),
            til_path: PathBuf::from(r"C:\work\DemoBoard\til.json"),
            li_path: Some(PathBuf::from(r"C:\work\DemoBoard\li.json")),
            source_root: Some(PathBuf::from(r"C:\work\DemoBoard")),
            auto_load: true,
            watch: true,
            source: SourceKind::Manual,
            last_build_sha: None,
            last_registered_ms: 0,
        };
        let cmd = cli_register_command(&clean).expect("clean project entry should format");
        assert!(cmd.contains("register --project \"DemoBoard\""));

        for bad_path in [
            r"C:\work\Demo&calc\til.json",
            r"C:\work\Demo|pipe\til.json",
            r"C:\work\DemoBoard\",
            "C:\\work\\Demo\ncmd\\til.json",
        ] {
            let mut bad = clean.clone();
            bad.til_path = PathBuf::from(bad_path);
            assert!(
                cli_register_command(&bad).is_err(),
                "expected rejection for path: {bad_path}"
            );
        }
    }
}
