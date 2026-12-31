//! Safe Trice `li.json` source-location resolution and external editor launch.
//! Never passes untrusted dictionary strings through a command shell.
use super::projects;
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

const MAX_SCAN_ENTRIES: usize = 8_000;
const MAX_SCAN_DEPTH: usize = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::desktop) enum EditorPreset {
    #[default]
    VsCode,
    Cursor,
    CLion,
    SystemDefault,
    Custom,
}

impl EditorPreset {
    pub(in crate::desktop) const ALL: [Self; 5] = [
        Self::VsCode,
        Self::Cursor,
        Self::CLion,
        Self::SystemDefault,
        Self::Custom,
    ];

    pub(in crate::desktop) fn label(self) -> &'static str {
        match self {
            Self::VsCode => "VS Code",
            Self::Cursor => "Cursor",
            Self::CLion => "CLion",
            Self::SystemDefault => "系统默认程序",
            Self::Custom => "自定义命令",
        }
    }

    pub(in crate::desktop) fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    pub(in crate::desktop) fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::desktop) struct EditorConfig {
    #[serde(default)]
    pub preset: EditorPreset,
    #[serde(default)]
    pub custom_command: String,
}

/// Infers a project source root from its `til.json` location by skipping
/// common dictionary / build helper directory names.
pub(in crate::desktop) fn infer_source_root(til_path: &Path) -> Option<PathBuf> {
    let skip = |s: &str| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "trice"
                | "tools"
                | "tool"
                | "dict"
                | "dicts"
                | "build"
                | "output"
                | "out"
                | "gen"
                | "generated"
                | "config"
                | "cfg"
                | "artifacts"
        )
    };
    for ancestor in til_path.ancestors().skip(1) {
        if let Some(name) = ancestor.file_name().and_then(|n| n.to_str())
            && !name.is_empty()
            && !skip(name)
            && ancestor.is_dir()
        {
            return Some(projects::strip_verbatim_prefix(ancestor.to_path_buf()));
        }
    }
    til_path
        .parent()
        .filter(|p| p.is_dir())
        .map(|p| projects::strip_verbatim_prefix(p.to_path_buf()))
}

fn should_skip_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git"
            | ".hg"
            | ".svn"
            | ".vs"
            | ".vscode"
            | ".idea"
            | "target"
            | "node_modules"
            | "build"
            | "dist"
            | "out"
            | "debug"
            | "release"
            | "__pycache__"
            | "objects"
            | "listings"
            | "rte"
    ) || lower.starts_with("cmake-build-")
}

fn rank_candidate(root: &Path, path: &Path) -> (usize, usize) {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let depth = rel.components().count();
    let preferred = rel
        .components()
        .next()
        .and_then(|c| c.as_os_str().to_str())
        .map(|s| {
            let l = s.to_ascii_lowercase();
            usize::from(!matches!(
                l.as_str(),
                "src" | "core" | "app" | "application" | "user" | "drivers" | "inc" | "bsp"
            ))
        })
        .unwrap_or(1);
    (preferred, depth)
}

fn path_matches_suffix(candidate: &Path, query_parts: &[String]) -> bool {
    let cand_parts: Vec<String> = candidate
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    if cand_parts.len() < query_parts.len() {
        return false;
    }
    let tail = &cand_parts[cand_parts.len() - query_parts.len()..];
    tail == query_parts
}

const ALLOWED_SOURCE_EXTS: &[&str] = &[
    "c", "h", "cpp", "cc", "cxx", "c++", "hpp", "hh", "hxx", "h++", "inc", "inl", "s", "asm",
    "rs", "py", "txt", "md", "json", "toml", "yaml", "yml", "ini", "cfg", "ld", "cmake",
];

fn is_allowed_source_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ALLOWED_SOURCE_EXTS.iter().any(|ok| ext.eq_ignore_ascii_case(ok)))
}

fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

