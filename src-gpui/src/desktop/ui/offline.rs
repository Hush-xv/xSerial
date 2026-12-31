mod export;
pub(super) mod player;
use player::Player;
use crate::desktop::trp::timeline::Timeline;
mod selection;
mod volumes;
use super::*;
use crate::desktop::trp::Trace;
use selection::{Pos, Selection};
use std::collections::VecDeque;
use std::path::PathBuf;
use volumes::{Query, Volumes};

/// Serial FIFO queue for trace-open requests (e.g. rapid single-instance forwards or drops).
#[derive(Default)]
pub(super) struct TraceQueue {
    pending: VecDeque<PathBuf>,
    failures: Vec<(String, String)>,
    batch_total: usize,
}

impl TraceQueue {
    pub(super) fn push(&mut self, path: PathBuf) {
        self.pending.push_back(path);
        self.batch_total += 1;
    }

    pub(super) fn next(&mut self) -> Option<PathBuf> {
        self.pending.pop_front()
    }

    pub(super) fn remaining(&self) -> usize {
        self.pending.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.pending.clear();
        self.failures.clear();
        self.batch_total = 0;
    }

    /// Records the outcome of one completed load. When the queue finishes draining,
    /// returns a user-facing error summary if any request in the batch failed.
    pub(super) fn finish_one(&mut self, name: &str, err: Option<String>) -> Option<String> {
        if let Some(msg) = err {
            self.failures.push((name.to_owned(), msg));
        }
        if !self.pending.is_empty() {
            return None;
        }
        let multi = self.batch_total > 1;
        self.batch_total = 0;
        let fails = std::mem::take(&mut self.failures);
        match fails.as_slice() {
            [] => None,
            [(fname, msg)] if multi => Some(format!("打开失败 · {fname} · {msg}")),
            [(_, msg)] => Some(format!("打开失败 · {msg}")),
            many => {
                let detail = many
                    .iter()
                    .map(|(f, m)| format!("{f}: {m}"))
                    .collect::<Vec<_>>()
                    .join("；");
                Some(format!("{} 个日志打开失败 · {detail}", many.len()))
            }
        }
    }
}

pub(in crate::desktop) struct Offline {
    pub(in crate::desktop) visible: bool,
    pub(in crate::desktop) view: Option<TraceView>,
    pub(in crate::desktop) busy: bool,
    pub(super) busy_session: Option<Entity<Lab>>,
    pub(in crate::desktop) notice: String,
    pub(super) toasts: dialogs::Toasts,
    feedback: Option<(String, Instant, usize, bool)>,
    queue: TraceQueue,
    query: Entity<InputState>,
    field_query: Entity<InputState>,
    jump_query: Entity<InputState>,
    pub(super) focus: FocusHandle,
    cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
}
// Publish the filter and its waveform snapshot together. Until then the previous
// projection remains usable for navigation, analysis and export.
struct FilterProjection {
    id: usize,
    level: usize,
    file: usize,
    keyword: String,
    shown: Arc<Vec<usize>>,
    columns: usize,
}

pub(in crate::desktop) struct TraceView {
    pub(in crate::desktop) scope:Option<crate::desktop::scope::Scope>,
    player: Player,
    pub(in crate::desktop) trend_log: Entity<Lab>,
    pub(super) readings: bool,
    export: Option<export::Options>,
    name: String,
    source: PathBuf,
    volumes: Option<Volumes>,
    pub(super) data: Arc<Trace>,
    shown: Arc<Vec<usize>>,
    keyword: String,
    level: usize,
    levels: Vec<String>,
    file: usize,
    files: Vec<String>,
    compare: Option<(PathBuf, crate::desktop::xlog::compare::XlogComparison)>,
    compare_scroll: ScrollHandle,
    compare_filter: u8,
    id: usize,
    selected: usize,
    selection: Selection,
    measured: std::cell::OnceCell<[usize;5]>,
    reference: usize,
    scroll: UniformListScrollHandle,
    pan: scroll::Pan,
    columns: usize,
    advance: f32,
}
impl TraceView {
    pub(super) fn candidate(&self)->Option<u16>{
        let profile=self.data.capture.as_ref()?.profile.as_ref()?;
        let r=self.data.rows.get(*self.shown.get(self.selected)?)?;
        let id=r.event.as_ref()?.id;
        if r.event.as_ref()?.is_extension(){return None;}
        if r.payload.is_empty(){return None;}
        profile.templates.get(&id)?.channels().map(|_|id)
    }
    pub(super) fn observe(&mut self,id:u16,stride:usize){
        let Some(cap)=self.data.capture.as_ref() else{return};
        let Some(profile)=cap.profile.as_ref() else{return};
        let Some(mut scope)=crate::desktop::scope::Scope::new(profile,id,stride) else{return};
        let rows=&self.data.rows;
        let end=self.shown.get(self.selected).map_or(rows.len(),|i|(*i+2048).max(4096).min(rows.len()));
        let mut i=end.saturating_sub(4096);
        while i>0 && rows[i-1].payload==rows[i].payload{i-=1;}
        while i<end {
            let r=&rows[i];
            let mut next=i+1;
            while next<rows.len() && rows[next].payload==r.payload{next+=1;}
            if i>0 && cap.crosses(rows[i-1].payload.start,r.payload.start) || rows[i..next].iter().any(|r|r.event.as_ref().is_some_and(|e|e.extra.contains_key("cycle_jump")||e.level=="RAW")){scope.interrupt();}
            if !r.payload.is_empty() && rows[i..next].iter().any(|r|r.event.as_ref().is_some_and(|e|!e.is_extension() && e.id==id)){
                scope.packet(profile,cap.framing,&self.data.payload(i),i,r.millis-rows[0].millis,|j|j<next && rows[j].event.as_ref().is_some_and(|e|!e.is_extension() && e.id==id));
            }
            i=next;
        }
        self.scope=Some(scope);
    }
    pub(super) fn locate(&mut self,index:usize)->bool{
        let Ok(j)=self.shown.binary_search(&index) else{return false};
        self.player.pause_at(j);
        self.selected=j;
        self.selection=Selection::default();
        if !paging::glide_to_row(&self.scroll, j, self.shown.len(), ScrollStrategy::Center) {
            self.scroll.scroll_to_item(j, ScrollStrategy::Center);
        }
        true
    }
    pub(super) fn grid(&self) -> Grid {
        if self.data.serial_csv || self.data.text_encoding.is_some() {
            Grid::Csv
        } else if self.data.capture.is_some() {
            Grid::Xlog
        } else {
            Grid::Trp
        }
    }

    fn apply_filter(&mut self, next: FilterProjection) {
        self.id = next.id;
        self.level = next.level;
        self.file = next.file;
        if let Some(volumes) = &mut self.volumes {
            volumes.clear()
        }
        self.shown = next.shown;
        self.selected = self.player.filter_rows(self.shown.clone());
        self.keyword = next.keyword;
        self.columns = next.columns;
        self.selection = Selection::default();
        self.export = None;
        self.scroll = UniformListScrollHandle::new();
        if !self.shown.is_empty() {
            self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
        }
    }

