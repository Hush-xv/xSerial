use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
use transport::Event;
#[derive(PartialEq)]
pub(super) enum Discovery {
    Pending,
    Ready,
    Failed(String),
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Physical,
    Demo,
    Pair,
    Network,
}
pub(super) struct Pending {
    rule: bool,
    bridge: bool,
    demo: bool,
    terminal_label: Option<String>,
    source: Source,
    entry: Entry,
    data: Vec<u8>,
    checked: bool,
    started: Instant,
}
pub(super) struct Session {
    pub peak: transport::Water,
    pub show_health: bool,
    pub faults: [u64; 5],
    pub boundaries: u64,
    pub(super) remember: bool,
    pub kind: Kind,
    pub network: Option<(transport::network::Endpoint, Arc<transport::network::Addresses>)>,
    pub cfg: PortConfig,
    pub baud: Entity<InputState>,
    pub selected: Option<Device>,
    pub waiting: Option<Device>,
    pub link: Option<Link>,
    pub notice: String,
    pub stopping: bool,
    pub bound: bool,
    pub auto_reconnect: bool,
    pub reconnect: Option<PortConfig>,
    pub absent: bool,
    pub(super) pending: Option<Pending>,
    rx: Vec<u8>,
    first: u64,
    last: Instant,
}
mod discovery;
pub(super) use discovery::{Scan, unique};

#[derive(Default)]
pub(super) struct RecentClose(std::collections::HashMap<String, Instant>);
impl RecentClose {
    const WINDOW: Duration = Duration::from_millis(300);
    const RETAIN: Duration = Duration::from_secs(5);
    pub(super) fn record(&mut self, instance: &str, now: Instant) {
        if instance.is_empty() {
            return;
        }
        self.0
            .retain(|_, at| now.saturating_duration_since(*at) < Self::RETAIN);
        self.0.insert(instance.to_owned(), now);
    }
    pub(super) fn clear(&mut self, instance: &str) {
        if !instance.is_empty() {
            self.0.remove(instance);
        }
    }
    pub(super) fn is_recent(&self, instance: &str, now: Instant) -> bool {
        !instance.is_empty()
            && self
                .0
                .get(instance)
                .is_some_and(|at| now.saturating_duration_since(*at) < Self::WINDOW)
    }
}

