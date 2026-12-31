//! Export uses the applied query. The input editor may still hold a draft.
use super::*;
use crate::desktop::archive;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Current,
    All,
    Visible,
    Matches,
}
impl Scope {
    fn cross(self) -> bool {
        matches!(self, Self::All | Self::Matches)
    }
    fn filtered(self) -> bool {
        matches!(self, Self::Visible | Self::Matches)
    }
}
pub(super) struct Options {
    scope: Scope,
    format: usize,
    separate: bool,
    preview: Option<Arc<Plan>>,
}
impl Options {
    pub(super) fn warned(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| !p.warning.is_empty())
    }
}
impl Console {
    pub(super) fn toggle_export(&mut self, cx: &mut Context<Self>) {
        let o = &mut self.offline;
        if o.busy {
            return;
        }
        let Some(v) = &mut o.view else { return };
        if v.export.take().is_none() {
            v.export = Some(Options {
                scope: if v.id != 0 || !v.keyword.is_empty() {
                    Scope::Visible
                } else {
                    Scope::Current
                },
                format: 1,
                separate: false,
                preview: None,
            });
            o.notice.clear();
        }
        cx.notify()
    }
    fn set_export(&mut self, edit: impl FnOnce(&mut Options), cx: &mut Context<Self>) {
        if !self.offline.busy
            && let Some(opt) = self.offline.view.as_mut().and_then(|v| v.export.as_mut())
        {
            edit(opt);
            opt.preview = None;
            self.offline.notice.clear();
            cx.notify()
        }
    }
    pub(super) fn csv_export_panel(
        &self,
        v: &TraceView,
        opt: &Options,
        p: Palette,
        dirty: bool,
        cx: &Context<Self>,
    ) -> Div {
        let busy = self.offline.busy;
        let cross = opt.scope.cross();
        let split = cross && opt.separate;
        let mut scopes = band(p, 36.).gap_1().child("导出范围");
        for (id, label, scope) in [
            ("one", "当前卷", Scope::Current),
            ("all", "全部分卷", Scope::All),
            ("shown", "本卷筛选结果", Scope::Visible),
            ("hits", "跨卷筛选结果", Scope::Matches),
        ] {
            if scope.cross() && v.volumes.is_none() {
                continue;
            }
            scopes = scopes.child(
                mark(btn(id, label), opt.scope == scope, p)
                    .disabled(busy)
                    .on_click(
                        cx.listener(move |s, _, _, cx| s.set_export(|x| x.scope = scope, cx)),
                    ),
            );
        }
        let filter = if opt.scope.filtered() {
            format!(
                "{} · {}",
                ["全部方向", "RX", "TX"][v.id],
                if v.keyword.is_empty() {
                    "任意内容"
                } else {
                    &v.keyword
                }
            )
        } else {
            "不使用筛选".into()
        };
        scopes = scopes
            .child(sep(p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.sub)
                    .child(filter),
            )
            .when(dirty, |d| {
                d.child(div().text_color(p.tx).child("未应用输入不参与导出"))
            });
        let mut formats = band(p, 38.).gap_1().child("文件格式");
        for (i, label) in ["TXT", "CSV", "BIN"].into_iter().enumerate() {
            formats = formats.child(
                mark(btn(label, label), opt.format == i, p)
                    .disabled(busy)
                    .on_click(cx.listener(move |s, _, _, cx| s.set_export(|x| x.format = i, cx))),
            );
        }
        if cross {
            formats = formats.child(sep(p));
            for (id, label, separate) in [
                ("merge", "合并为一个文件", false),
                ("split", "按卷分别保存", true),
            ] {
                formats = formats.child(
                    mark(btn(id, label), separate == split, p)
                        .disabled(busy)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.set_export(|x| x.separate = separate, cx)
                        })),
                );
            }
        }
        let preview = opt.preview.as_deref();
        let info = match preview {
            Some(a) => format!(
                "{} / {} 卷 · {} 条",
                a.matched,
                a.parts.len(),
                count(a.rows)
            ),
            None if cross => "按卷号顺序核对".to_owned(),
            None => format!(
                "{} 条",
                count(if opt.scope.filtered() {
                    v.shown.len()
                } else {
                    v.data.rows.len()
                })
            ),
        };
        let warning = preview.map_or("", |a| a.warning.as_str());
        let action = if preview.is_none() {
            "核对范围"
        } else if !warning.is_empty() {
            "仅导出有效记录…"
        } else if split {
            "另存为新目录…"
        } else {
            "另存为…"
        };
        let empty = preview.is_some_and(|a| a.rows == 0)
            || (opt.scope == Scope::Visible && v.shown.is_empty());
        formats = formats
            .child(sep(p))
            .child(div().text_color(p.sub).child(info))
            .child(spacer())
            .child(
                btn("export-dismiss", "关闭")
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_export(cx))),
            )
            .child(
                crate::desktop::ui::widgets::action("export-go")
                    .small()
                    .primary()
                    .label(action)
                    .disabled(busy || empty)
                    .on_click(cx.listener(|s, _, _, cx| s.run_export(cx))),
            );
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .child(scopes)
            .child(formats)
            .when(!warning.is_empty(), |d| {
                d.child(
                    div()
                        .bg(p.panel)
                        .px_4()
                        .py_1()
                        .text_color(p.bad)
                        .whitespace_normal()
                        .child(warning.to_string()),
                )
            })
    }
}