    fn apply_projection(&mut self, shown: Vec<usize>, columns: usize, keyword: String, timeline: Timeline) {
        self.player.replace(timeline,Arc::new(shown));
        self.selected=self.player.first();
        self.scope = None;
        self.export = None;
        self.shown = self.player.visible.clone();
        self.columns = columns;
        self.pan.set(0.);
        self.keyword = keyword;
        self.selection = Selection::default();
        self.scroll = UniformListScrollHandle::new();
    }
}
// Evaluate once per projection on the worker, never while scrolling.
fn message_columns(data: &Trace, shown: &[usize]) -> usize {
    shown
        .iter()
        .map(|&i| {
            data.rows[i]
                .message
                .chars()
                .map(|c| match c {
                    '\t' => 4,
                    c if c.is_ascii() => 1,
                    _ => 2,
                })
                .sum()
        })
        .max()
        .unwrap_or(0)
}
impl Offline {
    pub(in crate::desktop) fn composing(&self, cx: &App) -> bool {
        self.query.read(cx).is_composing()
    }
    pub(in crate::desktop) fn report(&mut self, text: String, success: bool) {
        if success && !text.is_empty(){
            self.toasts.push(text);
            self.feedback=None;
            self.notice.clear();
            return;
        }
        let repeats = self.feedback.as_ref()
            .filter(|(old, _, _, ok)| *old == text && *ok == success && self.notice == text)
            .map_or(1, |(_, _, n, _)| n + 1);
        self.feedback = Some((text.clone(), Instant::now(), repeats, success));
        self.notice = text;
    }
    fn current_feedback(&self) -> Option<(usize, bool)> {
        self.feedback.as_ref()
            .filter(|(text, _, _, _)| *text == self.notice && !self.busy)
            .map(|(_, _, n, ok)| (*n, *ok))
    }
    pub(in crate::desktop) fn expire_feedback(&mut self, now: Instant) -> bool {
        let expired=self.toasts.expire(now);
        if let Some((text, at, _, ok)) = &self.feedback {
            if self.notice != *text {
                self.feedback = None;
            } else if *ok && !self.busy && now.saturating_duration_since(*at) >= Duration::from_secs(4) {
                self.notice.clear();
                self.feedback = None;
                return true;
            }
        }
        expired
    }

    pub(super) fn remeasure(&mut self, advance: f32) {
        if let Some(view) = &mut self.view {
            view.advance = advance;
            view.selection.stop();
        }
    }
    pub(super) fn file_name(&self) -> &str {
        self.view.as_ref().map_or("", |view| view.name.as_str())
    }
    pub(super) fn fade_revision(&self) -> usize {
        self.view
            .as_ref()
            .map_or(0, |v| Arc::as_ptr(&v.data) as usize)
    }
    pub(super) fn search_composer(&self, w: &Window) -> Option<AnyElement> {
        let armed = self.visible && !self.busy && self.focus.is_focused(w);
        let query = self.query.clone();
        type_search::composer_element(self.query.clone(), armed, move |w, cx| {
            query.update(cx, |state, cx| state.focus(w, cx));
        })
    }
    pub(in crate::desktop) fn has_pending_traces(&self) -> bool {
        !self.queue.is_empty()
    }
    pub(in crate::desktop) fn clear_pending_traces(&mut self) {
        self.queue.clear();
    }
    pub(in crate::desktop) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let field_query=cx.new(|cx|InputState::new(w,cx).placeholder("搜索来源、字段"));
        let jump_query=cx.new(|cx|InputState::new(w,cx).placeholder("源行 / 时:分:秒"));
        cx.subscribe(&field_query, |s,_,_:&InputEvent,cx| s.regions.refresh(&[Part::Rail],cx)).detach();
        let query = cx.new(|cx| InputState::new(w, cx).placeholder("搜索日志内容 · Enter 筛选"));
        cx.subscribe(&query, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        Self {
            visible: false,
            view: None,
            busy: false,
            busy_session: None,
            notice: String::new(),
            feedback: None,
            toasts: Default::default(),
            queue: TraceQueue::default(),
            query,field_query,jump_query,
            focus: cx.focus_handle(),
            cancel: None,
        }
    }
}
impl Console {
    pub(super) fn reset_trace_selection(&mut self) {
        if let Some(view) = self.offline.view.as_mut() {
            view.selection.stop();
            view.selection = Default::default();
        }
    }
    pub(super) fn fit_trace(&self, col: usize) -> f32 {
        let Some(v) = &self.offline.view else {
            return 0.;
        };
        let n = v.shown.len();
        let max = (0..n.min(256))
            .map(|k| {
                let i = v.shown[k * (n - 1) / n.min(256).saturating_sub(1).max(1)];
                selection::metadata(&v.data, i)[col].chars().count()
            })
            .max()
            .unwrap_or(0);
        (max as f32 * v.advance + 14.).ceil()
    }

