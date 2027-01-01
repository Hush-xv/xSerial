//! File payload is frozen before the explicit send. At most one packet is in flight.
use super::*;
use std::io::Read;
pub(super) struct Transfer<Field = Entity<InputState>> {
    pub mode: xmodem::Mode,
    pub size: Field,
    pub gap: Field,
    pub name: String,
    pub loading: bool,
    bytes: Vec<u8>,
    pub running: bool,
    pub send_epoch: u64,
    pub sent_all: bool,
    pub stopping: bool,
    pub(super) failure: Option<String>,
    pub pending: Option<usize>,
    pub(super) pending_frame: Option<Vec<u8>>,
    proto: Option<xmodem::Sender>,
    last_proto_tick: u64,
    pub note: String,
    chunk: usize,
    interval: Duration,
    next: Instant,
    done: usize,
    started: Option<Instant>,
    elapsed: Duration,
    finished: Option<Instant>,
}
impl Transfer {
    pub fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        Self::with_fields(practical::field("1024", w, cx), practical::field("0", w, cx))
    }
}
impl<Field> Transfer<Field> {
    fn with_fields(size: Field, gap: Field) -> Self {
        Self {
            mode: xmodem::Mode::Raw,
            size,
            gap,
            name: String::new(),
            loading: false,
            bytes: vec![],
            running: false,
            send_epoch: 0,
            sent_all: false,
            stopping: false,
            failure: None,
            pending: None,
            pending_frame: None,
            proto: None,
            last_proto_tick: 0,
            note: String::new(),
            chunk: 1024,
            interval: Duration::ZERO,
            next: Instant::now(),
            done: 0,
            started: None,
            elapsed: Duration::ZERO,
            finished: None,
        }
    }
    pub fn len(&self) -> usize {
        self.bytes.len()
    }
    pub fn progress(&self) -> f32 {
        self.done as f32 / self.len().max(1) as f32
    }
    pub fn metrics(&self) -> String {
        let elapsed = self.started.map_or(self.elapsed, |at| at.elapsed());
        let speed = (self.done as f64 / elapsed.as_secs_f64().max(0.001)) as usize;
        let eta = if speed == 0 || !self.running {
            "—".into()
        } else {
            format!("约 {} s", (self.len() - self.done).div_ceil(speed))
        };
        format!(
            "平均 {:.1} KiB/s · 已用 {} s · 剩余 {eta}",
            speed as f64 / 1024.,
            elapsed.as_secs()
        )
    }
    pub fn recent_result(&self) -> bool {
        self.finished
            .is_some_and(|at| at.elapsed() < Duration::from_secs(4))
    }
    pub fn stop_label(&self) -> &'static str {
        if self.stopping {
            "等待写入回执…"
        } else {
            "停止发送"
        }
    }
}
impl Transfer {
    pub fn settings(&self, cx: &App) -> Result<(usize, u64), &'static str> {
        let size = self.size.read(cx);
        let gap = self.gap.read(cx);
        if size.is_composing() || gap.is_composing() {
            return Err("请先完成参数输入");
        }
        let size = size
            .value()
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|v| (1..=8192).contains(v))
            .ok_or("每包请填写 1～8192 B 的整数")?;
        let gap = gap
            .value()
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|v| *v <= 60000)
            .ok_or("间隔请填写 0～60000 ms 的整数")?;
        Ok((size, gap))
    }
}
impl<Field> Transfer<Field> {
    pub fn finish(&mut self, why: &str) {
        // A peer CAN may arrive between two writes of the same frame. The
        // transport still owns that frame until Written or End consumes it.
        if self.pending.is_some() {
            self.stopping = true;
            self.note = format!("{why} · 等待末包写入回执");
            return;
        }
        self.finished = Some(Instant::now());
        self.elapsed = self
            .started
            .take()
            .map_or(Duration::ZERO, |at| at.elapsed());
        if let Some(proto) = self.proto.take() {
            let (blocks, total, retries) = proto.stats();
            self.done = proto.confirmed_bytes();
            self.note = format!(
                "{why} · 已确认 {blocks}/{total} 包（{} / {} B · 重传 {retries}）",
                self.done,
                self.len()
            );
        } else {
            self.note = format!("{why} · 已写入 {} / {} B", self.done, self.len());
        }
        if self.done < self.len() && why != "已停止" {
            self.failure = Some(self.note.clone());
        }
        self.pending_frame = None;
        self.running = false;
        self.stopping = false;
    }
    pub fn cancel(&mut self) {
        if !self.running || self.stopping {
            return;
        }
        if let Some(proto) = &mut self.proto {
            proto.request_cancel();
            self.stopping = true;
            self.note = "正在发送 CAN 中止信号…".into();
            return;
        }
        if self.pending.is_some() {
            self.stopping = true;
            self.note = "正在停止 · 等待已提交包的回执".into();
        } else {
            self.finish("已停止");
        }
    }
    pub(super) fn on_rx(&mut self, bytes: &[u8]) {
        if !self.running || self.stopping || bytes.is_empty() {
            return;
        }
        let now = Instant::now();
        let Some(proto) = &mut self.proto else {
            return;
        };
        proto.on_rx(bytes, &self.bytes, now);
        self.done = proto.confirmed_bytes();
        let outcome = proto.outcome().cloned();
        let phase = proto.phase_note(now);
        match outcome {
            Some(xmodem::Outcome::Done) => {
                self.sent_all = !self.stopping;
                self.finish("传输完成");
            }
            Some(xmodem::Outcome::Stopped) => self.finish("已停止"),
            Some(xmodem::Outcome::Failed(why)) => self.finish(&why),
            None => {
                if !phase.is_empty() {
                    self.note = phase;
                }
            }
        }
    }
    // The file is immutable while running. Copy only acknowledged bytes into the log.
    pub(super) fn receipt(&mut self, n: usize) -> Option<(Vec<u8>, bool)> {
        let requested = self.pending.take()?;
        if let Some(frame) = self.pending_frame.take() {
            let take = n.min(frame.len()).min(requested);
            return Some((frame[..take].to_vec(), n == requested));
        }
        let start = self.done.min(self.bytes.len());
        let end = start.saturating_add(n.min(requested)).min(self.bytes.len());
        Some((self.bytes[start..end].to_vec(), n == requested))
    }
    pub(super) fn due_soon(&self, now: Instant) -> bool {
        if !self.running {
            return false;
        }
        if self.proto.is_some() {
            return true;
        }
        self.pending.is_some() || self.next <= now + Duration::from_millis(16)
    }
    pub fn ack(&mut self, n: usize, complete: bool) {
        if let Some(proto) = &mut self.proto {
            let now = Instant::now();
            proto.on_written(complete, now);
            self.done = proto.confirmed_bytes();
            let outcome = proto.outcome().cloned();
            let phase = proto.phase_note(now);
            match outcome {
                Some(xmodem::Outcome::Done) => {
                    self.sent_all = !self.stopping;
                    self.finish("传输完成");
                }
                Some(xmodem::Outcome::Stopped) => self.finish("已停止"),
                Some(xmodem::Outcome::Failed(why)) => self.finish(&why),
                None => {
                    if !phase.is_empty() {
                        self.note = phase;
                    }
                }
            }
            return;
        }
        self.done += n;
        if !complete {
            self.finish("部分写入 · 不重发");
        } else if self.done == self.len() {
            self.sent_all = !self.stopping;
            self.finish(if self.stopping {
                "末包已写入 · 文件已发完"
            } else {
                "完成"
            });
        } else if self.stopping {
            self.finish("已停止");
        } else {
            self.next = Instant::now() + self.interval;
            self.note = format!(
                "{}% · 已写入 {} / {} B",
                if self.done * 100 < self.len() {
                    "<1".to_owned()
                } else {
                    (100 * self.done / self.len()).to_string()
                },
                self.done,
                self.len()
            );
        }
    }
}
fn read_file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    const MAX: u64 = 32 * 1024 * 1024;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || !(1..=MAX).contains(&meta.len()) {
        return Err("请选择 1 B 至 32 MiB 的普通文件".into());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != meta.len() {
        return Err("文件大小发生变化，请重新选择".into());
    }
    Ok(bytes)
}
impl Console {
    pub(super) fn pick_payload(&mut self, cx: &mut Context<Self>) {
        let target = self.log();
        let f = &mut self.tabs[self.active].opts.file;
        if f.running || f.loading {
            return;
        }
        f.loading = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择待发送文件".into()),
        });
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let outcome = match picker.await {
                Ok(Ok(Some(mut paths))) => {
                    if let Some(path) = paths.pop() {
                        let name = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string();
                        Some(
                            cx.background_spawn(async move {
                                read_file(&path).map(|bytes| (name, bytes))
                            })
                            .await,
                        )
                    } else {
                        None
                    }
                }
                Ok(Ok(None)) => None,
                _ => Some(Err("无法打开文件选择器".into())),
            };
            let _ = weak.update(cx, |s, cx| {
                if let Some(t) = s.tabs.iter_mut().find(|t| t.log == target) {
                    let f = &mut t.opts.file;
                    f.loading = false;
                    if outcome.is_some() {
                        f.done = 0;
                        f.elapsed = Duration::ZERO;
                        f.finished = None;
                    }
                    match outcome {
                        Some(Ok((name, bytes))) => {
                            f.name = name;
                            f.bytes = bytes;
                            f.note = "已读取 · 尚未发送".into();
                        }
                        Some(Err(e)) => {
                            f.name.clear();
                            f.bytes = vec![];
                            f.note = e;
                        }
                        None => {}
                    }
                    cx.notify()
                }
            });
        })
        .detach()
    }
}
impl Tab {
    pub(super) fn file_plan(&self, cx: &App) -> Result<(usize, u64), &'static str> {
        let f = &self.opts.file;
        if f.running || f.pending.is_some() {
            return Err("已有发送任务");
        }
        if f.loading {
            return Err("正在读取文件…");
        }
        if f.bytes.is_empty() {
            return Err("请选择文件");
        }
        let settings = if f.mode.is_protocol() {
            (1024, 0)
        } else {
            f.settings(cx)?
        };
        if !self.log.read(cx).sim().connected {
            return Err("请先连接串口");
        }
        if f.mode.is_protocol() && self.serial.kind == ports::Kind::Demo {
            return Err("XMODEM/YMODEM 需真实串口、虚拟对连或网口会话");
        }
        if self.opts.closing || self.opts.confirm_close || self.serial.stopping {
            return Err("会话正在关闭");
        }
        if self.timer.is_some() {
            return Err("请先停止定时任务");
        }
        if !self.ready_for_task(cx) {
            return Err("等待写入完成");
        }
        Ok(settings)
    }
    pub(super) fn start_file(&mut self, cx: &mut Context<Console>) {
        let Ok((size, gap)) = self.file_plan(cx) else {
            return;
        };
        let now = Instant::now();
        let f = &mut self.opts.file;
        f.finished = None;
        f.chunk = size;
        f.interval = Duration::from_millis(gap);
        f.next = now;
        f.done = 0;
        f.send_epoch = f.send_epoch.wrapping_add(1);
        f.sent_all = false;
        f.stopping = false;
        f.pending_frame = None;
        f.started = Some(now);
        f.running = true;
        if f.mode.is_protocol() {
            let sender = xmodem::Sender::new(f.mode, f.name.clone(), f.bytes.len(), now);
            f.note = sender.phase_note(now);
            f.proto = Some(sender);
        } else {
            f.proto = None;
            f.note = "准备发送…".into();
        }
    }
    pub(super) fn pump_file(&mut self, cx: &mut Context<Console>) {
        let f = &mut self.opts.file;
        if !f.running {
            return;
        }
        if !self.log.read(cx).sim().connected || self.serial.stopping || self.opts.closing {
            // Wait for any in-flight write receipt or Event::End before clearing
            // transfer state so `pending` cannot be stranded across disconnect/exit.
            if f.pending.is_none() {
                f.finish("已停止");
                cx.notify();
            }
            return;
        }
        if f.pending.is_some() {
            return;
        }
        if f.proto.is_some() {
            let now = Instant::now();
            let (outcome, frame, phase) = {
                let proto = f.proto.as_mut().unwrap();
                proto.tick(now);
                let out = proto.outcome().cloned();
                let tx = if out.is_none() {
                    proto.take_tx()
                } else {
                    None
                };
                let note = proto.phase_note(now);
                (out, tx, note)
            };
            if let Some(out) = outcome {
                match out {
                    xmodem::Outcome::Done => {
                        f.sent_all = !f.stopping;
                        f.finish("传输完成");
                    }
                    xmodem::Outcome::Stopped => f.finish("已停止"),
                    xmodem::Outcome::Failed(why) => f.finish(&why),
                }
                cx.notify();
                return;
            }
            if let Some(data) = frame {
                let n = data.len();
                let sent = self.serial.link.as_ref().is_some_and(|link| {
                    if self.serial.kind == ports::Kind::Network {
                        link.send(data.clone())
                    } else {
                        link.send_file(data.clone(), self.serial.cfg.baud)
                    }
                });
                if sent {
                    f.pending = Some(n);
                    f.pending_frame = Some(data);
                    if !phase.is_empty() {
                        f.note = phase;
                    }
                } else {
                    f.finish("提交失败 · 已中止传输");
                }
                cx.notify();
                return;
            }
            // Refresh handshake/packet countdown text once per second while waiting.
            if !phase.is_empty() {
                let sec = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                if sec != f.last_proto_tick && f.note != phase {
                    f.last_proto_tick = sec;
                    f.note = phase;
                    cx.notify();
                }
            }
            return;
        }
        if Instant::now() < f.next {
            return;
        }
        let data = f.bytes[f.done..(f.done + f.chunk).min(f.len())].to_vec();
        let n = data.len();
        if self.serial.kind == ports::Kind::Demo {
            self.log.clone().update(cx, |l, _| {
                let ms = 52_337_140 + l.sim().started.elapsed().as_millis() as u64;
                self.flush_rx(l);
                l.record(ms, true, data.clone());
                self.receive(l, ms, data);
                l.publish();
                self.refresh.pending += n;
            });
            self.opts.file.ack(n, true);
            if self.opts.file.running {
                return;
            }
        } else if self
            .serial
            .link
            .as_ref()
            .is_some_and(|link| {
                // Keep a network file packet intact, especially for datagram peers.
                if self.serial.kind == ports::Kind::Network {
                    link.send(data)
                } else {
                    link.send_file(data, self.serial.cfg.baud)
                }
            })
        {
            f.pending = Some(n);
            return;
        } else {
            f.finish("提交失败 · 未重发");
        }
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::{Transfer, xmodem};
    use std::time::Instant;

    #[test]
    fn receiver_cancel_keeps_wire_frame_and_exclusive_owner_until_receipt() {
        for written in [64, 1029] {
            let mut file = Transfer::with_fields((), ());
            file.mode = xmodem::Mode::Xmodem1K;
            file.running = true;
            file.bytes = vec![0x5a; 1029];
            file.proto = Some(xmodem::Sender::new(
                file.mode, "app.bin".into(), file.len(), Instant::now(),
            ));
            file.on_rx(b"C");
            let frame = file.proto.as_mut().unwrap().take_tx().unwrap();
            assert_eq!(frame.len(), file.len());
            file.pending = Some(frame.len());
            file.pending_frame = Some(frame.clone());
            file.on_rx(&[xmodem::CAN, xmodem::CAN]);
            assert!(file.running && file.stopping);
            file.cancel();
            let (logged, complete) = file.receipt(written).unwrap();
            assert_eq!(logged, frame[..written]);
            file.ack(written, complete);
            assert!(!file.running && !file.sent_all);
            assert_eq!(file.done, 0);
            assert!(file.note.contains("接收端已取消"));
            assert!(file.receipt(written).is_none());
        }
    }
}
