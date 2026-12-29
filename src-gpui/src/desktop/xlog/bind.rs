//! Run the official binder on a private tree. It inserts includes even in ID-free source.
use super::*;
use dictionary::{hash, read_part};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq)]
pub(in crate::desktop) struct Project {
    pub source: PathBuf,
    pub output: PathBuf,
    pub tool: PathBuf,
}
pub(in crate::desktop) struct Report {
    pub profile: Arc<Profile>,
    pub previous: Option<Arc<Profile>>,
    pub files: usize,
    pub changed: usize,
    pub added: usize,
    pub published: bool,
}

fn collect(dir: &Path, root: &Path, entries: &mut Vec<PathBuf>, budget: &mut usize) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        ensure!(*budget > 0, "扫描超过 5 万项，请缩小源码范围");
        *budget -= 1;
        let entry = entry?;
        let path = entry.path();
        let rel = path.strip_prefix(root)?;
        ensure!(rel.components().count() <= 48, "目录层数超限");
        let md = entry.metadata()?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                md.file_attributes() & 0x400 == 0,
                "源码中含重解析点 {}",
                rel.display()
            );
        }
        ensure!(!md.is_symlink(), "源码中含符号链接 {}", rel.display());
        if md.is_dir() {
            if !matches!(entry.file_name().to_str(), Some(".git" | ".svn" | ".hg")) {
                collect(&path, root, entries, budget)?;
            }
        } else if md.is_file()
            && path.extension().and_then(|x| x.to_str()).is_some_and(|x| {
                matches!(
                    x.to_ascii_lowercase().as_str(),
                    "c" | "h" | "cpp" | "cc" | "hpp" | "cxx" | "hxx" | "hh" | "inc" | "inl" | "ipp"
                )
            })
        {
            entries.push(rel.to_owned());
        }
    }
    Ok(())
}

#[derive(Default)]
pub(in crate::desktop) struct BuildControl(std::sync::atomic::AtomicU8);
impl BuildControl {
    // An atomic transition closes the cancellation window before publishing any artifacts.
    pub fn cancel(&self) -> bool {
        self.0
            .compare_exchange(
                0,
                1,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            )
            .is_ok()
    }
    fn check(&self) -> Result<()> {
        ensure!(
            self.0.load(std::sync::atomic::Ordering::SeqCst) != 1,
            "已取消 · 未发布新副本"
        );
        Ok(())
    }
    fn commit(&self) -> Result<()> {
        ensure!(
            self.0
                .compare_exchange(
                    0,
                    2,
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst
                )
                .is_ok(),
            "已取消 · 未发布新副本"
        );
        Ok(())
    }
}
fn run_tool(tool: &Path, dir: &Path, control: &BuildControl) -> Result<()> {
    let tool = tool
        .canonicalize()
        .context("找不到 trice.exe，请选择官方 2.0.0 工具")?;
    ensure!(
        tool.is_file()
            && tool
                .file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case("trice.exe")),
        "请选择 trice.exe"
    );
    // Never dispatch a script through a shell. Redirect both streams so neither can block.
    let log = tempfile::tempfile_in(dir)?;
    let mut cmd = Command::new(tool);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    control.check()?;
    let mut child = cmd
        .current_dir(dir)
        .args([
            "bind",
            "-src",
            "src",
            "-genDir",
            "generated",
            "-til",
            "til.json",
            "-li",
            "li.json",
            "-IDMin",
            "1000",
            "-IDMax",
            "16383",
            "-IDMethod",
            "upward",
        ])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .spawn()
        .context("无法启动 trice bind")?;
    let start = Instant::now();
    loop {
        if let Err(cancelled) = control.check() {
            let _ = child.kill();
            child.wait().context("等待 Trice 退出失败")?;
            return Err(cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    use std::io::Seek;
                    let mut input = log;
                    input.rewind()?;
                    let mut msg = Vec::new();
                    input.take(2048).read_to_end(&mut msg)?;
                    bail!(
                        "trice bind {status} · {}",
                        String::from_utf8_lossy(&msg).trim()
                    );
                }
                break;
            }
            Ok(None) if start.elapsed() < Duration::from_secs(120) => {
                std::thread::sleep(Duration::from_millis(25))
            }
            other => {
                let _ = child.kill();
                let _ = child.wait();
                other.context("读取 trice 进程状态失败")?;
                bail!("trice bind 超过 120 秒，已中止")
            }
        }
    }
    Ok(())
}

