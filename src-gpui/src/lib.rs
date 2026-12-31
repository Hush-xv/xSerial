mod desktop;
mod log_numbers;
pub use desktop::{run, trice_cli};
mod live;
mod probe;
mod selection;
mod trial;
mod wrap;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    base::{AutoScroll, VirtualListScrollHandle, v_virtual_list},
    component::{
        ActiveTheme, Theme, ThemeMode,
        button::{Button, ButtonVariants},
        input::{Input, InputState, TextDecoration, Textarea, TextareaState},
    },
    *,
};
use serial_core::{Document, corpus, hex_row, line};
use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Empty,
    A,
    B,
    C,
    Flow,
    Hex,
}

struct Bench {
    start: Instant,
    warm: f64,
    seconds: f64,
    previous: Option<Instant>,
    paint: Rc<std::cell::Cell<Option<Instant>>>,
    frames: Vec<f64>,
    active: usize,
    moved: usize,
    last_top: Option<usize>,
    updates: Vec<f64>,
    append: bool,
    burst: bool,
    applied: Vec<f64>,
    published: usize,
    hold: Option<probe::Hold>,
}
fn quantile(samples: &mut [f64], p: f64) -> f64 {
    if samples.is_empty() {
        return f64::NAN;
    }
    samples.sort_by(f64::total_cmp);
    samples[(samples.len() as f64 * p).ceil() as usize - 1]
}

