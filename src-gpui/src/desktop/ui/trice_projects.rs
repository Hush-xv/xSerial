//! Unified Trice project dictionary UI (manager / add-project / diff modal)
//! and debounced background watcher for both Way A (manual project) and Way B
//! (build-time `xserial-trice register`).
use super::*;
use crate::desktop::xlog::{
    projects::{
        self, ConflictKind, FilePairStamp, FileStamp, ProjectEntry, Registry, SourceKind,
    },
    source_jump::{self, EditorPreset},
    trigger,
};
use gpui_kit::component::switch::Switch;
use std::collections::HashMap;
use std::path::PathBuf;

const WATCH_POLL_MS: u64 = 400;
const DEBOUNCE_MS: u64 = 400;
const RETRY_AFTER_MS: u64 = 550;

#[derive(Clone)]
pub(in crate::desktop) enum ProjectModalMode {
    Manager {
        custom_editor: Entity<InputState>,
    },
    Editor {
        editing: Option<Box<ProjectEntry>>,
        name: Entity<InputState>,
        path: Entity<InputState>,
        source_root: Entity<InputState>,
        auto_load: bool,
        watch: bool,
        saving: bool,
        error: String,
    },
    Diff,
}

#[derive(Clone)]
pub(in crate::desktop) struct ProjectModal {
    pub(super) mode: ProjectModalMode,
    focus: FocusHandle,
    restore: Option<FocusHandle>,
    scroll: ScrollHandle,
    note: String,
}

const MAX_FILE_RETRIES: u8 = 2;

struct PendingFileChange<T> {
    stamp: T,
    since: Instant,
    retries: u8,
}

impl<T> PendingFileChange<T> {
    fn new(stamp: T, now: Instant) -> Self {
        Self { stamp, since: now, retries: 0 }
    }

    fn observe(&mut self, stamp: T, now: Instant) -> bool
    where
        T: PartialEq,
    {
        if self.stamp != stamp {
            *self = Self::new(stamp, now);
        }
        self.ready(now)
    }

    fn failed(&mut self, now: Instant) {
        self.retries = self.retries.saturating_add(1);
        self.since = now;
    }

    fn ready(&self, now: Instant) -> bool {
        let delay = if self.retries == 0 { DEBOUNCE_MS } else { RETRY_AFTER_MS };
        self.retries <= MAX_FILE_RETRIES
            && now.saturating_duration_since(self.since) >= Duration::from_millis(delay)
    }
}

#[cfg(test)]
mod watcher_tests {
    use super::{DEBOUNCE_MS, PendingFileChange, WATCH_POLL_MS, projects};
    use std::time::{Duration, Instant};

    #[test]
    fn invalid_file_exhausts_retries_until_the_stamp_changes() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let path = dir.path().join("til.json");
        std::fs::write(&path, b"{").unwrap();
        let start = Instant::now();
        let entry =
            projects::ProjectEntry::edited(None, "Example".into(), path.clone(), None, true, true);
        let mut p = PendingFileChange::new(entry.stamp(), start);
        let mut attempts = 0;
        for tick in 0..100 {
            let now = start + Duration::from_millis(WATCH_POLL_MS * tick);
            if p.observe(entry.stamp(), now) {
                attempts += 1;
                assert!(projects::load_project_profile(&entry).is_err());
                p.failed(now);
            }
        }
        assert_eq!(attempts, 3);
        std::fs::write(&path, br#"{"100":{"Type":"TRICE0","Strg":"ok"}}"#).unwrap();
        let stamp = entry.stamp();
        assert_ne!(p.stamp, stamp);
        let now = start + Duration::from_secs(60);
        assert!(!p.observe(stamp, now));
        assert!(p.observe(stamp, now + Duration::from_millis(DEBOUNCE_MS)));
        assert_eq!(projects::load_project_profile(&entry).unwrap().stamp, stamp);
    }
}

/// Window-local coordinator for `projects.json` + debounced `til.json`/`li.json` watching.
pub(in crate::desktop) struct ProjectWatcher {
    pub(in crate::desktop) registry: Registry,
    registry_stamp: Option<FileStamp>,
    last_poll: Instant,
    /// Per-project debounce state for file changes awaiting stable read.
    pending_files: HashMap<String, PendingFileChange<FilePairStamp>>,
    registry_failure: Option<PendingFileChange<FileStamp>>,
    /// A stamp can recur while an older request is still reading the file.
    inflight: HashMap<String, (FilePairStamp, u64)>,
    next_reload: u64,
    /// Bounded cache for `li.json` source-file lookups `(root, file) -> resolved path`.
    source_cache: HashMap<(PathBuf, String), Option<PathBuf>>,
    pub(super) panel_scroll: ScrollHandle,
    last_trigger_tick: u64,
    /// Set after external registry updates (e.g. Settings Center backup restore) so the
    /// main window loop pushes updated trigger config into idle `InputState` fields.
    pub(in crate::desktop) trigger_sync_pending: bool,
}

impl ProjectWatcher {
    /// Syncs local stamp/caches after an external save to `projects.json` and requests
    /// main-window trigger input synchronization on the next loop tick.
    pub(in crate::desktop) fn mark_registry_saved(&mut self) {
        self.registry_stamp = None;
        self.registry_failure = None;
        self.source_cache.clear();
        self.trigger_sync_pending = true;
    }
}

impl Default for ProjectWatcher {
    fn default() -> Self {
        let stamp = projects::registry_stamp();
        let loaded = projects::load_registry();
        let registry_stamp = loaded.is_ok().then_some(stamp);
        let registry = loaded.unwrap_or_default();
        Self {
            registry,
            registry_stamp,
            last_poll: Instant::now() - Duration::from_secs(1),
            pending_files: HashMap::new(),
            registry_failure: None,
            inflight: HashMap::new(),
            next_reload: 0,
            source_cache: HashMap::new(),
            panel_scroll: ScrollHandle::new(),
            last_trigger_tick: 0,
            trigger_sync_pending: false,
        }
    }
}