fn absolute(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "请使用绝对路径");
    let mut existing = path;
    while !existing.try_exists()? {
        existing = existing.parent().context("找不到目录")?;
    }
    let suffix = path.strip_prefix(existing)?;
    ensure!(
        suffix
            .components()
            .all(|x| matches!(x, std::path::Component::Normal(_))),
        "路径不能含 .."
    );
    Ok(existing.canonicalize()?.join(suffix))
}

// Read-only previews use the verified baseline in place. Only a locked publish restores it.
fn baseline(out: &Path) -> Result<PathBuf> {
    let current = out.join("current");
    if current.try_exists()? {
        return Ok(current);
    }
    let out = if out.try_exists()? {
        out.canonicalize()?
    } else {
        return Ok(current);
    };
    let history = out.join("history");
    let journal = out.join(".xserial-publish");
    if !journal.try_exists()? {
        ensure!(
            !history.try_exists()? || fs::read_dir(history)?.next().is_none(),
            "缺少 current 和发布记录，请先核对历史版本"
        );
        return Ok(current);
    }
    let entry = String::from_utf8(read_part(&journal)?)?;
    let (name, build) = entry.split_once(' ').context("发布记录无效")?;
    ensure!(
        name.len() <= 96
            && name.starts_with(build.get(..12).context("版本号无效")?)
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
        "历史路径无效"
    );
    let old = history.join(name).join("current");
    ensure!(
        old.canonicalize()?
            == out
                .canonicalize()?
                .join("history")
                .join(name)
                .join("current")
            && Profile::load(&old)?.build == build,
        "历史字典校验失败"
    );
    ensure!(
        tree_hash(&old)? == read_part(&old.join(".xserial-tree"))?,
        "历史工程校验失败"
    );
    Ok(old)
}

