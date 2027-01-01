//! Coordination is scoped to a window. Routing is keyed by session identity, never tab index.
use super::*;
use automation::Plan;
use std::collections::VecDeque;
use transport::network::Endpoint;

#[derive(PartialEq, Clone)]
pub struct Target {
    pub id: EntityId,
    pub opened: Instant,
    pub codec: u8,
    pub name: String,
}
impl Target {
    fn matches(&self, t: &Tab, cx: &App) -> bool {
        let s = t.log.read(cx).sim();
        self.id == t.log.entity_id()
            && s.connected
            && s.connected_at == Some(self.opened)
            && t.serial.link.is_some()
            && !t.serial.stopping
            && !t.opts.closing
    }
}
fn target(t: &Tab, cx: &App) -> Result<Target, String> {
    if !t.ready_for_task(cx)
        || t.serial.link.is_none()
        || t.timer.is_some()
        || t.pending.is_some()
        || t.opts.closing
    {
        return Err(format!("{} 未连接或正在发送", t.target()));
    }
    let mut name = t.target();
    if let Some((_, a)) = &t.serial.network
        && let Some(peer) = a.peer.get()
    {
        name.push_str(&format!(" · {peer}"))
    }
    Ok(Target {
        id: t.log.entity_id(),
        opened: t.log.read(cx).sim().connected_at.ok_or("连接已变化")?,
        codec: t.serial.cfg.codec,
        name,
    })
}

