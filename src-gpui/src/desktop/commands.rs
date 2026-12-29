//! The command library is shared, while transmission targets always come from the active tab.
use super::*;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

pub(super) const GROUPS: [&str; 5] = ["分组 1", "分组 2", "分组 3", "分组 4", "个人收藏"];
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub(super) struct Command {
    #[serde(default)]
    pub encoding: usize,
    #[serde(default = "default_delay")]
    pub delay: u64,
    pub name: String,
    pub data: String,
    pub group: usize,
    pub hex: bool,
    pub end: usize,
    pub slot: usize,
}
fn default_delay() -> u64 {
    1000
}
impl Command {
    pub fn resolved(&self, t: &Tab) -> Result<Entry, String> {
        if !(10..=3600000).contains(&self.delay) {
            return Err("间隔应为 10～3600000 ms".into());
        }
        let codec = if self.encoding == 0 {
            t.serial.cfg.codec
        } else {
            (self.encoding - 1) as u8
        };
        let bytes = Tab::encoded(&self.data, self.hex, self.end, codec)?;
        if self.hex || codec == t.serial.cfg.codec {
            Ok((self.data.clone(), self.hex, self.end))
        } else {
            practical::wire_entry(&bytes)
        }
    }
    pub(super) fn valid(&self) -> bool {
        self.group < GROUPS.len()
            && self.encoding <= 3
            && (10..=3600000).contains(&self.delay)
            && self.end < 4
            && self.slot <= 7
            && !self.name.trim().is_empty()
            && self.name.chars().count() <= 30
            && !self.name.contains(char::is_control)
            && payload(&self.data, self.hex, self.end).is_ok()
    }
}
pub(super) struct Edit {
    pub encoding: usize,
    pub delay: Entity<InputState>,
    pub index: Option<usize>,
    pub name: Entity<InputState>,
    pub data: Entity<TextareaState>,
    pub group: usize,
    pub hex: bool,
    pub end: usize,
    pub slot: usize,
    pub deleting: bool,
}
impl Edit {
    pub fn command(&self, cx: &App) -> Command {
        Command {
            encoding: self.encoding,
            delay: self.delay.read(cx).value().trim().parse().unwrap_or(0),
            name: self.name.read(cx).value().trim().into(),
            data: self.data.read(cx).value().to_string(),
            group: self.group,
            hex: self.hex,
            end: self.end,
            slot: self.slot,
        }
    }
}
impl Console {
    pub(super) fn edit(
        &mut self,
        index: Option<usize>,
        group: usize,
        from_draft: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_busy || self.import_preview.is_some() || self.storage_error.is_some() {
            return;
        }
        if self.editing.is_some() {
            self.library_note = "请先保存或取消编辑".into();
            cx.notify();
            return;
        }
        let tab = self.tab();
        let c = index
            .map(|i| self.library[i].clone())
            .unwrap_or_else(|| Command {
                encoding: 0,
                delay: tab.period,
                name: String::new(),
                data: if from_draft {
                    tab.draft.read(cx).value().to_string()
                } else {
                    String::new()
                },
                hex: from_draft && tab.hex,
                end: if from_draft { tab.ending } else { 0 },
                group,
                slot: 0,
            });
        let name = cx.new(|cx| InputState::new(w, cx).placeholder("指令名称"));
        name.update(cx, |s, cx| {
            s.set_value(c.name, w, cx);
            s.focus(w, cx)
        });
        cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let data = cx.new(|cx| TextareaState::new(w, cx).default_value(c.data));
        cx.subscribe(&data, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        self.editing = Some(Edit {
            encoding: c.encoding,
            delay: practical::field(&c.delay.to_string(), w, cx),
            index,
            name,
            data,
            group: c.group,
            hex: c.hex,
            end: c.end,
            slot: c.slot,
            deleting: false,
        });
        self.pane = Some(Pane::Commands);
        self.library_note.clear();
        cx.notify();
    }
    pub(super) fn name_error(&self, index: Option<usize>, name: &str) -> Option<&'static str> {
        if name.trim().is_empty() {
            Some("名称不能为空")
        } else if name.chars().count() > 30 || name.contains(char::is_control) {
            Some("最多 30 字，不能含控制符")
        } else if self
            .library
            .iter()
            .enumerate()
            .any(|(i, c)| Some(i) != index && c.name == name)
        {
            Some("名称已存在")
        } else if index.is_none() && self.library.len() >= 128 {
            Some("最多 128 条指令")
        } else {
            None
        }
    }
    pub(super) fn commit(&mut self, cx: &mut Context<Self>) {
        if self.file_busy {
            return;
        }
        let Some(e) = self.editing.as_ref() else {
            return;
        };
        let cmd = e.command(cx);
        if let Some(err) = self.name_error(e.index, &cmd.name) {
            self.library_note = err.into()
        } else if let Err(err) = cmd.resolved(self.tab()) {
            self.library_note = err
        } else {
            let mut next = self.library.clone();
            let previous = e.index.map_or(0, |i| next[i].slot);
            if cmd.slot > 0
                && let Some(other) = next.iter_mut().find(|c| c.slot == cmd.slot)
            {
                other.slot = previous
            }
            self.groups[cmd.group] = true;
            if let Some(i) = e.index {
                next[i] = cmd
            } else {
                next.push(cmd)
            }
            self.persist(next, cx);
        }
        cx.notify()
    }
    pub(super) fn load_library(&mut self, cx: &mut Context<Self>) {
        if self.file_busy {
            return;
        }
        self.library_note.clear();
        self.file_busy = true;
        cx.spawn(async move |weak, cx| {
            let loaded = cx
                .background_spawn(async { read_library(&library_path()?) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                s.file_busy = false;
                match loaded {
                    Ok(items) => {
                        s.storage_error = None;
                        s.recovery = None;
                        s.library = items;
                    }
                    Err(err) => s.storage_error = Some(err),
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub(super) fn persist(&mut self, next: Vec<Command>, cx: &mut Context<Self>) {
        let restore = self.recovery.is_some();
        if self.file_busy || self.storage_error.is_some() != restore {
            return;
        }
        let before = self.library.clone();
        self.file_busy = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(
                    async move { save_library(&before, &next, restore).map(|()| next) },
                )
                .await;
            let _ = weak.update(cx, |s, cx| {
                s.file_busy = false;
                match result {
                    Ok(items) => {
                        s.storage_error = None;
                        s.recovery = None;
                        s.library = items;
                        s.editing = None;
                        s.import_preview = None;
                        for tab in &mut s.tabs {
                            tab.command_preview = None;
                            tab.feedback[Source::Command as usize] = None;
                        }
                        s.library_note = if restore {
                            "已恢复，原文件保留在同目录"
                        } else {
                            "指令库已保存到本机"
                        }
                        .into();
                    }
                    Err(err) => s.library_note = format!("保存失败 · {err}"),
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub(super) fn file(&mut self, import: bool, cx: &mut Context<Self>) {
        if self.editing.is_some() || self.file_busy || self.import_preview.is_some() {
            return;
        }
        self.file_busy = true;
        cx.notify();
        let picker = import.then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("导入指令 JSON".into()),
            })
        });
        let save = (!import).then(|| {
            cx.prompt_for_new_path(std::path::Path::new("."), Some("xserial-commands.json"))
        });
        let entries = self.library.clone();
        cx.spawn(async move |weak, cx| {
            let path = if let Some(p) = picker {
                p.await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
                    .and_then(|mut v| v.pop())
            } else {
                save.unwrap().await.ok().and_then(Result::ok).flatten()
            };
            let result = cx
                .background_spawn(async move { transfer(path, import, &entries) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                s.file_busy = false;
                s.library_note = match result {
                    Ok(Some(_)) if !import => "已导出指令库".into(),
                    Ok(Some(items)) if s.storage_error.is_some() => {
                        if items.is_empty() || has_conflicts(&items) {
                            "备份为空或有重名、位置冲突，请重新选择".into()
                        } else {
                            s.recovery = Some(items);
                            String::new()
                        }
                    }
                    Ok(Some(items)) => {
                        s.import_details.clear();
                        let mut next = s.library.clone();
                        let mut skipped = 0;
                        let mut slots = 0;
                        for mut item in items {
                            let duplicate = next.iter().any(|c| c.name == item.name);
                            if duplicate || next.len() >= 128 {
                                s.import_details.push(format!(
                                    "跳过 · {} · {}",
                                    item.name,
                                    if duplicate {
                                        "重名，保留已有指令"
                                    } else {
                                        "超过 128 条上限"
                                    }
                                ));
                                skipped += 1;
                                continue;
                            }
                            if let Some(other) =
                                next.iter().find(|c| item.slot > 0 && c.slot == item.slot)
                            {
                                s.import_details.push(format!(
                                    "新增 · {} · {:02} 已由「{}」占用，取消固定",
                                    item.name, item.slot, other.name
                                ));
                                item.slot = 0;
                                slots += 1;
                            } else {
                                s.import_details
                                    .push(format!("新增 · {} · {}", item.name, GROUPS[item.group]));
                            }
                            next.push(item);
                        }
                        let n = next.len() - s.library.len();
                        let report =
                            format!("新增 {n} · 重名或超限跳过 {skipped} · 取消冲突常用位 {slots}");
                        s.import_preview = Some((next, report));
                        String::new()
                    }
                    Ok(None) => String::new(),
                    Err(message) => message,
                };
                cx.notify()
            });
        })
        .detach()
    }
}
fn transfer(
    path: Option<std::path::PathBuf>,
    import: bool,
    entries: &[Command],
) -> Result<Option<Vec<Command>>, String> {
    let Some(path) = path else { return Ok(None) };
    if import {
        let mut data = vec![];
        std::fs::File::open(path)
            .and_then(|f| f.take(MAX_FILE as u64 + 1).read_to_end(&mut data))
            .map_err(|_| "无法读取文件")?;
        if data.len() > MAX_FILE {
            return Err("文件超过 8 MiB".into());
        }
        let items: Vec<Command> =
            serde_json::from_slice(&data).map_err(|_| "指令 JSON 格式无效")?;
        if items.len() > 128 || !items.iter().all(Command::valid) {
            return Err("指令超限或内容无效".into());
        }
        Ok(Some(items))
    } else {
        let bytes = serde_json::to_vec_pretty(&entries).map_err(|_| "导出失败")?;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(|_| "无法新建，请选择未占用的文件名")?;
        f.write_all(&bytes)
            .and_then(|_| f.sync_all())
            .map_err(|_| "写入失败，请检查磁盘")?;
        Ok(Some(vec![]))
    }
}
const MAX_FILE: usize = 8 * 1024 * 1024;
pub(super) fn library_path() -> Result<std::path::PathBuf, String> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("找不到本地用户目录")?;
    Ok(root.join("xSerial").join("commands.json"))
}
fn read_library(path: &std::path::Path) -> Result<Vec<Command>, String> {
    if !path.try_exists().map_err(|_| "无法访问本地指令库")? {
        return Ok(Vec::new());
    }
    let items = transfer(Some(path.into()), true, &[])?.ok_or("读取失败")?;
    if has_conflicts(&items) {
        return Err("本地指令库存在重名或位置冲突".into());
    }
    Ok(items)
}
pub(super) fn has_conflicts(items: &[Command]) -> bool {
    items.iter().enumerate().any(|(i, item)| {
        items[..i]
            .iter()
            .any(|other| item.name == other.name || (item.slot != 0 && item.slot == other.slot))
    })
}
fn save_library(before: &[Command], next: &[Command], restore: bool) -> Result<(), String> {
    let path = library_path()?;
    std::fs::create_dir_all(path.parent().ok_or("指令库目录无效")?)
        .map_err(|_| "无法创建指令库目录")?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))
        .map_err(|_| "指令库目录不可写")?;
    lock.try_lock()
        .map_err(|_| "其他窗口正在保存，请稍后重试")?;
    if restore {
        if read_library(&path).is_ok() {
            return Err("文件已变化，请先重新加载".into());
        }
        if !path.is_file() {
            return Err("请检查本地文件权限".into());
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "系统时间无效")?
            .as_nanos();
        // Keep the original file intact before atomically installing the verified backup.
        std::fs::hard_link(&path, path.with_extension(format!("original-{stamp}.json")))
            .map_err(|_| "无法保留原文件，已取消恢复")?;
    } else if read_library(&path)? != before {
        return Err("指令库已在外部修改，请重新打开软件".into());
    }
    let bytes = serde_json::to_vec_pretty(next).map_err(|_| "指令序列化失败")?;
    if bytes.len() > MAX_FILE {
        return Err("指令库超过 8 MiB".into());
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = std::fs::File::create_new(&tmp).map_err(|_| "无法创建临时文件，请检查目录权限")?;
    let write = f.write_all(&bytes).and_then(|_| f.sync_all());
    drop(f);
    if write.and_then(|_| std::fs::rename(&tmp, &path)).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err("保存失败，原文件已保留，请检查磁盘和权限".into());
    }
    Ok(())
}
