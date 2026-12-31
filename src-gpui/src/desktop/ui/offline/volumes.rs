//! CSV only. Sibling files must belong to the exact recording, never just a nearby time.
use super::*;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone)]
pub(super) struct Volumes {
    pub(super) files: Vec<(u64, PathBuf)>,
    pub(super) at: usize,
    pub(super) warning: String,
    hits: Vec<usize>,
    total: usize,
    scanned: bool,
    skipped: usize,
    damaged: usize,
}

pub(super) fn identity(path: &Path) -> Option<(&str, u64)> {
    if !path.extension()?.eq_ignore_ascii_case("csv") {
        return None;
    }
    let (key, part) = path.file_stem()?.to_str()?.rsplit_once("-part")?;
    let (stamp, seq) = key.strip_prefix("xserial-")?.split_once('-')?;
    stamp.parse::<u128>().ok()?;
    seq.parse::<usize>().ok()?;
    let n = part.parse::<u64>().ok()?;
    (n > 0 && part == format!("{n:06}")).then_some((key, n))
}

impl Volumes {
    pub(super) fn discover(path: &Path) -> Option<Self> {
        let (key, n) = identity(path)?;
        let dir = path.parent()?.to_path_buf();
        let dir = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        let mut files = vec![(n, path.to_owned())];
        let mut warning = String::new();
        match std::fs::read_dir(&dir) {
            Ok(entries) => {
                for entry in entries {
                    let Ok(e) = entry else {
                        warning = "部分目录项不可读".into();
                        continue;
                    };
                    let other = e.path();
                    if let Some((prefix, number)) = identity(&other)
                        && prefix == key
                        && number != n
                        && e.file_type().is_ok_and(|t| t.is_file())
                    {
                        files.push((number, other));
                    }
                }
            }
            Err(_) => warning = "无法读取同目录分卷".into(),
        }
        files.sort_unstable_by_key(|v| v.0);
        files.dedup_by_key(|v| v.0);
        let mut previous = 0;
        let mut gaps = Vec::new();
        let mut count = 0;
        for (num, _) in &files {
            if *num > previous + 1 {
                count += num - previous - 1;
                if gaps.len() < 3 {
                    gaps.push(if *num == previous + 2 {
                        format!("{:03}", previous + 1)
                    } else {
                        format!("{:03}–{:03}", previous + 1, num - 1)
                    })
                }
            }
            previous = *num;
        }
        if dir.join(format!("{key}.events.txt")).is_file() {
            warning = format!("有线路异常记录，请查看同名 .events.txt · {warning}");
        }
        if count > 0 {
            warning = format!("缺少 {count} 卷（{}） {warning}", gaps.join("、"))
        }
        let at = files.iter().position(|v| v.0 == n)?;
        Some(Self {
            files,
            at,
            warning,
            hits: vec![],
            total: 0,
            scanned: false,
            skipped: 0,
            damaged: 0,
        })
    }
    pub(super) fn warnings(&self) -> Vec<String> {
        let mut notes = vec![];
        if !self.warning.is_empty() {
            notes.push(self.warning.clone())
        }
        if self.skipped != 0 || self.damaged != 0 {
            notes.push(format!(
                "查找范围 · {} 卷无法读取，{} 卷存在损坏行",
                self.skipped, self.damaged
            ))
        }
        notes
    }
    pub(super) fn clear(&mut self) {
        self.scanned = false;
        self.hits.clear();
        self.total = 0;
        self.skipped = 0;
        self.damaged = 0;
    }
    fn read(&self, at: usize) -> Result<Trace, String> {
        let path = &self.files[at].1;
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err("文件缺失或不是普通文件".into());
        }
        Trace::load_csv(path)
    }
    fn scan(&mut self, query: &Query, cancel: &AtomicBool) -> Result<(), String> {
        self.clear();
        for i in 0..self.files.len() {
            if cancel.load(Ordering::Relaxed) {
                return Err("已取消跨卷查找".into());
            }
            let Ok(trace) = self.read(i) else {
                self.skipped += 1;
                continue;
            };
            if !trace.csv_warning.is_empty() {
                self.damaged += 1
            }
            let count = (0..trace.rows.len())
                .filter(|&j| query.matches(&trace, j))
                .count();
            if count != 0 {
                self.hits.push(i);
                self.total += count;
            }
        }
        self.scanned = true;
        Ok(())
    }
}

pub(super) struct Query {
    keyword: String,
    hex: Option<Vec<u8>>,
    wanted: Option<u16>,
    level: Option<String>,
    file: Option<String>,
}
impl Query {
    pub(super) fn new(
        v: &TraceView,
        id: usize,
        level: usize,
        file: usize,
        keyword: String,
    ) -> Result<Self, String> {
        let mut hex = None;
        if (v.data.serial_csv || v.data.text_encoding.is_some())
            && let Some(text) = keyword
                .get(..4)
                .filter(|p| p.eq_ignore_ascii_case("hex:"))
                .map(|_| &keyword[4..])
        {
            let bytes = text
                .split_ascii_whitespace()
                .map(|s| {
                    if s.len() == 2 && s.as_bytes().iter().all(u8::is_ascii_hexdigit) {
                        u8::from_str_radix(s, 16).ok()
                    } else {
                        None
                    }
                })
                .collect::<Option<Vec<_>>>()
                .filter(|b| !b.is_empty())
                .ok_or("HEX 格式错误 · 例如 hex:00 55 AA FF")?;
            hex = Some(bytes);
        }
        Ok(Self {
            keyword,
            hex,
            wanted: id.checked_sub(1).and_then(|i| v.data.ids.get(i)).copied(),
            level: v.levels.get(level).filter(|_| level != 0).cloned(),
            file: v.files.get(file).filter(|_| file != 0).cloned(),
        })
    }
    pub(super) fn matches(&self, data: &Trace, i: usize) -> bool {
        let r = &data.rows[i];
        if self.wanted.is_some_and(|id| id != r.id)
            || self
                .level
                .as_ref()
                .is_some_and(|l| r.event.as_ref().is_none_or(|e| &e.level != l))
            || self
                .file
                .as_ref()
                .is_some_and(|f| r.event.as_ref().is_none_or(|e| !e.file.eq_ignore_ascii_case(f)))
        {
            return false;
        }
        if let Some(pattern) = &self.hex {
            return data.payload(i).windows(pattern.len()).any(|v| v == pattern);
        }
        r.message.contains(&self.keyword)
            || r.event.as_ref().is_some_and(|e| e.detail().contains(&self.keyword))
            || (data.serial_csv
                && r.payload.len() > 4096
                && String::from_utf8_lossy(&data.payload(i)).contains(&self.keyword))
    }
    pub(super) fn project(&self, data: &Trace) -> Vec<usize> {
        (0..data.rows.len())
            .filter(|&i| self.matches(data, i))
            .collect()
    }
}