pub struct Buffer {
    since: Instant,
    enabled: bool,
    queue: VecDeque<Vec<u8>>,
    queued: usize,
    pub error: Option<&'static str>,
    pub accepted: usize,
    pub delivered: usize,
    limit: usize,
}
impl Buffer {
    fn new(enabled: bool, limit: usize, since: Instant) -> Self {
        Self {
            since,
            enabled,
            queue: VecDeque::new(),
            queued: 0,
            error: None,
            accepted: 0,
            delivered: 0,
            limit,
        }
    }
    pub fn accept(&mut self, at: Instant, data: &[u8]) {
        if !self.enabled || at < self.since || self.error.is_some() || self.accepted == self.limit {
            return;
        }
        if data.len() > self.limit - self.accepted {
            self.error = Some("本批超过剩余限额，未拆分转发");
            return;
        }
        if self.queue.len() >= 256 || self.queued + data.len() > 256 * 1024 {
            self.error = Some("桥接积压，已停止");
            return;
        }
        self.queue.push_back(data.to_vec());
        self.queued += data.len();
        self.accepted += data.len();
    }
    fn pop(&mut self, datagram: bool) -> Option<Vec<u8>> {
        let mut data = self.queue.pop_front()?;
        while !datagram
            && self
                .queue
                .front()
                .is_some_and(|v| v.len() + data.len() <= 8192)
        {
            data.extend(self.queue.pop_front().unwrap())
        }
        self.queued -= data.len();
        Some(data)
    }
    fn stop_accepting(&mut self) {
        self.enabled = false;
        self.queue.clear();
        self.queued = 0;
    }
    pub fn written(&mut self, n: usize, ok: bool) {
        self.delivered += n;
        if !ok {
            self.error = Some("部分写入，未重发");
        }
    }
}
#[derive(PartialEq, Clone)]
pub enum Preview {
    Socket(Endpoint),
    Forward([Target; 2], bool, usize),
    Tests(Vec<Target>, String, String),
}
pub struct Form {
    pub local: Entity<InputState>,
    pub remote: Entity<InputState>,
    pub limit: Entity<InputState>,
    pub script: Entity<TextareaState>,
    pub timeout: Entity<InputState>,
}
#[derive(serde::Serialize)]
pub struct Report {
    #[serde(skip)]
    pub target: Target,
    pub name: String,
    pub outcome: String,
    pub writes: usize,
    pub matches: usize,
    pub timeouts: usize,
    pub percentiles_ms: Option<[f64; 3]>,
    pub steps: Vec<automation::StepResult>,
    pub complete: bool,
}
impl Report {
    fn new(t: Target) -> Self {
        Self {
            name: t.name.clone(),
            target: t,
            outcome: "准备测试".into(),
            writes: 0,
            matches: 0,
            timeouts: 0,
            percentiles_ms: None,
            steps: vec![],
            complete: false,
        }
    }
    fn update(&mut self, t: &mut Tab) {
        let a = &mut t.automation;
        self.steps.append(&mut a.results);
        self.writes = a.stats.writes;
        self.matches = a.stats.matches;
        self.timeouts = a.stats.timeouts;
        self.percentiles_ms = (a.stats.matches != 0).then_some(a.stats.p);
        self.outcome = a.note.clone();
        self.complete = !a.active();
    }
}
#[derive(Default)]
pub struct Hub {
    pub form: Option<Form>,
    pub page: usize,
    pub mode: usize,
    pub duplex: bool,
    pub selected: Vec<EntityId>,
    pub preview: Option<Preview>,
    pub note: String,
    pub route: Option<[Target; 2]>,
    stopping: Option<String>,
    pub batch: bool,
    pub results_view: bool,
    pub reports: Vec<Report>,
    pub exporting: bool,
    pub timeline: Vec<Row>,
    pub marks: Vec<usize>,
    pub offset: usize,
    pub diff_page: usize,
}
impl Hub {
    pub fn running(&self) -> bool {
        self.route.is_some() || self.batch
    }
    pub fn reset_preview(&mut self) {
        self.preview = None;
        self.note.clear()
    }
}
impl Console {
    pub(super) fn joint_preview(&self, cx: &App) -> Result<(Preview, String), String> {
        let h = &self.joint;
        let f = h.form.as_ref().unwrap();
        if h.page == 0 {
            if self.tabs.len() >= 4 {
                return Err("最多四路会话，请先关闭一路".into());
            }
            let ep = Endpoint::parse(
                h.mode,
                &f.local.read(cx).value(),
                &f.remote.read(cx).value(),
            )?;
            return Ok((
                Preview::Socket(ep),
                format!("{} · {}", ep.name(), ep.description()),
            ));
        }
        if h.running() || h.exporting {
            return Err("请先结束当前联调任务".into());
        }
        let chosen = h
            .selected
            .iter()
            .map(|id| {
                self.tabs
                    .iter()
                    .find(|t| t.log.entity_id() == *id)
                    .ok_or("目标已关闭".into())
                    .and_then(|t| target(t, cx))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if h.page == 1 {
            let [a, b] = chosen.as_slice() else {
                return Err("请按顺序选择来源和目标".into());
            };
            if a.id == b.id
                || chosen.iter().all(|v| {
                    self.tabs
                        .iter()
                        .any(|t| t.log.entity_id() == v.id && t.serial.kind == ports::Kind::Pair)
                })
            {
                return Err("不能连接同一路或一对已直连的虚拟端口".into());
            }
            let session = |v: &Target| {
                self.tabs
                    .iter()
                    .find(|t| t.log.entity_id() == v.id)
                    .unwrap()
            };
            if let (Some((_, x)), Some((_, y))) =
                (&session(a).serial.network, &session(b).serial.network)
                && session(a).serial.datagram() == session(b).serial.datagram()
                && x.paired_with(y)
            {
                return Err("两端已直连，桥接会形成回环".into());
            }
            let limit = f
                .limit
                .read(cx)
                .value()
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|v| (1..=16_777_216).contains(v))
                .ok_or("单向限额为 1–16777216 B")?;
            return Ok((
                Preview::Forward([a.clone(), b.clone()], h.duplex, limit),
                format!(
                    "{} {} {} · 每方向最多 {limit} B",
                    a.name,
                    if h.duplex { "↔" } else { "→" },
                    b.name
                ),
            ));
        }
        if chosen.is_empty() {
            return Err("请至少选择一个会话".into());
        }
        let script = f.script.read(cx).value().to_string();
        let timeout = f.timeout.read(cx).value().to_string();
        if f.script.read(cx).is_composing() {
            return Err("请先完成输入".into());
        }
        let mut lines = vec![];
        for t in &chosen {
            let plan = Plan::script(&script, &timeout, t.codec)?;
            let b = plan.preview()?;
            lines.push(format!(
                "{} · 最多 {} 次 · 首包示例 {} B\n{}{}",
                t.name,
                plan.max_sends(),
                b.len(),
                ui::hexstr(&b[..b.len().min(36)]),
                if b.len() > 36 { " …" } else { "" }
            ));
        }
        Ok((Preview::Tests(chosen, script, timeout), lines.join("\n")))
    }
    pub(super) fn start_joint(
        &mut self,
        p: Preview,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.joint.reset_preview();
        match p {
            Preview::Socket(ep) => {
                let id = (3..=6)
                    .find(|id| !self.tabs.iter().any(|t| t.port == *id))
                    .ok_or("没有空闲网络会话")?;
                let wake = self.loop_wake.clone();
                let (link, addr) = ep
                    .open(Some(Arc::new(move || wake.notify())))
                    .map_err(|e| e.to_string())?;
                self.add(id, w, cx);
                let t = &mut self.tabs[self.active];
                t.serial.auto_reconnect = false;
                t.serial.network = Some((ep, addr));
                t.serial.link = Some(link);
                t.serial.notice = ep.description();
                t.opts.section = 9;
                self.pane = Some(Pane::Tools);
                self.collapsed = false;
                self.joint.note = format!("已新建 {} · 请查看左侧状态", t.target());
            }
            Preview::Forward(pair, both, limit) => {
                let now = Instant::now();
                for (i, t) in pair.iter().enumerate() {
                    let tab = self
                        .tabs
                        .iter_mut()
                        .find(|a| a.log.entity_id() == t.id)
                        .unwrap();
                    tab.relay = Some(Buffer::new(i == 0 || both, limit, now));
                }
                self.joint.note = format!("桥接中 · 每方向最多 {limit} B");
                self.joint.route = Some(pair);
            }
            Preview::Tests(targets, script, timeout) => {
                // Prepare all workers before installing any of them. Only a subsequent UI tick may dispatch.
                let mut prepared = vec![];
                for t in targets {
                    let plan = Plan::script(&script, &timeout, t.codec)?;
                    let mut a = automation::Session::default();
                    a.start(plan, self.loop_wake.clone())?;
                    prepared.push((t, a));
                }
                self.joint.reports.clear();
                for (t, a) in prepared {
                    self.tabs
                        .iter_mut()
                        .find(|v| v.log.entity_id() == t.id)
                        .unwrap()
                        .automation = a;
                    self.joint.reports.push(Report::new(t))
                }
                self.joint.batch = true;
                self.joint.results_view = true;
                self.joint.note = "批量测试中".into();
            }
        }
        self.loop_wake.notify();
        self.regions.batch(cx);
        cx.notify();
        Ok(())
    }
    pub(super) fn stop_joint(&mut self, cx: &mut Context<Self>) {
        if self.joint.route.is_some() {
            self.end_route("已停止桥接", cx);
        }
        if self.joint.batch {
            for report in self.joint.reports.iter().filter(|r| !r.complete) {
                if let Some(t) = self
                    .tabs
                    .iter_mut()
                    .find(|t| report.target.id == t.log.entity_id())
                {
                    t.automation.stop("已取消后续发送");
                }
            }
            self.pump_joint(true, cx)
        }
    }
    fn end_route(&mut self, reason: &str, cx: &mut Context<Self>) {
        // Pending writes retain their original owner. Do not accept, dispatch,
        // or let another sender take over until the last receipt or disconnect.
        if self.tabs.iter().any(|t| t.relay.is_some() && t.serial.pending.is_some()) {
            for t in &mut self.tabs {
                if let Some(b) = &mut t.relay {
                    b.stop_accepting();
                }
            }
            self.joint.stopping = Some(reason.into());
            self.joint.note = format!("{reason} · 等待末笔写入回执");
            cx.notify();
            return;
        }
        let mut messages = vec![reason.to_string()];
        for t in &mut self.tabs {
            if let Some(b) = t.relay.take() {
                messages.push(format!(
                    "{} · 接纳 {} B · 已写 {} B{}",
                    t.target(),
                    b.accepted,
                    b.delivered,
                    b.error.map_or_else(String::new, |e|format!(" · {e}"))
                ));
            }
        }
        self.joint.stopping = None;
        self.joint.route = None;
        self.joint.note = messages.join("\n");
        self.regions.batch(cx);
        cx.notify()
    }
    fn forward(&mut self) -> Result<(), &'static str> {
        let pair = self.joint.route.as_ref().unwrap();
        for i in 0..2 {
            let dst = self
                .tabs
                .iter()
                .position(|t| t.log.entity_id() == pair[1 - i].id)
                .unwrap();
            if self.tabs[dst].serial.pending.is_some() {
                continue;
            }
            let datagram = self.tabs[dst].serial.datagram();
            let src = self
                .tabs
                .iter_mut()
                .find(|t| t.log.entity_id() == pair[i].id)
                .unwrap();
            if let Some(data) = src.relay.as_mut().unwrap().pop(datagram)
                && !self.tabs[dst].queue_rule(data)
            {
                return Err("提交失败，已停止桥接");
            }
        }
        Ok(())
    }
    pub(super) fn pump_joint(&mut self, refresh: bool, cx: &mut Context<Self>) {
        if self.joint.stopping.is_some() {
            if !self.tabs.iter().any(|t| t.relay.is_some() && t.serial.pending.is_some()) {
                let reason = self.joint.stopping.take().unwrap();
                self.end_route(&reason, cx);
            }
            return;
        }
        if let Some(pair) = &self.joint.route {
            let mut full = false;
            for ep in pair {
                let Some(t) = self.tabs.iter().find(|t| ep.matches(t, cx)) else {
                    return self.end_route("连接变化，桥接已停止", cx);
                };
                let b = t.relay.as_ref().unwrap();
                if let Some(error) = b.error {
                    return self.end_route(error, cx);
                }
                full |= b.delivered >= b.limit;
            }
            if full {
                return self.end_route("达到单向限额，桥接已停止", cx);
            }
            if let Err(e) = self.forward() {
                return self.end_route(e, cx);
            }
        }
        if self.joint.batch {
            for r in self.joint.reports.iter_mut().filter(|r| !r.complete) {
                if let Some(t) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.log.entity_id() == r.target.id)
                {
                    if !r.target.matches(t, cx) {
                        t.automation.stop("连接已变化，测试中止")
                    }
                    r.update(t)
                } else {
                    r.complete = true;
                    r.outcome = "会话已关闭".into()
                }
            }
            if self.joint.reports.iter().all(|r| r.complete) {
                self.joint.batch = false;
                self.joint.note = "测试结束 · 请核对每路结果".into();
                self.regions.batch(cx);
                cx.notify()
            }
        }
        if refresh && self.pane == Some(Pane::Tools) && self.tab().opts.section == 9 {
            self.regions.status(cx)
        }
    }
}