fn verified_inside_root(candidate: &Path, canonical_root: &Path) -> Option<PathBuf> {
    let meta = fs::symlink_metadata(candidate).ok()?;
    if !meta.is_file() || is_reparse_or_symlink(&meta) {
        return None;
    }
    let canon = candidate.canonicalize().ok()?;
    if !canon.starts_with(canonical_root) {
        return None;
    }
    Some(projects::strip_verbatim_prefix(canon))
}

fn search_in_root(root: &Path, rel_norm: &str) -> Option<PathBuf> {
    let canonical_root = root.canonicalize().ok()?;
    let direct = root.join(rel_norm);
    if let Some(hit) = verified_inside_root(&direct, &canonical_root) {
        return Some(hit);
    }
    let query_parts: Vec<String> = Path::new(rel_norm)
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    if query_parts.is_empty() {
        return None;
    }
    let target_file = query_parts.last()?.as_str();

    let mut queue = VecDeque::new();
    queue.push_back((root.to_path_buf(), 0usize));
    let mut visited = 0usize;
    let mut best: Option<((usize, usize), PathBuf)> = None;

    while let Some((dir, depth)) = queue.pop_front() {
        if depth > MAX_SCAN_DEPTH || visited >= MAX_SCAN_ENTRIES {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_SCAN_ENTRIES {
                break;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_reparse_or_symlink(&meta) {
                continue;
            }
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if meta.is_dir() {
                if depth < MAX_SCAN_DEPTH && !should_skip_dir(&name_str) {
                    queue.push_back((path, depth + 1));
                }
            } else if meta.is_file()
                && name_str.eq_ignore_ascii_case(target_file)
                && path_matches_suffix(&path, &query_parts)
            {
                let rank = rank_candidate(root, &path);
                if best.as_ref().is_none_or(|(r, _)| rank < *r) {
                    best = Some((rank, path));
                }
            }
        }
    }
    best.and_then(|(_, p)| verified_inside_root(&p, &canonical_root))
}

/// Resolves a `li.json` `file` field to a concrete local file path inside `source_root`.
pub(in crate::desktop) fn resolve_source_file(
    file_ref: &str,
    source_root: Option<&Path>,
    til_path: Option<&Path>,
    cache: &mut HashMap<(PathBuf, String), Option<PathBuf>>,
) -> Result<PathBuf> {
    let trimmed = file_ref.trim();
    ensure!(!trimmed.is_empty(), "该日志未包含源文件信息（缺少 li.json 映射）");
    ensure!(
        !trimmed.chars().any(char::is_control),
        "源文件路径包含非法控制字符"
    );
    ensure!(
        !trimmed.starts_with(r"\\") && !trimmed.starts_with("//"),
        "拒绝网络共享或设备路径：{trimmed}"
    );

    let normalized_ref = trimmed.replace('\\', "/");
    let rel_path = Path::new(&normalized_ref);
    for comp in rel_path.components() {
        match comp {
            Component::ParentDir => bail!("拒绝包含上级穿越（..）的源文件路径：{trimmed}"),
            Component::RootDir | Component::Prefix(_) => {
                bail!("拒绝绝对路径或根目录逃逸路径：{trimmed}")
            }
            _ => {}
        }
    }

    let root = source_root
        .filter(|p| p.is_dir())
        .map(|p| projects::strip_verbatim_prefix(p.to_path_buf()))
        .or_else(|| til_path.and_then(infer_source_root));

    let Some(root) = root else {
        bail!("未找到工程源码目录 · 请在「字典管理 → 编辑工程」中指定源码目录");
    };

    let key = (root.clone(), normalized_ref.to_ascii_lowercase());
    if let Some(cached) = cache.get(&key) {
        if let Some(hit) = cached
            && hit.is_file()
        {
            return Ok(hit.clone());
        }
        if cached.is_none() {
            bail!(
                "在源码目录 {} 下未找到 {} · 可在「编辑工程」中调整源码目录",
                root.display(),
                trimmed
            );
        }
    }

    let found = search_in_root(&root, &normalized_ref);
    cache.insert(key, found.clone());
    found.with_context(|| {
        format!(
            "在源码目录 {} 下未找到 {} · 可在「编辑工程」中调整源码目录",
            root.display(),
            trimmed
        )
    })
}

/// Splits a command template into argv tokens respecting single and double quotes.
pub(in crate::desktop) fn split_command_args(template: &str) -> Result<Vec<String>> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut in_token = false;

    for ch in template.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                in_token = true;
            }
            c if c.is_whitespace() => {
                if in_token {
                    args.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            _ => {
                current.push(ch);
                in_token = true;
            }
        }
    }
    ensure!(quote.is_none(), "编辑器命令引号未闭合");
    if in_token {
        args.push(current);
    }
    ensure!(!args.is_empty(), "编辑器命令不能为空");
    Ok(args)
}