impl Project {
    // Project metadata only restores paths for review. Never restore a program to execute.
    pub fn reopen(out: &Path) -> Result<(PathBuf, Arc<Profile>)> {
        let current = baseline(out)?;
        let source = String::from_utf8(read_part(&current.join(".xserial-source"))?)?;
        // Windows canonicalize uses verbatim paths. Build tools expect ordinary drive paths.
        let src = PathBuf::from(
            source
                .strip_prefix(r"\\?\")
                .filter(|s| s.as_bytes().get(1) == Some(&b':'))
                .unwrap_or(&source),
        );
        ensure!(src.is_absolute() && src.is_dir(), "源码目录已移动");
        let profile = Profile::load(&current)?;
        Ok((src, Arc::new(profile)))
    }
    pub fn verify(&self) -> Result<String> {
        ensure!(
            self.tool.is_file()
                && self
                    .tool
                    .file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case("trice.exe")),
            "请检查 Trice CLI 路径"
        );
        ensure!(
            std::env::current_exe()?
                .with_file_name("xserial-trice.exe")
                .is_file(),
            "缺少 xserial-trice.exe"
        );
        let (src, p) = Self::reopen(&self.output).context("请先生成字典，或重新选择输出目录")?;
        ensure!(
            src.canonicalize()? == self.source.canonicalize()?,
            "生成目录属于其他工程"
        );
        let dir = self.output.join("current").canonicalize()?;
        let header = read_part(&dir.join("generated/xserial_build.h"))?;
        ensure!(
            std::str::from_utf8(&header)?.contains(&p.build),
            "头文件与字典不匹配，请重新生成"
        );
        ensure!(
            tree_hash(&dir)? == read_part(&dir.join(".xserial-tree"))?,
            "生成副本已变化，请重新生成"
        );
        ensure!(
            Profile::lookup(&p.build)?.build == p.build,
            "本机字典未登记"
        );
        Ok(p.build.clone())
    }
    pub fn command(&self, ide: usize) -> Result<String> {
        let exe = std::env::current_exe()?.with_file_name("xserial-trice.exe");
        let mut args = Vec::new();
        for path in [&exe, &self.source, &self.output, &self.tool] {
            let value = path.to_str().context("路径编码无效")?;
            ensure!(path.is_absolute(), "先在工程页选择源码、输出和工具绝对路径");
            ensure!(
                !value.contains([
                    '"', '%', '!', '^', '&', '|', '\n', '\r', '$', '#', ';', '`', '<', '>'
                ]) && !value.ends_with(['\\', '/']),
                "路径含构建脚本特殊字符或末尾斜杠，请改用普通目录名"
            );
            args.push(format!("\"{}\"", value.replace('\\', "/")));
        }
        let cmd = format!(
            "{} bind --src {} --out {} --tool {}",
            args[0], args[1], args[2], args[3]
        );
        Ok(match ide {
            2 => {
                format!(".PHONY: xserial_bind\n$(OBJECTS): | xserial_bind\nxserial_bind:\n\t{cmd}")
            }
            3 => format!(
                "add_custom_target(xserial_bind\n  COMMAND {cmd}\n  VERBATIM)\nadd_dependencies(app xserial_bind)"
            ),
            _ => cmd,
        })
    }
    // An expected fingerprint ties a UI publish to the exact preview. CLI builds run once.
    pub fn run(
        &self,
        publish: bool,
        expected: Option<&str>,
        control: &BuildControl,
    ) -> Result<Report> {
        ensure!(
            self.source.is_dir() && self.source.is_absolute(),
            "请选择源码目录"
        );
        ensure!(self.tool.is_absolute(), "请选择可信的 trice.exe 绝对路径");
        let src = self.source.canonicalize()?;
        let out = absolute(&self.output)?;
        ensure!(
            !src.starts_with(&out) && !out.starts_with(&src),
            "输出目录与源码目录必须相互独立"
        );
        let current = out.join("current");
        let _lock = if publish {
            fs::create_dir_all(&out)?;
            let lock = fs::File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(out.join(".xserial-bind.lock"))?;
            lock.try_lock().context("此输出目录有其他生成任务")?;
            Some(lock)
        } else {
            None
        };
        let prior = baseline(&out)?;
        let previous = if prior.try_exists()? {
            ensure!(
                prior.canonicalize()? == prior
                    && fs::read(prior.join(".xserial-source")).ok().as_deref()
                        == Some(src.to_string_lossy().as_bytes()),
                "current 非本工程生成目录，请更换输出位置"
            );
            Some(Arc::new(
                Profile::load(&prior).context("上一版字典校验失败")?,
            ))
        } else {
            None
        };
        let portable = std::env::current_exe()?.with_file_name("xserial-trice.portable");
        let stage = if publish {
            tempfile::tempdir_in(&out)?
        } else if portable.is_file() {
            tempfile::tempdir_in(portable.parent().context("缺少程序目录")?)?
        } else {
            tempfile::tempdir()?
        };
        let dir = stage.path();
        let tree = dir.join("src");
        let mut files = Vec::new();
        collect(&src, &src, &mut files, &mut 50_000)?;
        ensure!(
            !files.iter().any(|p| p
                .file_name()
                .is_some_and(|f| f.to_string_lossy().starts_with("trice_sidecar_"))),
            "源码目录含已生成的 sidecar，请选择原始源码"
        );
        ensure!(!files.is_empty(), "未找到 C/C++ 源文件或头文件");
        files.sort();
        let mut digest = Sha256::new();
        let mut total = 0;
        let mut hashes = Vec::new();
        for file in &files {
            control.check()?;
            let target = tree.join(file);
            fs::create_dir_all(target.parent().context("无效源码路径")?)?;
            let mut bytes = Vec::new();
            fs::File::open(src.join(file))?
                .take(16 * MIB as u64 + 1)
                .read_to_end(&mut bytes)?;
            total += bytes.len();
            ensure!(
                bytes.len() <= 16 * MIB && total <= 256 * MIB,
                "源码超出单文件 16 MiB 或合计 256 MiB"
            );
            digest.update(file.to_str().context("源码路径编码无效")?.as_bytes());
            digest.update([0]);
            let h = Sha256::digest(&bytes);
            digest.update(h);
            hashes.push(h);
            fs::write(target, bytes)?;
        }
        let seed = if previous.is_none() && src.join("til.json").try_exists()? {
            let til = read_part(&src.join("til.json"))?;
            let li = if src.join("li.json").try_exists()? {
                read_part(&src.join("li.json"))?
            } else {
                b"{}".to_vec()
            };
            if serde_json::from_slice::<serde_json::Value>(&til)? == serde_json::json!({}) {
                None
            } else {
                Some(Arc::new(Profile::from_parts(til, li, &hash(b"seed"))?))
            }
        } else {
            None
        };
        let base = previous.as_ref().or(seed.as_ref());
        for name in ["til.json", "li.json"] {
            fs::write(
                dir.join(name),
                base.map_or(&b"{}"[..], |p| p.files[name].as_slice()),
            )?;
        }
        run_tool(&self.tool, dir, control)?;
        let mut changed = 0;
        for (file, old) in files.iter().zip(hashes) {
            let data = fs::read(tree.join(file))?;
            if Sha256::digest(&data) != old {
                changed += 1;
            }
        }
        let headers = dir.join("generated");
        ensure!(
            headers.is_dir()
                && fs::read_dir(&headers)?.flatten().any(|e| e
                    .file_name()
                    .to_string_lossy()
                    .starts_with("trice_sidecar_")),
            "没有生成 sidecar，请检查 ID-free Trice 调用及 trice.h 引用"
        );
        let source = digest
            .finalize()
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>();
        let profile = Arc::new(Profile::from_parts(
            read_part(&dir.join("til.json"))?,
            read_part(&dir.join("li.json"))?,
            &source,
        )?);
        if let Some(old) = base {
            for (id, t) in &old.templates {
                ensure!(
                    profile.templates.get(id) == Some(t),
                    "ID {id} 已变更或丢失，停止生成"
                );
            }
        }
        let added = profile.templates.len() - base.map_or(0, |p| p.templates.len());
        if let Some(build) = expected {
            ensure!(profile.build == build, "源码或字典已更改，请重新预览");
        }
        control.commit()?;
        if publish && prior != current {
            fs::rename(&prior, &current).context("无法恢复上一版 current")?;
        }
        if publish {
            fs::write(dir.join("manifest.json"), &profile.files["manifest.json"])?;
            fs::write(
                dir.join(".xserial-source"),
                src.to_str().context("源码目录编码无效")?,
            )?;
            fs::write(
                headers.join("xserial_build.h"),
                format!(
                    "#pragma once\n#define XSERIAL_BUILD_ID \"{}\"\n#define XSERIAL_BUILD_RECORD \"XSERIAL-BUILD \" XSERIAL_BUILD_ID\n",
                    profile.build
                ),
            )?;
            dictionary::install(&profile).context("无法登记本地字典")?;
            // Bind keys depend on the temporary absolute path. Keep a verified, unchanged tree
            // so repeated builds retain the exact include names and file timestamps.
            if previous
                .as_ref()
                .is_some_and(|old| old.build == profile.build)
                && let Ok(saved) = fs::read(current.join(".xserial-tree"))
                && tree_hash(&current).is_ok_and(|actual| actual == saved)
            {
                return Ok(Report {
                    profile,
                    previous,
                    files: files.len(),
                    changed,
                    added,
                    published: true,
                });
            }
            fs::write(dir.join(".xserial-tree"), tree_hash(dir)?)?;
            let backup = if let Some(old) = &previous {
                let archive = out.join("history");
                fs::create_dir_all(&archive)?;
                ensure!(archive.canonicalize()? == archive, "历史目录不能是链接");
                let version = tempfile::Builder::new()
                    .prefix(&old.build[..12])
                    .tempdir_in(&archive)?;
                let backup = version.path().join("current");
                let name = version
                    .path()
                    .file_name()
                    .and_then(|n| n.to_str())
                    .context("历史目录无效")?;
                super::super::atomic_save(
                    &out.join(".xserial-publish"),
                    format!("{name} {}", old.build).as_bytes(),
                )?;
                fs::rename(&current, &backup).context("旧版本正在使用，无法归档")?;
                let _ = version.keep();
                Some(backup)
            } else {
                None
            };
            if let Err(e) = fs::rename(dir, &current) {
                if let Some(old) = backup {
                    fs::rename(&old, &current)
                        .with_context(|| format!("发布失败，上一版保存在 {}", old.display()))?;
                }
                return Err(e.into());
            }
            if backup.is_some() {
                fs::remove_file(out.join(".xserial-publish"))
                    .context("已发布，清理发布记录失败")?;
            }
        }
        Ok(Report {
            profile,
            previous: previous.or(seed),
            files: files.len(),
            changed,
            added,
            published: publish,
        })
    }
}

