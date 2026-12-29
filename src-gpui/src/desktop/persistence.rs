//! Merge a window's edits against its original snapshot under the file lock.
//! Persist a separate copy before replacing damage or reporting a conflict.
use super::atomic_save;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

fn merge(
    base: Option<&Value>,
    local: Option<&Value>,
    disk: Option<&Value>,
    conflict: &mut bool,
) -> Option<Value> {
    if local == base || disk == local {
        return disk.cloned();
    }
    if disk == base {
        return local.cloned();
    }
    if let (Some(Value::Object(l)), Some(Value::Object(d))) = (local, disk) {
        let mut out = d.clone();
        let original = base.and_then(Value::as_object);
        for k in l.keys().chain(
            original
                .into_iter()
                .flat_map(|m| m.keys())
                .filter(|k| !l.contains_key(*k)),
        ) {
            let before = original.and_then(|m| m.get(k));
            if before == l.get(k) {
                continue;
            }
            if let Some(v) = merge(before, l.get(k), d.get(k), conflict) {
                out.insert(k.clone(), v);
            } else {
                out.remove(k);
            }
        }
        return Some(Value::Object(out));
    }
    // Arrays can describe ordered commands, history, geometry or key bindings.
    // Never combine their elements by index or resurrect deleted entries.
    *conflict = true;
    disk.cloned()
}

fn copy(path: &Path, kind: &str, bytes: &[u8]) -> io::Result<String> {
    let mut f = tempfile::Builder::new()
        .prefix(&format!(
            "{}-{kind}-",
            path.file_stem().unwrap_or_default().to_string_lossy()
        ))
        .suffix(".json")
        .tempfile_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    f.write_all(bytes)?;
    f.as_file().sync_all()?;
    let (_, file) = f.keep().map_err(|e| e.error)?;
    Ok(file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned())
}

fn damaged(path: &Path) -> io::Result<()> {
    // Copy from a read-only handle even when the damaged file exceeds the parser limit.
    let mut source = fs::File::open(path)?;
    let mut f = tempfile::Builder::new()
        .prefix(&format!(
            "{}-damaged-",
            path.file_stem().unwrap_or_default().to_string_lossy()
        ))
        .suffix(".json")
        .tempfile_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    io::copy(&mut source, &mut f)?;
    f.as_file().sync_all()?;
    f.keep().map_err(|e| e.error)?;
    Ok(())
}

pub(super) fn save<T: Serialize + DeserializeOwned>(
    path: &Path,
    base: &T,
    local: &T,
    limit: usize,
    read: impl Fn(&Path) -> io::Result<T>,
    valid: impl Fn(&T) -> bool,
    repair: bool,
) -> io::Result<()> {
    fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let guard = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    let proposed = serde_json::to_vec(local)?;
    if proposed.len() > limit || !valid(local) {
        return Err(io::Error::other("配置无效或超限"));
    }
    if guard.try_lock().is_err() {
        let name = copy(path, "conflict", &proposed)?;
        return Err(io::Error::other(format!(
            "配置正在使用，本窗口副本已保留为 {name}"
        )));
    }
    let load = |p: &Path| -> io::Result<Option<T>> {
        if !p.try_exists()? {
            return Ok(None);
        }
        match read(p) {
            Ok(v) => Ok(Some(v)),
            Err(e)
                if repair
                    && matches!(
                        e.kind(),
                        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
                    ) =>
            {
                damaged(p)?;
                Ok(None)
            }
            Err(e) => Err(e),
        }
    };
    let disk = load(path)?;
    let mut conflict = false;
    let encoded = if let Some(other) = &disk {
        let next = merge(
            Some(&serde_json::to_value(base)?),
            Some(&serde_json::to_value(local)?),
            Some(&serde_json::to_value(other)?),
            &mut conflict,
        )
        .unwrap();
        let encoded = serde_json::to_vec(&next)?;
        if encoded.len() > limit || !serde_json::from_value::<T>(next).is_ok_and(|v| valid(&v)) {
            let name = copy(path, "conflict", &proposed)?;
            return Err(io::Error::other(format!(
                "合并结果无效，本窗口副本已保留为 {name}"
            )));
        }
        encoded
    } else {
        proposed.clone()
    };
    let saved = if conflict {
        Some(copy(path, "conflict", &proposed)?)
    } else {
        None
    };
    let backup = path.with_extension("json.bak");
    if let Some(prev) = disk {
        if repair && backup.try_exists()? {
            load(&backup)?;
        }
        atomic_save(&backup, &serde_json::to_vec(&prev)?)?;
    } else if !backup.try_exists()? {
        atomic_save(&backup, &encoded)?;
    }
    atomic_save(path, &encoded)?;
    if let Some(name) = saved {
        return Err(io::Error::other(format!(
            "同项冲突保留磁盘值，本窗口副本已保存为 {name}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn read(p: &Path) -> io::Result<Value> {
        Ok(serde_json::from_slice(&fs::read(p)?)?)
    }
    #[test]
    fn independent_changes_and_conflicts_survive() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let p = dir.path().join("sessions.json");
        let base = json!({"devices":{},"history":{},"last":null});
        let a = json!({"devices":{"A":{"baud":9600}},"history":{"A":[1]},"last":"A"});
        let b = json!({"devices":{"B":{"baud":4800}},"history":{"B":[2]},"last":"B"});
        save(&p, &base, &a, 4096, read, |_| true, false).unwrap();
        assert!(
            save(&p, &base, &b, 4096, read, |_| true, false)
                .unwrap_err()
                .to_string()
                .contains("conflict")
        );
        let merged = read(&p).unwrap();
        assert_eq!(merged["history"], json!({"A":[1],"B":[2]}));
        assert_eq!(merged["last"], "A");
        assert_eq!(merged["devices"]["B"]["baud"], 4800);
        let backup = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .find(|f| f.file_name().to_string_lossy().contains("conflict"))
            .unwrap();
        assert_eq!(read(&backup.path()).unwrap(), b);
    }
    #[test]
    fn concurrent_independent_fields_merge_without_a_conflict() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let path = dir.path().join("layout.json");
        let base = json!({"optics":{"theme":1,"size":10}});
        let a = json!({"optics":{"theme":2,"size":10}});
        let b = json!({"optics":{"theme":1,"size":12}});
        save(&path, &base, &a, 4096, read, |_| true, true).unwrap();
        save(&path, &base, &b, 4096, read, |_| true, true).unwrap();
        assert_eq!(
            read(&path).unwrap(),
            json!({"optics":{"theme":2,"size":12}})
        );
    }
    #[test]
    fn damaged_primary_and_backup_can_be_saved_again() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let p = dir.path().join("appearance.json");
        let base = json!({"zoom":100});
        fs::write(&p, b"{bad").unwrap();
        fs::write(p.with_extension("json.bak"), b"{broken").unwrap();
        save(&p, &base, &base, 4096, read, |_| true, true).unwrap();
        let next = json!({"zoom":120});
        save(&p, &base, &next, 4096, read, |_| true, true).unwrap();
        assert_eq!(read(&p).unwrap(), next);
        assert_eq!(read(&p.with_extension("json.bak")).unwrap(), base);
        assert_eq!(
            fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains("damaged"))
                .count(),
            2
        );
    }
}