pub struct Row {
    pub log: EntityId,
    pub generation: u64,
    pub i: usize,
    pub name: String,
    pub ms: u64,
    pub tx: bool,
    pub bytes: Vec<u8>,
}
pub fn differences(a: &[u8], b: &[u8]) -> Vec<usize> {
    (0..a.len().max(b.len()))
        .filter(|i| a.get(*i) != b.get(*i))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Buffer, Instant, differences};
    #[test]
    fn bridge_preserves_bytes_limits_and_datagrams() {
        let now = Instant::now();
        let mut a = Buffer::new(true, 6, now);
        a.accept(now - std::time::Duration::from_secs(1), b"old");
        assert_eq!(a.accepted, 0);
        a.accept(now, b"abc");
        a.accept(now, b"123");
        assert_eq!(a.pop(false).unwrap(), b"abc123");
        a.accept(now, b"never");
        assert!(a.pop(false).is_none());
        let mut b = Buffer::new(true, 6, now);
        b.accept(now, b"a");
        b.accept(now, b"bc");
        assert_eq!(b.pop(true).unwrap(), b"a");
        assert_eq!(b.pop(true).unwrap(), b"bc");
        b.accept(now, b"defg");
        assert!(b.error.is_some());
        assert!(b.pop(false).is_none());
        b.written(1, false);
        assert_eq!(b.delivered, 1);
        assert!(b.error.is_some());
    }
    #[test]
    fn one_way_ignores_reverse_and_overload_stops() {
        let t = Instant::now();
        let mut recv = Buffer::new(false, 100000, t);
        recv.accept(t, b"rx");
        assert_eq!(recv.accepted, 0);
        let mut send = Buffer::new(true, 100000, t);
        for _ in 0..257 {
            send.accept(t, b"x")
        }
        assert!(send.error.is_some());
        assert_eq!(send.accepted, 256);
    }
    #[test]
    fn stopped_bridge_keeps_only_the_pending_receipt() {
        let t = Instant::now();
        let mut buffer = Buffer::new(true, 256, t);
        buffer.accept(t, b"first");
        assert_eq!(buffer.pop(true).unwrap(), b"first");
        buffer.accept(t, b"second");
        buffer.stop_accepting();
        buffer.accept(t, b"late");
        buffer.written(5, true);
        assert_eq!((buffer.accepted, buffer.delivered), (11, 5));
        assert!(buffer.pop(false).is_none());
    }
    #[test]
    fn diff_includes_extra_bytes_and_crlf() {
        assert_eq!(differences(b"A\0\r\n", b"A\x01\r"), [1, 3]);
        assert!(differences(b"same", b"same").is_empty());
    }
}
