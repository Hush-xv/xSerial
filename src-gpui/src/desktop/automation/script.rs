//! Declarative, finite serial test scripts. No external evaluation or file access.
use super::*;

#[derive(Clone, Debug, serde::Serialize)]
pub(in crate::desktop) struct StepResult {
    pub round: usize,
    pub step: usize,
    pub bytes: usize,
    pub outcome: &'static str,
    pub elapsed_ms: Option<f64>,
}
struct Line<'a> {
    send: &'a str,
    delay: Option<Duration>,
    check: Option<(&'a str, &'a str, &'a str)>,
}
impl Plan {
    pub(in crate::desktop) fn script(text: &str, timeout: &str, codec: u8) -> Result<Self, String> {
        if text.len() > 32768 {
            return Err("脚本最多 32 KiB".into());
        }
        let mut vars = vec![];
        let mut rounds = None;
        let mut pause = None;
        let mut lines: Vec<Line> = vec![];
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let err = |s: &str| format!("第 {} 行 · {s}", n + 1);
            let (op, rest) = line
                .split_once(char::is_whitespace)
                .ok_or_else(|| err("缺少参数"))?;
            let arg = rest.trim();
            if arg.contains("=>") && op != "if" {
                return Err(err("只有 if 使用 =>"));
            }
            match op {
                "let" if lines.is_empty() && pause.is_none() => vars.push(arg),
                "repeat" if lines.is_empty() && pause.is_none() && rounds.is_none() => {
                    rounds = Some(arg)
                }
                "wait" if pause.is_none() => {
                    let ms = arg
                        .parse::<u64>()
                        .ok()
                        .filter(|x| (10..=60000).contains(x))
                        .ok_or_else(|| err("等待范围 10–60000 ms"))?;
                    pause = Some(Duration::from_millis(ms));
                }
                "send" => lines.push(Line {
                    send: arg,
                    delay: pause.take(),
                    check: None,
                }),
                "assert" | "if" if pause.is_none() => {
                    let step = lines
                        .last_mut()
                        .filter(|l| l.check.is_none())
                        .ok_or_else(|| err("应紧跟一条 send"))?;
                    step.check = Some(if op == "assert" {
                        (arg, "next", "fail")
                    } else {
                        let parts = arg.split("=>").map(str::trim).collect::<Vec<_>>();
                        let [pattern, yes, no] = parts.as_slice() else {
                            return Err(err("使用 if 条件 => 命中去向 => 超时去向"));
                        };
                        if yes.is_empty() || no.is_empty() {
                            return Err(err("需要两个去向"));
                        }
                        (*pattern, *yes, *no)
                    });
                }
                _ => return Err(err("指令无效或位置不正确")),
            }
        }
        if pause.is_some() {
            return Err("wait 后需要 send".into());
        }
        let mut compiled = vec![];
        for l in &lines {
            let s = if let Some((p, y, n)) = l.check {
                format!("{} => {p} => {y} => {n}", l.send)
            } else {
                l.send.into()
            };
            compiled.push(s);
        }
        let mut plan = Self::parse(
            false,
            &compiled.join("\n"),
            &vars.join(";"),
            ["50", rounds.unwrap_or("1"), timeout, "0"],
            codec,
        )?;
        for (i, (step, line)) in plan.steps.iter_mut().zip(lines).enumerate() {
            if [step.yes, step.no]
                .iter()
                .any(|j| matches!(j,Jump::To(k) if *k<=i))
            {
                return Err("分支只能向前跳转，循环请用 repeat".into());
            }
            step.delay = line.delay;
        }
        plan.report = true;
        Ok(plan)
    }
    pub(in crate::desktop) fn max_sends(&self) -> usize {
        self.count * self.steps.len()
    }
}
impl Engine {
    pub(super) fn log_result(&mut self, outcome: &'static str, elapsed: Option<Duration>) {
        if self.plan.report {
            self.result = Some(StepResult {
                round: self.round + 1,
                step: self.step + 1,
                bytes: self.last.len(),
                outcome,
                elapsed_ms: elapsed.map(|d| d.as_secs_f64() * 1000.),
            })
        }
    }
}
