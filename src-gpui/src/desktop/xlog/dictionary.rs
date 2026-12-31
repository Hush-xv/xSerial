use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

const NAMES: [&str; 3] = ["manifest.json", "til.json", "li.json"];
// Historical build fingerprint. Actual wire framing belongs to the RX channel.
const CONFIG: &str =
    r#"{"decoder": "trice-2.0.0", "encoding": "TREX", "endian": "little", "framing": "COBS"}"#;

pub(in crate::desktop) struct Profile {
    pub files: BTreeMap<String, Vec<u8>>,
    dictionary: trice_protocol::Dictionary,
}
impl std::ops::Deref for Profile {
    type Target = trice_protocol::Dictionary;
    fn deref(&self) -> &Self::Target {
        &self.dictionary
    }
}
pub(super) fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub(super) use trice_protocol::valid_build as valid;
// Compatibility with the lab's Python sorted-key JSON, including separator spaces.
fn manifest(til: &[u8], li: &[u8], source: &str) -> Result<Value> {
    ensure!(valid(source), "固件源标识无效");
    let text = format!(
        r#"{{"files": {{"li.json": "{}", "til.json": "{}"}}, "profile": {}, "source": "{}"}}"#,
        hash(li),
        hash(til),
        CONFIG,
        source
    );
    let mut v: Value = serde_json::from_str(&text)?;
    v["build"] = Value::String(hash(text.as_bytes()));
    Ok(v)
}
impl Profile {
    pub(super) fn configured(profile:&mut Arc<Self>,options:trice_protocol::Options)->Result<()>{
        if profile.options!=options{
            let dictionary=trice_protocol::Dictionary::configured(profile.build.clone(),&profile.files["til.json"],&profile.files["li.json"],options)?;
            *profile=Arc::new(Self{dictionary,files:profile.files.clone()});
        }
        Ok(())
    }
    pub fn parse(files: BTreeMap<String, Vec<u8>>) -> Result<Self> {
        let get = |k: &str| {
            files
                .get(k)
                .context("缺少 manifest.json、til.json 或 li.json")
        };
        let (til, li) = (get(NAMES[1])?, get(NAMES[2])?);
        let actual: Value = serde_json::from_slice(get(NAMES[0])?)?;
        let source = actual["source"].as_str().context("缺少源标识")?;
        ensure!(
            actual == manifest(til, li, source)?,
            "构建标识、字典摘要或解码参数不符"
        );
        let build = actual["build"].as_str().context("缺少构建标识")?.to_owned();
        let dictionary = trice_protocol::Dictionary::parse(build, til, li)?;
        Ok(Self { files, dictionary })
    }
    pub(super) fn from_parts(til: Vec<u8>, li: Vec<u8>, source: &str) -> Result<Self> {
        let meta = manifest(&til, &li, source)?;
        Self::parse(BTreeMap::from([
            ("manifest.json".into(), serde_json::to_vec_pretty(&meta)?),
            ("til.json".into(), til),
            ("li.json".into(), li),
        ]))
    }
    pub(super) fn load(dir: &Path) -> Result<Self> {
        let mut files = BTreeMap::new();
        for name in NAMES {
            files.insert(name.to_owned(), read_part(&dir.join(name))?);
        }
        Self::parse(files)
    }
    pub fn lookup(build: &str) -> Result<Self> {
        ensure!(valid(build), "构建标识无效");
        let demo = Self::demo()?;
        if demo.build == build {
            return Ok(demo);
        }
        let profile = Self::load(&root()?.join(build))?;
        ensure!(profile.build == build, "仓库与设备构建标识不符");
        Ok(profile)
    }
    pub fn demo() -> Result<Self> {
        let til = serde_json::to_vec(&json!({
            "1000":{"Type":"trice","Strg":"info:Sample {seq}"},
            "1001":{"Type":"trice","Strg":"warning:Queue depth {depth}"},
            "1002":{"Type":"trice","Strg":"error:Timeout {elapsed_ms} ms"}
        }))?;
        let li = serde_json::to_vec(&json!({
            "1000":{"File":"demo.c","Line":12},"1001":{"File":"queue.c","Line":45},
            "1002":{"File":"timer.c","Line":78}
        }))?;
        let meta = manifest(&til, &li, &hash(b"xSerial V5.8 local demonstration"))?;
        Self::parse(BTreeMap::from([
            ("manifest.json".into(), serde_json::to_vec(&meta)?),
            ("til.json".into(), til),
            ("li.json".into(), li),
        ]))
    }
}
pub(super) fn read_part(path: &Path) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    fs::File::open(path)
        .with_context(|| format!("无法打开 {}", path.display()))?
        .take(MAX_DICTIONARY_PART as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= MAX_DICTIONARY_PART, "字典文件超过 4 MiB");
    Ok(data)
}
fn migrate_legacy_root(target: &Path, legacy: &Path) {
    if !target.exists() && legacy.is_dir() {
        let _ = fs::rename(legacy, target);
    }
}
pub(super) fn root() -> Result<PathBuf> {
    let portable = std::env::current_exe()?.with_file_name("xserial-trice.portable");
    if portable.is_file() {
        let target = portable.with_file_name("trice");
        migrate_legacy_root(&target, &portable.with_file_name("trice-dictionaries"));
        return Ok(target);
    }
    let lib = super::super::commands::library_path().map_err(anyhow::Error::msg)?;
    let target = lib.with_file_name("trice");
    migrate_legacy_root(&target, &lib.with_file_name("dictionaries"));
    Ok(target)
}
pub(in crate::desktop) fn import(path: &Path) -> Result<(Arc<Profile>, bool)> {
    let (profile, standalone) = load_import(path)?;
    install(&profile)?;
    Ok((profile, standalone))
}
pub(super) fn load_import(path: &Path) -> Result<(Arc<Profile>, bool)> {
    let dir = path.parent().context("无效目录")?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    // til.json and li.json next to a validated manifest belong to its build.
    let mut standalone = false;
    let profile = if name.ends_with(".xlog") {
        let mut capture = super::read_capture(path)?;
        ensure!(capture.profile.is_some(), "XLOG 未内嵌有效字典");
        capture.resolve();
        capture.profile.context("XLOG 未内嵌有效字典")?
    } else if name == "manifest.json"
        || (matches!(name.as_str(), "til.json" | "li.json") && dir.join(NAMES[0]).try_exists()?)
    {
        Arc::new(Profile::load(dir)?)
    } else {
        ensure!(
            matches!(name.as_str(), "til.json" | "li.json"),
            "选择 til.json、li.json、manifest.json 或 XLOG"
        );
        standalone = true;
        let til = read_part(&dir.join(NAMES[1]))?;
        let li = if dir.join(NAMES[2]).try_exists()? {
            read_part(&dir.join(NAMES[2]))?
        } else {
            b"{}".to_vec()
        };
        Arc::new(Profile::from_parts(
            til,
            li,
            &hash(b"xSerial manual dictionary"),
        )?)
    };
    Ok((profile, standalone))
}
pub(super) fn install(profile: &Profile) -> Result<()> {
    install_at(profile, &root()?)
}
fn install_at(profile: &Profile, dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".install.lock"))?;
    lock.try_lock().context("字典仓库正在更新")?;
    ensure!(valid(&profile.build), "构建标识无效");
    let dest = dir.join(&profile.build);
    let exists = dest.try_exists()?;
    if exists {
        ensure!(
            dest.symlink_metadata()?.file_type().is_dir()
                && dest.canonicalize()? == dir.canonicalize()?.join(&profile.build),
            "字典路径异常，停止安装"
        );
        if let Ok(installed) = Profile::load(&dest) {
            ensure!(
                installed.build == profile.build,
                "仓库中同名目录的字典不一致"
            );
            return Ok(());
        }
    }
    let stage = tempfile::tempdir_in(dir)?;
    for name in NAMES {
        let path = stage.path().join(name);
        super::super::atomic_save(&path, profile.files.get(name).context("缺少字典文件")?)?;
    }
    ensure!(
        Profile::load(stage.path())?.build == profile.build,
        "暂存字典校验失败"
    );
    let backup = if exists {
        let saved = tempfile::Builder::new()
            .prefix("damaged-")
            .tempdir_in(dir)?
            .keep()
            .join(&profile.build);
        fs::rename(&dest, &saved)?;
        Some(saved)
    } else {
        None
    };
    if let Err(err) = fs::rename(stage.path(), &dest) {
        if let Some(old) = backup {
            fs::rename(&old, &dest).with_context(|| format!("旧字典保存在 {}", old.display()))?;
        }
        return Err(err.into());
    }
    Ok(())
}