fn tree_hash(dir: &Path) -> Result<Vec<u8>> {
    let mut files = Vec::new();
    for sub in ["src", "generated"] {
        let folder = dir.join(sub);
        ensure!(folder.canonicalize()? == folder, "输出包含链接");
        collect(&folder, dir, &mut files, &mut 50_000)?;
    }
    files.sort();
    let mut sum = Sha256::new();
    for file in files {
        sum.update(file.to_string_lossy().as_bytes());
        sum.update([0]);
        sum.update(Sha256::digest(fs::read(dir.join(file))?));
    }
    Ok(sum.finalize().to_vec())
}

fn print_cli_help() {
    println!(
        "xserial-trice — Trice 字典工具\n\n用法:\n  xserial-trice register [--project NAME] --til FILE [--li FILE] [--auto-load|--no-auto-load] [--watch|--no-watch]\n  xserial-trice bind    --src DIR --out DIR --tool EXE\n  xserial-trice preview --src DIR --out DIR --tool EXE\n\n说明:\n  register  方式 B 编译后自动注册工程字典（未指定 --project 时自动读取环境变量 PROJECT_NAME）\n  bind      使用官方 trice.exe 绑定并发布带 manifest 的字典\n  preview   预演绑定但不写入正式输出目录\n\n运行 `xserial-trice register --help` 查看注册参数详情。"
    );
}