#[cfg(windows)]
fn resolve_windows_executable(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() && p.is_file() {
        return Some(p.to_path_buf());
    }
    let lower = name.to_ascii_lowercase();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        let candidates: &[&str] = match lower.as_str() {
            "code" | "code.exe" => &[
                r"Programs\Microsoft VS Code\Code.exe",
                r"Programs\Microsoft VS Code Insiders\Code - Insiders.exe",
            ],
            "cursor" | "cursor.exe" => &[r"Programs\cursor\Cursor.exe", r"Programs\Cursor\Cursor.exe"],
            _ => &[],
        };
        for rel in candidates {
            let full = local.join(rel);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    if matches!(lower.as_str(), "code" | "code.exe") {
        for base in [r"C:\Program Files\Microsoft VS Code\Code.exe", r"C:\Program Files (x86)\Microsoft VS Code\Code.exe"] {
            let full = PathBuf::from(base);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let direct = dir.join(name);
            if direct.is_file() {
                return Some(direct);
            }
            if !lower.ends_with(".exe") {
                let exe = dir.join(format!("{name}.exe"));
                if exe.is_file() {
                    return Some(exe);
                }
            }
            // VS Code / Cursor put a `bin\code.cmd` shim on PATH; prefer the real sibling GUI exe.
            let cmd_shim = dir.join(format!("{name}.cmd"));
            if cmd_shim.is_file()
                && let Some(parent) = dir.parent()
            {
                for exe_name in ["Code.exe", "Cursor.exe"] {
                    let real = parent.join(exe_name);
                    if real.is_file() {
                        return Some(real);
                    }
                }
            }
        }
    }
    None
}

/// Builds `(program, args)` for direct `Command::new` execution without shell interpolation.
pub(in crate::desktop) fn build_launch_command(
    config: &EditorConfig,
    file: &Path,
    line: u32,
) -> Result<(String, Vec<String>)> {
    let line_num = line.max(1);
    let file_str = file.to_string_lossy().into_owned();
    let line_str = line_num.to_string();

    let (exe, args) = match config.preset {
        EditorPreset::VsCode => (
            "code".to_owned(),
            vec!["-g".to_owned(), format!("{file_str}:{line_str}")],
        ),
        EditorPreset::Cursor => (
            "cursor".to_owned(),
            vec!["-g".to_owned(), format!("{file_str}:{line_str}")],
        ),
        EditorPreset::CLion => (
            "clion".to_owned(),
            vec!["--line".to_owned(), line_str, file_str],
        ),
        EditorPreset::SystemDefault => ("explorer.exe".to_owned(), vec![file_str]),
        EditorPreset::Custom => {
            let raw = config.custom_command.trim();
            ensure!(
                !raw.is_empty(),
                "请先在「字典管理」中填写自定义编辑器命令，例如：code -g \"{{file}}:{{line}}\""
            );
            let mut parts = split_command_args(raw)?;
            let prog = parts.remove(0);
            let mut substituted = false;
            let args: Vec<String> = parts
                .into_iter()
                .map(|tok| {
                    if tok.contains("{file}") || tok.contains("{line}") {
                        substituted = true;
                        tok.replace("{file}", &file_str)
                            .replace("{line}", &line_str)
                    } else {
                        tok
                    }
                })
                .collect();
            let mut final_args = args;
            if !substituted {
                final_args.push(file_str);
            }
            (prog, final_args)
        }
    };
    Ok((exe, args))
}

/// Spawns the configured editor directly on `(file, line)`.
pub(in crate::desktop) fn open_in_editor(
    config: &EditorConfig,
    file: &Path,
    line: u32,
) -> Result<()> {
    ensure!(
        is_allowed_source_extension(file),
        "拒绝打开非源码/文本类型文件：{}",
        file.display()
    );
    let (exe, args) = build_launch_command(config, file, line)?;
    #[cfg(windows)]
    let program: PathBuf = resolve_windows_executable(&exe).unwrap_or_else(|| PathBuf::from(&exe));
    #[cfg(not(windows))]
    let program = PathBuf::from(&exe);

    let mut cmd = Command::new(&program);
    cmd.args(&args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn().with_context(|| {
        format!(
            "无法启动编辑器「{}」· 请确认已安装或改为系统默认/自定义路径",
            config.preset.label()
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infer_source_root_skips_tools_and_trice_dirs() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let proj = dir.path().join("DemoBoard");
        let til_dir = proj.join("Tools").join("trice");
        fs::create_dir_all(&til_dir).unwrap();
        let til = til_dir.join("til.json");
        fs::write(&til, b"{}").unwrap();
        let inferred = infer_source_root(&til).unwrap();
        assert_eq!(inferred.file_name().unwrap(), "DemoBoard");
    }

    #[test]
    fn resolve_source_file_handles_relative_basename_and_blocks_traversal() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let proj = dir.path().join("DemoMcu");
        fs::create_dir_all(proj.join("Core").join("Src")).unwrap();
        fs::create_dir_all(proj.join("build")).unwrap();
        let real = proj.join("Core").join("Src").join("main.c");
        fs::write(&real, b"int main(void) { return 0; }\n").unwrap();
        fs::write(proj.join("build").join("main.c"), b"// ignored build copy\n").unwrap();

        let mut cache = HashMap::new();
        // Relative path direct hit
        let r1 = resolve_source_file("Core/Src/main.c", Some(&proj), None, &mut cache).unwrap();
        assert!(r1.ends_with(Path::new("Core").join("Src").join("main.c")));

        // Bare filename BFS search skips build/ and finds Core/Src/main.c
        let r2 = resolve_source_file("main.c", Some(&proj), None, &mut cache).unwrap();
        assert_eq!(r1, r2);

        // Traversal, root-dir escape, absolute, and UNC paths must be rejected
        assert!(resolve_source_file("../secret.c", Some(&proj), None, &mut cache).is_err());
        assert!(resolve_source_file("/Windows/System32/cmd.exe", Some(&proj), None, &mut cache).is_err());
        assert!(resolve_source_file(r"\\attacker\share\evil.c", Some(&proj), None, &mut cache).is_err());
        assert!(resolve_source_file(real.to_str().unwrap(), Some(&proj), None, &mut cache).is_err());

        // Executable extensions must be rejected by open_in_editor
        assert!(is_allowed_source_extension(Path::new("main.c")));
        assert!(!is_allowed_source_extension(Path::new("evil.exe")));
        assert!(!is_allowed_source_extension(Path::new("run.bat")));
        assert!(!is_allowed_source_extension(Path::new("drop.lnk")));
        assert!(open_in_editor(&EditorConfig::default(), Path::new("evil.exe"), 1).is_err());
    }

    #[test]
    fn build_launch_command_preserves_spaces_and_never_splits_filename() {
        let cfg = EditorConfig {
            preset: EditorPreset::Custom,
            custom_command: r#""C:\Program Files\Editor\ed.exe" --goto "{file}:{line}""#.into(),
        };
        let file = Path::new(r"F:\my proj\Core\Src\main & app.c");
        let (exe, args) = build_launch_command(&cfg, file, 42).unwrap();
        assert_eq!(exe, r"C:\Program Files\Editor\ed.exe");
        assert_eq!(
            args,
            vec!["--goto", r"F:\my proj\Core\Src\main & app.c:42"]
        );
    }
}