struct Lab {
    // The desktop supplies time/direction metadata separately from raw bytes.
    simulation: Option<desktop::Simulation>,
    wrap: wrap::Wrap,
    advance: f32,
    width_override: Option<f32>,
    trace_drag: bool,
    live: Option<live::Live>,
    base: u64,
    marks: bool,
    mode: Mode,
    doc: Arc<Document>,
    query: Entity<InputState>,
    editor: Option<Entity<TextareaState>>,
    uniform: UniformListScrollHandle,
    variable: VirtualListScrollHandle,
    offsets: Vec<u64>,
    flow: ListState,
    flow_doc: std::sync::Weak<Document>,
    flow_glide: Rc<std::cell::RefCell<desktop::scroll::FlowSmoothScroll>>,
    tail_pace: Rc<std::cell::RefCell<desktop::scroll::TailPace>>,
    heights: Rc<Vec<Size<Pixels>>>,
    selection: selection::Anchor,
    autoscroll: AutoScroll,
    focus: FocusHandle,
    status: String,
    saved_raw: Option<std::path::PathBuf>,
    bench: Option<Bench>,
    query_text: String,
    found: Option<usize>,
    generation: u64,
    cancelled: Arc<AtomicBool>,
}
impl Drop for Lab {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}
impl Lab {
    fn new(mode: Mode, doc: Arc<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("查找文本"));
        let ts = window.text_system();
        let advance = f32::from(
            ts.advance(ts.resolve_font(&font("Consolas")), px(14.), '0')
                .expect("Consolas")
                .width,
        );
        let mut view = Self {
            simulation: None,
            wrap: wrap::Wrap::default(),
            advance,
            width_override: None,
            trace_drag: false,
            live: None,
            base: 0,
            marks: false,
            mode,
            doc,
            query,
            editor: None,
            uniform: desktop::scroll::new_isolated_uniform(),
            variable: VirtualListScrollHandle::new(),
            offsets: Vec::new(),
            flow: ListState::new(0, ListAlignment::Top, px(44.)),
            flow_doc: std::sync::Weak::new(),
            flow_glide: Default::default(),
            tail_pace: Default::default(),
            heights: Rc::new(Vec::new()),
            selection: selection::Anchor::default(),
            autoscroll: AutoScroll::default(),
            focus: cx.focus_handle(),
            status: String::new(),
            saved_raw: None,
            bench: None,
            query_text: String::new(),
            found: None,
            generation: 0,
            cancelled: Arc::default(),
        };
        view.prepare(window, cx);
        view
    }
    fn stop_drag(&mut self) {
        self.autoscroll.stop();
        self.selection.dragging = false;
    }
    fn drag_edge(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let bounds = match self.mode {
            Mode::B | Mode::Hex => self.uniform.0.borrow().base_handle.bounds(),
            Mode::C => self.variable.base_handle().bounds(),
            Mode::Flow => self.flow.viewport_bounds(),
            _ => return,
        };
        let delta = AutoScroll::compute_delta(y, bounds);
        self.autoscroll.set(delta, cx, |delta, this, cx| {
            if !this.selection.dragging {
                return;
            }
            let step = (f32::from(delta).abs() / 20.).ceil() as isize
                * if delta < px(0.) { -1 } else { 1 };
            let end = this.selection.end;
            let top = probe::first_row(this, cx).unwrap_or(0);
            let count = if this.mode == Mode::Hex {
                let stride = this.hex_stride();
                this.selection.end = end
                    .saturating_add_signed(step * stride as isize)
                    .min(this.byte_count());
                this.byte_count().div_ceil(stride)
            } else {
                let count = this.doc.lines();
                let from = this.doc.row_at(end).unwrap_or(count.saturating_sub(1));
                let to = from
                    .saturating_add_signed(step)
                    .min(count.saturating_sub(1));
                // At a viewport limit the pointer already supplied the exact byte position.
                if to == from {
                    this.autoscroll.stop();
                    return;
                }
                let line = this.doc.row(to);
                let mut col = end.saturating_sub(this.doc.start(from)).min(line.len());
                match this.simulation.as_ref().map_or(0, |s| s.codec) {
                    2 => col = desktop::codec::gbk_floor(&line, col),
                    0 => {
                        while col > 0 && col < line.len() && line[col] & 0xc0 == 0x80 {
                            col -= 1;
                        }
                    }
                    _ => {}
                }
                this.selection.end = this.doc.start(to) + col;
                count
            };
            if end == this.selection.end {
                this.autoscroll.stop();
                return;
            }
            this.jump(
                top.saturating_add_signed(step).min(count.saturating_sub(1)),
                cx,
            );
        });
    }
    fn cancel_search(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        self.generation += 1;
        self.status.clear();
    }

    fn switch_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode || self.live.is_some() || self.bench.is_some() {
            return;
        }
        if mode == Mode::A && std::str::from_utf8(&self.doc.slice(0..self.doc.byte_len())).is_err()
        {
            self.status = "二进制数据请使用 HEX 或 B 字节预览".into();
            cx.notify();
            return;
        }
        if let Some(editor) = &self.editor {
            let selected = editor.read(cx).selected_range();
            self.selection.start(selected.start, false);
            self.selection.end = selected.end;
            self.selection.dragging = false;
        }
        let top = self.source(probe::first_row(self, cx).unwrap_or(0));
        let anchor = if self.mode == Mode::Flow {
            self.flow_top()
        } else if self.mode == Mode::B {
            let x = if self.simulation.is_some() {
                self.desktop_pan()
            } else {
                -f32::from(self.uniform.0.borrow().base_handle.offset().x)
            };
            self.doc.start(top)
                + ((x / self.advance).round() as usize)
                    .min(self.doc.row_range(top).len().saturating_sub(1))
        } else if self.mode == Mode::Hex {
            top * self.hex_stride()
        } else {
            self.doc.start(top)
        };
        self.stop_drag();
        self.mode = mode;
        self.prepare(window, cx);
        if let Some(editor) = &self.editor {
            editor.update(cx, |s, cx| s.set_selected_range(self.selection.range(), cx));
        }
        let weak = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                if this.mode == mode && !this.simulation.as_ref().is_some_and(|s| s.live()) {
                    this.seek(anchor, cx)
                }
            });
        });
        cx.notify();
    }
    fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.status.clear();
        self.heights = Rc::new(Vec::new());
        self.offsets.clear();
        self.found = None;
        self.cancel_search();
        // ListState::reset builds one SumTree item per row. Reuse only the same
        // snapshot. Arc::make_mut dissociates this weak reference on append.
        if self.mode == Mode::Flow && !self.flow_doc.ptr_eq(&Arc::downgrade(&self.doc)) {
            self.wrap = wrap::Wrap::default();
            self.flow.reset(self.displayed());
            self.flow_doc = Arc::downgrade(&self.doc);
        }
        if self.mode == Mode::A {
            let text =
                String::from_utf8_lossy(&self.doc.slice(0..self.doc.byte_len())).into_owned();
            self.editor = Some(cx.new(|cx| {
                TextareaState::new(window, cx)
                    .soft_wrap(false)
                    .default_value(text)
            }));
        }
        if self.mode == Mode::C {
            self.heights = Rc::new(
                (0..self.doc.lines())
                    .map(|i| height(&self.doc.row(i)))
                    .collect(),
            );
            self.offsets.push(0);
            for item in self.heights.iter() {
                self.offsets.push(
                    self.offsets.last().copied().unwrap_or(0) + f32::from(item.height) as u64,
                );
            }
        }
        if self.simulation.is_none() {
            window.set_window_title(&format!("xSerial  ·  离线模拟  /  {:?}", self.mode));
        }
    }
    pub(crate) fn cancel_log_glides(&self) {
        self.flow_glide.borrow_mut().cancel();
        self.tail_pace.borrow_mut().uniform_pending = false;
        let base = self.uniform.0.borrow().base_handle.clone();
        if base.gliding() {
            base.glide_to(base.offset());
        }
    }

    pub(crate) fn scroll_to_row(
        &mut self,
        index: usize,
        strategy: ScrollStrategy,
        smooth: bool,
        cx: &mut Context<Self>,
    ) {
        self.cancel_log_glides();
        let total = if self.mode == Mode::Hex {
            self.byte_count().div_ceil(self.hex_stride())
        } else {
            self.displayed()
        };
        if total == 0 {
            return;
        }
        let target = index.min(total - 1);
        if matches!(self.mode, Mode::B | Mode::Hex) {
            let from = probe::first_row(self, cx).unwrap_or(0);
            let did_glide = smooth
                && desktop::scroll::motion_allowed(cx)
                && desktop::scroll::should_glide_distance(from, target)
                && desktop::scroll::glide_uniform_row(&self.uniform, target, total, strategy);
            if !did_glide {
                self.uniform.scroll_to_item(target, strategy);
            }
            cx.notify();
        } else {
            self.jump(target, cx);
        }
    }

    fn jump(&mut self, i: usize, cx: &mut Context<Self>) {
        self.cancel_log_glides();
        match self.mode {
            Mode::A => {
                if let Some(ed) = &self.editor {
                    ed.update(cx, |s, cx| {
                        if let Some(h) = s.line_height() {
                            s.set_scroll_y_f64(-(i as f64) * f32::from(h) as f64, cx)
                        }
                    });
                }
            }
            Mode::Flow => self.flow.scroll_to(ListOffset {
                item_ix: if self.filtered() {
                    i
                } else {
                    self.wrap.item(i)
                },
                offset_in_item: px(0.),
            }),
            Mode::C => {
                let y = self.offsets.get(i).copied().unwrap_or(0) as f32;
                self.variable
                    .base_handle()
                    .set_offset(point(px(0.), px(-y)));
            }
            _ => self.uniform.scroll_to_item_strict(i, ScrollStrategy::Top),
        }
        cx.notify();
    }
    fn save_selection(&mut self, cx: &mut Context<Self>) {
        let mut range = self.selection.range();
        if range.is_empty() && self.simulation.is_some() {
            range = 0..self.doc.byte_len()
        }
        if let Some(ids) = self.projected()
            && let (Some(first), Some(last)) = (
                self.doc.row_at(range.start),
                self.doc.row_at(range.end.saturating_sub(1)),
            )
            && ids.partition_point(|&i| i <= last) - ids.partition_point(|&i| i < first)
                != last - first + 1
        {
            self.status = "选中范围含隐藏行，请先取消过滤再保存原始字节".into();
            cx.notify();
            return;
        }
        if range.is_empty() || self.bench.is_some() {
            return;
        }
        self.cancel_search();
        self.cancelled = Arc::default();
        let cancel = self.cancelled.clone();
        let token = self.generation;
        let base = self.base;
        let history = self.live.as_ref().map(|l| l.history.clone());
        let doc = self.doc.clone();
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let picker = cx.prompt_for_new_path(
            std::path::Path::new("."),
            Some(&format!("selection-{id}.bin")),
        );
        self.saved_raw = None;
        self.status = "请选择原始字节保存位置".into();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let picked = picker.await;
            let path = match picked {
                Ok(Ok(Some(path))) => path,
                other => {
                    let _ = weak.update(cx, |this, cx| {
                        if token == this.generation {
                            this.status = if matches!(other, Ok(Ok(None))) {
                                "已取消保存"
                            } else {
                                "无法打开另存为窗口"
                            }
                            .into();
                            cx.notify()
                        }
                    });
                    return;
                }
            };
            if !matches!(
                weak.update(cx, |this, cx| {
                    if token != this.generation {
                        return false;
                    }
                    this.status = "正在保存原始字节，Esc 取消".into();
                    cx.notify();
                    true
                }),
                Ok(true)
            ) {
                return;
            }
            let result = cx
                .background_spawn(async move {
                    use std::io::{self, Write};
                    let mut path = path;
                    if path.extension().is_none() {
                        path.set_extension("bin");
                    }
                    let dir = path.parent().ok_or_else(|| io::Error::other("目录无效"))?;
                    desktop::archive::preflight(dir, range.len() as u64)?;
                    let mut out = tempfile::NamedTempFile::new_in(dir)?;
                    for i in range.clone().step_by(65536) {
                        if cancel.load(Ordering::Acquire) {
                            return Err(io::Error::other("已取消保存"));
                        }
                        let end = (i + 65536).min(range.end);
                        if let Some(h) = &history {
                            out.write_all(
                                &h.read(base + i as u64..base + end as u64)
                                    .ok_or_else(|| io::Error::other("缺口"))?,
                            )?;
                        } else {
                            out.write_all(&doc.slice(i..end))?;
                        }
                    }
                    out.as_file().sync_all()?;
                    if cancel.load(Ordering::Acquire) {
                        return Err(io::Error::other("已取消保存"));
                    }
                    out.persist_noclobber(&path).map_err(|e| e.error)?;
                    Ok(path)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if token == this.generation {
                    this.status = match result {
                        Ok(path) => {
                            let note = "已保存 BIN".to_owned();
                            this.saved_raw = Some(path);
                            note
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                            "文件已存在，请更换文件名".into()
                        }
                        Err(e) => format!("保存失败 · {e}"),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        self.copy_as(self.mode == Mode::Hex, cx)
    }
    pub(crate) fn copy_full(&mut self, cx: &mut Context<Self>) {
        let r = self.selection.range();
        if r.is_empty() {
            return;
        }
        let Some(sim) = self.simulation.as_ref() else {
            self.copy_as(self.mode == Mode::Hex, cx);
            return;
        };
        let doc = self.doc.clone();
        let token = self.generation;
        if self.mode == Mode::Hex {
            let stride = self.hex_stride().max(1);
            let total = doc.byte_len();
            if total == 0 {
                return;
            }
            let first = r.start / stride;
            let last = (r.end.saturating_sub(1).min(total - 1)) / stride;
            let mut hex_rows = Vec::with_capacity(last - first + 1);
            for row_ix in first..=last {
                let start = row_ix * stride;
                let end = (start + stride).min(total);
                let (ms, dir) = sim.hex_row_meta(&doc, start, end);
                hex_rows.push((start, end, ms, dir));
            }
            self.status = "准备复制…".into();
            cx.spawn(async move |weak, cx| {
                let result = cx
                    .background_spawn(async move { format_full_hex_rows(&doc, &hex_rows, stride) })
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    if token != this.generation {
                        return;
                    }
                    if let Some((text, count)) = result {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        this.status = format!("已复制全部 {count} 行 HEX（含元信息）");
                    } else {
                        this.status = "超过 16 MiB，Ctrl+S 可另存原始字节".into();
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        let ids = self.projected();
        let codec = sim.codec;
        let show_delta = sim.delta();
        let show_bytes = sim.show_bytes();
        let index = sim.text_index().cloned();
        // Snapshot the row range & metadata for every row intersecting selection.
        let mut selected_rows: Vec<(usize, u64, bool, Option<String>)> = Vec::new();
        let mut push_row = |i: usize| {
            let lo = doc.start(i);
            let hi = doc.start(i + 1);
            if hi > r.start && lo < r.end {
                let (ms, tx) = sim.row_stamp(i);
                let delta = show_delta.then(|| sim.interval(i));
                selected_rows.push((i, ms, tx, delta));
            }
        };
        if let Some(ids) = ids {
            for &i in ids.iter() {
                push_row(i);
            }
        } else {
            let first = doc.row_at(r.start).unwrap_or(0);
            let last = doc
                .row_at(r.end.saturating_sub(1))
                .unwrap_or(doc.lines().saturating_sub(1));
            for i in first..=last.min(doc.lines().saturating_sub(1)) {
                push_row(i);
            }
        }
        if selected_rows.is_empty() {
            return;
        }
        self.status = "准备复制…".into();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move {
                    format_full_log_rows(&doc, &selected_rows, codec, show_bytes, index.as_deref())
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if token != this.generation {
                    return;
                }
                if let Some((text, count)) = result {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    this.status = format!("已复制全部 {count} 行（含元信息）");
                } else {
                    this.status = "超过 16 MiB，Ctrl+S 可另存原始字节".into();
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn copy_as(&mut self, hex: bool, cx: &mut Context<Self>) {
        let r = self.selection.range();
        if r.is_empty() {
            return;
        }
        let doc = self.doc.clone();
        let history = self.live.as_ref().map(|l| l.history.clone());
        let base = self.base;
        let token = self.generation;
        self.status = "准备复制…".into();
        let ids = self.projected();
        let codec = self.simulation.as_ref().map_or(0, |s| s.codec);
        let index = self.simulation.as_ref().filter(|_| !hex && self.mode != Mode::Hex)
            .and_then(|s| s.text_index()).cloned();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move {
                    if hex && r.len() > 16 * 1024 * 1024 / 6 {
                        return None;
                    }
                    let raw;
                    let sliced;
                    let mut visible = Vec::new();
                    let data = if let Some(ids) = ids {
                        for &i in ids.iter() {
                            let lo = doc.start(i).max(r.start);
                            let hi = doc.start(i + 1).min(r.end);
                            if hi > lo {
                                visible.extend_from_slice(&desktop::codec::strip(&doc.slice(lo..hi), index.as_deref(), lo))
                            }
                        }
                        visible.as_slice()
                    } else if let Some(history) = history {
                        raw = history.read(base + r.start as u64..base + r.end as u64)?;
                        raw.as_slice()
                    } else {
                        let start = r.start;
                        sliced = doc.copy(r, 16 * 1024 * 1024)?;
                        if let Some(index) = index.as_deref() {
                            visible = desktop::codec::strip(&sliced, Some(index), start).into_owned();
                            visible.as_slice()
                        } else {
                            sliced.as_ref()
                        }
                    };
                    let estimated = if hex {
                        data.len() * 6
                    } else {
                        desktop::codec::decode(data, codec).encode_utf16().count() * 2 + 2
                    };
                    if estimated > 16 * 1024 * 1024 {
                        return None;
                    }
                    let text = if hex {
                        let mut s = String::with_capacity(data.len() * 3);
                        for chunk in data.chunks(16) {
                            s.push_str(&hex_row(chunk, 0)[12..]);
                        }
                        s.pop();
                        s
                    } else {
                        desktop::codec::decode(data, codec)
                    };
                    Some((text, data.len()))
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if token != this.generation {
                    return;
                }
                if let Some((text, n)) = result {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    this.status = format!("已复制 {n} B");
                } else {
                    this.status = "超过 16 MiB 或存在缺口，Ctrl+S 可另存原始字节".into();
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn find(&mut self, cx: &mut Context<Self>) {
        let q = self.query.read(cx).value().to_string();
        if self.query_text != q {
            self.found = None;
        }
        self.query_text = q;
        self.cancel_search();
        self.cancelled = Arc::default();
        let cancel = self.cancelled.clone();
        let token = self.generation;
        let doc = self.doc.clone();
        let query = self.query_text.clone();
        if query.is_empty() {
            self.status.clear();
            self.found = None;
            cx.notify();
            return;
        }
        let from = self.found.map_or(0, |i| i + 1);
        self.status = "查找中…".into();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move {
                    (from..doc.lines())
                        .chain(0..from.min(doc.lines()))
                        .take_while(|_| !cancel.load(Ordering::Acquire))
                        .find_map(|i| doc.find_literal(i, &query, &cancel).map(|p| (i, p)))
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if token != this.generation {
                    return;
                }
                this.found = result.map(|(i, _)| i);
                this.status = if result.is_some() {
                    String::new()
                } else {
                    "无匹配".into()
                };
                if let Some((_, byte)) = result {
                    this.seek(byte, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut b) = self.bench.take() else {
            return;
        };
        let now = Instant::now();
        let top = probe::first_row(self, cx);
        let elapsed = now.duration_since(b.start).as_secs_f64();
        if elapsed >= b.warm + b.seconds {
            if !b.applied.is_empty() {
                println!(
                    "append_samples={} append_p95_ms={:.3} append_max_ms={:.3}",
                    b.applied.len(),
                    quantile(&mut b.applied, 0.95),
                    quantile(&mut b.applied, 1.0)
                );
            }
            if let Some(h) = &mut b.hold {
                h.observe(self, cx, top, elapsed, b.warm, b.seconds);
            }
            let n = b.frames.len();
            let total: f64 = b.frames.iter().sum();
            println!(
                "window_active_samples={} changed_top={} last_top={:?} scale={}",
                b.active,
                b.moved,
                b.last_top,
                window.scale_factor()
            );
            println!(
                "mode={:?} rows={} appended={} callback_intervals={} mean_hz={:.2} p95_ms={:.3} p99_ms={:.3} max_ms={:.3} update_p95_ms={:.3}",
                self.mode,
                self.doc.lines(),
                b.published,
                n,
                n as f64 * 1000. / total,
                quantile(&mut b.frames, 0.95),
                quantile(&mut b.frames, 0.99),
                quantile(&mut b.frames, 1.),
                quantile(&mut b.updates, 0.95)
            );
            cx.quit();
            return;
        }
        if elapsed >= b.warm {
            b.active += usize::from(window.is_window_active());
            if top != b.last_top {
                b.moved += 1;
            }
            b.last_top = top;
            if let Some(prev) = b.previous {
                let dt = now.duration_since(prev).as_secs_f64() * 1000.;
                if dt > 33.4 {
                    let paint = b
                        .paint
                        .get()
                        .and_then(|x| x.checked_duration_since(prev))
                        .map(|d| d.as_secs_f64() * 1000.);
                    println!(
                        "event=gap at_s={elapsed:.5} gap_ms={dt:.3} previous_update_ms={:.3} previous_paint_marker_ms={paint:?} active={} rows={}",
                        b.updates.last().copied().unwrap_or_default(),
                        window.is_window_active(),
                        self.doc.lines()
                    );
                }
                b.frames.push(dt);
            }
            b.previous = Some(now);
        }
        if b.append {
            let goal = if b.burst {
                (elapsed * 10.) as usize * 750
            } else {
                (elapsed * 7500.) as usize
            };
            if goal > b.published {
                let mut batch = String::with_capacity((goal - b.published) * 80);
                let first = self.doc.lines();
                for i in first..first + goal - b.published {
                    batch.push_str(&line(i, false))
                }
                let document = Arc::make_mut(&mut self.doc);
                let before = document.capacities();
                let model_start = Instant::now();
                document.append(batch.as_bytes());
                let model_ms = model_start.elapsed().as_secs_f64() * 1000.;
                let after = document.capacities();
                let batch_ms = now.elapsed().as_secs_f64() * 1000.;
                if (before != after && after.0.is_multiple_of(16 * 1024 * 1024)) || batch_ms > 20. {
                    println!(
                        "event=append at_s={elapsed:.4} first={first} bytes={} capacity={before:?}->{after:?} model_ms={model_ms:.3} batch_ms={batch_ms:.3}",
                        batch.len()
                    );
                }
                if let Some(ed) = &self.editor {
                    ed.update(cx, |s, cx| {
                        let sel = s.selected_range();
                        let y = s.scroll_y_f64();
                        let end = s.text().len();
                        s.set_selected_range(end..end, cx);
                        s.insert(batch, window, cx);
                        s.set_selected_range(sel, cx);
                        s.set_scroll_y_f64(y, cx);
                    });
                }
                if self.mode == Mode::Flow {
                    let ix = self.wrap.item(first);
                    self.flow.splice(ix..ix, goal - b.published);
                }
                if self.mode == Mode::C {
                    let base = self.offsets[first];
                    self.offsets
                        .extend((1..=goal - b.published).map(|k| base + k as u64 * 20));
                    Rc::make_mut(&mut self.heights).resize(self.doc.lines(), size(px(0.), px(20.)));
                }
                b.published = goal;
                if elapsed >= b.warm {
                    b.applied.push(now.elapsed().as_secs_f64() * 1000.);
                }
            }
        }
        let phase = elapsed % 20.;
        let row = (phase.min(20. - phase) * 96.) as usize;
        let count = if self.mode == Mode::Hex {
            self.byte_count().div_ceil(16)
        } else {
            self.doc.lines()
        };
        let row = row % count.saturating_sub(64).max(1);
        if self.marks
            && let Some(ed) = &self.editor
        {
            let mut marks = Vec::new();
            for i in row..(row + 64).min(self.doc.lines()) {
                let start = self.doc.start(i);
                for (r, style) in keyword_marks(&String::from_utf8_lossy(&self.doc.row(i)), cx) {
                    marks.push(TextDecoration::new(start + r.start..start + r.end, style));
                }
            }
            ed.update(cx, |s, cx| s.set_decorations(marks, cx));
        }
        if let Some(h) = &mut b.hold {
            // Apply the initial anchor after the editor restores its previous scroll
            // position. Its public scroll setter is deferred until layout.
            h.observe(self, cx, top, elapsed, b.warm, b.seconds);
            cx.notify();
        } else {
            self.jump(row, cx);
        }
        if elapsed >= b.warm {
            b.updates.push(now.elapsed().as_secs_f64() * 1000.)
        }
        self.bench = Some(b);
    }
}
fn height(bytes: &[u8]) -> Size<Pixels> {
    size(px(0.), px((bytes.len().div_ceil(88).max(1) * 20) as f32))
}
fn keyword_marks(text: &str, cx: &App) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let mut marks = Vec::new();
    for (idx, key) in [
        "RX", "TX", "MARK", "INFO", "WARN", "stream", "data", "ABCDEF",
    ]
    .iter()
    .enumerate()
    {
        let color = if idx % 2 == 0 {
            cx.theme().primary
        } else {
            cx.theme().muted_foreground
        };
        for (p, word) in text.match_indices(key) {
            marks.push((
                p..p + word.len(),
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            ))
        }
    }
    marks.sort_by_key(|(r, _)| r.start);
    marks
}
fn make_row(lab: &Lab, view: &Entity<Lab>, i: usize, cx: &App) -> AnyElement {
    let mode = lab.mode;
    let hex = mode == Mode::Hex;
    if !hex && i >= lab.displayed() {
        return div().into_any_element();
    }
    let i = lab.source(i);
    let doc = &lab.doc;
    if !hex && i >= doc.lines() {
        return div().into_any_element();
    }
    let start = if hex {
        i * lab.hex_stride()
    } else {
        doc.start(i)
    };
    let end = if hex {
        (start + lab.hex_stride()).min(lab.byte_count())
    } else {
        doc.row_range(i).end
    };
    if hex && lab.simulation.is_some() {
        return lab.hex_fragment(view, start, end, cx).into_any_element();
    }
    if mode == Mode::B && lab.simulation.is_none() && end - start > serial_core::WIDE {
        let h = &lab.uniform.0.borrow().base_handle;
        let x = (-f32::from(h.offset().x)).max(0.);
        let visible = (f32::from(h.bounds().size.width) / lab.advance).ceil() as usize;
        let left = ((x / lab.advance) as usize)
            .saturating_sub(32)
            .min(end - start);
        let lo = doc.character_floor(start + left);
        let hi = doc.character_floor((lo + visible + 96).min(end));
        return div()
            .w(px((end - start) as f32 * lab.advance))
            .h(px(lab.line_px()))
            .pl(px((lo - start) as f32 * lab.advance))
            .child(make_fragment(lab, view, i, lo..hi, cx))
            .into_any_element();
    }
    make_fragment(lab, view, i, start..end, cx)
}
fn make_fragment(
    lab: &Lab,
    view: &Entity<Lab>,
    i: usize,
    range: std::ops::Range<usize>,
    cx: &App,
) -> AnyElement {
    let doc = &lab.doc;
    let mode = lab.mode;
    let hex = mode == Mode::Hex;
    let start = range.start;
    let end = range.end;
    let mut runs = Vec::new();
    let (text, map) = if hex {
        let text = if let Some(live) = &lab.live {
            let absolute = lab.base + start as u64;
            let raw = live
                .history
                .read(absolute..lab.base + end as u64)
                .unwrap_or_default();
            let mut h = hex_row(&raw, 0);
            h.replace_range(0..12, &format!("{absolute:011X} "));
            h
        } else {
            let mut h = hex_row(&doc.slice(start..end), 0);
            h.replace_range(..8, &format!("{start:08X}"));
            h
        };
        (SharedString::from(text), Arc::new(desktop::codec::Map::default()))
    } else {
        let sim = lab.simulation.as_ref();
        let show = sim.is_some_and(|s| s.controls || s.codec == 3);
        let end = if show && end == doc.row_range(i).end {
            doc.start(i + 1)
        } else {
            end
        };
        let index = sim.and_then(|s| s.text_index()).map(Arc::as_ref);
        let bytes = doc.slice(start..end);
        if let Some(sim) = sim.filter(|_| index.is_none() && bytes.len() <= 256) {
            sim.decoded_row(i, &bytes, show)
        } else {
            let (t, m) = desktop::codec::Map::log(
                &bytes, sim.map_or(0, |s| s.codec), show, index, start, true,
            );
            if let Some(index) = index {
                runs = index.runs(lab.sim().row_stamp(i).1, start, end - start, |n| m.shown(n));
            }
            (SharedString::from(t), Arc::new(m))
        }
    };
    let selected = lab
        .selection
        .project(start..end, hex)
        .map(|r| map.shown(r.start)..map.shown(r.end));
    let mut marks = if lab.simulation.is_some() {
        lab.desktop_marks(start, &text, &map, runs, cx)
    } else if lab.marks {
        keyword_marks(&text, cx)
    } else {
        Vec::new()
    };
    if lab.simulation.is_none() && !lab.marks && !lab.query_text.is_empty() {
        for (p, q) in text.match_indices(lab.query_text.as_str()) {
            let r = p..p + q.len();
            if selected
                .as_ref()
                .is_none_or(|s| s.end <= r.start || s.start >= r.end)
            {
                marks.push((
                    r,
                    HighlightStyle {
                        background_color: Some(cx.theme().accent),
                        ..Default::default()
                    },
                ));
            }
        }
    }
    if let Some(mut r) = selected {
        // A partial multibyte selection expands only for painting.
        while r.start > 0 && !text.is_char_boundary(r.start) {
            r.start -= 1;
        }
        while r.end < text.len() && !text.is_char_boundary(r.end) {
            r.end += 1;
        }
        if r.end <= text.len() {
            desktop::syntax::select(&mut marks, r, HighlightStyle {
                background_color: Some(cx.theme().selection),
                ..Default::default()
            });
        }
    }
    if let Some(sim) = &lab.simulation
        && matches!(mode, Mode::Flow | Mode::B)
    {
        let sel_range = lab.selection.range();
        let row_selected = sel_range.start < end && sel_range.end > start;
        return sim.build_log_row(
            view,
            doc,
            i,
            mode,
            start,
            end,
            row_selected,
            text,
            marks,
            map,
            cx,
        );
    }
    let numeric = lab.simulation.is_some() && matches!(mode, Mode::Flow | Mode::B);
    let (text, layout) = log_numbers::row_text(text, marks, numeric);
    let at = move |mut pos: Point<Pixels>, dragging_origin: Option<usize>| {
        let layout = layout.borrow();
        let bounds = layout.bounds();
        if !hex {
            if mode != Mode::Flow {
                // Clamp Y to the text line's vertical center so row edges never jump.
                pos.y = bounds.center().y;
            }
            if pos.x < bounds.left() {
                return match dragging_origin {
                    Some(origin) if origin < start => end,
                    _ => start,
                };
            }
        }
        let index = layout.index_for_position(pos).unwrap_or_else(|i| i);
        (start
            + if hex {
                selection::hex_hit(index)
            } else if dragging_origin.is_some_and(|origin| origin < start + map.raw_end(index)) {
                map.raw_end(index)
            } else {
                map.raw(index)
            })
        .min(end)
    };
    let down = at.clone();
    let begin = view.downgrade();
    let drag = view.downgrade();
    let row = div()
        .w_full()
        .overflow_hidden()
        .line_height(px(lab.line_px()))
        .child(text);
    let row = if let Some(sim) = &lab.simulation {
        let sel_range = lab.selection.range();
        let row_selected = !hex && sel_range.start < end && sel_range.end > start;
        sim.hint(sim.decorate(row, doc, i, mode, start, row_selected, cx),view,i)
    } else {
        row
    };
    let row = row
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |e, w, cx| {
            let _ = begin.update(cx, |this, cx| {
                this.focus.focus(w, cx);
                let pos = down(e.position, None);
                this.selection.start(pos, e.modifiers.shift);
                if this.simulation.is_some() {
                    this.link(i, false, cx)
                }
                this.status.clear();
                if e.click_count == 2 && this.simulation.is_some() && !hex {
                    let r = this.doc.row_range(i);
                    this.selection.start(r.start, false);
                    this.selection.end = r.end;
                    this.stop_drag();
                    this.copy_selection(cx);
                }
                cx.notify();
            });
            cx.stop_propagation();
        })
        .on_mouse_move(move |e, _, cx| {
            if e.pressed_button == Some(MouseButton::Left) {
                let mut handled = false;
                let _ = drag.update(cx, |this, cx| {
                    if this.selection.dragging {
                        handled = true;
                        this.drag_edge(e.position.y, cx);
                        let idx = at(e.position, Some(this.selection.origin));
                        if idx != this.selection.end {
                            this.selection.end = idx;
                            cx.notify();
                        }
                    }
                });
                if handled {
                    cx.stop_propagation();
                }
            }
        });
    if mode == Mode::Flow {
        row.into_any_element()
    } else if mode == Mode::C {
        row.h(height(&doc.row(i)).height).into_any_element()
    } else {
        row.h(px(lab.line_px())).whitespace_nowrap().into_any_element()
    }
}
impl Render for Lab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "motion-bench")]
        desktop::motion_bench::log_render();
        if let Some(sim) = &mut self.simulation {
            sim.begin_log_frame();
        }
        if self.bench.is_some() {
            let weak = cx.weak_entity();
            window.on_next_frame(move |window, cx| {
                let _ = weak.update(cx, |this, cx| this.tick(window, cx));
            });
            window.request_animation_frame();
        }
        let view = cx.entity();
        let mode = self.mode;

        let count = if mode == Mode::Hex {
            self.byte_count().div_ceil(self.hex_stride())
        } else {
            self.displayed()
        };
        if mode == Mode::Flow {
            self.reflow(
                self.width_override
                    .unwrap_or(f32::from(window.viewport_size().width) - 16.),
            );
        }
        let body = match mode {
            Mode::Empty => div().into_any_element(),
            Mode::A => Textarea::new(self.editor.as_ref().expect("editor prepared"))
                .readonly(true)
                .size_full()
                .into_any_element(),
            Mode::Flow => list(self.flow.clone(), move |i, _, cx| {
                view.read(cx).flow_item(&view, i, cx)
            })
            .size_full()
            .when_some(self.width_override, |el, width| el.w(px(width)))
            .into_any_element(),
            Mode::C => v_virtual_list(
                cx.entity(),
                "variable",
                self.heights.clone(),
                move |this, r, _, _cx| r.map(|i| make_row(this, &view, i, _cx)).collect(),
            )
            .track_scroll(&self.variable)
            .size_full()
            .into_any_element(),
            _ => uniform_list("uniform", count, move |r, _, cx| {
                r.map(|i| make_row(view.read(cx), &view, i, cx)).collect()
            })
            .when(mode == Mode::B && self.simulation.is_none(), |list| {
                list.with_width_from_item(self.longest_visible())
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            })
            .track_scroll(&self.uniform)
            .size_full()
            .into_any_element(),
        };
        let viewport = div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .map(|el| {
                if self.simulation.is_some() {
                    // During drawer motion GPUI lays out the cached log as a root.
                    // flex_1 alone needs a parent and can leave the list zero-height.
                    el.size_full().font(desktop::log_font())
                        .text_size(px(desktop::log_size()))
                        .line_height(px(self.line_px()))
                } else {
                    el.px_2()
                        .font_family("Consolas")
                        .text_size(px(14.))
                        .line_height(px(20.))
                }
            })
            .on_scroll(cx.listener(|this, _e: &ScrollEvent, _, cx| {
                if this.simulation.is_none() && this.live.is_some() {
                    this.freeze();
                    cx.notify()
                }
            }))
            .track_focus(&self.focus)
            .focus_visible(|d| d.border_1().border_color(cx.theme().accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    if this.mode == Mode::A || this.byte_count() == 0 {
                        return;
                    }
                    let bounds = match this.mode {
                        Mode::B | Mode::Hex => this.uniform.0.borrow().base_handle.bounds(),
                        Mode::C => this.variable.base_handle().bounds(),
                        Mode::Flow => this.flow.viewport_bounds(),
                        _ => return,
                    };
                    if !bounds.contains(&e.position) {
                        return;
                    }
                    // Blank space below the last row: start drag selection from document end.
                    this.cancel_log_glides();
                    this.focus.focus(w, cx);
                    this.selection.start(this.byte_count(), e.modifiers.shift);
                    this.status.clear();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) && this.selection.dragging {
                    this.drag_edge(e.position.y, cx);
                    let bounds = match this.mode {
                        Mode::B | Mode::Hex => this.uniform.0.borrow().base_handle.bounds(),
                        Mode::C => this.variable.base_handle().bounds(),
                        Mode::Flow => this.flow.viewport_bounds(),
                        _ => return,
                    };
                    let target = if e.position.y < bounds.top() {
                        Some(0)
                    } else if bounds.contains(&e.position) {
                        Some(this.byte_count())
                    } else {
                        None
                    };
                    if let Some(end) = target
                        && this.selection.end != end
                    {
                        this.selection.end = end;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.stop_drag()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.stop_drag()),
            )
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let mods = e.keystroke.modifiers;
                if mods.control && !mods.alt {
                    match e.keystroke.key.as_str() {
                        "s" if this.mode != Mode::A => {
                            this.save_selection(cx);
                            cx.stop_propagation();
                        }
                        "a" => {
                            this.selection.all(this.byte_count());
                            cx.stop_propagation();
                            cx.notify();
                        }
                        "c" => {
                            if mods.shift {
                                this.copy_full(cx);
                            } else {
                                this.copy_selection(cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }
                        _ => {}
                    }
                    return;
                }
                if !mods.control && !mods.alt && !mods.platform && this.mode != Mode::A {
                    if !mods.shift && e.keystroke.key == "escape" {
                        let had_sel = !this.selection.range().is_empty();
                        let held = this
                            .simulation
                            .as_ref()
                            .is_some_and(|s| s.hold);
                        if had_sel || held {
                            this.selection = Default::default();
                            this.stop_drag();
                            if this.simulation.is_some() {
                                this.release_hold(true, cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                    }
                    let total = if this.mode == Mode::Hex {
                        this.byte_count().div_ceil(this.hex_stride())
                    } else {
                        this.displayed()
                    };
                    if total == 0 {
                        return;
                    }
                    let top = probe::first_row(this, cx).unwrap_or(0);
                    let key = e.keystroke.key.as_str();
                    if this.mode == Mode::Flow
                        && matches!(key, "pageup" | "pagedown")
                        && desktop::scroll::motion_allowed(cx)
                    {
                        let vh = f32::from(this.flow.viewport_bounds().size.height).max(200.0);
                        let delta = vh * 0.85 * if key == "pageup" { -1.0 } else { 1.0 };
                        this.flow_glide.borrow_mut().add_delta(delta, Instant::now());
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if matches!(this.mode, Mode::B | Mode::Hex) {
                        let base = this.uniform.0.borrow().base_handle.clone();
                        let vh = f32::from(base.bounds().size.height);
                        let max_y = f32::from(base.max_offset().y);
                        if matches!(key, "pageup" | "pagedown") {
                            if desktop::scroll::motion_allowed(cx) && vh > 1.0 && max_y > 0.0 {
                                this.tail_pace.borrow_mut().uniform_pending = false;
                                let cur_y = -f32::from(base.wheel_target().y);
                                let to_y = desktop::scroll::uniform_page_target_y(
                                    cur_y,
                                    vh,
                                    this.line_px(),
                                    max_y,
                                    key == "pagedown",
                                );
                                base.glide_to(point(base.offset().x, px(-to_y)));
                                cx.stop_propagation();
                                cx.notify();
                                return;
                            }
                            let page_rows = ((vh / this.line_px().max(1.0)) * 0.85)
                                .round()
                                .max(20.0) as isize;
                            let row = top
                                .saturating_add_signed(if key == "pageup" {
                                    -page_rows
                                } else {
                                    page_rows
                                })
                                .min(total - 1);
                            this.jump(row, cx);
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        if key == "home" {
                            if desktop::scroll::motion_allowed(cx)
                                && desktop::scroll::should_glide_distance(top, 0)
                                && vh > 1.0
                            {
                                this.tail_pace.borrow_mut().uniform_pending = false;
                                base.glide_to(point(base.offset().x, px(0.)));
                            } else {
                                this.jump(0, cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                    }
                    let page = 20isize;
                    let target = match key {
                        "home" => Some(0usize),
                        "up" => Some(top.saturating_sub(1)),
                        "down" => Some((top + 1).min(total - 1)),
                        "pageup" => Some(top.saturating_add_signed(-page).min(total - 1)),
                        "pagedown" => Some(top.saturating_add_signed(page).min(total - 1)),
                        _ => None,
                    };
                    if let Some(row) = target {
                        this.jump(row, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .child(if self.simulation.is_some() {
                self.desktop_list(body, window, cx).into_any_element()
            } else {
                body
            })
            .when_some(self.bench.as_ref().map(|b| b.paint.clone()), |el, stamp| {
                el.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, _, _| stamp.set(Some(Instant::now())),
                    )
                    .absolute()
                    .size(px(1.)),
                )
            })
            .when(self.trace_drag, |el| {
                el.child(
                    canvas(|_, _, _| (), |_, _, w, _| probe::trace_gestures(w))
                        .absolute()
                        .size(px(1.)),
                )
            });
        if self.simulation.is_some() {
            return viewport;
        }
        let mut bar = div()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child("xSerial");
        for (m, name) in [
            (Mode::A, "A  编辑器"),
            (Mode::B, "B  等高"),
            (Mode::C, "C  估高"),
            (Mode::Flow, "C2  折行"),
            (Mode::Hex, "HEX"),
        ] {
            let btn =
                Button::new(name)
                    .label(name)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.switch_mode(m, window, cx);
                    }));
            bar = bar.child(if mode == m { btn.primary() } else { btn });
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    this.cancel_search();
                    this.query_text.clear();
                    this.found = None;
                    this.focus.focus(w, cx);
                    cx.notify();
                }
                if e.keystroke.modifiers.control && e.keystroke.key == "f" && this.live.is_none() {
                    this.query.update(cx, |q, cx| q.focus(w, cx));
                    cx.stop_propagation();
                }
            }))
            .child(if self.live.is_some() {
                self.live_bar(cx)
            } else {
                bar.child(div().flex_1().child(Input::new(&self.query)))
                    .child(
                        Button::new("find")
                            .label("查找下一个")
                            .on_click(cx.listener(|this, _, _, cx| this.find(cx))),
                    )
            })
            .child(viewport)
            .child(
                div()
                    .flex()
                    .gap_4()
                    .p_2()
                    .bg(cx.theme().muted)
                    .text_sm()
                    .items_center()
                    .child("离线模拟")
                    .child(self.live_summary())
                    .child(self.status.clone())
                    .child(format!("{count} 行"))
                    .child(format!("{} B", self.byte_count()))
                    .child(
                        self.found
                            .map(|i| format!("文本行 {}", i + 1))
                            .unwrap_or_default(),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("theme")
                            .label(if cx.theme().is_dark() {
                                "浅色"
                            } else {
                                "深色"
                            })
                            .on_click(|_, w, cx| {
                                let target = if cx.theme().is_dark() {
                                    ThemeMode::Light
                                } else {
                                    ThemeMode::Dark
                                };
                                Theme::change(target, Some(w), cx);
                            }),
                    )
                    .child(Button::new("other").label("新窗口").on_click(|_, _, cx| {
                        gpui_kit::open_window(WindowOptions::default(), cx, |w, cx| {
                            cx.new(|cx| Lab::new(Mode::B, Arc::new(corpus(1000, false)), w, cx))
                        })
                        .detach_and_log_err(cx);
                    })),
            )
    }
}
pub fn run_lab() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let integrated = args.first().is_some_and(|s| s == "trial");
    let live = integrated || args.first().is_some_and(|s| s == "live");
    let exercise = args.iter().any(|s| s == "exercise");
    let mixed = args.iter().any(|s| s == "mixed");
    let burst = args.iter().any(|s| s == "burst");
    let mode = match args.first().map(String::as_str) {
        Some("A") => Mode::A,
        Some("C2") => Mode::Flow,
        Some("C") => Mode::C,
        Some("HEX" | "live" | "trial") => Mode::Hex,
        Some("empty") => Mode::Empty,
        _ => Mode::B,
    };
    let n = args
        .get(1)
        .map_or(10000, |v| v.parse::<usize>().expect("rows"));
    assert!((1..=1_000_000).contains(&n));
    let seconds = args
        .get(2)
        .map_or(0., |v| v.parse::<f64>().expect("duration"));
    let warm = args
        .get(3)
        .filter(|_| !live)
        .map_or(0., |v| v.parse::<f64>().expect("warmup"));
    assert!(seconds.is_finite() && (0.0..=300.0).contains(&seconds));
    assert!(warm.is_finite() && (0.0..=60.0).contains(&warm));
    let append = args.iter().any(|v| v == "append");
    let marks = args.iter().any(|v| v == "mark");
    let hold = args.iter().any(|v| v == "hold");
    let probing = args.iter().any(|v| v == "probe");
    let cycles = args.iter().any(|v| v == "windows");
    let jumps = args.iter().any(|v| v == "jumps");
    let wrap_probe = args.iter().any(|s| s == "reflow");
    let tail = args.iter().any(|s| s == "tail");
    let horizontal = args.iter().any(|v| v == "horizontal");
    assert!(!horizontal || (mixed && mode == Mode::B && n >= 200));
    assert!(!jumps || (!live && !matches!(mode, Mode::Hex | Mode::Empty)));
    assert!(
        !hold
            || (append
                && !live
                && warm >= 2.
                && n >= 10000
                && matches!(mode, Mode::A | Mode::B | Mode::C | Mode::Flow))
    );
    let compact = args.iter().any(|v| v == "compact");
    assert!(
        !args.iter().any(|s| s == "reserve"),
        "reserve only applies to the archived contiguous build"
    );
    let long = args
        .iter()
        .find_map(|s| s.strip_prefix("long="))
        .map(|s| s.parse::<usize>().unwrap());
    let doc = Arc::new(if live {
        Document::default()
    } else if let Some(n) = long {
        assert!([65536, 1048576, 16777216].contains(&n) && matches!(mode, Mode::B | Mode::Flow));
        let mut d = Document::default();
        let mut raw = vec![b'x'; n];
        for (at, key) in [(0, b"HEAD"), (n / 2, b"MIDL"), (n - 4, b"TAIL")] {
            raw[at..at + 4].copy_from_slice(key);
        }
        d.append(&raw);
        d
    } else if mode == Mode::Hex && !append {
        let mut d = Document::default();
        let data = (0..16 * n).map(|i| i as u8).collect::<Vec<_>>();
        d.append(&data);
        d
    } else {
        corpus(n, mixed)
    });
    let trial = if integrated {
        match trial::Trial::prepare(n as u64) {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("cannot start trial: {e}");
                std::process::exit(2)
            }
        }
    } else {
        None
    };
    assert!(!tail || long.is_some());
    assert!(!wrap_probe || long.is_some() || (mixed && mode == Mode::Flow && n >= 200));
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let mut options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    if compact {
                        size(px(960.), px(600.))
                    } else {
                        size(px(1280.), px(800.))
                    },
                    cx,
                ))),
                ..Default::default()
            };
            // Equalize the documented 30 Hz inactive-window cap only for the artificial benchmark.
            if (seconds > 0. && !probing) || jumps || integrated {
                options.inactive_frame_interval = None;
            }
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| {
                    let mut view = Lab::new(mode, doc, window, cx);
                    view.marks = marks;
                    if let Some(t) = trial {
                        t.begin(&mut view, cx.entity(), window);
                    } else if live {
                        assert!(n <= 28800, "maximum simulated duration is 8 hours");
                        view.live = Some(live::Live::start(n as u64, mixed, burst));
                        cx.spawn(async move |weak, cx| {
                            let start = Instant::now();
                            let mut previous = 0;
                            loop {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_millis(16))
                                    .await;
                                let keep = weak.update(cx, |this, cx| {
                                    this.refresh_live(cx);
                                    let step = start.elapsed().as_secs();
                                    if exercise && step != previous {
                                        this.exercise_live(step, cx);
                                        previous = step;
                                    }
                                    let keep = this.live_running();
                                    if !keep && seconds > 0. {
                                        cx.quit();
                                    }
                                    keep
                                });
                                if !matches!(keep, Ok(true)) {
                                    break;
                                }
                            }
                        })
                        .detach();
                    } else if cycles {
                        probe::windows(window, 0, 0);
                    } else if tail {
                        let lab = cx.entity();
                        window.on_next_frame(move |_, cx| {
                            lab.update(cx, |v, cx| {
                                let pos = v.doc.byte_len() - 4;
                                v.selection.start(pos, false);
                                v.selection.end = pos + 4;
                                v.selection.dragging = false;
                                v.seek(pos, cx);
                            })
                        });
                        if seconds > 0. {
                            cx.spawn(async move |_, cx| {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_secs_f64(seconds))
                                    .await;
                                cx.update(|cx| cx.quit());
                            })
                            .detach();
                        }
                    } else if wrap_probe {
                        probe::reflow(cx.entity(), window, 0);
                    } else if horizontal {
                        probe::horizontal(cx.entity(), window, 0);
                    } else if jumps {
                        probe::Jumps::default().schedule(cx.entity(), window, 0);
                    } else if probing {
                        probe::schedule(cx.entity(), window, 0);
                    } else if seconds > 0. {
                        view.bench = Some(Bench {
                            start: Instant::now(),
                            warm,
                            seconds,
                            previous: None,
                            paint: Rc::new(std::cell::Cell::new(None)),
                            active: 0,
                            moved: 0,
                            last_top: None,
                            frames: vec![],
                            updates: vec![],
                            append,
                            burst,
                            applied: vec![],
                            published: 0,
                            hold: hold.then(|| probe::Hold::new(n)),
                        });
                    }
                    view
                })
            })
            .detach_and_log_err(cx);
        });
}

fn format_full_log_rows(
    doc: &Document,
    rows: &[(usize, u64, bool, Option<String>)],
    codec: u8,
    show_bytes: bool,
    index: Option<&desktop::ansi::Index>,
) -> Option<(String, usize)> {
    use std::fmt::Write as _;
    let mut out = String::new();
    for &(i, ms, tx, ref delta) in rows {
        if !out.is_empty() {
            out.push_str("\r\n");
        }
        let dir = if tx { "↑ TX" } else { "↓ RX" };
        let _ = write!(out, "{}\t{}", i + 1, desktop::simulation::clock_text(ms));
        if let Some(d) = delta {
            let _ = write!(out, "\t{d}");
        }
        let _ = write!(out, "\t{dir}");
        if show_bytes {
            let len = doc.start(i + 1).saturating_sub(doc.start(i));
            let _ = write!(out, "\t{len}");
        }
        let row = doc.row(i);
        let visible = desktop::codec::strip(&row, index, doc.start(i));
        let content = desktop::codec::decode(&visible, codec);
        let _ = write!(out, "\t{content}");
        if out.len() > 16 * 1024 * 1024 {
            return None;
        }
    }
    Some((out, rows.len()))
}

fn format_full_hex_rows(
    doc: &Document,
    rows: &[(usize, usize, u64, &'static str)],
    stride: usize,
) -> Option<(String, usize)> {
    use std::fmt::Write as _;
    let mut out = String::new();
    for &(start, end, ms, dir) in rows {
        if !out.is_empty() {
            out.push_str("\r\n");
        }
        let raw = doc.slice(start..end);
        let _ = write!(
            out,
            "{start:08X}\t{}\t{dir}\t",
            desktop::simulation::clock_text(ms)
        );
        for (i, b) in raw.iter().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            let _ = write!(out, "{b:02X}");
        }
        for _ in raw.len()..stride {
            out.push_str("   ");
        }
        out.push('\t');
        for b in raw.iter() {
            out.push(if (0x20..=0x7E).contains(b) {
                *b as char
            } else {
                '.'
            });
        }
        if out.len() > 16 * 1024 * 1024 {
            return None;
        }
    }
    Some((out, rows.len()))
}

#[cfg(test)]
mod copy_tests {
    use super::{format_full_hex_rows, format_full_log_rows};
    use serial_core::Document;

    #[test]
    fn copy_full_includes_line_timestamp_direction_and_text() {
        let mut doc = Document::default();
        doc.append_record(b"111\r\n");
        doc.append_record(b"222\r\n");
        let rows = vec![
            (0usize, 12 * 3_600_000 + 5 * 60_000 + 48_397, true, None),
            (
                1usize,
                12 * 3_600_000 + 5 * 60_000 + 48_400,
                false,
                Some("+3.0".to_owned()),
            ),
        ];
        let (text, count) = format_full_log_rows(&doc, &rows, 0, true, None).unwrap();
        assert_eq!(count, 2);
        let lines: Vec<_> = text.split("\r\n").collect();
        assert_eq!(lines[0], "1\t12:05:48.397\t↑ TX\t5\t111");
        assert_eq!(lines[1], "2\t12:05:48.400\t+3.0\t↓ RX\t5\t222");
    }

    #[test]
    fn copy_full_hex_includes_offset_time_dir_bytes_and_ascii() {
        let mut doc = Document::default();
        doc.append_record(b"AB\x01\x7F");
        let rows = vec![(0usize, 4usize, 12 * 3_600_000 + 5 * 60_000 + 48_397, "↑ TX")];
        let (text, count) = format_full_hex_rows(&doc, &rows, 4).unwrap();
        assert_eq!(count, 1);
        assert_eq!(text, "00000000\t12:05:48.397\t↑ TX\t41 42 01 7F\tAB..");
    }
}