impl Console {
    pub(super) fn open_project_manager(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.refresh_project_registry();
        let restore = self
            .project_modal
            .as_ref()
            .and_then(|m| m.restore.clone())
            .or_else(|| w.focused(cx));
        let custom_val = self.project_watcher.registry.editor.custom_command.clone();
        let custom_editor = cx.new(|cx| {
            InputState::new(w, cx).placeholder("例如 code -g \"{file}:{line}\"")
        });
        custom_editor.update(cx, |s, cx| s.set_value(custom_val, w, cx));
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        self.project_modal = Some(ProjectModal {
            mode: ProjectModalMode::Manager { custom_editor },
            focus,
            restore,
            scroll: ScrollHandle::new(),
            note: String::new(),
        });
        cx.notify();
    }

    pub(super) fn open_project_editor(
        &mut self,
        editing: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_project_registry();
        let existing = editing
            .as_deref()
            .and_then(|n| self.project_watcher.registry.get(n))
            .cloned();
        if editing.is_some() && existing.is_none() {
            if let Some(modal) = &mut self.project_modal {
                modal.note = "工程已移除，请重新选择".into();
            }
            cx.notify();
            return;
        }
        let name_val = existing.as_ref().map(|e| e.name.clone()).unwrap_or_default();
        let path_val = existing
            .as_ref()
            .map(|e| e.til_path.display().to_string())
            .unwrap_or_default();
        let root_val = existing
            .as_ref()
            .and_then(|e| e.source_root.as_ref())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let auto_load = existing.as_ref().is_none_or(|e| e.auto_load);
        let watch = existing.as_ref().is_none_or(|e| e.watch);

        let name = cx.new(|cx| InputState::new(w, cx).placeholder("例如 DemoBoard"));
        name.update(cx, |s, cx| s.set_value(name_val, w, cx));
        let path = cx.new(|cx| InputState::new(w, cx).placeholder("选择或输入 til.json 路径"));
        path.update(cx, |s, cx| s.set_value(path_val, w, cx));
        let source_root =
            cx.new(|cx| InputState::new(w, cx).placeholder("可选 · 留空则按 til.json 自动推断"));
        source_root.update(cx, |s, cx| s.set_value(root_val, w, cx));

        let restore = self
            .project_modal
            .as_ref()
            .and_then(|m| m.restore.clone())
            .or_else(|| w.focused(cx));
        let focus = cx.focus_handle();
        name.read(cx).focus_handle(cx).focus(w, cx);
        self.project_modal = Some(ProjectModal {
            mode: ProjectModalMode::Editor {
                editing: existing.map(Box::new),
                name,
                path,
                source_root,
                auto_load,
                watch,
                saving: false,
                error: String::new(),
            },
            focus,
            restore,
            scroll: ScrollHandle::new(),
            note: String::new(),
        });
        cx.notify();
    }

    pub(super) fn open_project_diff(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab().trice.project_conflict.is_none() {
            return;
        }
        let restore = self
            .project_modal
            .as_ref()
            .and_then(|m| m.restore.clone())
            .or_else(|| w.focused(cx));
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        self.project_modal = Some(ProjectModal {
            mode: ProjectModalMode::Diff,
            focus,
            restore,
            scroll: ScrollHandle::new(),
            note: String::new(),
        });
        cx.notify();
    }

