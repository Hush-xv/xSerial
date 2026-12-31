//! Per-session, explicitly armed automation. Only the UI owner can submit a write.
mod packet;
mod script;
pub(super) use script::StepResult;
use self::packet::{Packet, pattern_bytes, variables};
use super::{Console, Context, Tab, WakeSignal};
use regex::bytes::{Regex, RegexBuilder};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

const MAX_WRITES: usize = 10_000;
const WINDOW: usize = 8192;
pub(super) fn pattern(input: &str, codec: u8) -> Result<Regex, String> {
    if input.is_empty() || input.len() > 1024 {
        return Err("匹配内容应为 1–1024 字节".into());
    }
    let mut expr = String::new();
    let byte = |v: u8| format!(r"\x{v:02X}");
    if let Some(s) = input.strip_prefix("re:") {
        expr = s.to_owned();
    } else if let Some(s) = input.strip_prefix("hex:") {
        let s = s.split_ascii_whitespace().collect::<String>();
        if !s.is_ascii() || s.len() % 2 != 0 {
            return Err("HEX 匹配需要完整字节或 ??".into());
        }
        for i in (0..s.len()).step_by(2) {
            let pair = &s[i..i + 2];
            if pair == "??" {
                expr.push('.')
            } else {
                if !pair.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err("HEX 匹配只接受字节和 ??".into());
                }
                expr.push_str(&byte(u8::from_str_radix(pair, 16).map_err(|_| "无效 HEX")?))
            }
        }
    } else {
        let glob = input.starts_with("glob:");
        let s = input
            .strip_prefix("txt:")
            .or_else(|| input.strip_prefix("glob:"))
            .unwrap_or(input);
        for b in pattern_bytes(s, codec)? {
            match b {
                b'*' if glob => expr.push_str(".*"),
                b'?' if glob => expr.push('.'),
                _ => expr.push_str(&byte(b)),
            }
        }
    }
    let re = RegexBuilder::new(&expr)
        .unicode(false)
        .dot_matches_new_line(true)
        .size_limit(512 * 1024)
        .dfa_size_limit(512 * 1024)
        .build()
        .map_err(|e| format!("表达式无效 · {e}"))?;
    if re.is_match(b"") {
        return Err("匹配条件不能命中空串".into());
    }
    Ok(re)
}
#[derive(Clone, Copy)]
enum Jump {
    Next,
    To(usize),
    Pass,
    Fail,
}
fn jump(text: &str, count: usize, default: Jump) -> Result<Jump, String> {
    match text {
        "" => Ok(default),
        "next" => Ok(Jump::Next),
        "ok" => Ok(Jump::Pass),
        "fail" => Ok(Jump::Fail),
        s => s
            .parse::<usize>()
            .ok()
            .filter(|i| (1..=count).contains(i))
            .map(|i| Jump::To(i - 1))
            .ok_or_else(|| "跳转应为步骤号、next、ok 或 fail".into()),
    }
}
struct Step {
    delay: Option<Duration>,
    packet: Packet,
    matcher: Option<Regex>,
    yes: Jump,
    no: Jump,
}
pub(super) struct Plan {
    report: bool,
    steps: Vec<Step>,
    reply: bool,
    delay: Duration,
    timeout: Duration,
    retries: usize,
    count: usize,
}
impl Plan {
    pub fn parse(
        reply: bool,
        script: &str,
        vars: &str,
        params: [&str; 4],
        codec: u8,
    ) -> Result<Self, String> {
        if script.len() > 32768 || vars.len() > 4096 {
            return Err("规则最多 32 KiB，变量最多 4 KiB".into());
        }
        let lines = script
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        if !(1..=32).contains(&lines.len()) {
            return Err("请输入 1–32 行规则".into());
        }
        let vars = variables(vars)?;
        let mut steps = Vec::new();
        let mut total = 0;
        for (i, line) in lines.iter().enumerate() {
            let cols = line.split("=>").map(str::trim).collect::<Vec<_>>();
            if (reply && cols.len() != 2)
                || cols.len() > 4
                || cols.iter().take(2).any(|x| x.is_empty())
            {
                return Err(format!("第 {} 行格式错误，请检查 =>", i + 1));
            }
            let (send, wait) = if reply {
                (cols[1], Some(cols[0]))
            } else {
                (cols[0], cols.get(1).copied())
            };
            let locate = |e: String| format!("第 {} 行 · {e}", i + 1);
            let packet = Packet::compile(send, &vars, codec).map_err(locate)?;
            total += packet.bytes(1)?.len();
            if total > 65536 {
                return Err("规则总发送内容超过 64 KiB".into());
            }
            let matcher = wait
                .map(|s| pattern(s, codec))
                .transpose()
                .map_err(locate)?;
            let yes = jump(cols.get(2).unwrap_or(&""), lines.len(), Jump::Next).map_err(locate)?;
            let no = jump(cols.get(3).unwrap_or(&""), lines.len(), Jump::Fail).map_err(locate)?;
            steps.push(Step {
                delay: None,
                packet,
                matcher,
                yes,
                no,
            });
        }
        let number = |s: &str, min, max, label: &str| {
            s.trim()
                .parse::<usize>()
                .ok()
                .filter(|x| (min..=max).contains(x))
                .ok_or_else(|| format!("{label}应为 {min}–{max}"))
        };
        let delay = number(params[0], 10, 60000, "延迟 ms")?;
        let count = number(params[1], 1, MAX_WRITES, "次数")?;
        let timeout = if reply {
            0
        } else {
            number(params[2], 1, 600000, "超时 ms")?
        };
        let retries = if reply {
            0
        } else {
            number(params[3], 0, 10, "重试次数")?
        };
        if !reply && steps.len() * count > MAX_WRITES {
            return Err("总步骤超过 10000".into());
        }
        Ok(Self {
            steps,
            report: false,
            reply,
            delay: Duration::from_millis(delay as u64),
            timeout: Duration::from_millis(timeout as u64),
            retries,
            count,
        })
    }
    pub fn preview(&self) -> Result<Vec<u8>, String> {
        self.steps[0].packet.bytes(1)
    }
}
#[derive(Default, Clone)]
pub(super) struct Stats {
    pub writes: usize,
    pub matches: usize,
    pub timeouts: usize,
    pub p: [f64; 3],
}
enum Input {
    Tick(Instant),
    Rx(Instant, Vec<u8>),
    Written(Instant),
}
#[derive(Clone, Copy)]
enum Phase {
    Listen(Instant),
    Due(Instant),
    Writing,
    Wait(Instant),
    End,
}
struct Engine {
    result: Option<StepResult>,
    plan: Plan,
    phase: Phase,
    step: usize,
    round: usize,
    retry: usize,
    seq: u64,
    last: Vec<u8>,
    buf: Vec<u8>,
    stats: Stats,
    times: Vec<Duration>,
    note: String,
}
impl Engine {
    fn new(plan: Plan, now: Instant) -> Self {
        let phase = if plan.reply {
            Phase::Listen(now)
        } else {
            Phase::Due(now + plan.steps[0].delay.unwrap_or_default())
        };
        Self {
            plan,
            result: None,
            phase,
            step: 0,
            round: 0,
            retry: 0,
            seq: 0,
            last: vec![],
            buf: vec![],
            stats: Stats::default(),
            times: vec![],
            note: String::new(),
        }
    }
    fn finish(&mut self, note: &str) {
        self.note = note.into();
        self.phase = Phase::End
    }
    fn branch(&mut self, go: Jump, at: Instant) {
        self.retry = 0;
        match go {
            Jump::Next => self.step += 1,
            Jump::To(i) => self.step = i,
            Jump::Fail => {
                self.finish("失败 · 已停止");
                return;
            }
            Jump::Pass => self.step = self.plan.steps.len(),
        }
        if self.step >= self.plan.steps.len() {
            self.round += 1;
            if self.round == self.plan.count {
                self.finish("序列完成");
                return;
            }
            self.step = 0;
        }
        self.phase = Phase::Due(at + self.plan.steps[self.step].delay.unwrap_or(self.plan.delay));
        self.note = format!("第 {} 轮 · 等待步骤 {}", self.round + 1, self.step + 1);
    }
    fn advance(&mut self, event: Input) -> Option<Vec<u8>> {
        match (self.phase, event) {
            (Phase::Due(t), Input::Tick(at)) if at >= t => {
                if self.stats.writes >= MAX_WRITES {
                    self.finish("已达到 10000 次安全上限");
                    return None;
                }
                if self.retry == 0 {
                    self.seq += 1;
                    match self.plan.steps[self.step].packet.bytes(self.seq) {
                        Ok(b) => self.last = b,
                        Err(e) => {
                            self.finish(&e);
                            return None;
                        }
                    }
                }
                self.phase = Phase::Writing;
                self.note = format!("规则 {} · 等待写入回执", self.step + 1);
                return Some(self.last.clone());
            }
            (Phase::Writing, Input::Written(at)) => {
                self.stats.writes += 1;
                self.buf.clear();
                if self.plan.reply {
                    if self.stats.writes >= self.plan.count {
                        self.finish("应答次数已达上限")
                    } else {
                        self.phase = Phase::Listen(at);
                        self.note = "等待下一条匹配".into()
                    }
                } else if self.plan.steps[self.step].matcher.is_some() {
                    self.phase = Phase::Wait(at);
                    self.note = format!("步骤 {} · 等待设备回复", self.step + 1);
                } else {
                    self.log_result("写入完成", None);
                    self.branch(self.plan.steps[self.step].yes, at)
                }
            }
            (Phase::Wait(t), Input::Tick(at) | Input::Rx(at, _)) if at > t + self.plan.timeout => {
                self.stats.timeouts += 1;
                self.log_result("响应超时", Some(self.plan.timeout));
                if self.retry < self.plan.retries {
                    self.retry += 1;
                    self.phase = Phase::Due(at + self.plan.delay);
                    self.note = format!("超时 · 准备重试 {}", self.retry);
                } else {
                    self.branch(self.plan.steps[self.step].no, at);
                    if matches!(self.phase, Phase::End) && self.note.contains("失败") {
                        self.note = "响应超时 · 已停止".into()
                    }
                }
            }
            (Phase::Listen(t) | Phase::Wait(t), Input::Rx(at, data)) if at >= t => {
                for chunk in data.chunks(WINDOW) {
                    let prev = self.buf.len();
                    self.buf.extend_from_slice(chunk);
                    let hit = |s: &Step| {
                        s.matcher.as_ref().is_some_and(|r| {
                            r.find(&self.buf)
                                .is_some_and(|m| !m.is_empty() && m.end() > prev)
                        })
                    };
                    if self.plan.reply {
                        if let Some(i) = self.plan.steps.iter().position(hit) {
                            self.stats.matches += 1;
                            self.step = i;
                            self.buf.clear();
                            self.phase = Phase::Due(at + self.plan.delay);
                            self.note = format!("命中规则 {} · 等待应答", i + 1);
                            break;
                        }
                    } else if hit(&self.plan.steps[self.step]) {
                        let elapsed = at - t;
                        self.log_result("匹配", Some(elapsed));
                        let i = self.times.partition_point(|x| *x < elapsed);
                        self.times.insert(i, elapsed);
                        let n = self.times.len();
                        self.stats.matches = n;
                        self.stats.p = [50, 95, 99]
                            .map(|p| self.times[(n * p).div_ceil(100) - 1].as_secs_f64() * 1000.);
                        self.branch(self.plan.steps[self.step].yes, at);
                        break;
                    }
                    if self.buf.len() > WINDOW {
                        self.buf.drain(..self.buf.len() - WINDOW);
                    }
                }
            }
            _ => {}
        }
        None
    }
}