pub(in crate::desktop) fn versions() -> Result<Vec<(String, String)>> {
    let dir = root()?;
    if !dir.try_exists()? {
        return Ok(Vec::new());
    }
    let mut versions = Vec::new();
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let name = e.file_name().to_string_lossy().into_owned();
        if valid(&name) && e.file_type()?.is_dir() {
            // Creation in this registry is not firmware compilation time.
            versions.push((e.metadata()?.created().ok(), name));
        }
    }
    versions.sort_unstable_by(|a, b| b.cmp(a));
    Ok(versions
        .into_iter()
        .map(|(stamp, name)| {
            let label = stamp
                .map(|t| {
                    let t = time::OffsetDateTime::from(t);
                    format!(
                        "{:04}-{:02}-{:02} {:02}:{:02} UTC",
                        t.year(),
                        t.month() as u8,
                        t.day(),
                        t.hour(),
                        t.minute()
                    )
                })
                .unwrap_or_else(|| "登记时间未知".into());
            (name, label)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{Profile, fs, install_at};
    #[test]
    fn reinstall_keeps_damaged_copy() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let p = Profile::demo().unwrap();
        install_at(&p, dir.path()).unwrap();
        let dest = dir.path().join(&p.build);
        fs::write(dest.join("til.json"), b"{").unwrap();
        install_at(&p, dir.path()).unwrap();
        assert_eq!(Profile::load(&dest).unwrap().build, p.build);
        assert!(
            fs::read_dir(dir.path()).unwrap().flatten().any(|e| e
                .file_name()
                .to_string_lossy()
                .starts_with("damaged-")
                && fs::read(e.path().join(&p.build).join("til.json")).unwrap() == b"{")
        );
    }
}