type Stamp = Option<(u64, std::time::SystemTime)>;
fn stamp(path: &Path) -> Stamp {
    let m = path.symlink_metadata().ok()?;
    if !m.is_file() {
        return None;
    }
    Some((m.len(), m.modified().ok()?))
}
const CHANGED: &str = "源日志已变化，请重新打开并核对范围";
struct Part {
    number: u64,
    path: PathBuf,
    stamp: Stamp,
    crc: Option<u32>,
    rows: usize,
}
struct Plan {
    source: PathBuf,
    cross: bool,
    parts: Vec<Part>,
    query: Option<Query>,
    warning: String,
    matched: usize,
    payload: u64,
    rows: usize,
}
#[derive(Default)]
struct Job {
    cancel: Arc<AtomicBool>,
    progress: std::sync::Mutex<String>,
}
impl Job {
    fn check(&self) -> Result<(), String> {
        if self.cancel.load(Relaxed) {
            Err("已取消导出".into())
        } else {
            Ok(())
        }
    }
    fn report(&self, s: String) {
        if let Ok(mut m) = self.progress.lock() {
            *m = s
        }
    }
}
impl Plan {
    fn verify(&self) -> Result<(), String> {
        if self
            .parts
            .iter()
            .any(|part| stamp(&part.path) != part.stamp)
        {
            return Err(CHANGED.into());
        }
        if self.cross {
            let list = Volumes::discover(&self.source).ok_or(CHANGED)?;
            if !list
                .files
                .iter()
                .map(|v| &v.1)
                .eq(self.parts.iter().map(|p| &p.path))
            {
                return Err(CHANGED.into());
            }
        }
        Ok(())
    }
    fn preview(
        source: PathBuf,
        crc: u32,
        known: Option<Vec<(u64, PathBuf)>>,
        query: Option<Query>,
        job: &Job,
    ) -> Result<Self, String> {
        let mut notes = vec![];
        let cross = known.is_some();
        let files = if let Some(known) = known {
            let group = Volumes::discover(&source).ok_or(CHANGED)?;
            if known != group.files {
                return Err(CHANGED.into());
            }
            if !group.warning.is_empty() {
                notes.push(group.warning)
            }
            group.files
        } else {
            vec![(
                volumes::identity(&source).map_or(1, |v| v.1),
                source.clone(),
            )]
        };
        let mut plan = Self {
            source,
            cross,
            parts: Vec::new(),
            query,
            warning: String::new(),
            matched: 0,
            payload: 0,
            rows: 0,
        };
        let n = files.len();
        let mut broken = 0;
        for (j, (number, path)) in files.into_iter().enumerate() {
            job.check()?;
            job.report(format!(
                "正在核对 {}/{} 卷 · 已选 {} 条",
                j + 1,
                n,
                count(plan.rows)
            ));
            let mut part = Part {
                number,
                stamp: stamp(&path),
                path,
                rows: 0,
                crc: None,
            };
            let trace = part
                .stamp
                .ok_or_else(|| "文件不可用".to_string())
                .and_then(|_| Trace::load_csv(&part.path));
            if part.path == plan.source && trace.as_ref().map_or(true, |data| data.csv_crc != crc) {
                return Err(CHANGED.into());
            }
            match trace {
                Err(e) => {
                    broken += 1;
                    if broken <= 2 {
                        notes.push(format!("卷 {number:03} 无法读取 · {e}"))
                    }
                }
                Ok(data) => {
                    part.crc = Some(data.csv_crc);
                    if !data.csv_warning.is_empty() {
                        broken += 1;
                        if broken <= 2 {
                            notes.push(format!("卷 {number:03} · {}", data.csv_warning))
                        }
                    }
                    for i in 0..data.rows.len() {
                        if i % 256 == 0 {
                            job.check()?
                        }
                        if plan.query.as_ref().is_none_or(|q| q.matches(&data, i)) {
                            plan.payload += data.rows[i].payload.len() as u64;
                            part.rows += 1
                        }
                    }
                    plan.rows += part.rows;
                    plan.matched += usize::from(part.rows > 0);
                }
            }
            plan.parts.push(part);
        }
        if broken > 2 {
            notes.push(format!("另有 {} 卷异常", broken - 2))
        }
        plan.warning = notes.join(" · ");
        plan.verify()?;
        job.check()?;
        Ok(plan)
    }
    fn save(
        &self,
        mut target: PathBuf,
        fmt: usize,
        split: bool,
        job: &Job,
    ) -> Result<String, String> {
        job.check()?;
        self.verify()?;
        let ext = trp::EXTENSIONS[fmt];
        if !split {
            if target.extension().is_none() {
                target.set_extension(ext);
            }
            if !target
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case(ext))
            {
                return Err(format!("请使用 .{ext} 扩展名"));
            }
        }
        if target.try_exists().map_err(|e| e.to_string())? {
            return Err("目标已存在，为保护日志请换用新名称".into());
        }
        let parent = target.parent().ok_or("目录无效")?;
        let io = |e: std::io::Error| format!("{} · {e}", target.display());
        let estimate = match fmt {
            0 => self.payload * 4 + self.rows as u64 * 48,
            1 => self.payload * 3 + self.rows as u64 * 40 + self.matched as u64 * 32,
            _ => self.payload,
        };
        archive::preflight(parent, estimate).map_err(io)?;
        let mut merged = if split {
            None
        } else {
            Some(tempfile::NamedTempFile::new_in(parent).map_err(io)?)
        };
        let folder = if split {
            Some(tempfile::tempdir_in(parent).map_err(io)?)
        } else {
            None
        };
        let mut written = 0usize;
        let mut size = 0u64;
        let mut line = Vec::new();
        for (j, part) in self.parts.iter().enumerate() {
            job.check()?;
            if part.rows == 0 {
                continue;
            }
            let data = Trace::load_csv(&part.path).map_err(|e| format!("{CHANGED} · {e}"))?;
            if Some(data.csv_crc) != part.crc {
                return Err(CHANGED.into());
            }
            let mut single;
            let file = if let Some(dir) = &folder {
                single = std::fs::File::create_new(
                    dir.path().join(format!("part{:06}.{ext}", part.number)),
                )
                .map_err(io)?;
                &mut single
            } else {
                merged.as_mut().ok_or("目标文件未创建")?.as_file_mut()
            };
            let mut out = BufWriter::new(file);
            if fmt == 1 && (split || written == 0) {
                writeln!(out, "{}", archive::CSV_HEADER).map_err(io)?;
                size += archive::CSV_HEADER.len() as u64 + 1;
            }
            let before = written;
            for (i, r) in data.rows.iter().enumerate() {
                if i % 128 == 0 {
                    job.check()?;
                    job.report(format!(
                        "正在导出 {}/{} 卷 · {} / {} 条 · {} B",
                        j + 1,
                        self.parts.len(),
                        count(written),
                        count(self.rows),
                        size
                    ));
                }
                if self.query.as_ref().is_some_and(|q| !q.matches(&data, i)) {
                    continue;
                }
                let bytes = data.payload(i);
                line.clear();
                let buf = match fmt {
                    0 => {
                        write!(
                            line,
                            "{}\t{}\t{} B\t",
                            r.time,
                            if r.id == 1 { "TX" } else { "RX" },
                            bytes.len()
                        )
                        .map_err(io)?;
                        if let Ok(s) = std::str::from_utf8(&bytes)
                            && !s
                                .chars()
                                .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
                        {
                            for c in s.chars() {
                                match c {
                                    '\r' => line.extend_from_slice(br"\r"),
                                    '\n' => line.extend_from_slice(br"\n"),
                                    '\t' => line.extend_from_slice(br"\t"),
                                    '\\' => line.extend_from_slice(br"\\"),
                                    _ => line
                                        .extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
                                }
                            }
                        } else {
                            line.extend_from_slice(b"HEX");
                            for b in bytes.iter() {
                                write!(line, " {b:02X}").map_err(io)?
                            }
                        }
                        line.push(b'\n');
                        line.as_slice()
                    }
                    1 => {
                        archive::csv_line(&mut line, r.millis as u64, r.id == 1, &bytes)
                            .map_err(io)?;
                        line.as_slice()
                    }
                    _ => bytes.as_ref(),
                };
                out.write_all(buf).map_err(io)?;
                size += buf.len() as u64;
                written += 1;
            }
            out.flush().map_err(io)?;
            if split {
                out.get_ref().sync_all().map_err(io)?;
            }
            if written - before != part.rows {
                return Err(CHANGED.into());
            }
        }
        if written == 0 || written != self.rows {
            return Err(CHANGED.into());
        }
        self.verify()?;
        job.check()?;
        // Publish only a complete file or a fully staged new directory.
        if let Some(tmp) = merged {
            tmp.as_file().sync_all().map_err(io)?;
            tmp.persist_noclobber(&target).map_err(|e| io(e.error))?;
        }
        if let Some(dir) = folder {
            if target.try_exists().map_err(io)? {
                return Err("目标已存在，请另选目录名".into());
            }
            std::fs::rename(dir.path(), &target).map_err(io)?;
        }
        Ok(format!(
            "已导出{} · {} 卷 · {} 条 · {size} B · {}",
            if self.warning.is_empty() {
                ""
            } else {
                "有效记录（部分数据缺失）"
            },
            self.matched,
            count(written),
            target.display()
        ))
    }
}