fn print_register_help() {
    println!(
        "用法:\n  xserial-trice register [--project NAME] --til FILE [--li FILE] [--auto-load|--no-auto-load] [--watch|--no-watch]\n\n选项:\n  -p, --project NAME   工程名称（省略时优先读取环境变量 PROJECT_NAME，否则按目录推断）\n      --til FILE       工程中的 til.json 路径（必填）\n      --li FILE        可选 li.json 路径（省略时自动探测同目录 li.json）\n      --auto-load      默认自动加载该工程字典\n      --no-auto-load   不自动加载该工程字典\n      --watch          开启字典更新监听（默认开启）\n      --no-watch       关闭字典更新监听\n  -h, --help           显示本帮助信息\n\n示例:\n  set \"PROJECT_NAME=DemoBoard\"\n  xserial-trice register --til \"C:\\work\\DemoBoard\\Tools\\trice\\til.json\""
    );
}

pub fn trice_cli() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let Some(action) = args.next() else {
        print_cli_help();
        return Ok(());
    };
    let action_str = action.to_string_lossy();
    if matches!(action_str.as_ref(), "-h" | "--help" | "help") {
        print_cli_help();
        return Ok(());
    }
    if action_str == "register" {
        return run_register_cli(args);
    }
    ensure!(
        action_str == "bind" || action_str == "preview",
        "子命令应为 bind、preview 或 register（运行 --help 查看用法）"
    );
    let mut next = |name: &str| -> Result<PathBuf> {
        ensure!(args.next().is_some_and(|flag| flag == name), "缺少 {name}");
        let path = PathBuf::from(args.next().context("缺少路径")?);
        ensure!(!path.as_os_str().is_empty(), "路径不能为空");
        Ok(std::env::current_dir()?.join(path))
    };
    let project = Project {
        source: next("--src")?,
        output: next("--out")?,
        tool: next("--tool")?,
    };
    ensure!(args.next().is_none(), "参数过多");
    let r = project.run(action_str == "bind", None, &BuildControl::default())?;
    println!(
        "{} {} files={} changed={} ids={} added={}",
        action_str,
        r.profile.build,
        r.files,
        r.changed,
        r.profile.templates.len(),
        r.added
    );
    Ok(())
}