    pub(in crate::desktop) fn show_trace(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.offline.view.is_none() {
            return;
        }
        let t = self.tab();
        if t.timer.is_some() || t.opts.file.running || t.automation.active() || !t.term.tx.is_empty() {
            self.offline.report("当前会话正在发送，请先停止任务，再点打开日志旁的播放图标查看文件".into(), false);
            cx.notify();
            return;
        }
        self.offline.visible = true;
        self.drag = None;
        self.offline.focus.focus(w, cx);
        cx.notify()
    }
    pub(super) fn drop_trace(
        &mut self,
        paths: &ExternalPaths,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files: Vec<PathBuf> = paths.paths().to_vec();
        if files.is_empty() {
            return;
        }
        self.enqueue_traces(files, w, cx);
    }
    pub(in crate::desktop) fn pick_trace(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.offline.busy {
            return;
        }
        self.offline.busy = true;
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("打开 LOG、TXT、串口 CSV、TRP 或 XLOG 日志".into()),
        });
        cx.spawn_in(w, async move |weak, cx| {
            let result = picker.await;
            let _ = weak.update_in(cx, |s, w, cx| {
                s.offline.busy = false;
                match result {
                    Ok(Ok(Some(mut files))) => {
                        if let Some(path) = files.pop() {
                            s.open_trace(path, w, cx)
                        }
                    }
                    Ok(Ok(None)) => (),
                    _ => s.offline.notice = "无法打开文件选择器".into(),
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(in crate::desktop) fn enqueue_traces(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut added = false;
        for path in paths {
            self.offline.queue.push(path);
            added = true;
        }
        if added {
            self.drain_trace_queue(w, cx);
        }
    }
    pub(in crate::desktop) fn open_trace(
        &mut self,
        path: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.enqueue_traces([path], w, cx);
    }
    pub(in crate::desktop) fn drain_trace_queue(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.offline.busy || self.exiting {
            return;
        }
        let Some(path) = self.offline.queue.next() else {
            return;
        };
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.read_trace(name, path, None, w, cx)
    }
    pub(super) fn read_trace(
        &mut self,
        name: String,
        path: PathBuf,
        snapshot: Option<xlog::Capture>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.offline.busy {
            return;
        }
        let from_file = snapshot.is_none();
        self.offline.busy = true;
        let queued = self.offline.queue.remaining();
        self.offline.notice = if queued > 0 {
            format!("正在读取日志（队列剩余 {queued} 个）…")
        } else {
            "正在读取日志…".into()
        };
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let result = cx
                .background_spawn(async move {
                    let trace = if let Some(snap) = snapshot {
                        snap.trace_resolved().map_err(|e| format!("{e:#}"))
                    } else {
                        Trace::load(&path)
                    };
                    trace.map(|data| {
                        let shown = (0..data.rows.len()).collect::<Vec<_>>();
                        let columns = message_columns(&data, &shown);
                        let mut levels = vec!["全部等级".to_owned()];
                        levels.extend(
                            data.rows
                                .iter()
                                .filter_map(|r| r.event.as_ref().map(|e| e.level.clone()))
                                .collect::<std::collections::BTreeSet<_>>(),
                        );
                        let mut files = vec!["全部文件".to_owned()];
                        files.extend(
                            data.rows
                                .iter()
                                .filter_map(|r| {
                                    r.event
                                        .as_ref()
                                        .filter(|e| !e.file.is_empty())
                                        .map(|e| e.file.clone())
                                })
                                .collect::<std::collections::BTreeSet<_>>(),
                        );
                        let volumes = if data.serial_csv { Volumes::discover(&path) } else { None };
                        (
                            Timeline::build(&data),
                            data,
                            shown,
                            volumes,
                            path,
                            columns,
                            levels,
                            files,
                        )
                    })
                })
                .await;
            let _ = weak.update_in(cx, |s, w, cx| {
                let o = &mut s.offline;
                o.busy = false;
                let trace_name = name.clone();
                let outcome_err = match result {
                    Ok((timeline, data, shown, volumes, source, columns, levels, files)) => {
                        let ts = w.text_system();
                        let advance = ts
                            .advance(ts.resolve_font(&log_font()), px(log_size()), '0')
                            .map_or(9., |a| f32::from(a.width));
                        let reference = timeline.origin;
                        let shown=Arc::new(shown);
                        o.view = Some(TraceView {
                            measured: Default::default(),
                            player: Player::new(timeline,shown.clone()),
                            // Detached plot owner. Never entered into the serial tab list.
                            trend_log: cx.new(|cx| Lab::simulated(w,cx,0)),
                            readings: false,
                            scope:None,
                            export: None,
                            volumes,
                            levels,
                            level: 0,
                            files,
                            file: 0,
                            compare: None,
                            compare_scroll: ScrollHandle::new(),
                            compare_filter: 0,
                            columns,
                            advance,
                            pan: scroll::Pan::default(),
                            name,
                            source,
                            data: Arc::new(data),
                            shown,
                            keyword: String::new(),
                            id: 0,
                            selected: reference,
                            reference,
                            selection: Selection::default(),
                            scroll: UniformListScrollHandle::new(),
                        });
                        o.field_query.update(cx,|q,cx|q.set_value("",w,cx));
                        o.jump_query.update(cx,|q,cx|q.set_value("",w,cx));
                        o.query.update(cx, |q, cx| q.set_value("", w, cx));
                        o.notice.clear();
                        s.show_trace(w, cx);
                        None
                    }
                    Err(e) => Some(e),
                };
                if from_file {
                    if let Some(summary) = s.offline.queue.finish_one(&trace_name, outcome_err) {
                        s.offline.report(summary, false);
                    }
                } else if let Some(err) = outcome_err {
                    s.offline.report(format!("打开失败 · {err}"), false);
                }
                if !s.exiting && s.offline.has_pending_traces() {
                    s.drain_trace_queue(w, cx);
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn filter_trace(
        &mut self,
        id: usize,
        level: usize,
        file: usize,
        keyword: String,
        cx: &mut Context<Self>,
    ) {
        let o = &mut self.offline;
        if o.busy {
            return;
        }
        let Some(v) = &o.view else { return };
        if let Err(msg) = v.player.check_projection_change() {
            o.notice = msg.into();
            cx.notify();
            return;
        }
        let data = v.data.clone();
        let query = match Query::new(v, id, level, file, keyword.clone()) {
            Ok(q) => q,
            Err(e) => {
                o.notice = e;
                cx.notify();
                return;
            }
        };
        // A second request supersedes any pending waveform rebuild.
        if let Some(v) = &mut o.view {
            v.player.supersede_rebuild();
        }
        o.busy = true;
        o.notice = "正在筛选…".into();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let (shown, keyword, columns) = cx
                .background_spawn(async move {
                    let shown = query.project(&data);
                    let columns = message_columns(&data, &shown);
                    (shown, keyword, columns)
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                s.offline.busy = false;
                s.offline.notice.clear();
                if let Some(v) = &mut s.offline.view {
                    let next = FilterProjection {
                        id, level, file, keyword, shown: Arc::new(shown), columns,
                    };
                    if v.player.filtered {
                        v.reload_visible(true, Some(next), cx);
                    } else {
                        v.apply_filter(next);
                    }
                }
                s.regions.refresh(&[Part::Rail,Part::Offline,Part::Playback,Part::Trend],cx);
                cx.notify()
            });
        })
        .detach()
    }
    fn pick_compare_xlog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.offline.busy {
            return;
        }
        let Some(v) = &self.offline.view else {
            return;
        };
        let base_data = v.data.clone();
        let base_name = v.name.clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择用于对比的 .xlog 文件".into()),
        });
        self.offline.busy = true;
        self.offline.notice = "选择对比 XLOG 文件…".into();
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let chosen = match picker.await {
                Ok(Ok(Some(mut paths))) => paths.pop(),
                _ => None,
            };
            let outcome = if let Some(path) = chosen {
                let target_name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                let res = cx
                    .background_spawn(async move {
                        let other = Trace::load(&path)?;
                        let cmp = crate::desktop::xlog::compare::compare_traces(
                            base_name,
                            &base_data,
                            target_name,
                            &other,
                        );
                        Ok::<_, String>((path, cmp))
                    })
                    .await;
                Some(res)
            } else {
                None
            };
            let _ = weak.update(cx, |s, cx| {
                s.offline.busy = false;
                s.offline.notice.clear();
                match outcome {
                    Some(Ok((path, cmp))) => {
                        if let Some(v) = &mut s.offline.view {
                            v.compare = Some((path, cmp));
                            v.compare_scroll = ScrollHandle::new();
                            v.compare_filter = 0;
                        }
                    }
                    Some(Err(e)) => {
                        s.offline.report(format!("对比失败 · {e}"), false);
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn export_trace(&mut self, format: usize, cx: &mut Context<Self>) {
        let o = &mut self.offline;
        if o.busy {
            return;
        }
        let Some(v) = &o.view else { return };
        if v.shown.is_empty() {
            return;
        }
        let data = v.data.clone();
        let indices = v.shown.clone();
        let mut suggested = v.source.with_extension(trp::EXTENSIONS[format]);
        if suggested == v.source {
            suggested.set_file_name(format!("{}-export.{}",v.source.file_stem().unwrap_or_default().to_string_lossy(),trp::EXTENSIONS[format]));
        }
        self.export_rows(suggested, move |path| data.export(path, format, &indices), cx)
    }
    pub(super) fn export_rows(&mut self, suggested: PathBuf,
        write: impl FnOnce(PathBuf) -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let o = &mut self.offline;
        o.busy = true;
        o.notice.clear();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let (suggested, warning) = cx
                .background_spawn(async move { trp::suggest_export(suggested) })
                .await;
            let Ok(picker) = weak.update(cx, |s, cx| {
                s.offline.notice = warning;
                cx.notify();
                cx.prompt_for_new_path(
                    suggested
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new(".")),
                    suggested.file_name().and_then(|n| n.to_str()),
                )
            }) else {
                return;
            };
            let note = match picker.await {
                Ok(Ok(Some(path))) => cx
                    .background_spawn(async move { write(path) })
                    .await
                    .unwrap_or_else(|e| format!("导出失败 · {e}")),
                Ok(Ok(None)) => String::new(),
                Ok(Err(e)) => format!("导出失败 · 无法打开另存为窗口 · {e}"),
                Err(_) => "导出失败 · 另存为窗口异常关闭".into(),
            };
            let _ = weak.update(cx, |s, cx| {
                s.offline.busy = false;
                let success = note.starts_with("已导出");
                s.offline.report(note, success);
                cx.notify()
            });
        })
        .detach()
    }
    pub(in crate::desktop) fn offline_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let o = &mut self.offline;
        let Some(v) = &mut o.view else { return };
        let q = o.query.read(cx);
        if q.is_composing() {
            return;
        }
        let key = e.keystroke.key.as_str();
        match (e.keystroke.modifiers.control, key) {
            (false,"enter") if o.jump_query.read(cx).focus_handle(cx).is_focused(w) && !o.jump_query.read(cx).is_composing()=>self.jump_input(w,cx),
            (true, "o") => self.pick_trace(w, cx),
            (true, "b") if !self.zen => self.toggle_rail(w, cx),
            (true, "enter") => {}
            (true, "tab") => {
                self.return_to_live(w, cx);
            }
            (true, "f") => o.query.update(cx, |q, cx| q.focus(w, cx)),
            (false, "escape") if o.cancel.is_some() => {
                if let Some(c) = &o.cancel {
                    c.store(true, std::sync::atomic::Ordering::Relaxed)
                }
            }
            (false, "escape") => {
                if !o.busy {
                    v.export = None;
                }
                o.focus.focus(w, cx);
                cx.notify()
            }
            (false, "enter") if q.focus_handle(cx).is_focused(w) => {
                let id = v.id;
                let level = v.level;
                let file = v.file;
                let keyword = q.value().to_string();
                self.filter_trace(id, level, file, keyword, cx);
            }
            (false, "space" | "left" | "right") if (o.focus.is_focused(w) || key=="space" && self.rate_focus.is_focused(w)) && !o.busy && !v.shown.is_empty() => {
                v.follow_head(cx);
                if key=="space" {
                    if !e.is_held { v.toggle_playback(); }
                } else {
                    v.step_playback(key=="right");
                }
            }
            (false, "up" | "down" | "pageup" | "pagedown" | "home" | "end")
                if o.focus.is_focused(w) && !v.shown.is_empty() =>
            {
                v.selection = Selection::default();
                let last = v.shown.len() - 1;
                v.selected = match key {
                    "up" => v.selected.saturating_sub(1),
                    "down" => (v.selected + 1).min(last),
                    "pageup" => v.selected.saturating_sub(15),
                    "pagedown" => (v.selected + 15).min(last),
                    "home" => 0,
                    _ => last,
                };
                v.follow_head(cx);
                v.player.pause_at(v.selected);
                if !paging::glide_to_row(&v.scroll, v.selected, v.shown.len(), ScrollStrategy::Nearest)
                {
                    v.scroll.scroll_to_item(v.selected, ScrollStrategy::Center);
                }
            }
            (true, "a") if o.focus.is_focused(w) && !v.shown.is_empty() => {
                v.select_all_rows()
            }
            (true, "c") if o.focus.is_focused(w) && !v.shown.is_empty() => {
                self.copy_trace(e.keystroke.modifiers.shift, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default();
        self.refresh_replay(true,cx);
        cx.notify()
    }

    pub(in crate::desktop) fn close_offline(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.offline.busy { return; }
        self.offline.view = None;
        if self.offline.visible {
            self.offline.visible = false;
            self.focus_workspace(w, cx);
        }
        self.offline.notice.clear();
        cx.notify()
    }
    pub(super) fn return_to_live(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = &mut self.offline.view {
            v.selection.stop();
            v.player.last = None;
        }
        self.offline.visible = false;
        self.focus_workspace(w, cx);
        cx.notify();
    }
    pub(super) fn open_trace_button(&self, cx: &Context<Self>) -> Div {
        row().flex_shrink_0()
            .when(!self.offline.visible && self.offline.view.is_some(), |d| {
                d.child(tool("resume-replay", I::Play, "继续查看已打开的日志")
                    .on_click(cx.listener(|s, _, w, cx| s.show_trace(w, cx))))
            })
            .child(tool("open-trace", I::FolderOpen, "打开 LOG / TXT / CSV / TRP / XLOG 日志 · Ctrl+O")
                .disabled(self.offline.busy)
                .on_click(cx.listener(|s, _, w, cx| s.pick_trace(w, cx))))
    }
    pub(super) fn trace_notice(&self, p: Palette, cx: &Context<Self>) -> Div {
        let feedback = self.offline.current_feedback();
        band(p, 32.)
            .when_some(feedback, |d, (n, ok)| d.child(
                icon(if ok { I::CircleCheck } else { I::TriangleAlert })
                    .text_color(if ok { p.good } else { p.tx }))
                .when(n > 1, |d| d.child(format!("×{n}"))))
            .text_color(if self.offline.notice.contains("失败") {
                p.bad
            } else {
                p.sub
            })
            .child(div().id("trace-notice").role(Role::Status).aria_label(self.offline.notice.clone()).flex_1().truncate().child(self.offline.notice.clone()))
            .when_some(self.offline.cancel.clone(), |d, c| {
                d.child(
                    btn("cancel-parts", "取消").on_click(move |_, _, _| {
                        c.store(true, std::sync::atomic::Ordering::Relaxed)
                    }),
                )
            })
            .when(!self.offline.busy, |d| {
                d.child(tool("notice-close", I::X, "关闭提示").on_click(cx.listener(
                    |s, _, _, cx| {
                        s.offline.notice.clear();
                        cx.notify()
                    },
                )))
            })
    }
    pub(super) fn trace_body(&self, p: Palette, width: f32, playback:AnyElement,cx: &Context<Self>) -> Div {
        let o = &self.offline;
        let Some(v) = o.view.as_ref() else {
            return div().child("请选择离线日志");
        };
        let csv = v.data.serial_csv || v.data.text_encoding.is_some();
        let mut notes = v.volumes.as_ref().map_or_else(Vec::new, Volumes::warnings);
        if !v.data.csv_warning.is_empty() {
            notes.push(v.data.csv_warning.clone())
        }
        let warning = notes.join(" · ");
        let mut ids = vec![if csv { "全部方向" } else { "全部 ID" }.to_string()];
        let is_xlog = v.data.capture.is_some();
        ids.extend(v.data.ids.iter().map(|b| {
            if csv {
                if *b >= 2 {
                    trp::text::direction(*b).to_string()
                } else if *b == 1 {
                    "↑ TX".to_string()
                } else {
                    "↓ RX".to_string()
                }
            } else if is_xlog {
                if *b == xlog::EXTENSION_FILTER_ID {
                    "TypeX0".to_owned()
                } else {
                    format!("ID {b}")
                }
            } else {
                format!("ID  {b:02X}")
            }
        }));
        let id = v.id;
        // A live tab can outlast multiple offline documents. Bind both the
        // document and its projection without retaining the old file.
        let source=Arc::downgrade(&v.data);
        let projection=Arc::downgrade(&v.shown);
        let current=move |s:&Console|s.offline.visible && !s.offline.busy &&
            s.offline.view.as_ref().is_some_and(|view|
                source.ptr_eq(&Arc::downgrade(&view.data)) &&
                projection.ptr_eq(&Arc::downgrade(&view.shown)));
        let level_current=current.clone();
        let id_current=current.clone();
        let level = v.level;
        let dirty = v.keyword != o.query.read(cx).value().as_ref();
        let tier = self.fit_level(3, width, [850., 1100., 1350.], cx);
        let toolbar = self
            .fit_band(3, tier, band(p, 44.), cx)
            .when(tier < 2, |d| d.gap_1().px_1())
            .when(self.collapsed && !self.zen, |d| {
                d.child(tool("expand-ports", I::ChevronRight, "展开串口设置 · Ctrl+B")
                    .on_click(cx.listener(|s, _, w, cx| s.toggle_rail(w, cx))))
            })
            .child(div().flex_shrink_0().text_color(p.sub).child(
                v.data.text_encoding.filter(|_| tier > 0)
                    .map_or_else(|| "回放".to_owned(), |enc| format!("回放 · {enc}"))
            ))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD)
                .when(width >= 1000., |d| d.child(v.name.clone())))
            .child(
                div()
                    .w(px([116., 155., 198., 235.][tier]))
                    .child(widgets::input(&o.query).small().disabled(o.busy)),
            )
            .child(
                btn("trp-filter", if dirty { "应用筛选" } else { "筛选" })
                    .disabled(o.busy)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let file = s.offline.view.as_ref().map_or(0, |v| v.file);
                        s.filter_trace(
                            id,
                            level,
                            file,
                            s.offline.query.read(cx).value().to_string(),
                            cx,
                        )
                    })),
            )
            .when(is_xlog, |d| d.child(self.observe_button(true,v.candidate(),cx)))
            .when(is_xlog, |d| {
                d.child(choices(
                    self.log(),
                    btn("xlog-level", v.levels[level].clone()).disabled(o.busy),
                    v.levels.clone(),
                    level,
                    cx,
                    move |s, i, _, cx| {
                        if !level_current(s){return}
                        if let Some(v) = &s.offline.view {
                            s.filter_trace(v.id, i, v.file, v.keyword.clone(), cx)
                        }
                    },
                ))
            })
            .when(is_xlog && v.files.len() > 1, |d| {
                let file_idx = v.file;
                let file_label = if file_idx == 0 {
                    "文件".to_owned()
                } else {
                    std::path::Path::new(&v.files[file_idx])
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| v.files[file_idx].clone())
                };
                let file_current = {
                    let source = Arc::as_ptr(&v.data) as usize;
                    move |s: &Console| {
                        s.offline.visible
                            && !s.offline.busy
                            && s.offline
                                .view
                                .as_ref()
                                .is_some_and(|v| Arc::as_ptr(&v.data) as usize == source)
                    }
                };
                d.child(choices(
                    self.log(),
                    mark(
                        btn("xlog-file", file_label)
                            .disabled(o.busy)
                            .tooltip("按 li.json 源文件模块过滤"),
                        file_idx != 0,
                        p,
                    ),
                    v.files.clone(),
                    file_idx,
                    cx,
                    move |s, i, _, cx| {
                        if !file_current(s) {
                            return;
                        }
                        if let Some(v) = &s.offline.view {
                            s.filter_trace(v.id, v.level, i, v.keyword.clone(), cx);
                        }
                    },
                ))
            })
            .child(choices(
                self.log(),
                btn("trp-id", ids[id].clone()).disabled(o.busy),
                ids,
                id,
                cx,
                move |s, i, _, cx| {
                        if !id_current(s){return}
                    if let Some(v) = &s.offline.view {
                        s.filter_trace(i, v.level, v.file, v.keyword.clone(), cx)
                    }
                },
            ))
            .when(is_xlog, |d| {
                d.child(
                    mark(
                        btn("xlog-compare", "对比 XLOG…")
                            .disabled(o.busy)
                            .tooltip("选择另一个 .xlog 文件，对比新增故障 ID、缺失里程碑与模块异常增量"),
                        v.compare.is_some(),
                        p,
                    )
                    .on_click(cx.listener(|s, _, w, cx| s.pick_compare_xlog(w, cx))),
                )
            })
            .child(
                btn("trp-reset", "重置")
                    .disabled(o.busy)
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.offline.query.update(cx, |q, cx| q.set_value("", w, cx));
                        s.filter_trace(0, 0, 0, String::new(), cx)
                    })),
            )
            .child(sep(p))
            .child(tool("trace-close", I::X, "关闭文件并返回实时日志 · Ctrl+W")
                .disabled(o.busy)
                .on_click(cx.listener(|s, _, w, cx| s.close_offline(w, cx))))
            .child(self.open_trace_button(cx))
            .when(v.data.serial_csv, |d| {
                d.child(
                    mark(
                        tool("csv-save", I::Download, "导出日志 · 选择范围和格式"),
                        v.export.is_some(),
                        p,
                    )
                    .disabled(o.busy)
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_export(cx))),
                )
            })
            .when(!v.data.serial_csv, |d| {
                d.child(choice_menu(
                    self.log(),
                    tool(
                        "trp-save",
                        I::Download,
                        if is_xlog {
                            "导出列表或保存完整 XLOG"
                        } else {
                            "导出列表 · TXT、CSV、BIN"
                        },
                    )
                    .disabled(o.busy || v.shown.is_empty()),
                    if is_xlog {
                        vec![
                            "TXT · 当前列表".into(),
                            "CSV · 当前列表".into(),
                            "BIN · 全部原始 RX".into(),
                            "XLOG · 分享完整日志".into(),
                            "XLOG · 紧凑完整日志".into(),
                        ]
                    } else {
                        vec![
                            "TXT · 日志文本".into(),
                            "CSV · 含 HEX".into(),
                            "BIN · 原始载荷".into(),
                        ]
                    },
                    usize::MAX,
                    cx,
                    move |s, i, _, cx| {
                        if !current(s){return}
                        if i < 3 {
                            s.export_trace(i, cx)
                        } else if let Some(v) = &s.offline.view
                            && let Some(c) = &v.data.capture
                        {
                            s.save_xlog(
                                c.clone(),
                                v.source.with_extension(if i == 3 {
                                    "share.xlog"
                                } else {
                                    "compact.xlog"
                                }),
                                i == 4,
                                cx,
                            )
                        }
                    },
                ))
            });
        let grid = v.grid();
        let measured = *v.measured.get_or_init(|| {
            let mut digits = [2,12,5,if csv {5} else {2},7];
            let n = v.data.rows.len();
            for k in 0..n.min(256) {
                let i = k * (n-1) / n.min(256).saturating_sub(1).max(1);
                for (len, val) in digits.iter_mut().zip(selection::metadata(&v.data,i)) {
                    *len = (*len).max(val.chars().count());
                }
            }
            digits
        });
        let widths = grid.widths(self.widths(grid).measured(measured,v.advance), width - 200., [true;5]);
        let order = self.widths(grid).order();
        let head = self.column_menu(
            self.headings(
                band(p, 30.)
                    .px(px(16.))
                    .gap_0()
                    .bg(p.chrome)
                    .text_color(p.sub),
                grid,
                widths,
                p,
                cx,
            )
            .child("日志内容"),
            grid,
            cx,
        );
        let mut body = div()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .track_focus(&o.focus)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| {
                    if let Some(v) = &mut s.offline.view {
                        v.selection.stop()
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, _| {
                    if let Some(v) = &mut s.offline.view {
                        v.selection.stop()
                    }
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                if let Some(v) = &mut s.offline.view {
                    if e.pressed_button != Some(MouseButton::Left) {
                        v.selection.stop();
                    } else if !v
                        .scroll
                        .0
                        .borrow()
                        .base_handle
                        .bounds()
                        .contains(&e.position)
                    {
                        s.trace_drag(None, e.position.y, w, cx);
                    }
                }
            }))
            .child(toolbar)
            .when_some(v.compare.as_ref(), |d, (other_path, cmp)| {
                use crate::desktop::xlog::compare::IdDiffKind;
                let open_other = other_path.clone();
                let cmp_filter = v.compare_filter;
                let first_err_str = cmp
                    .target
                    .first_error_offset_ms
                    .map(|ms| format!(" · 首次异常 +{ms} ms"))
                    .unwrap_or_default();
                let filtered_rows: Vec<_> = cmp
                    .rows
                    .iter()
                    .filter(|item| match cmp_filter {
                        1 => item.kind == IdDiffKind::OnlyTarget,
                        2 => item.kind == IdDiffKind::OnlyBase,
                        3 => item.kind == IdDiffKind::CountChanged,
                        _ => true,
                    })
                    .collect();
                let mut diff_rows = div()
                    .id("xlog-compare-list")
                    .max_h(px(164.))
                    .overflow_y_scroll()
                    .track_scroll(&v.compare_scroll)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .pr(px(scrollbar::SIZE));
                if cmp.rows.is_empty() {
                    diff_rows = diff_rows.child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.good)
                            .child("两份 XLOG 的 Trice ID 集合与出现次数完全一致。"),
                    );
                } else if filtered_rows.is_empty() {
                    diff_rows = diff_rows.child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.sub)
                            .child("当前筛选分类下没有差异项。"),
                    );
                } else {
                    for (ri, item) in filtered_rows.iter().take(60).enumerate() {
                        let (badge, badge_color) = match item.kind {
                            IdDiffKind::OnlyTarget => ("仅对比新增", p.bad),
                            IdDiffKind::OnlyBase => ("对比缺失", p.tx),
                            IdDiffKind::CountChanged => ("频次变化", p.blue),
                        };
                        let id_label = if item.is_extension {
                            "X0".to_owned()
                        } else {
                            format!("#{}", item.id)
                        };
                        let id_in_base = if item.is_extension {
                            None
                        } else {
                            v.data
                                .ids
                                .iter()
                                .position(|&x| x == item.id)
                                .map(|idx| idx + 1)
                        };
                        let jfile = item.file.clone();
                        let jline = item.line;
                        diff_rows = diff_rows.child(
                            row()
                                .gap_2()
                                .text_size(px(12.))
                                .child(
                                    div()
                                        .w(px(72.))
                                        .flex_shrink_0()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(badge_color)
                                        .child(badge),
                                )
                                .child(
                                    btn(("cmp-id", ri), id_label)
                                        .ghost()
                                        .disabled(id_in_base.is_none())
                                        .tooltip("在当前基准 XLOG 中筛选此 ID")
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            if let Some(id_pos) = id_in_base
                                                && let Some(v) = &s.offline.view
                                            {
                                                s.filter_trace(
                                                    id_pos,
                                                    v.level,
                                                    v.file,
                                                    v.keyword.clone(),
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                                .child(
                                    mono(format!(
                                        "{} → {} ({:+})",
                                        item.base_count,
                                        item.target_count,
                                        item.delta()
                                    ))
                                    .w(px(120.))
                                    .flex_shrink_0()
                                    .text_color(p.sub),
                                )
                                .when(!jfile.is_empty(), |r| {
                                    let short = std::path::Path::new(&jfile)
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| jfile.clone());
                                    r.child(
                                        btn(
                                            ("cmp-src", ri),
                                            format!("{short}:{} ↗", jline.max(1)),
                                        )
                                        .ghost()
                                        .tooltip("跳转到源码对应行")
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            s.jump_to_trice_source(&jfile, jline, cx);
                                        })),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(p.ink)
                                        .child(item.sample.clone()),
                                ),
                        );
                    }
                    if filtered_rows.len() > 60 {
                        diff_rows = diff_rows.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.sub)
                                .child(format!(
                                    "… 其余 {} 项差异已省略（点击「复制报告」包含前 100 项）",
                                    filtered_rows.len() - 60
                                )),
                        );
                    }
                }
                let filter_bar = {
                    let pills = [
                        (0u8, format!("全部 {}", cmp.rows.len())),
                        (1u8, format!("新增 {}", cmp.only_target_ids)),
                        (2u8, format!("缺失 {}", cmp.only_base_ids)),
                        (3u8, format!("变化 {}", cmp.changed_ids)),
                    ];
                    let mut r = row().gap_1().flex_wrap();
                    for (code, label) in pills {
                        r = r.child(
                            mark(btn(("cmp-flt", code as usize), label).ghost(), cmp_filter == code, p)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(v) = &mut s.offline.view {
                                        v.compare_filter = code;
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    r
                };
                let mod_chips = (!cmp.file_errors.is_empty()).then(|| {
                    let mut r = row()
                        .gap_1()
                        .flex_wrap()
                        .child(div().text_size(px(12.)).text_color(p.tx).child("模块异常："));
                    for (mi, f) in cmp.file_errors.iter().take(6).enumerate() {
                        let matched_file = v
                            .files
                            .iter()
                            .enumerate()
                            .skip(1)
                            .find(|(_, path)| {
                                path.eq_ignore_ascii_case(&f.file)
                                    || std::path::Path::new(path)
                                        .file_name()
                                        .is_some_and(|n| {
                                            n.to_string_lossy().eq_ignore_ascii_case(&f.file)
                                        })
                            })
                            .map(|(idx, _)| idx);
                        let label = format!("{}: {}→{}", f.file, f.base_errors, f.target_errors);
                        let active = matched_file.is_some_and(|idx| v.file == idx);
                        r = r.child(
                            mark(
                                btn(("cmp-mod", mi), label)
                                    .ghost()
                                    .disabled(matched_file.is_none() || o.busy)
                                    .tooltip(if matched_file.is_some() {
                                        "按此源文件模块筛选当前基准 XLOG"
                                    } else {
                                        "此模块仅出现在对比 XLOG 中"
                                    }),
                                active,
                                p,
                            )
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(file_idx) = matched_file
                                    && let Some(v) = &s.offline.view
                                {
                                    let next = if v.file == file_idx { 0 } else { file_idx };
                                    s.filter_trace(v.id, v.level, next, v.keyword.clone(), cx);
                                }
                            })),
                        );
                    }
                    r
                });
                d.child(
                    div()
                        .px_4()
                        .py_2()
                        .bg(p.chrome)
                        .border_b_1()
                        .border_color(p.edge)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            row()
                                .gap_2()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.ink)
                                        .child(format!(
                                            "双 XLOG 对比 · {} vs {}",
                                            cmp.base.name, cmp.target.name
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(p.sub)
                                        .child(format!(
                                            "异常 {}→{}{}",
                                            cmp.base.error_count,
                                            cmp.target.error_count,
                                            first_err_str
                                        )),
                                )
                                .child(filter_bar)
                                .child(spacer())
                                .child(
                                    btn("cmp-copy", "复制报告")
                                        .outline()
                                        .tooltip("复制 Markdown 格式双 XLOG 对比摘要（含模块异常与前 100 项差异）")
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            if let Some(md) = s
                                                .offline
                                                .view
                                                .as_ref()
                                                .and_then(|v| v.compare.as_ref())
                                                .map(|(_, c)| c.format_markdown())
                                            {
                                                cx.write_to_clipboard(ClipboardItem::new_string(md));
                                                s.offline.report(
                                                    "已复制双 XLOG 对比报告（Markdown）".into(),
                                                    true,
                                                );
                                                cx.notify();
                                            }
                                        })),
                                )
                                .child(
                                    btn("cmp-open-other", "打开对比文件")
                                        .outline()
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            s.enqueue_traces(vec![open_other.clone()], w, cx);
                                        })),
                                )
                                .child(
                                    tool("cmp-close", I::X, "关闭对比面板").on_click(cx.listener(
                                        |s, _, _, cx| {
                                            if let Some(v) = &mut s.offline.view {
                                                v.compare = None;
                                            }
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                        .when_some(mod_chips, |box_d, chips| box_d.child(chips))
                        .child(
                            div()
                                .relative()
                                .child(diff_rows)
                                .child(scrollbar::scrollbar(
                                    "xlog-compare-bar",
                                    &v.compare_scroll,
                                    p.dark,
                                )),
                        ),
                )
            })
            .when_some(v.volumes.as_ref(), |d, parts| {
                d.child(self.volume_bar(parts, dirty, p, cx))
            })
            .when(v.data.serial_csv && v.volumes.is_none(), |d| {
                d.child(band(p, 26.).text_color(p.sub).child(
                    "串口 CSV · 搜索文本或 hex:00 55 AA FF · 长报文仅预览，CSV / BIN 保留全部字节",
                ))
            })
            .when_some(
                v.data.capture.as_ref().filter(|c| !c.note.is_empty()),
                |d, c| d.child(band(p, 30.).text_color(p.sub).child(c.note.clone())),
            )
            .when_some(v.export.as_ref(), |d, opt| {
                d.child(self.csv_export_panel(v, opt, p, dirty, cx))
            })
            .when(
                !warning.is_empty() && !v.export.as_ref().is_some_and(export::Options::warned),
                |d| {
                    d.child(
                        div()
                            .px_3()
                            .py_1()
                            .bg(p.bad.opacity(0.08))
                            .text_color(p.bad)
                            .whitespace_normal()
                            .child(warning),
                    )
                },
            )
            .when(!v.shown.is_empty(), |d|d.child(playback))
            .child(head);
        let Some(&index) = v.shown.get(v.selected) else {
            return body.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(p.sub)
                    .child(if v.volumes.is_some() {
                        "本卷无匹配记录，可跨卷查找或重置筛选"
                    } else {
                        "无匹配记录，点击重置查看全部"
                    }),
            );
        };
        let data = v.data.clone();
        let shown = v.shown.clone();
        let selected = v.selected;
        let span = v.selection.span();
        let selection_bg = cx.theme().selection;
        let left = 16. + widths.iter().sum::<f32>();
        let visible = (width - left - 16. - scroll::GUTTER).max(1.);
        let content = (v.columns as f32 * v.advance + 4.).max(visible);
        let limit = content - visible;
        let shift = v.pan.get().min(limit);
        v.pan.set(shift);
        let query = v.keyword.clone();
        let owner = cx.weak_entity();
        let count = shown.len();
        let draw: selection::DrawLine = Rc::new(move |j, span| {
                    let i = shown[j];
                    let owner = owner.clone();
                    let trace=data.clone();
                    let mut line = tips::target(row(),tips::id(("offline",i,j)),move |_|{
                        let r=&trace.rows[i];
                        Some(format!("{} · {} B\n{}",r.time,r.payload.len(),r.message.chars().take(512).collect::<String>()))
                    }).id(("trace", j)).group("log-record")
                        .h(px(log_height()))
                        .px(px(16.))
                        .gap_0()
                        .w_full()
                        .cursor_text()
                        .when(j == selected, |d| d.bg(p.log_selection()))
                        .when(j != selected, |d| d.hover(move |d| d.bg(p.hover)));
                    let colors = [
                        if j == selected { p.accent } else { p.sub },
                        p.rx,
                        data.rows[i]
                            .event
                            .as_ref()
                            .map_or(p.blue, |e| trice::level_color(&e.level, p)),
                        if csv && data.rows[i].id == 1 {
                            p.tx
                        } else {
                            p.rx
                        },
                        p.sub,
                        p.ink,
                    ];
                    let mut layouts = Vec::with_capacity(6);
                    let mut values = selection::cells(&data, i);
                    for (slot, col) in order.into_iter().chain([5]).enumerate() {
                        let value = std::mem::take(&mut values[col]);
                        if col < 5 && widths[col] == 0. {
                            continue;
                        }
                        let mut marks = Vec::new();
                        if col == 5 {
                            if !query.is_empty() {
                                marks.extend(value.match_indices(&query).map(|(start, s)| {
                                    (
                                        start..start + s.len(),
                                        HighlightStyle {
                                            background_color: Some(p.search_match),
                                            color: Some(if csv { p.ink } else { p.search_ink }),
                                            ..Default::default()
                                        },
                                    )
                                }));
                            }
                            let runs = data.colors.get(&i).cloned().unwrap_or_default();
                            syntax::paint(&value, p, &[], runs, true, &mut marks);
                        }
                        if let Some(range) =
                            span.and_then(|bounds| selection::selected(bounds, j, slot, &value))
                            && !range.is_empty()
                        {
                            syntax::select(&mut marks, range, HighlightStyle {
                                background_color: Some(selection_bg),
                                color: Some(p.ink),
                                ..Default::default()
                            });
                        }
                        let text = StyledText::new(value).with_highlights(marks);
                        layouts.push((col, text.layout().clone()));
                        let cell = div().text_color(colors[col]);
                        line = if col == 5 {
                            line.child(cell.flex_1().min_w_0().overflow_hidden().child(
                                div().relative().left(px(-shift)).w(px(content)).child(text),
                            ))
                        } else if csv && col == 3 && data.rows[i].id < 2 {
                            line.child(cell.w(px(widths[col])).flex_shrink_0().overflow_hidden()
                                .child(p.direction(data.rows[i].id == 1, text, j == selected, log_height())))
                        } else if col == 2 && data.rows[i].event.is_some() && !csv {
                            line.child(cell.flex().w(px(widths[col])).flex_shrink_0().overflow_hidden()
                                .child(p.level_badge(colors[col], text, j == selected)))
                        } else {
                            line.child(
                                cell.text_size(px(log_size().min(15.)))
                                    .w(px(widths[col]))
                                    .pr(px(6.))
                                    .flex_shrink_0()
                                    .overflow_hidden()
                                    .child(text),
                            )
                        };
                    }
                    let hit = Rc::new(move |point: Point<Pixels>| {
                        // The first visible column may be an inset direction/level badge.
                        // Use the unpanned message origin as the fixed column boundary.
                        let Some((_, message)) = layouts.last() else { return Pos(j, 5, 0) };
                        let mut boundary = message.bounds().left() + px(shift - widths.iter().sum::<f32>());
                        let (col, layout) = layouts
                            .iter()
                            .find(|(col, _)| {
                                if *col == 5 {
                                    return true;
                                }
                                boundary += px(widths[*col]);
                                point.x < boundary
                            })
                            .expect("message column always visible");
                        let col = order.iter().position(|v| v == col).unwrap_or(5);
                        // Use the nearest caret, including the right half of the
                        // last glyph. Shaped positions preserve UTF-8 byte boundaries.
                        let byte = layout.line_layout_for_index(0).map_or(0, |line| {
                            let origin = layout.position_for_index(0).unwrap_or(layout.bounds().origin);
                            line.closest_index_for_position(
                                gpui_kit::gpui::point(point.x - origin.x, px(0.)), px(log_height()),
                            ).unwrap_or_else(|i| i)
                        });
                        Pos(j, col, byte)
                    });
                    let down = hit.clone();
                    let up = hit.clone();
                    let context = owner.clone();
                    let finish = owner.clone();
                    let begin = owner.clone();
                    line.on_mouse_down(MouseButton::Left, move |e, w, cx| {
                        if menus::active(w, cx) {
                            return;
                        }
                        let _ = begin.update(cx, |s, cx| {
                            if !s.offline.busy
                                && let Some(v) = &mut s.offline.view
                                && v.shown.get(j) == Some(&i)
                                && v.selection.accepts_press(j, e.click_count)
                            {
                                v.follow_head(cx); v.player.pause_at(j);
                                v.selected = j;
                                if let Some(q)=&mut v.scope { q.highlight(i..i+1); }
                                v.selection.start(down(e.position), e.modifiers.shift);
                                if !e.modifiers.shift {
                                    v.selection.line = Some(cx.new(|_| selection::DragLine {
                                        row: j,
                                        ..Default::default()
                                    }));
                                }
                                s.offline.focus.focus(w, cx);
                                s.refresh_replay(true, cx);
                                cx.notify()
                            }
                        });
                    })
                    .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                        let _ = context.update(cx, |s, cx| {
                            if let Some(v) = &mut s.offline.view
                                && v.shown.get(j) == Some(&i)
                            {
                                v.player.last = None;
                                if !v.selection.span().is_some_and(|(a, b)| (a.0..=b.0).contains(&j)) {
                                    v.selection = Selection::default();
                                    v.follow_head(cx); v.player.pause_at(j);
                                    v.selected = j;
                                    if let Some(q) = &mut v.scope { q.highlight(i..i + 1); }
                                }
                                s.offline.focus.focus(w, cx);
                                s.refresh_replay(true, cx);
                                cx.notify();
                            }
                        });
                    })
                    .on_mouse_up(MouseButton::Left, move |e, _, cx| {
                        let _ = finish.update(cx, |s, cx| {
                            if let Some(v) = &mut s.offline.view
                                && v.shown.get(j) == Some(&i)
                                && v.selection.finish(up(e.position))
                            {
                                v.follow_head(cx); v.player.pause_at(j);
                                v.selected = j;
                                s.refresh_replay(true, cx);
                                cx.notify();
                            }
                        });
                    })
                    .on_mouse_move(move |e, w, cx| {
                        if e.pressed_button == Some(MouseButton::Left) {
                            let _ = owner.update(cx, |s, cx| {
                                if s.offline
                                    .view
                                    .as_ref()
                                    .is_some_and(|v| v.shown.get(j) == Some(&i))
                                {
                                    s.trace_drag(Some(hit(e.position)), e.position.y, w, cx);
                                }
                            });
                        }
                    })
        });
        let active = v.selection.line.clone();
        if let Some(line) = &active {
            let state = line.read(cx);
            state.span.set(span);
            state.draw.replace(Some(draw.clone()));
        }
        let list = uniform_list("trace-list", count, move |range, _, _| {
            range.map(|j| {
                if j == selected && let Some(line) = &active {
                    return line.clone().cached(band_style(log_height())).into_any_element();
                }
                draw(j, span).into_any_element()
            }).collect()
        })
        .size_full()
        .track_scroll(&v.scroll);
        let r = &v.data.rows[index];
        let raw = if v.player.detail {v.data.payload(index)} else {Default::default()};
        let delta = trp::timeline::delta_ms(r,&v.data.rows[v.reference],true);
        let ctx_owner = cx.weak_entity();
        body = body
            .child(
                div()
                    .id("trace-list-area")
                    .flex_1()
                    .min_h_0()
                    .track_focus(&self.offline.focus)
                    .focus_visible(|d| d.border_1().border_color(p.blue))
                    .font(log_font())
                    .text_size(px(log_size()))
                    .line_height(px(log_height()))
                    .flex()
                    .reason_context(move |mut menu, _, cx| {
                        let Some(app) = ctx_owner.upgrade() else {
                            return menu;
                        };
                        let state = app.read(cx);
                        if !state.offline.visible {
                            return menu;
                        }
                        let Some(v) = &state.offline.view else {
                            return menu;
                        };
                        let empty = v.shown.is_empty();
                        let busy = state.offline.busy;
                        menu = v.curve_menu(menu, ctx_owner.clone(), busy,cx);
                        let jump_target = v
                            .shown
                            .get(v.selected)
                            .and_then(|&row_idx| v.data.rows.get(row_idx))
                            .and_then(|r| r.event.as_ref())
                            .filter(|e| !e.file.is_empty())
                            .map(|e| (e.file.clone(), e.line));
                        if let Some((jfile, jline)) = jump_target {
                            let owner = ctx_owner.clone();
                            let short = std::path::Path::new(&jfile)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| jfile.clone());
                            menu = menu
                                .item(
                                    PopupMenuItem::new(format!(
                                        "跳转到源码（{short}:{}）",
                                        jline.max(1)
                                    ))
                                    .on_click(move |_, _, cx| {
                                        let _ = owner.update(cx, |s, cx| {
                                            if !s.offline.visible {
                                                return;
                                            }
                                            s.jump_to_trice_source(&jfile, jline, cx);
                                        });
                                    }),
                                )
                                .separator();
                        }
                        for (idx, (label, sc, disabled)) in [
                            ("复制文本", Some("Ctrl+C"), v.copy_bounds().is_none()),
                            ("复制完整行（含元信息）", Some("Ctrl+Shift+C"), v.copy_bounds().is_none()),
                            ("全选", Some("Ctrl+A"), empty),
                            ("查找…", Some("Ctrl+F"), busy),
                            ("导出 TXT…", None, empty || busy),
                            ("导出 CSV…", None, empty || busy),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            if idx == 4 {
                                menu = menu.separator();
                            }
                            let owner = ctx_owner.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label)
                                    .shortcut(sc.map(str::to_owned))
                                    .disabled(disabled)
                                    .on_click(move |_, w, cx| {
                                        let _ = owner.update(cx, |s, cx| {
                                            if !s.offline.visible {
                                                return;
                                            }
                                            match idx {
                                                0 => s.copy_trace(false, cx),
                                                1 => s.copy_trace(true, cx),
                                                2 => {
                                                    if let Some(v) = &mut s.offline.view {
                                                        v.select_all_rows();
                                                        s.offline.focus.focus(w, cx);
                                                    }
                                                }
                                                3 => s.offline.query.update(cx, |q, cx| q.focus(w, cx)),
                                                4 => s.export_trace(0, cx),
                                                5 => s.export_trace(1, cx),
                                                _ => {}
                                            }
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        menu
                    })
                    .child(div().flex_1().min_w_0().h_full().child(list))
                    .child(scroll::vertical(&v.scroll, p))
                    .when(limit > 0., |d| {
                        let pan = v.pan.clone();
                        d.on_scroll(cx.listener(move |_, e: &ScrollEvent, _, cx| {
                            let delta = e.delta.pixel_delta(px(log_height()));
                            let dx = if e.modifiers.shift && delta.x == px(0.) {
                                delta.y
                            } else {
                                delta.x
                            };
                            if dx != px(0.) {
                                pan.set((pan.get() - f32::from(dx)).min(limit));
                                cx.stop_propagation();
                                cx.notify()
                            }
                        }))
                    }),
            )
            .when(limit > 0., |d| d.child(v.pan.bar(left, visible, limit, p)))
            .when_some(v.scope.as_ref(),|d,q|d.child(self.scope_panel(q,true,p,cx)))
            .child(
                band(p, 36.)
                    .bg(p.chrome)
                    .border_t_1()
                    .child(format!("第 {} 行", v.data.row_number(index)))
                    .child(
                        div()
                            .font(log_font())
                            .text_size(px(log_size()))
                            .child(r.time.clone()),
                    )
                    .child(sep(p))
                    .child(if r.time.is_empty() || v.data.rows[v.reference].time.is_empty() {
                        "无源时间戳".to_string()
                    } else {
                        format!("距第 {} 行  {delta} ms", v.data.row_number(v.reference))
                    })
                    .child(btn("ref", "设为基准").on_click(cx.listener(|s, _, _, cx| {
                        if let Some(v) = &mut s.offline.view {
                            v.reference = v.shown[v.selected];
                            cx.notify()
                        }
                    })))
                    .when_some(
                        r.event
                            .as_ref()
                            .filter(|e| !e.file.is_empty())
                            .map(|e| (e.file.clone(), e.line)),
                        |d, (jfile, jline)| {
                            let short = std::path::Path::new(&jfile)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| jfile.clone());
                            d.child(
                                btn("offline-src-jump", format!("{short}:{} ↗", jline.max(1)))
                                    .icon(icon(I::SquareTerminal))
                                    .outline()
                                    .tooltip("点击在外部编辑器中跳转到源码对应行")
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.jump_to_trice_source(&jfile, jline, cx);
                                    })),
                            )
                        },
                    )
                    .child(spacer())
                    .child(format!(
                        "{} / {} 条    ·    共 {} B",
                        v.shown.len(),
                        v.data.rows.len(),
                        v.data.raw.byte_len()
                    )),
            )
            .when(v.player.detail,|d|d.child(
                div()
                    .id("trace-detail")
                    .w_full().min_w_0().overflow_x_hidden()
                    .h(px(86.))
                    .overflow_y_scroll()
                    .px_4()
                    .py_2()
                    .font(log_font())
                    .text_size(px(log_size()))
                    .line_height(px(log_height()))
                    .child({
                        let mut detail = Vec::new();
                        let runs = v.data.colors.get(&index).cloned().unwrap_or_default();
                        syntax::paint(&r.message, p, &[], runs, true, &mut detail);
                        div().child(StyledText::new(r.message.clone()).with_highlights(detail))
                    })
                    .when_some(r.event.as_ref(), |d, e| {
                    let detail = e.detail();
                    d.when(!detail.is_empty(), |d| d.child(div().text_color(p.sub).child(detail)))
                })
                    .when(is_xlog && raw.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(p.sub)
                                .child("此事件未关联单独字节 · 可导出完整 RX"),
                        )
                    })
                    .when(!is_xlog || !raw.is_empty(), |d| {
                        d.child(div().text_color(p.rx).child(format!(
                            "HEX  ·  {} B    {}",
                            raw.len(),
                            hexstr(&raw[..raw.len().min(512)])
                        )))
                    })
                    .when(raw.len() > 512, |d| {
                        d.child("仅预览前 512 B，导出包含完整载荷")
                    }),
            ));
        body
    }
}