impl Console {
    fn run_export(&mut self, cx: &mut Context<Self>) {
        let o = &mut self.offline;
        if o.busy {
            return;
        }
        let Some(v) = &o.view else { return };
        let Some(opt) = &v.export else { return };
        let source = v.source.clone();
        let crc = v.data.csv_crc;
        let cross = opt.scope.cross();
        let known = if cross {
            v.volumes.as_ref().map(|parts| parts.files.clone())
        } else {
            None
        };
        let split = cross && opt.separate;
        let fmt = opt.format;
        let query = if opt.scope.filtered() {
            match Query::new(v, v.id, 0, 0, v.keyword.clone()) {
                Ok(q) => Some(q),
                Err(e) => {
                    o.notice = e;
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let preview = opt.preview.clone();
        let job = Arc::new(Job::default());
        o.cancel = Some(job.cancel.clone());
        o.busy = true;
        o.notice = if preview.is_some() {
            "选择保存位置"
        } else {
            "正在核对记录"
        }
        .into();
        cx.notify();
        let monitor = job.clone();
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
                if weak
                    .update(cx, |s, cx| {
                        let o = &mut s.offline;
                        if !o
                            .cancel
                            .as_ref()
                            .is_some_and(|c| Arc::ptr_eq(c, &monitor.cancel))
                        {
                            return false;
                        }
                        if let Ok(msg) = monitor.progress.try_lock()
                            && !msg.is_empty()
                            && *msg != o.notice
                        {
                            o.notice = msg.clone();
                            cx.notify()
                        }
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    monitor.cancel.store(true, Relaxed);
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |weak, cx| {
            let result = if let Some(plan) = preview {
                let suffix = if split {
                    "parts".to_string()
                } else {
                    format!("export.{}", trp::EXTENSIONS[fmt])
                };
                let (suggestion, warning) = cx
                    .background_spawn(
                        async move { trp::suggest_export(source.with_extension(suffix)) },
                    )
                    .await;
                let Ok(picker) = weak.update(cx, |s, cx| {
                    if !warning.is_empty() {
                        s.offline.notice = warning;
                        cx.notify()
                    }
                    cx.prompt_for_new_path(
                        suggestion.parent().unwrap_or(Path::new(".")),
                        suggestion.file_name().and_then(|x| x.to_str()),
                    )
                }) else {
                    return;
                };
                match picker.await {
                    Ok(Ok(Some(path))) => cx
                        .background_spawn(async move { plan.save(path, fmt, split, &job) })
                        .await
                        .map(|s| (None, s)),
                    Ok(Ok(None)) => Ok((Some(plan), "已取消另存为".into())),
                    _ => Err("无法打开另存为窗口".into()),
                }
            } else {
                cx.background_spawn(async move { Plan::preview(source, crc, known, query, &job) })
                    .await
                    .map(|a| {
                        let msg = if a.rows == 0 {
                            "没有符合条件的记录，请调整范围或筛选条件"
                        } else if split {
                            "请为分卷指定一个新目录名"
                        } else {
                            "范围已核对，请另存为新文件"
                        };
                        (Some(Arc::new(a)), msg.into())
                    })
            };
            let _ = weak.update(cx, |s, cx| {
                let o = &mut s.offline;
                o.busy = false;
                o.cancel = None;
                if let Some(v) = &mut o.view
                    && let Some(opt) = &mut v.export
                {
                    match result {
                        Ok((plan, msg)) => {
                            o.notice = msg;
                            if plan.is_none() {
                                v.export = None
                            } else {
                                opt.preview = plan
                            }
                        }
                        Err(e) => {
                            opt.preview = None;
                            o.notice = if e == "已取消导出" {
                                e
                            } else {
                                format!("导出失败 · {e}")
                            }
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }
}