    pub(in crate::desktop) fn close_project_modal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(modal) = self.project_modal.take() {
            if let Some(restore) = modal.restore {
                restore.focus(w, cx);
            } else {
                self.focus_workspace(w, cx);
            }
        }
        cx.notify();
    }

    pub(in crate::desktop) fn project_modal_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(modal) = &self.project_modal else {
            return false;
        };
        if let ProjectModalMode::Manager { custom_editor } = &modal.mode {
            if custom_editor.read(cx).is_composing() {
                return false;
            }
            if key == "enter" && custom_editor.read(cx).focus_handle(cx).is_focused(w) {
                self.save_custom_editor_command(cx);
                return true;
            }
        }
        if let ProjectModalMode::Editor {
            name,
            path,
            source_root,
            saving,
            ..
        } = &modal.mode
        {
            if name.read(cx).is_composing()
                || path.read(cx).is_composing()
                || source_root.read(cx).is_composing()
            {
                return false;
            }
            if key == "tab" {
                let name_fh = name.read(cx).focus_handle(cx);
                let path_fh = path.read(cx).focus_handle(cx);
                let root_fh = source_root.read(cx).focus_handle(cx);
                if name_fh.is_focused(w) {
                    path_fh.focus(w, cx);
                } else if path_fh.is_focused(w) {
                    root_fh.focus(w, cx);
                } else {
                    name_fh.focus(w, cx);
                }
                return true;
            }
            if key == "enter" {
                if !*saving {
                    self.commit_project_editor(w, cx);
                }
                return true;
            }
        }
        if key == "escape" {
            self.close_project_modal(w, cx);
            return true;
        }
        false
    }

    fn refresh_project_registry(&mut self) {
        self.project_watcher.registry_failure = None;
        self.project_watcher.pending_files.clear();
        let stamp = projects::registry_stamp();
        if let Ok(reg) = projects::load_registry() {
            self.project_watcher.registry = reg;
            self.project_watcher.registry_stamp = Some(stamp);
            self.project_watcher.source_cache.clear();
        }
    }

    fn browse_project_til(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(ProjectModalMode::Editor { path, saving: false, .. }) =
            self.project_modal.as_ref().map(|m| &m.mode) else { return };
        let owner = path.entity_id();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择工程中的 til.json".into()),
        });
        cx.spawn_in(w, async move |weak, cx| {
            if let Ok(Ok(Some(files))) = picker.await
                && let Some(chosen) = files.into_iter().next()
            {
                let _ = weak.update_in(cx, |s, w, cx| {
                    if let Some(modal) = &mut s.project_modal
                        && let ProjectModalMode::Editor {
                            name, path, error, saving: false, ..
                        } = &mut modal.mode
                        && path.entity_id() == owner
                    {
                        path.update(cx, |inp, cx| {
                            inp.set_value(chosen.display().to_string(), w, cx);
                        });
                        if name.read(cx).value().trim().is_empty() {
                            let suggested = projects::suggest_name(&chosen);
                            name.update(cx, |inp, cx| inp.set_value(suggested, w, cx));
                        }
                        error.clear();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn browse_project_source_root(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(ProjectModalMode::Editor { source_root, saving: false, .. }) =
            self.project_modal.as_ref().map(|m| &m.mode) else { return };
        let owner = source_root.entity_id();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择工程源码根目录".into()),
        });
        cx.spawn_in(w, async move |weak, cx| {
            if let Ok(Ok(Some(dirs))) = picker.await
                && let Some(chosen) = dirs.into_iter().next()
            {
                let _ = weak.update_in(cx, |s, w, cx| {
                    if let Some(modal) = &mut s.project_modal
                        && let ProjectModalMode::Editor {
                            source_root, error, saving: false, ..
                        } = &mut modal.mode
                        && source_root.entity_id() == owner
                    {
                        let clean = projects::strip_verbatim_prefix(chosen);
                        source_root.update(cx, |inp, cx| {
                            inp.set_value(clean.display().to_string(), w, cx);
                        });
                        error.clear();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn update_trice_registry(
        &mut self,
        mutate: impl FnOnce(&mut projects::Registry) -> anyhow::Result<()>,
    ) -> Result<(), String> {
        match projects::update_registry(mutate) {
            Ok(updated) => {
                self.project_watcher.registry = updated;
                self.project_watcher.registry_stamp = None;
                self.project_watcher.registry_failure = None;
                self.project_watcher.source_cache.clear();
                Ok(())
            }
            Err(e) => {
                let msg = format!("保存 Trice 工程清单失败 · {e:#}");
                if let Some(m) = &mut self.project_modal {
                    m.note = msg.clone();
                } else {
                    self.offline.notice = msg.clone();
                }
                Err(msg)
            }
        }
    }

    fn save_custom_editor_command(&mut self, cx: &mut Context<Self>) {
        let cmd = match self.project_modal.as_ref().map(|m| &m.mode) {
            Some(ProjectModalMode::Manager { custom_editor }) => {
                custom_editor.read(cx).value().trim().to_owned()
            }
            _ => return,
        };
        if self
            .update_trice_registry(move |reg| {
                reg.editor.custom_command = cmd;
                Ok(())
            })
            .is_ok()
            && let Some(m) = &mut self.project_modal
        {
            m.note = "已保存自定义编辑器命令".into();
        }
        cx.notify();
    }

    pub(super) fn jump_to_trice_source(&mut self, file: &str, line: u32, cx: &mut Context<Self>) {
        let bound_name = self
            .tab()
            .trice
            .project
            .as_ref()
            .map(|p| p.name.clone())
            .or_else(|| self.project_watcher.registry.active.clone());
        let entry = bound_name
            .as_deref()
            .and_then(|n| self.project_watcher.registry.get(n))
            .cloned();
        let source_root = entry.as_ref().and_then(|e| e.source_root.as_deref());
        let til_path = entry.as_ref().map(|e| e.til_path.as_path());
        let editor = self.project_watcher.registry.editor.clone();

        match source_jump::resolve_source_file(
            file,
            source_root,
            til_path,
            &mut self.project_watcher.source_cache,
        ) {
            Ok(resolved) => match source_jump::open_in_editor(&editor, &resolved, line) {
                Ok(()) => {
                    let fname = resolved
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| file.to_owned());
                    self.offline
                        .report(format!("已打开源码 {fname}:{}", line.max(1)), true);
                }
                Err(e) => {
                    self.offline.notice = format!("源码跳转失败 · {e:#}");
                }
            },
            Err(e) => {
                self.offline.notice = format!("源码定位失败 · {e:#}");
            }
        }
        cx.notify();
    }

    fn commit_project_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = &self.project_modal else {
            return;
        };
        let ProjectModalMode::Editor {
            editing,
            name,
            path,
            source_root,
            auto_load,
            watch,
            saving,
            ..
        } = &modal.mode
        else {
            return;
        };
        if *saving {
            return;
        }
        let editing = editing.clone();
        let dialog = name.entity_id();
        let target = self.log();
        let generation = self.tab().trice.generation;
        let name_str = name.read(cx).value().trim().to_owned();
        let path_str = projects::clean_user_path(&path.read(cx).value());
        let root_str = projects::clean_user_path(&source_root.read(cx).value());
        let auto_load = *auto_load;
        let watch = *watch;

        if let Err(e) = projects::validate_name(&name_str) {
            self.set_project_editor_error(e.to_string(), cx);
            return;
        }
        if path_str.is_empty() {
            self.set_project_editor_error("请选择或输入 til.json 路径".into(), cx);
            return;
        }
        let til_path = projects::normalize_path(PathBuf::from(&path_str));
        if !til_path.is_file() {
            self.set_project_editor_error("找不到指定的 til.json 文件".into(), cx);
            return;
        }
        let source_root_path = if root_str.is_empty() {
            None
        } else {
            let p = projects::normalize_path(PathBuf::from(&root_str));
            if !p.is_dir() {
                self.set_project_editor_error("找不到指定的源码目录".into(), cx);
                return;
            }
            Some(p)
        };
        if editing
            .as_deref()
            .is_none_or(|old| !old.name.eq_ignore_ascii_case(&name_str))
            && self.project_watcher.registry.get(&name_str).is_some()
        {
            self.set_project_editor_error(format!("工程「{name_str}」已存在"), cx);
            return;
        }
        if let Some(m) = &mut self.project_modal
            && let ProjectModalMode::Editor { saving, error, .. } = &mut m.mode
        {
            *saving = true;
            error.clear();
            cx.notify();
        }

        let entry = ProjectEntry::edited(
            editing.as_deref(), name_str, til_path, source_root_path, auto_load, watch,
        );

        let test_entry = entry.clone();
        cx.spawn_in(w, async move |weak, cx| {
            let result = cx
                .background_spawn(async move { projects::load_project_profile(&test_entry) })
                .await;
            let _ = weak.update_in(cx, |s, w, cx| {
                let Some(ProjectModalMode::Editor {
                    name, path, source_root, auto_load: current_auto, watch: current_watch,
                    saving: true, ..
                }) = s.project_modal.as_ref().map(|m| &m.mode) else { return };
                if name.entity_id() != dialog {
                    return;
                }
                if s.log() != target || s.tab().trice.generation != generation
                    || name.read(cx).value().trim() != entry.name
                    || projects::clean_user_path(&path.read(cx).value()) != path_str
                    || projects::clean_user_path(&source_root.read(cx).value()) != root_str
                    || *current_auto != auto_load || *current_watch != watch
                {
                    s.set_project_editor_error("会话或输入已变化，请重新保存".into(), cx);
                    return;
                }
                let loaded = match result {
                    Ok(loaded) if loaded.stamp == entry.stamp() => loaded,
                    Ok(_) => {
                        s.set_project_editor_error("字典文件已变化，请重新保存".into(), cx);
                        return;
                    }
                    Err(e) => {
                        s.set_project_editor_error(format!("字典校验失败 · {e:#}"), cx);
                        return;
                    }
                };
                if let Err(e) = s.update_trice_registry(|reg| {
                    reg.commit_edit(editing.as_deref(), entry.clone())
                }) {
                    s.set_project_editor_error(e, cx);
                    return;
                }
                s.project_watcher.pending_files.remove(&entry.name);
                s.project_watcher.inflight.remove(&entry.name);
                let tab = &mut s.tabs[s.active];
                let note = match tab.trice.bind_project(loaded) {
                    Ok(()) => {
                        tab.poll_trice(cx);
                        format!("已保存并加载工程 {}", entry.name)
                    }
                    Err(e) => format!("工程已保存，未切换字典 · {e}"),
                };
                s.open_project_manager(w, cx);
                if let Some(m) = &mut s.project_modal {
                    m.note = note;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_project_editor_error(&mut self, msg: String, cx: &mut Context<Self>) {
        if let Some(modal) = &mut self.project_modal
            && let ProjectModalMode::Editor { saving, error, .. } = &mut modal.mode
        {
            *saving = false;
            *error = msg;
            cx.notify();
        }
    }

    pub(super) fn select_trice_project(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        let Some(name) = name else {
            if self.update_trice_registry(|reg| {
                reg.active = None;
                Ok(())
            }).is_err() {
                cx.notify();
                return;
            }
            if let Err(e) = self.tabs[self.active].trice.clear_project() {
                self.offline.notice = e.to_string();
            } else {
                self.tabs[self.active].poll_trice(cx);
            }
            cx.notify();
            return;
        };
        let Some(entry) = self.project_watcher.registry.get(&name).cloned() else {
            return;
        };
        if self.update_trice_registry(|reg| {
            anyhow::ensure!(reg.get(&name) == Some(&entry), "工程已变化，请重新选择");
            reg.active = Some(entry.name.clone());
            Ok(())
        }).is_err() {
            cx.notify();
            return;
        }
        let ticket = self.tabs[self.active].trice.project_selection.begin();
        let expected = entry.clone();
        let target_log = self.log();
        let epoch = self.tab().trice.generation;
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move { projects::load_project_profile(&entry) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if let Some(tab) = s.tabs.iter_mut().find(|t| t.log == target_log) {
                    if tab.trice.generation != epoch || !tab.trice.project_selection.finish(ticket) {
                        return;
                    }
                    if s.project_watcher.registry.get(&name) != Some(&expected) {
                        s.offline.notice = "工程已变化，请重新选择".into();
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(loaded) if expected.stamp() != loaded.stamp => {
                            s.offline.notice = "字典文件已变化，请重新选择".into();
                        }
                        Ok(loaded) => {
                            if let Err(e) = tab.trice.bind_project(loaded) {
                                s.offline.notice = e.to_string();
                            } else {
                                tab.poll_trice(cx);
                            }
                        }
                        Err(e) => {
                            s.offline.notice = format!("加载工程字典失败 · {e:#}");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_active_project_watch(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(name) = self
            .tab()
            .trice
            .project
            .as_ref()
            .map(|p| p.name.clone())
        else {
            return;
        };
        let target_name = name.clone();
        if self
            .update_trice_registry(move |reg| {
                if let Some(entry) = reg.get_mut(&target_name) {
                    entry.watch = enabled;
                }
                Ok(())
            })
            .is_ok()
            && !enabled
        {
            self.project_watcher.pending_files.remove(&name);
        }
        cx.notify();
    }

    pub(super) fn accept_trice_conflict(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.tabs[self.active].trice.accept_project_conflict() {
            self.offline.notice = e.to_string();
        } else {
            self.tabs[self.active].poll_trice(cx);
        }
        cx.notify();
    }

    pub(in crate::desktop) fn auto_load_trice_project(&mut self, tab_idx: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        if tab.trice.manual.is_some()
            || tab.trice.decoded.is_some()
            || tab.trice.received.is_some()
            || tab.trice.changed
        {
            return;
        }
        let Some(entry) = self.project_watcher.registry.default_auto_project().cloned() else {
            return;
        };
        let target_log = tab.log.clone();
        let epoch = tab.trice.generation;
        let Some(ticket) = tab.trice.project_selection.idle_ticket() else { return };
        let expected = entry.clone();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move { projects::load_project_profile(&entry) })
                .await;
            if let Ok(loaded) = result {
                let _ = weak.update(cx, |s, cx| {
                    if s.project_watcher.registry.default_auto_project() == Some(&expected)
                        && expected.stamp() == loaded.stamp
                        && let Some(tab) = s.tabs.iter_mut().find(|t| t.log == target_log)
                        && tab.trice.generation == epoch
                        && tab.trice.project_selection.idle_ticket() == Some(ticket)
                        && tab.trice.enabled
                        && !tab.trice.changed
                        && tab.trice.manual.is_none()
                        && tab.trice.decoded.is_none()
                        && tab.trice.received.is_none()
                        && tab.trice.bind_project(loaded).is_ok()
                    {
                        tab.poll_trice(cx);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    /// Periodic non-blocking watcher invoked from `Console`'s main loop.
    /// Polls `projects.json` (Way B build registration) and active project
    /// `til.json`/`li.json` stamps (Way A + Way B hot reload) with 400 ms debounce.
    pub(in crate::desktop) fn poll_trice_projects(&mut self, now: Instant, cx: &mut Context<Self>) {
        if now.saturating_duration_since(self.project_watcher.last_poll)
            < Duration::from_millis(WATCH_POLL_MS)
        {
            return;
        }
        self.project_watcher.last_poll = now;

        // 1. Detect external Way B (`xserial-trice register`) updates to projects.json.
        let reg_stamp = projects::registry_stamp();
        if self.project_watcher.registry_failure.as_ref().is_some_and(|p| p.stamp != reg_stamp) {
            self.project_watcher.registry_failure = None;
        }
        if Some(reg_stamp) != self.project_watcher.registry_stamp
            && self.project_watcher.registry_failure.as_ref().is_none_or(|p| p.ready(now))
        {
            if let Ok(new_reg) = projects::load_registry() {
                self.project_watcher.registry_failure = None;
                self.project_watcher.registry_stamp = Some(reg_stamp);
                self.project_watcher.source_cache.clear();
                let changed = new_reg != self.project_watcher.registry;
                if changed {
                    self.project_watcher.pending_files.retain(|name, _| {
                        new_reg.get(name) == self.project_watcher.registry.get(name)
                    });
                }
                self.project_watcher.registry = new_reg;
                // Auto-load on enabled tabs that still have no dictionary.
                for idx in 0..self.tabs.len() {
                    if changed && self.tabs[idx].trice.enabled
                        && self.tabs[idx].trice.manual.is_none()
                        && self.tabs[idx].trice.decoded.is_none()
                        && self.tabs[idx].trice.received.is_none()
                    {
                        self.auto_load_trice_project(idx, cx);
                    }
                }
                cx.notify();
            } else {
                // Keep the last valid bindings and continue polling their dictionaries.
                self.project_watcher.registry_failure
                    .get_or_insert_with(|| PendingFileChange::new(reg_stamp, now))
                    .failed(now);
            }
        }

        // 2. Watch distinct bound projects across all tabs whose `watch == true`.
        let mut bound: Vec<String> = Vec::new();
        for tab in &self.tabs {
            if let Some(loaded) = &tab.trice.project
                && !bound.iter().any(|n| n.eq_ignore_ascii_case(&loaded.name))
            {
                bound.push(loaded.name.clone());
            }
        }
        for name in bound {
            let Some(entry) = self.project_watcher.registry.get(&name).cloned() else {
                continue;
            };
            if !entry.watch {
                self.project_watcher.pending_files.remove(&name);
                continue;
            }
            let current_stamp = entry.stamp();
            if !current_stamp.til.exists {
                self.project_watcher.pending_files.remove(&name);
                continue;
            }
            // Skip re-reading disk if every bound tab already holds either this exact
            // loaded stamp or an already-pending conflict for the same file stamp.
            let needs_reload = self.tabs.iter().any(|t| {
                let Some(p) = &t.trice.project else {
                    return false;
                };
                if !p.name.eq_ignore_ascii_case(&name) {
                    return false;
                }
                if t.trice.changed || t.trice.received.is_some()
                    || t.trice.project_selection.idle_ticket().is_none()
                {
                    return false;
                }
                // A manually changed file can legitimately differ from the last build SHA.
                // Compare with the registration seen at load, not the file content digest.
                let observed = t.trice.project_conflict.as_ref().map_or(p, |c| &c.candidate);
                observed.stamp != current_stamp || *observed.registration != entry
            });
            if !needs_reload {
                // A transient busy tab must not replenish an exhausted retry budget.
                if self.project_watcher.pending_files.get(&name)
                    .is_some_and(|p| p.stamp != current_stamp || p.retries == 0)
                {
                    self.project_watcher.pending_files.remove(&name);
                }
                continue;
            }
            if self.project_watcher.inflight.get(&name).is_some_and(|(stamp, _)| *stamp == current_stamp) {
                continue;
            }
            let ready = match self.project_watcher.pending_files.get_mut(&name) {
                Some(pending) => pending.observe(current_stamp, now),
                _ => {
                    self.project_watcher.pending_files.insert(
                        name.clone(), PendingFileChange::new(current_stamp, now),
                    );
                    false
                }
            };
            if !ready {
                continue;
            }
            let watcher = &mut self.project_watcher;
            watcher.next_reload = watcher.next_reload.wrapping_add(1);
            let request = (current_stamp, watcher.next_reload);
            watcher.inflight.insert(name.clone(), request);
            let dispatch_name = name.clone();
            let expected = entry.clone();
            let owners: Vec<_> = self.tabs.iter().filter_map(|tab| {
                let t = &tab.trice;
                if !t.project.as_ref()?.name.eq_ignore_ascii_case(&name) {
                    return None;
                }
                Some((tab.log.entity_id(), t.generation, t.project_selection.idle_ticket()?))
            }).collect();
            cx.spawn(async move |weak, cx| {
                let result = cx
                    .background_spawn(async move { projects::load_project_profile(&entry) })
                    .await;
                let _ = weak.update(cx, |s, cx| {
                    if s.project_watcher.inflight.get(&dispatch_name) != Some(&request) {
                        return;
                    }
                    s.project_watcher.inflight.remove(&dispatch_name);
                    if s.project_watcher.registry.get(&dispatch_name) != Some(&expected)
                        || expected.stamp() != current_stamp
                        || result.as_ref().is_ok_and(|p| p.stamp != current_stamp)
                    {
                        return;
                    }
                    match result {
                        Ok(candidate) => {
                            s.project_watcher.pending_files.remove(&dispatch_name);
                            let mut changed = false;
                            for tab in &mut s.tabs {
                                let Some(ticket) = tab.trice.project_selection.idle_ticket() else { continue };
                                if !owners.contains(&(tab.log.entity_id(), tab.trice.generation, ticket)) {
                                    continue;
                                }
                                match tab.trice.apply_project_reload(candidate.clone()) {
                                    xlog::ProjectReload::Applied => {
                                        tab.poll_trice(cx);
                                        changed = true;
                                    }
                                    xlog::ProjectReload::Conflict
                                    | xlog::ProjectReload::Unchanged => {
                                        changed = true;
                                    }
                                    xlog::ProjectReload::Ignored => {}
                                }
                            }
                            if changed {
                                s.regions.batch(cx);
                                cx.notify();
                            }
                        }
                        Err(_) => {
                            // Keep the exhausted stamp. Removing it would restart the budget
                            // on the next poll even though the broken file never changed.
                            if let Some(pending) = s.project_watcher.pending_files.get_mut(&dispatch_name)
                                && pending.stamp == current_stamp
                            {
                                pending.failed(Instant::now());
                            }
                        }
                    }
                });
            })
            .detach();
        }
    }

    pub(super) fn save_trice_trigger_config(&mut self, cfg: trigger::TriggerConfig) {
        if self.project_watcher.registry.trigger == cfg {
            return;
        }
        let _ = self.update_trice_registry(move |reg| {
            reg.trigger = cfg;
            Ok(())
        });
    }

    /// Drives Trice post-trigger capture countdowns and dispatches background `.xlog` saves.
    pub(in crate::desktop) fn poll_trice_triggers(&mut self, now: Instant, cx: &mut Context<Self>) {
        let mut any_tick = false;
        let mut expired = false;
        let mut due_saves = Vec::new();
        for tab in &mut self.tabs {
            if tab.trice.trigger.pending.is_some()
                || tab.trice.trigger.remaining_cooldown_secs(now).is_some()
            {
                any_tick = true;
            }
            if tab.trice.trigger.clear_expired_cooldown(now) {
                expired = true;
            }
            if let Some(pending) = tab.trice.trigger.take_due_capture(now) {
                let cap = tab.trice.window_snapshot(pending.pre_start_ns);
                let target = tab.target();
                let tab_log = tab.log.clone();
                due_saves.push((tab_log, target, cap, pending.reason));
            }
        }
        if expired {
            cx.notify();
        } else if any_tick {
            let sec = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            if sec != self.project_watcher.last_trigger_tick {
                self.project_watcher.last_trigger_tick = sec;
                cx.notify();
            }
        }
        for (tab_log, target, cap, reason) in due_saves {
            cx.notify();
            cx.spawn(async move |weak, cx| {
                let res = cx
                    .background_spawn(async move {
                        let path = trigger::capture_output_path(&target)
                            .map_err(|e| e.to_string())?;
                        let fallback = cap.clone();
                        match cap.save(path.clone(), false) {
                            Ok(_) => Ok(path),
                            Err(_) => fallback
                                .save(path.clone(), true)
                                .map(|_| path)
                                .map_err(|e| e.to_string()),
                        }
                    })
                    .await;
                let _ = weak.update(cx, |s, cx| {
                    if let Some(tab) = s.tabs.iter_mut().find(|t| t.log == tab_log) {
                        tab.trice.trigger.finish_save(res.clone());
                    }
                    match res {
                        Ok(path) => {
                            let fname = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string());
                            s.offline.report(
                                format!("Trice 异常抓拍已保存（{reason}）· {fname}"),
                                true,
                            );
                        }
                        Err(e) => {
                            s.offline.notice = format!("Trice 异常抓拍失败 · {e}");
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(super) fn project_modal_overlay(
        &self,
        modal: &ProjectModal,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let card = match &modal.mode {
            ProjectModalMode::Manager { custom_editor } => {
                self.project_manager_card(modal, custom_editor, p, cx)
            }
            ProjectModalMode::Editor {
                editing,
                name,
                path,
                source_root,
                auto_load,
                watch,
                saving,
                error,
            } => self.project_editor_card(
                editing.as_ref().map(|e| e.name.as_str()),
                name,
                path,
                source_root,
                *auto_load,
                *watch,
                *saving,
                error,
                p,
                cx,
            ),
            ProjectModalMode::Diff => self.project_diff_card(modal, p, cx),
        };
        dialogs::scrim()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| s.close_project_modal(w, cx)),
            )
            .child(
                card.id("trice-project-dialog")
                    .track_focus(&modal.focus)
                    .role(Role::Dialog)
                    .aria_label("Trice 工程字典管理"),
            )
    }

    fn project_manager_card(
        &self,
        modal: &ProjectModal,
        custom_editor: &Entity<InputState>,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let active_name = self.tab().trice.project.as_ref().map(|lp| lp.name.as_str());
        let reg = &self.project_watcher.registry;
        let mut list = div()
            .id("trice-projects-list")
            .max_h(px(340.))
            .overflow_y_scroll()
            .track_scroll(&modal.scroll)
            .flex()
            .flex_col()
            .gap_2()
            .pr(px(scrollbar::SIZE));
        if reg.projects.is_empty() {
            list = list.child(
                div()
                    .py_6()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .text_color(p.sub)
                    .child("尚未登记 Trice 工程")
                    .child(
                        div()
                            .text_size(px(12.))
                            .child("方式 A：点击「添加工程」选择 til.json · 方式 B：编译后调用 xserial-trice register"),
                    ),
            );
        } else {
            for (idx, entry) in reg.projects.iter().enumerate() {
                let is_active = active_name.is_some_and(|n| n.eq_ignore_ascii_case(&entry.name));
                let name_use = entry.name.clone();
                let name_edit = entry.name.clone();
                let delete_entry = entry.clone();
                let cmd = projects::cli_register_command(entry);
                let src_tag = match entry.source {
                    SourceKind::Manual => "手动添加",
                    SourceKind::BuildAuto => "编译注册",
                };
                let mut flags = Vec::new();
                if entry.auto_load {
                    flags.push("自动加载");
                }
                if entry.watch {
                    flags.push("监听更新");
                }
                let registered_at = projects::format_registered_time(entry.last_registered_ms);
                let mut meta = if flags.is_empty() {
                    "仅手动切换".to_owned()
                } else {
                    flags.join(" · ")
                };
                if !registered_at.is_empty() {
                    meta.push_str(" · ");
                    meta.push_str(&registered_at);
                }
                let missing_file = !projects::file_stamp(&entry.til_path).exists;
                list = list.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(if is_active { p.accent } else { p.edge })
                        .bg(if is_active {
                            p.row_selected
                        } else {
                            p.bg.opacity(0.45)
                        })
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
                                        .child(entry.name.clone()),
                                )
                                .child(
                                    div()
                                        .px_1()
                                        .rounded_sm()
                                        .bg(p.hover)
                                        .text_size(px(11.))
                                        .text_color(if entry.source == SourceKind::BuildAuto {
                                            p.good
                                        } else {
                                            p.sub
                                        })
                                        .child(src_tag),
                                )
                                .when(missing_file, |r| {
                                    r.child(
                                        div()
                                            .px_1()
                                            .rounded_sm()
                                            .bg(p.search_match)
                                            .text_size(px(11.))
                                            .text_color(p.tx)
                                            .child("文件未找到"),
                                    )
                                })
                                .child(div().text_size(px(11.)).text_color(p.sub).child(meta))
                                .child(spacer())
                                .child(
                                    btn(("proj-use", idx), if is_active { "当前使用" } else { "选用" })
                                        .when_else(is_active, |b| b.ghost().disabled(true), |b| b.primary())
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            s.select_trice_project(Some(name_use.clone()), cx);
                                            s.close_project_modal(w, cx);
                                        })),
                                )
                                .child(btn(("proj-edit", idx), "编辑").outline().on_click(
                                    cx.listener(move |s, _, w, cx| {
                                        s.open_project_editor(Some(name_edit.clone()), w, cx);
                                    }),
                                ))
                                .child(
                                    btn(("proj-copy", idx), "")
                                        .icon(icon(I::Copy))
                                        .tooltip("复制方式 B 编译自动注册命令")
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            match &cmd {
                                                Ok(text) => {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                                        text.clone(),
                                                    ));
                                                    if let Some(m) = &mut s.project_modal {
                                                        m.note = "已复制编译自动注册命令（支持 set PROJECT_NAME=...）".into();
                                                    }
                                                }
                                                Err(err) => {
                                                    if let Some(m) = &mut s.project_modal {
                                                        m.note = format!("拒绝复制命令 · {err}");
                                                    }
                                                }
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    btn(("proj-del", idx), "")
                                        .icon(icon(I::Trash))
                                        .tooltip("移除工程登记（不删磁盘文件）")
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            let name_del = delete_entry.name.clone();
                                            if s.update_trice_registry(|reg| {
                                                anyhow::ensure!(reg.get(&name_del) == Some(&delete_entry), "工程已变化，请刷新");
                                                reg.remove(&name_del);
                                                Ok(())
                                            })
                                            .is_ok()
                                            {
                                                for tab in &mut s.tabs {
                                                    if tab.trice.project.as_ref().is_some_and(|p| {
                                                        p.name.eq_ignore_ascii_case(&name_del)
                                                    }) {
                                                        let _ = tab.trice.clear_project();
                                                    }
                                                }
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.sub)
                                .truncate()
                                .child(entry.til_path.display().to_string()),
                        ),
                );
            }
        }
        let scroll_wrap = div()
            .relative()
            .child(list)
            .child(scrollbar::scrollbar(
                "trice-projects-bar",
                &modal.scroll,
                p.dark,
            ));

        dialogs::card(p, 580.)
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child("Trice 字典管理"),
                    )
                    .child(spacer())
                    .child(
                        btn("proj-open-dir", "打开目录")
                            .icon(icon(I::FolderOpen))
                            .outline()
                            .tooltip("在资源管理器中打开 Trice 字典存储目录")
                            .on_click(cx.listener(|s, _, _, cx| match projects::root_dir() {
                                Ok(dir) => {
                                    let _ = std::fs::create_dir_all(&dir);
                                    cx.reveal_path(&dir);
                                }
                                Err(e) => {
                                    if let Some(m) = &mut s.project_modal {
                                        m.note = format!("无法打开目录 · {e}");
                                    }
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        btn("proj-open-toolbox", "Trice 工具箱…")
                            .outline()
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.close_project_modal(w, cx);
                                s.open_toolbox(cx);
                            })),
                    )
                    .child(
                        tool("proj-close", I::X, "关闭 · Esc")
                            .on_click(cx.listener(|s, _, w, cx| s.close_project_modal(w, cx))),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.sub)
                    .child("方式 A 手动添加工程后自动监听 til.json 更新；方式 B 可在编译脚本中调用 xserial-trice register 自动注册。"),
            )
            .child(scroll_wrap)
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(p.edge)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        row()
                            .gap_2()
                            .child(div().text_size(px(12.)).text_color(p.sub).child("源码跳转编辑器"))
                            .child(spacer())
                            .child(parameter(
                                self.log(),
                                btn(
                                    "proj-editor-preset",
                                    reg.editor.preset.label(),
                                )
                                .outline()
                                .tooltip("点击 Trice 日志的 file:line 时使用的外部编辑器"),
                                EditorPreset::ALL
                                    .iter()
                                    .map(|e| e.label().to_owned())
                                    .collect(),
                                reg.editor.preset.index(),
                                cx,
                                |s, i, _, cx| {
                                    let preset = EditorPreset::from_index(i);
                                    let _ = s.update_trice_registry(move |reg| {
                                        reg.editor.preset = preset;
                                        Ok(())
                                    });
                                    cx.notify();
                                },
                            )),
                    )
                    .when(reg.editor.preset == EditorPreset::Custom, |d| {
                        d.child(
                            row()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(widgets::input(custom_editor).small()),
                                )
                                .child(btn("proj-editor-save", "保存命令").outline().on_click(
                                    cx.listener(|s, _, _, cx| s.save_custom_editor_command(cx)),
                                )),
                        )
                    }),
            )
            .when(!modal.note.is_empty(), |d| {
                d.child(div().text_size(px(12.)).text_color(p.good).child(modal.note.clone()))
            })
            .child(
                row()
                    .gap_2()
                    .child(
                        btn("proj-add", "添加工程")
                            .icon(icon(I::Plus))
                            .primary()
                            .on_click(cx.listener(|s, _, w, cx| s.open_project_editor(None, w, cx))),
                    )
                    .child(spacer())
                    .child(
                        btn("proj-done", "关闭")
                            .outline()
                            .on_click(cx.listener(|s, _, w, cx| s.close_project_modal(w, cx))),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn project_editor_card(
        &self,
        editing: Option<&str>,
        name: &Entity<InputState>,
        path: &Entity<InputState>,
        source_root: &Entity<InputState>,
        auto_load: bool,
        watch: bool,
        saving: bool,
        error: &str,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let is_edit = editing.is_some();
        dialogs::card(p, 520.)
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child(if is_edit { "编辑工程" } else { "添加工程" }),
                    )
                    .child(spacer())
                    .child(
                        tool("proj-ed-close", I::X, "关闭 · Esc")
                            .on_click(cx.listener(|s, _, w, cx| s.close_project_modal(w, cx))),
                    ),
            )
            .child(
                row()
                    .gap_2()
                    .child(div().w(px(76.)).flex_shrink_0().text_color(p.sub).child("工程名称"))
                    .child(div().flex_1().min_w_0().child(widgets::input(name).small())),
            )
            .child(
                row()
                    .gap_2()
                    .child(div().w(px(76.)).flex_shrink_0().text_color(p.sub).child("字典路径"))
                    .child(div().flex_1().min_w_0().child(widgets::input(path).small()))
                    .child(
                        btn("proj-browse", "浏览…")
                            .outline()
                            .on_click(cx.listener(|s, _, w, cx| s.browse_project_til(w, cx))),
                    ),
            )
            .child(
                row()
                    .gap_2()
                    .child(div().w(px(76.)).flex_shrink_0().text_color(p.sub).child("源码目录"))
                    .child(div().flex_1().min_w_0().child(widgets::input(source_root).small()))
                    .child(
                        btn("proj-browse-root", "浏览…")
                            .outline()
                            .tooltip("用于点击 Trice 日志 file:line 跳转源码；留空自动推断")
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.browse_project_source_root(w, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .pl(px(84.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        row()
                            .gap_2()
                            .child(
                                Switch::new("proj-auto-load")
                                    .checked(auto_load)
                                    .color(p.accent)
                                    .accessibility_label("自动加载")
                                    .on_change(cx.listener(|s, v: &bool, _, cx| {
                                        if let Some(m) = &mut s.project_modal
                                            && let ProjectModalMode::Editor { auto_load, .. } =
                                                &mut m.mode
                                        {
                                            *auto_load = *v;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child("自动加载（新建会话或启用 Trice 时默认选用）"),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(
                                Switch::new("proj-watch")
                                    .checked(watch)
                                    .color(p.accent)
                                    .accessibility_label("监听更新")
                                    .on_change(cx.listener(|s, v: &bool, _, cx| {
                                        if let Some(m) = &mut s.project_modal
                                            && let ProjectModalMode::Editor { watch, .. } =
                                                &mut m.mode
                                        {
                                            *watch = *v;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child("监听更新（纯新增 ID 静默重载，ID 冲突时保留当前并提示）"),
                    ),
            )
            .when(!error.is_empty(), |d| {
                d.child(div().text_size(px(12.)).text_color(p.bad).child(error.to_owned()))
            })
            .child(
                row()
                    .gap_2()
                    .child(
                        btn("proj-back", "返回列表")
                            .ghost()
                            .on_click(cx.listener(|s, _, w, cx| s.open_project_manager(w, cx))),
                    )
                    .child(spacer())
                    .child(
                        btn("proj-cancel", "取消")
                            .outline()
                            .on_click(cx.listener(|s, _, w, cx| s.close_project_modal(w, cx))),
                    )
                    .child(
                        btn(
                            "proj-submit",
                            if saving {
                                "校验中…"
                            } else if is_edit {
                                "保存"
                            } else {
                                "添加"
                            },
                        )
                        .primary()
                        .disabled(saving)
                        .on_click(cx.listener(|s, _, w, cx| s.commit_project_editor(w, cx))),
                    ),
            )
    }

    fn project_diff_card(
        &self,
        modal: &ProjectModal,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let Some(conflict) = &self.tab().trice.project_conflict else {
            return dialogs::card(p, 480.)
                .child("当前没有待处理的字典冲突。")
                .child(
                    row().child(spacer()).child(
                        btn("diff-empty-close", "关闭")
                            .outline()
                            .on_click(cx.listener(|s, _, w, cx| s.close_project_modal(w, cx))),
                    ),
                );
        };
        let diff = &conflict.diff;
        let summary = format!(
            "工程 {} · 冲突 {} 项（修改 {} / 移除 {}）· 新增 {} 项",
            conflict.project_name,
            diff.conflicts.len(),
            diff.modified_count(),
            diff.removed_count(),
            diff.added.len()
        );
        let mut rows = div()
            .id("trice-diff-list")
            .max_h(px(340.))
            .overflow_y_scroll()
            .track_scroll(&modal.scroll)
            .flex()
            .flex_col()
            .gap_2()
            .pr(px(scrollbar::SIZE));
        for item in &diff.conflicts {
            let (tag, tag_color) = match item.kind {
                ConflictKind::Modified => ("修改", p.tx),
                ConflictKind::Removed => ("移除", p.bad),
            };
            rows = rows.child(
                div()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(p.edge)
                    .bg(p.bg.opacity(0.45))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        row()
                            .gap_2()
                            .child(mono(format!("#{}", item.id)).text_color(p.blue))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(tag_color)
                                    .child(tag),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.sub)
                            .child(format!("原：{}", item.before)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.ink)
                            .child(format!("新：{}", item.after)),
                    ),
            );
        }
        if !diff.added.is_empty() {
            let mut added_box = div()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(p.edge)
                .bg(p.bg.opacity(0.35))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.good)
                        .child(format!("同步新增 {} 项", diff.added.len())),
                );
            for (id, text) in diff.added.iter().take(20) {
                added_box = added_box.child(
                    row()
                        .gap_2()
                        .child(mono(format!("#{id}")).text_size(px(12.)).text_color(p.blue))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(p.sub)
                                .child(text.clone()),
                        ),
                );
            }
            if diff.added.len() > 20 {
                added_box = added_box.child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.sub)
                        .child(format!("… 其余 {} 项新增已省略", diff.added.len() - 20)),
                );
            }
            rows = rows.child(added_box);
        }
        let scroll_wrap = div()
            .relative()
            .child(rows)
            .child(scrollbar::scrollbar("trice-diff-bar", &modal.scroll, p.dark));

        dialogs::card(p, 580.)
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .text_color(p.tx)
                            .child("字典 ID 冲突差异"),
                    )
                    .child(spacer())
                    .child(
                        tool("diff-close", I::X, "关闭 · Esc")
                            .on_click(cx.listener(|s, _, w, cx| s.close_project_modal(w, cx))),
                    ),
            )
            .child(div().text_size(px(12.)).text_color(p.sub).child(summary))
            .child(scroll_wrap)
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.sub)
                            .child("当前仍保留旧字典以防止已采记录错位"),
                    )
                    .child(spacer())
                    .child(
                        btn("diff-keep", "保留当前字典")
                            .outline()
                            .on_click(cx.listener(|s, _, w, cx| s.close_project_modal(w, cx))),
                    )
                    .child(
                        btn("diff-switch", "切换版本")
                            .primary()
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.accept_trice_conflict(cx);
                                s.close_project_modal(w, cx);
                            })),
                    ),
            )
    }
}
