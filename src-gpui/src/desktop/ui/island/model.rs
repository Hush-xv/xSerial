//! A task's owner is a log entity, never a tab index. This model has no I/O.
use gpui_kit::EntityId;
use std::time::{Duration, Instant};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Export,
    Replay,
    Record,
    Trace,
    Timer,
    Reconnect,
}
impl Kind {
    pub fn label(self, en: bool) -> &'static str {
        let labels = if en {
            [
                "File send",
                "Export",
                "Trice",
                "Recording",
                "Trice REC",
                "Auto send",
                "Reconnect",
            ]
        } else {
            [
                "文件发送",
                "日志导出",
                "Trice 重解析",
                "日志录制",
                "Trice 录制",
                "定时发送",
                "自动重连",
            ]
        };
        labels[self as usize]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Running,
    Stopping,
    Done,
    Failed,
    Stopped,
}
impl Phase {
    pub fn live(self) -> bool {
        matches!(self, Self::Running | Self::Stopping)
    }
    pub fn text(self, en: bool) -> &'static str {
        if en {
            ["Running", "Stopping", "Done", "Failed", "Stopped"][self as usize]
        } else {
            ["进行中", "正在停止", "已完成", "失败", "已停止"][self as usize]
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Sample {
    pub generation: u64,
    pub phase: Phase,
    pub progress: Option<u16>,
    pub count: usize,
    pub seconds: u64,
}
pub(super) struct Item {
    pub id: u64,
    pub owner: EntityId,
    pub port: String,
    pub kind: Kind,
    pub data: Sample,
    pub started: Instant,
    pub finished: Option<Instant>,
    pub unread: bool,
}
impl Item {
    pub fn elapsed(&self, now: Instant) -> u64 {
        if matches!(self.kind, Kind::Record | Kind::Trace) {
            self.data.seconds
        } else {
            self.finished
                .unwrap_or(now)
                .saturating_duration_since(self.started)
                .as_secs()
        }
    }
    fn priority(&self, now: Instant) -> u8 {
        if self.unread {
            return 5;
        }
        if let Some(t) = self.finished {
            return if now.saturating_duration_since(t)
                < Duration::from_millis(if self.data.phase == Phase::Stopped {
                    810
                } else {
                    2200
                }) {
                4
            } else {
                0
            };
        }
        match self.kind {
            Kind::File | Kind::Export | Kind::Replay => 3,
            Kind::Reconnect => 2,
            _ => 1,
        }
    }
}
#[derive(Default)]
pub(super) struct Model {
    pub items: Vec<Item>,
    pub pinned: Option<u64>,
    serial: u64,
}
impl Model {
    pub fn observe(
        &mut self,
        owner: EntityId,
        port: impl FnOnce() -> String,
        kind: Kind,
        data: Sample,
        now: Instant,
    ) -> bool {
        if let Some(i) = self
            .items
            .iter()
            .position(|a| a.owner == owner && a.kind == kind && a.finished.is_none())
        {
            let a = &mut self.items[i];
            if a.data.generation == data.generation {
                if a.data == data {
                    return false;
                }
                if !data.phase.live() {
                    a.finished = Some(now);
                    let mut result = data;
                    result.seconds = result.seconds.max(a.data.seconds);
                    result.count = result.count.max(a.data.count);
                    a.data = result;
                    a.unread = data.phase == Phase::Failed;
                    if self.pinned == Some(a.id) {
                        self.pinned = None
                    }
                }
                if data.phase.live() {
                    a.data = data;
                }
                return true;
            }
            // Replacement isn't confirmation of the previous operation.
            self.items.remove(i);
        }
        if !data.phase.live() {
            return false;
        }
        self.serial += 1;
        self.items.push(Item {
            id: self.serial,
            owner,
            port: port(),
            kind,
            data,
            started: now,
            finished: None,
            unread: false,
        });
        true
    }
    pub fn trim(&mut self, exists: impl Fn(EntityId) -> bool) {
        let mut ended = self.items.iter().filter(|a| a.finished.is_some()).count();
        self.items.retain(|a| {
            if a.finished.is_some() && ended > 32 {
                ended -= 1;
                return false;
            }
            exists(a.owner)
        });
        if self
            .pinned
            .is_some_and(|id| !self.items.iter().any(|a| a.id == id))
        {
            self.pinned = None
        }
    }
    pub fn current(&self, active: EntityId, now: Instant) -> Option<&Item> {
        self.items
            .iter()
            .filter(|a| a.priority(now) > 0)
            .max_by_key(|a| {
                let rank = a.priority(now);
                (
                    rank == 5,
                    Some(a.id) == self.pinned,
                    rank == 4,
                    a.owner == active,
                    rank,
                    a.finished.unwrap_or(a.started),
                    a.id,
                )
            })
    }
    pub fn cycle(&mut self, current: u64, forward: bool) {
        let n = self.items.len();
        let Some(i) = self.items.iter().position(|a| a.id == current) else {
            return;
        };
        for step in 1..=n {
            let a = &self.items[if forward {
                (i + step) % n
            } else {
                (i + n - step) % n
            }];
            if a.data.phase.live() {
                self.pinned = Some(a.id);
                break;
            }
        }
    }
}