#[cfg(test)]
mod queue_tests {
    use super::TraceQueue;
    use std::path::PathBuf;

    #[test]
    fn serial_queue_preserves_order_and_failure_summary() {
        let mut q = TraceQueue::default();
        q.push(PathBuf::from("A.trp"));
        q.push(PathBuf::from("B.xlog"));
        q.push(PathBuf::from("C.csv"));

        assert_eq!(q.next(), Some(PathBuf::from("A.trp")));
        assert_eq!(q.remaining(), 2);
        assert_eq!(q.finish_one("A.trp", None), None);

        assert_eq!(q.next(), Some(PathBuf::from("B.xlog")));
        assert_eq!(q.finish_one("B.xlog", Some("文件损坏".into())), None);

        assert_eq!(q.next(), Some(PathBuf::from("C.csv")));
        assert!(q.is_empty());
        assert_eq!(
            q.finish_one("C.csv", None).as_deref(),
            Some("打开失败 · B.xlog · 文件损坏")
        );
    }

    #[test]
    fn serial_queue_aggregates_multiple_failures_and_keeps_single_format() {
        let mut q = TraceQueue::default();
        q.push(PathBuf::from("only.trp"));
        assert_eq!(q.next(), Some(PathBuf::from("only.trp")));
        assert_eq!(
            q.finish_one("only.trp", Some("权限不足".into())).as_deref(),
            Some("打开失败 · 权限不足")
        );

        q.push(PathBuf::from("one.trp"));
        q.push(PathBuf::from("two.xlog"));
        let _ = q.next();
        assert_eq!(q.finish_one("one.trp", Some("不存在".into())), None);
        let _ = q.next();
        assert_eq!(
            q.finish_one("two.xlog", Some("格式错误".into())).as_deref(),
            Some("2 个日志打开失败 · one.trp: 不存在；two.xlog: 格式错误")
        );
    }
}