fn run_register_cli(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    let mut name: Option<String> = None;
    let mut til: Option<PathBuf> = None;
    let mut li: Option<PathBuf> = None;
    let mut auto_load: Option<bool> = None;
    let mut watch: Option<bool> = None;
    let cwd = std::env::current_dir()?;
    while let Some(flag) = args.next() {
        match flag.to_string_lossy().as_ref() {
            "-h" | "--help" => {
                print_register_help();
                return Ok(());
            }
            "--project" | "-p" => {
                let val = args
                    .next()
                    .context("缺少 --project 参数值")?
                    .to_string_lossy()
                    .into_owned();
                name = Some(val);
            }
            "--til" => {
                let raw = args.next().context("缺少 --til 路径")?;
                let cleaned = super::projects::clean_user_path(&raw.to_string_lossy());
                ensure!(!cleaned.is_empty(), "--til 路径不能为空");
                til = Some(cwd.join(cleaned));
            }
            "--li" => {
                let raw = args.next().context("缺少 --li 路径")?;
                let cleaned = super::projects::clean_user_path(&raw.to_string_lossy());
                ensure!(!cleaned.is_empty(), "--li 路径不能为空");
                li = Some(cwd.join(cleaned));
            }
            "--auto-load" => auto_load = Some(true),
            "--no-auto-load" => auto_load = Some(false),
            "--watch" => watch = Some(true),
            "--no-watch" => watch = Some(false),
            other => bail!("未知参数: {other}（运行 `xserial-trice register --help` 查看用法）"),
        }
    }
    let til = til.context("缺少 --til FILE（运行 `xserial-trice register --help` 查看用法）")?;
    let name = name
        .or_else(|| std::env::var("PROJECT_NAME").ok())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| super::projects::suggest_name(&til));
    let (entry, loaded) = super::projects::register_from_build(&name, til, li, auto_load, watch)?;
    println!(
        "registered {} sha={} ids={} path={}",
        entry.name,
        &loaded.content_sha[..12],
        loaded.profile.templates.len(),
        entry.til_path.display()
    );
    Ok(())
}

#[cfg(test)]
mod recovery_tests {
    use super::{Profile, baseline, fs, tree_hash};
    #[test]
    fn interrupted_publish_requires_verified_baseline() {
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let out = d.path().canonicalize().unwrap();
        let p = Profile::demo().unwrap();
        let name = format!("{}abc", &p.build[..12]);
        let old = out.join("history").join(&name).join("current");
        fs::create_dir_all(old.join("src")).unwrap();
        fs::create_dir_all(old.join("generated")).unwrap();
        fs::write(old.join("src/demo.c"), b"sample").unwrap();
        for (k, v) in &p.files {
            fs::write(old.join(k), v).unwrap();
        }
        fs::write(old.join(".xserial-tree"), tree_hash(&old).unwrap()).unwrap();
        assert!(baseline(&out).is_err());
        fs::write(out.join(".xserial-publish"), format!("{name} {}", p.build)).unwrap();
        assert_eq!(baseline(&out).unwrap(), old);
        fs::write(old.join("src/demo.c"), b"changed").unwrap();
        assert!(baseline(&out).is_err());
    }
}