impl Session {
    pub fn new(id: u8, mut cfg: PortConfig, w: &mut Window, cx: &mut Context<Console>) -> Self {
        let kind = match id {
            0 => Kind::Physical,
            1 | 2 => Kind::Pair,
            3..=6 => Kind::Network,
            _ => Kind::Demo,
        };
        if !cfg.valid() || kind != Kind::Physical {
            cfg = PortConfig::default()
        }
        // Line overrides are never restored across sessions.
        cfg.dtr = 0;
        cfg.rts = 0;
        let baud = cx.new(|cx| InputState::new(w, cx).default_value(cfg.baud.to_string()));
        cx.subscribe(&baud, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        Self {
            peak: Default::default(),
            show_health: false,
            faults: [0; 5],
            boundaries: 0,
            remember: false,
            kind,
            network: None,
            cfg,
            baud,
            selected: None,
            waiting: None,
            link: None,
            notice: String::new(),
            stopping: false,
            bound: false,
            auto_reconnect: false,
            reconnect: None,
            absent: false,
            pending: None,
            rx: vec![],
            first: 0,
            last: Instant::now(),
        }
    }
    pub fn datagram(&self) -> bool {
        matches!(self.network,Some((transport::network::Endpoint::Datagram(..),_)))
    }
    pub fn water(&self) -> transport::Water {
        self.link.as_ref().map_or(self.peak, Link::water)
    }
    pub fn write_waiting(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.started.elapsed() >= Duration::from_millis(250))
    }
    pub fn target(&self, id: u8) -> String {
        match self.kind {
            Kind::Demo => format!("SIM{id}"),
            Kind::Pair => format!("VIRT{id}"),
            Kind::Network => format!("{}{}", if self.network.as_ref().is_some_and(|v|matches!(v.0,transport::network::Endpoint::Datagram(..))) {"UDP"}else{"TCP"},id-2),
            Kind::Physical => self
                .selected
                .as_ref()
                .map_or_else(|| "选串口".into(), |d| format!("COM{}", d.number)),
        }
    }
    pub fn arm_reconnect(&mut self) {
        let eligible = self.auto_reconnect && self.kind == Kind::Physical
            && self.cfg.dtr == 0 && self.cfg.rts == 0
            && self.selected.as_ref().is_some_and(|d| !d.instance.is_empty());
        self.reconnect = eligible.then_some(self.cfg);
        self.absent = false;
        if self.auto_reconnect && !eligible {
            self.notice = "自动重连不可用 · 请检查设备标识或控制信号".into();
        }
    }
    pub fn codec(&self) -> &'static str {
        ["UTF-8", "ASCII", "GBK"][self.cfg.codec as usize]
    }
    pub fn options(&self, cx: &App) -> PortConfig {
        PortConfig {
            baud: self.baud.read(cx).value().trim().parse().unwrap_or(0),
            ..self.cfg
        }
    }
    pub fn summary(&self, cx: &App) -> String {
        if let Some((endpoint,_)) = &self.network {return endpoint.name().into()}
        let c = self.options(cx);
        format!(
            "{} · {}{}{}",
            c.baud,
            c.bits,
            ["N", "O", "E", "M", "S"][c.parity as usize],
            c.stops
        )
    }
    pub(super) fn stop(&mut self) {
        if let Some(link) = &mut self.link {
            link.close();
            self.stopping = true
        }
    }
}
impl Console {
    pub(super) fn add_pair(&mut self, codec: u8, w: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() > 2 || self.tabs.iter().any(|t| t.serial.kind == Kind::Pair) {
            return;
        }
        match transport::virtual_pair_with_wake(Some(self.loop_wake.callback())) {
            Ok((a, b)) => {
                let first = self.tabs.len();
                for (id, link) in [(1, a), (2, b)] {
                    self.add(id, w, cx);
                    let t = &mut self.tabs[self.active];
                    t.serial.cfg.codec = codec;
                    t.log.update(cx,|l,_| l.sim_mut().codec = codec);
                    t.serial.link = Some(link);
                }
                self.active = first;
                self.pane = None;
            }
            Err(e) => {
                if self.tabs.is_empty() {
                    self.add(7, w, cx)
                }
                self.tabs[self.active].serial.notice = e.to_string();
            }
        }
    }
    pub(super) fn scan(&mut self, cx: &mut Context<Self>) {
        if !self.discovery_scan.begin() {
            return;
        }
        cx.spawn(async move |weak, cx| {
            let result = cx.background_spawn(async { transport::enumerate() }).await;
            let _ = weak.update(cx, |s, cx| {
                // Coalesce changes during enumeration. Schedule before any early return.
                let rescan = s.discovery_scan.finish() && !s.exiting;
                if rescan { s.scan(cx); }
                let mut refresh = false;
                match result {
                    Ok(list) => {
                        let changed = list != s.devices || s.discovery != Discovery::Ready;
                        let mut reopen = Vec::new();
                        s.discovery = Discovery::Ready;
                        for (i, t) in s.tabs.iter_mut().enumerate() {
                            let port = &mut t.serial;
                            if port.kind != Kind::Physical { continue; }
                            if !port.bound && port.link.is_none() {
                                refresh |= discovery::select_present(&mut port.selected, &mut port.waiting, &list);
                            }
                            if let (Some(saved), Some(dev)) = (port.reconnect, &port.selected) {
                                let idle = port.link.is_none() && !t.opts.closing && !s.exiting && !rescan;
                                let unchanged = saved == port.options(cx) && !port.baud.read(cx).is_composing();
                                match discovery::rejoin(dev, &list, &mut port.absent, idle, unchanged)
                                {
                                    discovery::Rejoin::Wait => {}
                                    discovery::Rejoin::Open => reopen.push(i),
                                    discovery::Rejoin::Review => {
                                        refresh = true;
                                        port.reconnect = None;
                                        port.notice = "设备或参数变化 · 请手动核对后连接".into();
                                    }
                                }
                            }
                            if t.serial.link.is_some()
                                && !t.serial.stopping
                                && t.serial
                                    .selected
                                    .as_ref()
                                    .is_some_and(|dev| !list.contains(dev))
                            {
                                t.timer = None;
                                t.serial.stop();
                                refresh = true;
                                t.serial.notice = "设备已移除或变化".into()
                            }
                        }
                        if !changed && !refresh && reopen.is_empty() {
                            return;
                        }
                        if changed {
                            for t in &mut s.tabs {
                                if let Some(dev) = &t.serial.selected
                                    && t.serial.link.is_none()
                                    && t.serial.reconnect.is_none()
                                    && !s.devices.contains(dev)
                                    && list.contains(dev)
                                    && t.serial.notice.starts_with("设备已移除")
                                {
                                    t.serial.notice = "设备已重新上线 · 请核对后手动连接".into();
                                }
                            }
                        }
                        s.devices = list;
                        for i in reopen {
                            // Consume the attempt. Only a successful open arms the next one.
                            s.tabs[i].serial.reconnect = None;
                            s.connect_tab(i, cx);
                        }
                    }
                    Err(e) => {
                        let state = Discovery::Failed(format!("枚举失败 · {e}"));
                        if s.discovery == state {
                            return;
                        }
                        s.devices.clear();
                        s.discovery = state;
                    }
                }
                s.regions.connection(true, cx);
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn connect(&mut self, cx: &mut Context<Self>) {
        self.tabs[self.active].serial.absent = false;
        self.tabs[self.active].serial.reconnect = None;
        self.connect_tab(self.active, cx)
    }
    fn connect_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let t = &self.tabs[index];
        if t.serial.kind != Kind::Physical || t.serial.link.is_some() {
            return;
        }
        let Some(d) = t.serial.selected.clone().filter(|d| self.unique_device(d)) else {
            return;
        };
        let cfg = t.serial.options(cx);
        if !cfg.valid() || t.serial.baud.read(cx).is_composing() {
            return;
        }
        let busy = self.tabs.iter().any(|other| {
            other.serial.link.is_some()
                && other
                    .serial
                    .selected
                    .as_ref()
                    .is_some_and(|x| x.number == d.number)
        });
        let recent_close = self.recent_closed.is_recent(&d.instance, Instant::now());
        let wake = self.loop_wake.callback();
        let t = &mut self.tabs[index];
        if busy {
            t.serial.notice = "端口被其他会话占用，请先断开该会话".into()
        } else {
            match Link::open_with_options(d, cfg, recent_close, Some(wake)) {
                Ok(link) => {
                    t.timer = None;
                    t.feedback = Default::default();
                    t.serial.cfg = cfg;
                    t.serial.link = Some(link);
                    t.serial.notice = "正在打开…".into();
                    self.loop_wake.notify();
                }
                Err(e) => t.serial.notice = format!("无法启动连接 · {e}"),
            }
        }
        cx.notify()
    }
    pub(super) fn open_rail(&mut self, cx: &mut Context<Self>) {
        self.collapsed = false;
        self.zen = false;
        cx.notify();
    }
    pub(super) fn connection(&mut self, cx: &mut Context<Self>) {
        self.connection_at(self.active, cx)
    }
    pub(super) fn connection_at(&mut self, index: usize, cx: &mut Context<Self>) {
        let t = &mut self.tabs[index];
        t.automation.stop("会话断开 · 自动化停止");
        t.opts.file.cancel();
        t.serial.reconnect = None;
        t.serial.absent = false;
        t.timer = None;
        t.feedback = Default::default();
        if t.serial.kind == Kind::Demo {
            t.term.interrupt(cx);
            t.trice.disconnect();
            t.log.clone().update(cx, |l, cx| {
                t.flush_rx(l);
                l.publish();
                let sim = l.sim_mut();
                sim.connected = !sim.connected;
                sim.connected_at = sim.connected.then(Instant::now);
                if sim.connected {
                    sim.reset_colors();
                    sim.monitor.connected([sim.rx, sim.tx], sim.row_count());
                    sim.watch.connection(true);
                } else {
                    sim.monitor
                        .disconnected([sim.rx, sim.tx], sim.row_count(), None);
                    sim.watch.connection(false);
                }
                sim.rate = [0; 2];
                cx.notify()
            })
        } else if t.serial.link.is_some() {
            t.serial.stop();
            t.serial.notice = "正在断开…".into();
            self.loop_wake.notify();
        } else {
            self.collapsed = false;
            self.zen = false
        }
        cx.notify()
    }
}
fn stamp(when: SystemTime) -> u64 {
    when.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
impl Tab {
    pub(super) fn ready(&self, cx: &App) -> bool {
        self.serial.pending.is_none() && self.send_available(cx)
    }
    // A single in-flight write gates dispatch, not the appearance of the controls.
    pub(super) fn send_available(&self, cx: &App) -> bool {
        self.relay.is_none() && !self.automation.active() && self.log.read(cx).sim().connected
            && !self.opts.file.running
            && !self.serial.stopping
            && !self.serial.link.as_ref().is_some_and(Link::break_pending)
            && (self.serial.kind == Kind::Demo || self.serial.link.is_some())
    }
    pub(super) fn encode(&self, text: &str, hex: bool, end: usize) -> Result<Vec<u8>, String> {
        Self::encoded(text, hex, end, self.serial.cfg.codec)
    }
    pub(super) fn encoded(text: &str, hex: bool, end: usize, codec: u8) -> Result<Vec<u8>, String> {
        let data = payload(text, hex, end)?;
        if hex {
            return Ok(data);
        }
        match codec {
            1 if !data.is_ascii() => Err("ASCII 无法表示非英文字符".into()),
            2 => {
                let (out, _, bad) =
                    encoding_rs::GBK.encode(std::str::from_utf8(&data).map_err(|_| "文本无效")?);
                if bad {
                    Err("存在 GBK 无法表示的字符".into())
                } else {
                    Ok(out.into_owned())
                }
            }
            _ => Ok(data),
        }
    }
    pub(super) fn queue(
        &mut self,
        entry: Entry,
        source: Source,
        bytes: Result<Vec<u8>, String>,
        checked: bool,
        cx: &mut Context<Console>,
    ) {
        let idx = source as usize;
        match bytes {
            Ok(data)
                if self.ready(cx)
                    && self
                        .serial
                        .link
                        .as_ref()
                        .is_some_and(|l| l.send(data.clone())) =>
            {
                if !matches!(source, Source::Draft)
                    || self.feedback[idx].as_ref().is_some_and(|(_, r, _)| r.is_err())
                {
                    self.feedback[idx] = None;
                }
                if self.term.active && matches!(source, Source::Command) {
                    let codec = self.serial.cfg.codec;
                    self.term.view.update(cx, |v, cx| {
                        v.feed_local_echo(&data, codec);
                        cx.notify();
                    });
                }
                self.serial.pending = Some(Pending {
                    rule: false,
                    bridge: false,
                    demo: false,
                    terminal_label: None,
                    source,
                    entry,
                    data,
                    checked,
                    started: Instant::now(),
                })
            }
            other => {
                let msg = other
                    .err()
                    .unwrap_or_else(|| "未发送 · 端口忙或已断开".into());
                if matches!(source, Source::Timer) {
                    self.timer = None;
                    self.serial.notice = msg.clone()
                }
                self.feedback[idx] = Some((Instant::now(), Err(msg), Some(entry)))
            }
        }
        cx.notify()
    }
    pub(super) fn queue_rule(&mut self, data: Vec<u8>) -> bool {
        if (!self.automation.active() && self.relay.is_none()) || self.serial.stopping || self.serial.pending.is_some()
            || self.opts.file.running || self.timer.is_some()
            || !self.serial.link.as_ref().is_some_and(|l| l.send(data.clone()))
        {
            return false;
        }
        self.serial.pending = Some(Pending {
            rule: true, bridge: self.relay.is_some(), demo: false, source: Source::Timer, entry: (String::new(), true, 3),
            terminal_label: None,
            data, checked: false, started: Instant::now(),
        });
        true
    }
    pub(super) fn queue_terminal(&mut self, data: Vec<u8>, terminal_label: Option<String>) -> bool {
        if self.serial.stopping
            || self.serial.pending.is_some()
            || self.opts.file.running
            || !self.serial.link.as_ref().is_some_and(|l| l.send(data.clone()))
        {
            return false;
        }
        self.serial.pending = Some(Pending {
            rule: false,
            bridge: false,
            demo: true,
            terminal_label,
            source: Source::Timer,
            entry: (String::new(), true, 3),
            data,
            checked: false,
            started: Instant::now(),
        });
        true
    }
    pub(super) fn queue_sample(&mut self,line:String,cx:&mut Context<Console>){
        if self.serial.kind!=Kind::Pair || self.port!=2 || !self.ready(cx){return}
        let wire=format!("{line}\r\n").into_bytes();
        self.queue((line,false,0),Source::Timer,Ok(wire),false,cx);
        if let Some(p)=&mut self.serial.pending{p.demo=true;}
    }
    pub(super) fn flush_rx(&mut self, log: &mut Lab) {
        self.finish_rx(log, false);
    }
    fn finish_rx(&mut self, log: &mut Lab, complete: bool) {
        if !self.serial.rx.is_empty() {
            log.record_part(
                self.serial.first,
                false,
                std::mem::take(&mut self.serial.rx),
                complete,
            );
        }
    }
    pub(super) fn receive(&mut self, log: &mut Lab, ms: u64, data: Vec<u8>) {
        let line_break = log.sim().line_break;
        let watch = &mut log.sim_mut().watch;
        let at = watch.clock.take().unwrap_or_else(Instant::now);
        if let Some(relay) = &mut self.relay {relay.accept(at, &data);}
        self.automation.receive(at, &data);
        self.opts.file.on_rx(&data);
        self.trice.receive(ms, &data);
        if matches!(self.opts.frame, 1 | 3 | 4)
            && ms.saturating_sub(self.opts.last_rx) >= self.opts.gap
        {
            self.finish_rx(log, self.opts.frame == 1);
        }
        log.sim_mut().watch.raw(ms, at, &data);
        self.opts.last_rx = ms;
        self.serial.last = Instant::now();
        if self.opts.frame >= 3 {
            // Preserve noise and partial frames too. Never discard bytes during resync.
            for b in data {
                if self.serial.rx.is_empty() {
                    self.serial.first = ms;
                }
                let buf = &mut self.serial.rx;
                buf.push(b);
                // A trailer wins when it is also a header (e.g. 7E ... 7E).
                let complete = buf.ends_with(&self.opts.tail)
                    && (self.opts.frame == 3
                        || (buf.starts_with(&self.opts.head)
                            && buf.len() >= self.opts.head.len() + self.opts.tail.len()));
                if complete {
                    self.finish_rx(log, true);
                } else if self.opts.frame == 4
                    && buf.ends_with(&self.opts.head)
                    && buf.len() > self.opts.head.len()
                {
                    let header = buf.split_off(buf.len() - self.opts.head.len());
                    self.flush_rx(log);
                    self.serial.first = ms;
                    self.serial.rx = header;
                } else if buf.len() >= serial_core::WIDE {
                    self.flush_rx(log);
                }
            }
            return;
        }
        let mut rest = data.as_slice();
        while !rest.is_empty() {
            if self.serial.rx.is_empty() {
                self.serial.first = ms
            }
            let cap = if self.opts.frame == 2 {
                self.opts.length
            } else {
                serial_core::WIDE
            };
            let take = rest.len().min(cap - self.serial.rx.len());
            self.serial.rx.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            let buf = &mut self.serial.rx;
            let end = if self.opts.frame != 0 {
                if buf.len() == cap { cap } else { 0 }
            } else if buf.len() >= serial_core::WIDE {
                super::codec::boundary(buf, log.sim().codec)
            } else {
                serial_core::last_line_end(buf, line_break).unwrap_or(0)
            };
            if end > 0 {
                let tail = buf.split_off(end);
                self.finish_rx(log, self.opts.frame == 2);
                self.serial.rx = tail;
                self.serial.first = ms;
            }
        }
    }
    pub(super) fn poll_port(
        &mut self,
        layout: &SavedLayout,
        recent_closed: &mut RecentClose,
        cx: &mut Context<Console>,
    ) {
        let idle = self.opts.frame != 2
            && self.serial.last.elapsed() >= Duration::from_millis(self.opts.gap);
        if self.serial.kind == Kind::Demo && idle && !self.serial.rx.is_empty() {
            self.log.clone().update(cx, |l, _| {
                let before = l.sim().rx + l.sim().tx;
                self.finish_rx(l, self.opts.frame == 1);
                l.publish();
                self.refresh.pending += l.sim().rx + l.sim().tx - before;
            });
        }
        let Some(link) = self.serial.link.as_ref() else {
            return;
        };
        let mut events = Vec::new();
        let mut bytes = 0;
        // Keep the 64 KiB per-poll byte budget, but allow dense short reads to drain.
        for _ in 0..512 {
            let event = match link.try_event() {
                Ok(e) => e,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => Event::End("通信线程异常退出".into()),
            };
            let done = matches!(event, Event::End(_));
            if let Event::Rx(_, data) = &event {
                bytes += data.len()
            }
            events.push(event);
            if done || bytes >= 65536 {
                break;
            }
        }
        if events.is_empty() && (self.serial.rx.is_empty() || !idle) {
            return;
        }

        // A file packet receipt only changes progress. Errors and final receipts remain immediate.
        let mut control = events
            .iter()
            .any(|e| matches!(e, Event::Open | Event::Line(..) | Event::End(_)));
        let mut term_rx = Vec::new();
        let mut passive_len = 0;
        let mut term_disconnected = false;
        let mut terminal_status = None;
        // Open and the peer's first query can arrive in the same poll.
        // A busy session must not release queued replies when a job ends mid-batch.
        let can_reply = self.terminal_available(cx) || matches!(events.first(), Some(Event::Open));
        self.log.clone().update(cx, |l, _| {
            let before = l.sim().rx + l.sim().tx;
            for event in events {
                match event {
                    Event::Open => {
                        if !self.serial.stopping {
                            if let Some(dev) = &self.serial.selected {
                                recent_closed.clear(&dev.instance);
                            }
                            self.serial.faults = [0; 5];
                            self.serial.boundaries = 0;
                            self.serial.bound = true;
                            self.serial.notice.clear();
                            let s = l.sim_mut();
                            s.reset_colors();
                            s.connected = true;
                            s.started = Instant::now();
                            s.connected_at = Some(s.started);
                            s.monitor.connected([s.rx, s.tx], s.row_count());
                            s.watch.connection(true);
                            s.codec = self.opts.display.unwrap_or(self.serial.cfg.codec);
                            if self.serial.kind == Kind::Physical {
                                self.serial.arm_reconnect();
                                self.serial.remember = true;
                                let mut saved = layout.get();
                                saved.defaults = PortConfig {
                                    dtr: 0,
                                    rts: 0,
                                    ..self.serial.cfg
                                };
                                layout.set(saved)
                            }
                        }
                    }
                    Event::BreakComplete(ms) => {
                        terminal_status = Some(format!("Break 已完成 · {ms} ms"));
                        control = true;
                    }
                    Event::Line(at, fault) => {
                        if let Some(relay) = &mut self.relay {relay.error = Some("线路异常");}
                        self.automation.stop("线路异常 · 自动化停止");
                        self.flush_rx(l);
                        for (i, n) in self.serial.faults.iter_mut().enumerate() {
                            *n += u64::from(fault.bits() & (1 << i) != 0);
                        }
                        self.serial.boundaries += 1;
                        let s = l.sim_mut();
                        s.watch.interrupt();
                        s.monitor.interrupt();
                        if let Some(r) = &mut s.recorder {
                            r.line_event(stamp(at), fault.bits());
                        }
                        let reason = if fault.overflow() {
                            "可能丢失数据，数量未知"
                        } else {
                            "已分隔接收流"
                        };
                        let mut msg = format!("{} · {reason} · 继续接收", fault.description());
                        if self.trice.enabled {
                            self.trice.disable();
                            self.trice.stopped = "线路异常 · 请保存并清空后重新采集".into();
                            msg.push_str(" · Trice 采集已停止");
                        }
                        s.monitor.alert("线路异常", msg.clone());
                        l.status = msg;
                    }
                    Event::Rx((at, t), data) => {
                        term_rx.extend_from_slice(&data);
                        if self.term.active && t < self.term.input_since {
                            passive_len = term_rx.len();
                        }
                        l.sim_mut().watch.clock = Some(t);
                        self.receive(l, stamp(at), data);
                        if self.serial.datagram() {self.finish_rx(l, true);}
                    }
                    Event::Written((at, t), n) => {
                        self.flush_rx(l);
                        if let Some((data, complete)) = self.opts.file.receipt(n) {
                            if n != 0 {
                                l.sim_mut().watch.clock = Some(t);
                                l.record(stamp(at), true, data);
                            }
                            self.opts.file.ack(n, complete);
                            control |= !self.opts.file.running;
                            if !complete {
                                self.serial.reconnect = None;
                                self.serial.stop();
                            }
                        } else if let Some(Pending {
                            demo, rule, bridge,
                            terminal_label,
                            source,
                            entry,
                            mut data,
                            checked,
                            ..
                        }) = self.serial.pending.take()
                        {
                            control = true;
                            let complete = n == data.len();
                            if let Some(label) = terminal_label {
                                terminal_status = Some(if complete {
                                    format!("已写入 · {label}")
                                } else {
                                    format!("{label} · 仅写入 {n}/{} B", data.len())
                                });
                            }
                            if bridge {
                                if let Some(relay) = &mut self.relay { relay.written(n, complete); }
                            } else if rule {
                                self.automation.written(t, complete);
                            }
                            let history = if demo || rule {None} else if checked {
                                practical::wire_entry(&data).ok()
                            } else {
                                Some(entry.clone())
                            };
                            data.truncate(n);
                            let ms = stamp(at);
                            if n != 0 {
                                l.sim_mut().watch.clock = Some(t);
                                l.record(ms, true, data);
                            }
                            if complete {
                                if let Some(h) = history {
                                    self.history.retain(|(e, _, _)| e != &h);
                                    self.history.insert(0, (h, simulation::clock_text(ms), n));
                                    self.history.truncate(32);
                                    touch_history(&mut self.opts);
                                }
                                if !matches!(source, Source::Timer) {
                                    self.feedback[source as usize] = Some((
                                        Instant::now() + Duration::from_secs(3),
                                        Ok(n),
                                        Some(entry),
                                    ))
                                }
                            } else {
                                self.timer = None;
                                self.serial.stop()
                            }
                        }
                    }
                    Event::End(msg) => {
                        term_disconnected = true;
                        if self.serial.link.as_ref().is_some_and(Link::break_pending) {
                            terminal_status = Some(format!("Break 未确认 · {msg}"));
                        } else if let Some(label) = self.serial.pending.as_ref()
                            .and_then(|p| p.terminal_label.as_ref())
                        {
                            terminal_status = Some(format!("{label} · 写入未确认"));
                        } else if !self.term.tx.is_empty() {
                            terminal_status = Some("连接已断开 · 待发送队列已清空".into());
                        }
                        self.automation.stop("通信中断 · 已停止，请核对末次写入");
                        let expected = self.serial.stopping
                            && msg == "已断开"
                            && self.serial.pending.is_none()
                            && !self.serial.notice.starts_with("设备已");
                        self.trice.disconnect();
                        self.flush_rx(l);
                        self.timer = None;
                        let had_file_pending = self.opts.file.pending.take().is_some();
                        self.opts.file.pending_frame = None;
                        if had_file_pending {
                            self.serial.reconnect = None;
                        }
                        if self.opts.file.running {
                            if had_file_pending {
                                self.opts.file.finish("末包未确认 · 已停止");
                            } else {
                                self.opts.file.finish("连接已断开");
                            }
                        }
                        if msg.contains("溢出") {
                            self.serial.boundaries += 1;
                            if let Some(r) = &mut l.sim_mut().recorder {
                                r.line_event(stamp(SystemTime::now()), 0);
                            }
                        }
                        let w = self.serial.water();
                        self.serial.peak = transport::Water {
                            bytes: 0,
                            events: 0,
                            ..w
                        };
                        self.serial.link = None;
                        self.serial.stopping = false;
                        if expected
                            && let Some(dev) = &self.serial.selected
                        {
                            recent_closed.record(&dev.instance, Instant::now());
                        } else if let Some(dev) = &self.serial.selected {
                            recent_closed.clear(&dev.instance);
                        }
                        if self.serial.reconnect.is_some()
                            && (self.serial.pending.is_some()
                                || msg.contains("部分写入")
                                || msg.contains("溢出"))
                        {
                            self.serial.reconnect = None;
                        }
                        if self.serial.pending.as_ref().is_some_and(|p| p.bridge)
                            && let Some(relay) = &mut self.relay {
                            relay.error = Some("末笔桥接写入未确认");
                        }
                        self.serial.notice = if self.serial.pending.take().is_some() {
                            format!("写入未确认 · {msg}")
                        } else if msg == "已断开" && self.serial.notice.starts_with("设备已")
                        {
                            self.serial.notice.clone()
                        } else {
                            if msg.contains("os error 5") || msg.contains("os error 32") {
                                format!("端口被占用或权限不足 · {msg}")
                            } else {
                                msg
                            }
                        };
                        let s = l.sim_mut();
                        if s.connected {
                            s.monitor.disconnected(
                                [s.rx, s.tx],
                                s.row_count(),
                                (!expected).then(|| self.serial.notice.clone()),
                            );
                        } else if !expected {
                            s.monitor.alert("打开失败", self.serial.notice.clone());
                        }
                        s.connected = false;
                        s.watch.connection(false);
                        s.connected_at = None;
                        s.rate = [0; 2];
                    }
                }
            }
            if self.opts.frame != 2
                && self.serial.last.elapsed() >= Duration::from_millis(self.opts.gap)
            {
                self.finish_rx(l, self.opts.frame == 1)
            }
            l.publish();
            self.refresh.pending += (l.sim().rx + l.sim().tx).saturating_sub(before);
        });
        if let Some(msg) = terminal_status {
            self.term.status(msg, cx);
        }
        if !term_rx.is_empty() && (self.term.active || !self.trice.enabled) {
            let codec = self.log.read(cx).sim().codec;
            let active = self.term.active;
            let replies = self.term.view.update(cx, |v, cx| {
                // RX queued before activation can still update scrollback, never the wire.
                if passive_len != 0 {
                    let _ = v.feed_rx(&term_rx[..passive_len], codec);
                    v.term.interrupt_input();
                }
                let r = v.feed_rx(&term_rx[passive_len..], codec);
                if active {
                    cx.notify();
                }
                r
            });
            let can_reply = can_reply && self.terminal_available(cx);
            self.term.tx.accept_replies(replies, can_reply, term_disconnected);
        }
        if term_disconnected {
            // End can share a poll with the final RX. Clear after rendering that tail.
            self.term.interrupt(cx);
            return cx.notify();
        }
        if !self.term.tx.is_empty() {
            self.pump_terminal(Instant::now(), cx);
        }
        if control {
            cx.notify()
        }
    }
}

#[cfg(test)]
mod recent_close_tests {
    use super::RecentClose;
    use std::time::{Duration, Instant};

    #[test]
    fn recent_close_tracks_instance_across_tabs_within_window() {
        let mut tracker = RecentClose::default();
        let t0 = Instant::now();
        tracker.record("USB\\VID_1A86&PID_55D5\\0001", t0);

        assert!(tracker.is_recent("USB\\VID_1A86&PID_55D5\\0001", t0 + Duration::from_millis(50)));
        assert!(!tracker.is_recent("USB\\VID_1A86&PID_55D5\\0001", t0 + Duration::from_millis(300)));
        assert!(!tracker.is_recent("USB\\VID_1A86&PID_55D5\\0002", t0 + Duration::from_millis(50)));
        assert!(!tracker.is_recent("", t0 + Duration::from_millis(10)));

        tracker.clear("USB\\VID_1A86&PID_55D5\\0001");
        assert!(!tracker.is_recent("USB\\VID_1A86&PID_55D5\\0001", t0 + Duration::from_millis(50)));
    }
}