impl Console {
    fn change_volume(&mut self, target: Option<usize>, cx: &mut Context<Self>) {
        let o = &mut self.offline;
        if o.busy {
            return;
        }
        let Some(v) = &mut o.view else { return };
        let Some(mut volumes) = v.volumes.clone() else {
            return;
        };
        let keyword = o.query.read(cx).value().to_string();
        let query = match Query::new(v, v.id, 0, 0, keyword.clone()) {
            Ok(q) => q,
            Err(msg) => {
                o.notice = msg;
                cx.notify();
                return;
            }
        };
        if let Err(msg) = v.player.begin_projection_change() {
            o.notice = msg.into();
            cx.notify();
            return;
        }
        if keyword != v.keyword {
            volumes.clear()
        }
        let cancel = Arc::new(AtomicBool::new(false));
        if target.is_none() {
            o.cancel = Some(cancel.clone())
        }
        o.busy = true;
        o.notice = if target.is_some() {
            "正在切换分卷…"
        } else {
            "正在逐卷查找 · Esc 取消"
        }
        .into();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move {
                    let at = if let Some(i) = target {
                        i
                    } else {
                        if let Some(latest) = Volumes::discover(&volumes.files[volumes.at].1) {
                            volumes = latest
                        }
                        volumes.scan(&query, &cancel)?;
                        volumes.hits.first().copied().unwrap_or(volumes.at)
                    };
                    if cancel.load(Ordering::Relaxed) {
                        return Err("已取消跨卷查找".to_owned());
                    }
                    let data = volumes
                        .read(at)
                        .map_err(|err| format!("第 {} 卷打开失败 · {err}", volumes.files[at].0))?;
                    let shown = query.project(&data);
                    let columns = message_columns(&data, &shown);
                    volumes.at = at;
                    Ok((volumes, Timeline::build(&data), data, shown, columns))
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                let o = &mut s.offline;
                o.busy = false;
                if o.cancel.take().is_some_and(|v| v.load(Ordering::Relaxed)) {
                    o.notice = "已取消跨卷查找".into();
                    cx.notify();
                    return;
                }
                match result {
                    Ok((volumes, timeline, data, shown, columns)) => {
                        o.notice.clear();
                        if let Some(v) = &mut o.view {
                            v.source = volumes.files[volumes.at].1.clone();
                            v.name = v
                                .source
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            v.volumes = Some(volumes);
                            v.data = Arc::new(data);
                            v.measured.take();
                            v.reference = shown.first().copied().unwrap_or(0);
                            v.apply_projection(shown, columns, keyword, timeline);
                                v.rebuild_curves(cx);
                        }
                    }
                    Err(msg) => o.notice = msg,
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn volume_bar(
        &self,
        v: &Volumes,
        dirty: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let nav = |id: &'static str, label: &'static str, target: Option<usize>| {
            btn(id, label)
                .disabled(target.is_none() || self.offline.busy)
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(i) = target {
                        s.change_volume(Some(i), cx)
                    }
                }))
        };
        let n = v.files[v.at].0;
        let next = (v.at + 1 < v.files.len()).then_some(v.at + 1);
        band(p, 34.)
            .gap_1()
            .child(mono(format!("卷 {n:03} · {} 卷", v.files.len())))
            .child(nav("prev-part", "上一卷", v.at.checked_sub(1)))
            .child(nav("next-part", "下一卷", next))
            .child(sep(p))
            .child(
                btn("search-parts", "跨卷查找")
                    .icon(icon(I::Search))
                    .disabled(self.offline.busy)
                    .tooltip("在同次记录的所有 CSV 分卷查找，保留方向条件")
                    .on_click(cx.listener(|s, _, _, cx| s.change_volume(None, cx))),
            )
            .when(v.scanned && !dirty, |d| {
                d.child(div().text_color(p.sub).child(format!(
                    "{} 卷 · {} 条匹配",
                    v.hits.len(),
                    count(v.total)
                )))
                .child(nav(
                    "prev-hit",
                    "上一匹配卷",
                    v.hits.iter().rev().find(|&&i| i < v.at).copied(),
                ))
                .child(nav(
                    "next-hit",
                    "下一匹配卷",
                    v.hits.iter().find(|&&i| i > v.at).copied(),
                ))
            })
            .child(spacer())
            .child(
                div()
                    .text_color(p.sub)
                    .text_size(px(12.))
                    .child("支持跨卷导出"),
            )
    }
}