struct Update {
    dispatched: Option<StepResult>,
    result: Option<StepResult>,
    wire: Option<Vec<u8>>,
    stats: Stats,
    note: String,
    done: bool,
    next: Option<Instant>,
    wait_rx: bool,
}
struct Worker {
    tx: mpsc::SyncSender<Input>,
    rx: mpsc::Receiver<Update>,
    next: Option<Instant>,
    wait_rx: bool,
}
#[derive(Default)]
pub(super) struct Session {
    pub results: Vec<StepResult>,
    dispatched: Option<StepResult>,
    worker: Option<Worker>,
    pub stats: Stats,
    pub note: String,
}
impl Session {
    pub fn active(&self) -> bool {
        self.worker.is_some()
    }
    pub fn start(&mut self, plan: Plan, wake: WakeSignal) -> Result<(), String> {
        if self.active() {
            return Err("请先停止自动化".into());
        }
        let now = Instant::now();
        let reply = plan.reply;
        let first = now + plan.steps[0].delay.unwrap_or_default();
        let (tx, input) = mpsc::sync_channel(128);
        let (output, rx) = mpsc::sync_channel(8);
        std::thread::Builder::new()
            .name("serial-rules".into())
            .spawn(move || {
                let mut engine = Engine::new(plan, now);
                while let Ok(e) = input.recv() {
                    let wire = engine.advance(e);
                    if engine.note.is_empty() {
                        continue;
                    }
                    let done = matches!(engine.phase, Phase::End);
                    let wait_rx = matches!(engine.phase, Phase::Wait(_));
                    let next = match engine.phase {
                        Phase::Wait(t) => Some(t + engine.plan.timeout + Duration::from_micros(1)),
                        Phase::Due(t) => Some(t),
                        _ => None,
                    };
                    if output
                        .try_send(Update {
                            dispatched: wire.as_ref().filter(|_| engine.plan.report).map(|b| StepResult {
                                round: engine.round + 1,
                                step: engine.step + 1,
                                bytes: b.len(),
                                outcome: "步骤中止 · 请核对收发日志",
                                elapsed_ms: None,
                            }),
                            wire,
                            result: engine.result.take(),
                            stats: engine.stats.clone(),
                            note: std::mem::take(&mut engine.note),
                            done,
                            next,
                            wait_rx,
                        })
                        .is_err()
                    {
                        break;
                    }
                    wake.notify();
                    if done {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        self.worker = Some(Worker {
            tx,
            rx,
            next: (!reply).then_some(first),
            wait_rx: false,
        });
        self.results.clear();
        self.dispatched = None;
        self.stats = Stats::default();
        self.note = if reply {
            "等待接收匹配"
        } else {
            "准备发送"
        }
        .into();
        Ok(())
    }
    pub fn stop(&mut self, why: &str) {
        if self.worker.take().is_some() {
            if let Some(step) = self.dispatched.take() {
                self.results.push(step);
            }
            self.note = why.into()
        }
    }
    fn push(&mut self, event: Input) {
        if let Some(w) = self.worker.as_ref()
            && w.tx.try_send(event).is_err()
        {
            // The last result can already be queued when the worker has finished.
            if let Some(u) = self
                .worker
                .as_ref()
                .and_then(|w| w.rx.try_iter().find(|u| u.done))
            {
                if let Some(r) = u.result {
                    self.dispatched = None;
                    self.results.push(r);
                }
                self.stats = u.stats;
                self.stop(&u.note);
                return;
            }
            self.stop("规则处理积压或中断 · 已停止发送")
        }
    }
    pub fn receive(&mut self, t: Instant, data: &[u8]) {
        if self.active() {
            for bytes in data.chunks(WINDOW) {
                self.push(Input::Rx(t, bytes.to_vec()));
                if !self.active() {
                    break;
                }
            }
        }
    }
    pub fn written(&mut self, t: Instant, complete: bool) {
        if complete {
            self.push(Input::Written(t))
        } else {
            self.stop("写入不完整 · 已停止，请核对设备")
        }
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.worker.as_ref()?.next
    }
}
impl Tab {
    pub(super) fn pump_rules(&mut self, cx: &mut Context<Console>) {
        if !self.automation.active() {
            return;
        }
        if self.serial.stopping
            || self.opts.closing
            || !self.log.read(cx).sim().connected
            || self.serial.link.is_none()
        {
            self.automation.stop("连接已关闭 · 自动化停止");
            cx.notify();
            return;
        }
        while let Some(w) = &mut self.automation.worker {
            let u = match w.rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.automation.stop("规则线程中断 · 请核对设备");
                    cx.notify();
                    return;
                }
            };
            if let Some(r) = u.result {
                self.automation.dispatched = None;
                self.automation.results.push(r);
            }
            if let Some(step) = u.dispatched {
                self.automation.dispatched = Some(step);
            }
            self.automation.stats = u.stats;
            self.automation.note = u.note;
            w.next = u.next;
            w.wait_rx = u.wait_rx;
            cx.notify();
            if u.done {
                self.automation.worker = None;
                return;
            }
            if let Some(data) = u.wire
                && !self.queue_rule(data)
            {
                self.automation.stop("无法提交写入 · 已停止");
                return;
            }
        }
        if let Some(w) = &mut self.automation.worker
            && w.next.is_some_and(|at| Instant::now() >= at)
            && (!w.wait_rx || self.serial.water().events == 0)
        {
            w.next = None;
            self.automation.push(Input::Tick(Instant::now()));
        }
    }
}

#[cfg(test)]
mod tests;
