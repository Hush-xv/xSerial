//! Portable subset only. Neither device identity nor an active job belongs in a backup.
use super::*;
use crate::desktop::ui::lanes;
type Tracks=Vec<(Vec<usize>,Option<f32>)>;
fn valid_tracks(tracks:&Tracks,n:usize)->bool{
    if tracks.is_empty(){return true}
    let mut seen=std::collections::HashSet::new();
    tracks.len()<=n && tracks.iter().all(|(ids,h)|!ids.is_empty()
        && h.is_none_or(|x|(82.0..=800.0).contains(&x))
        && ids.iter().all(|&i|i<n && seen.insert(i))) && seen.len()==n
}
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use serial_core::{numeric::Mapping, watch::Rule};
const GROUPS: [(&str, &[&str]); 11] = [
    ("外观", &["theme", "ui", "body", "zoom"]),
    ("日志字体", &["mono", "log", "spacing"]),
    ("动画与性能", &["performance"]),
    ("快捷键", &["keys", "enter_send"]),
    ("配色", &["colors"]),
    ("列布局", &["grids"]),
    ("关键词高亮", &["highlights"]),
    ("快捷指令", &["commands"]),
    ("日志观察", &["observations"]),
    ("Trice 通道", &["channels"]),
    ("Trice 工程", &["trice_projects"]),
];
const VERSION: &str = "xserial-settings/1";
pub(super) const LIMIT: usize = 9 * 1024 * 1024;
#[derive(Default, Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Observations {
    rules: Vec<Keyword>,
    numeric: Vec<Number>,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    tracks:Tracks,
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Keyword {
    name: String,
    text: String,
    hex: bool,
    codec: u8,
    direction: usize,
    fold: bool,
    frame: bool,
    paused: bool,
}
impl Keyword {
    fn rule(&self) -> Rule {
        Rule {
            id: 0,
            name: self.name.clone(),
            text: self.text.clone(),
            hex: self.hex,
            codec: self.codec,
            direction: self.direction,
            fold: self.fold,
            frame: self.frame,
            paused: self.paused,
        }
    }
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Number {
    pattern: String,
    tx: bool,
    codec: u8,
    name: String,
    unit: String,
    scale: f64,
    #[serde(default)]
    offset: f64,
    group: String,
    visible: bool,
}
impl Observations {
    fn read(s: &watch::Session) -> Self {
        Self {
            rules: s
                .rules
                .iter()
                .map(|r| Keyword {
                    name: r.name.clone(),
                    text: r.text.clone(),
                    hex: r.hex,
                    codec: r.codec,
                    direction: r.direction,
                    fold: r.fold,
                    frame: r.frame,
                    paused: r.paused,
                })
                .collect(),
            tracks: {
                let mut items = lanes::signals(&s.trend);
                items.retain(|(id, _, _)| !s.binary_ids.contains(id)
                    && !s.derived.iter().any(|d| d.id == *id));
                s.trend.lanes.snapshot(&items)
            },
            numeric: s
                .trend
                .channels
                .iter()
                .filter(|c| {
                    !s.binary_ids.contains(&c.map.id)
                        && !s.derived.iter().any(|d| d.id == c.map.id)
                })
                .map(|c| Number {
                    pattern: c.source.to_string(),
                    tx: c.tx,
                    codec: c.codec,
                    name: c.map.name.clone(),
                    unit: c.map.unit.clone(),
                    scale: c.map.scale,
                    offset: c.map.offset,
                    group: c.map.group.clone(),
                    visible: c.visible,
                })
                .collect(),
        }
    }
    fn compile(&self) -> Result<Vec<regex::Regex>, &'static str> {
        if self.rules.len() + self.numeric.len() > 16
            || self.rules.iter().any(|r| {
                r.name.chars().count() > 64
                    || r.text.len() > 2048
                    || r.direction > 2
                    || r.codec > 3
                    || r.rule().pattern().is_err()
            })
        {
            return Err("观察规则无效");
        }
        self.numeric
            .iter()
            .map(|n| {
                if n.pattern.len() > 4096
                    || n.codec > 3
                    || !n.scale.is_finite()
                    || !(1..=16).contains(&n.name.chars().count())
                    || n.unit.chars().count() > 8
                {
                    return Err("数值通道无效");
                }
                let re = regex::RegexBuilder::new(&n.pattern)
                    .size_limit(512 * 1024)
                    .dfa_size_limit(512 * 1024)
                    .build()
                    .map_err(|_| "数值表达式无效")?;
                if re.capture_names().flatten().count() > 8
                    || !re.capture_names().flatten().any(|g| g == n.group)
                {
                    return Err("数值通道与表达式不符");
                }
                Ok(re)
            })
            .collect()
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Columns {
    layout: [Widths; 6],
    visible: [bool; 4],
    delta: bool,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableProject {
    name: String,
    til_path: std::path::PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    li_path: Option<std::path::PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_root: Option<std::path::PathBuf>,
    auto_load: bool,
    watch: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TriceBackup {
    #[serde(default)]
    active: Option<String>,
    #[serde(default)]
    editor: crate::desktop::xlog::source_jump::EditorConfig,
    #[serde(default)]
    trigger: crate::desktop::xlog::trigger::TriggerConfig,
    #[serde(default)]
    projects: Vec<PortableProject>,
}

fn safe_portable_path(path: &std::path::Path) -> bool {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 1024 || trimmed.chars().any(char::is_control) {
        return false;
    }
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        return false;
    }
    for comp in path.components() {
        match comp {
            std::path::Component::ParentDir => return false,
            std::path::Component::Prefix(p)
                if !matches!(p.kind(), std::path::Prefix::Disk(_)) =>
            {
                return false;
            }
            _ => {}
        }
    }
    true
}

impl TriceBackup {
    fn merge(&self, reg: &mut crate::desktop::xlog::projects::Registry) -> anyhow::Result<()> {
        use crate::desktop::xlog::projects::{ProjectEntry, SourceKind};
        use crate::desktop::xlog::source_jump::EditorPreset;
        self.validate().map_err(anyhow::Error::msg)?;
        // Never overwrite local custom editor commands from imported backups.
        if self.editor.preset != EditorPreset::Custom {
            reg.editor.preset = self.editor.preset;
        }
        reg.trigger = self.trigger.clone();
        for p in &self.projects {
            if reg.get(&p.name).is_none() {
                // Force passive defaults so imported paths never auto-poll disk/SMB.
                reg.upsert(ProjectEntry {
                    name: p.name.clone(),
                    til_path: p.til_path.clone(),
                    li_path: p.li_path.clone(),
                    source_root: p.source_root.clone(),
                    auto_load: false,
                    watch: false,
                    source: SourceKind::Manual,
                    last_build_sha: None,
                    last_registered_ms: 0,
                })?;
            }
        }
        if reg.active.is_none() {
            if let Some(name) = &self.active {
                anyhow::ensure!(reg.get(name).is_some(), "默认工程不存在");
                reg.active = Some(name.clone());
            }
        }
        Ok(())
    }
    fn read(reg: &crate::desktop::xlog::projects::Registry) -> Self {
        use crate::desktop::xlog::source_jump::{EditorConfig, EditorPreset};
        // Security boundary: never export arbitrary custom executable commands.
        let editor = if reg.editor.preset == EditorPreset::Custom {
            EditorConfig::default()
        } else {
            EditorConfig {
                preset: reg.editor.preset,
                custom_command: String::new(),
            }
        };
        Self {
            active: reg.active.clone(),
            editor,
            trigger: reg.trigger.clone(),
            projects: reg
                .projects
                .iter()
                .map(|p| PortableProject {
                    name: p.name.clone(),
                    til_path: p.til_path.clone(),
                    li_path: p.li_path.clone(),
                    source_root: p.source_root.clone(),
                    auto_load: p.auto_load,
                    watch: p.watch,
                })
                .collect(),
        }
    }

    fn validate(&self) -> Result<(), &'static str> {
        use crate::desktop::xlog::source_jump::EditorPreset;
        if self.projects.len() > 64 {
            return Err("Trice 工程数量超过上限（64）");
        }
        if self.editor.preset == EditorPreset::Custom
            || !self.editor.custom_command.trim().is_empty()
        {
            return Err("备份不支持导入自定义可执行编辑器命令");
        }
        for p in &self.projects {
            if crate::desktop::xlog::projects::validate_name(&p.name).is_err() {
                return Err("Trice 工程名称无效");
            }
            if !safe_portable_path(&p.til_path)
                || p.li_path.as_deref().is_some_and(|lp| !safe_portable_path(lp))
                || p.source_root
                    .as_deref()
                    .is_some_and(|sr| !safe_portable_path(sr))
            {
                return Err("Trice 工程路径包含不安全的前缀或上级穿越");
            }
        }
        if self.trigger.keyword.len() > 256 || self.trigger.ids.len() > 256 {
            return Err("Trice 抓拍配置超长");
        }
        Ok(())
    }
}

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Extra {
    #[serde(skip_serializing_if = "Option::is_none")]
    grids: Option<Columns>,
    #[serde(skip_serializing_if = "Option::is_none")]
    highlights: Option<Vec<(String, usize)>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    commands: Option<Vec<Command>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    observations: Option<Observations>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<Vec<scope::Channel>>,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    scope_tracks:Tracks,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trice_projects: Option<TriceBackup>,
}
impl Extra {
    fn read(s: &Console, mask: &[bool; 11], cx: &App) -> Result<Self, &'static str> {
        if mask[7]
            && (s.file_busy
                || s.storage_error.is_some()
                || s.editing.is_some()
                || s.import_preview.is_some())
        {
            return Err("请先完成指令库操作");
        }
        let log = s.log();
        let sim = log.read(cx).sim();
        let a = &sim.analysis;
        let channels = if s.offline.visible {
            s.offline.view.as_ref().and_then(|v| v.scope.as_ref())
        } else {
            s.tab().trice.scope.as_ref()
        };
        Ok(Self {
            grids: mask[5].then(|| Columns {
                layout: s.layout.get().grids,
                visible: a.columns,
                delta: a.delta,
            }),
            highlights: mask[6].then(|| a.custom.clone()),
            commands: mask[7].then(|| s.library.clone()),
            observations: mask[8].then(|| Observations::read(&sim.watch)),
            scope_tracks:channels.filter(|_|mask[9]).map(|q|q.view.lanes.snapshot(&lanes::wave_items(&q.view))).unwrap_or_default(),
            channels: if mask[9] {
                channels.map(|q| q.view.channels.clone())
            } else {
                None
            },
            trice_projects: mask[10].then(|| TriceBackup::read(&s.project_watcher.registry)),
        })
    }
    fn validate(&self) -> Result<(), &'static str> {
        if self
            .grids
            .as_ref()
            .is_some_and(|g| !g.layout.iter().all(Widths::valid_backup))
        {
            return Err("列布局无效");
        }
        if self.highlights.as_ref().is_some_and(|v| {
            v.len() > 16
                || v.iter()
                    .any(|(s, i)| s.len() > 128 || s.trim().is_empty() || *i >= 5)
        }) {
            return Err("高亮规则无效");
        }
        if self.commands.as_ref().is_some_and(|v| {
            v.len() > 128 || !v.iter().all(Command::valid) || commands::has_conflicts(v)
        }) {
            return Err("指令库无效或存在冲突");
        }
        if !valid_tracks(&self.scope_tracks,self.channels.as_ref().map_or(0,Vec::len))
            || self.observations.as_ref().is_some_and(|o| !valid_tracks(&o.tracks,o.numeric.len())){
            return Err("波形分组或轨道高度无效");
        }
        if self.channels.as_ref().is_some_and(|v| {
            v.len() > 128
                || v.iter().enumerate().any(|(i, c)| {
                    c.col >= 8
                        || c.color >= 8
                        || !c.scale.is_finite()
                        || c.scale == 0.
                        || !c.offset.is_finite()
                        || !(1..=16).contains(&c.name.chars().count())
                        || c.unit.chars().count() > 8
                        || v[..i].iter().any(|o| o.id == c.id && o.col == c.col)
                })
        }) {
            return Err("Trice 通道无效");
        }
        if let Some(tp) = &self.trice_projects {
            tp.validate()?;
        }
        Ok(())
    }
}
struct Staged {
    id: EntityId,
    offline: bool,
    mask: [bool; 11],
    before: Extra,
    after: Extra,
    patterns: Vec<regex::Regex>,
}
#[derive(Default)]
pub(super) struct Backup {
    pub(super) busy: bool,
    pub(super) mask: [bool; 11],
    staged: Option<Staged>,
}
impl Backup {
    pub(super) fn new() -> Self {
        Self {
            mask: [
                true, true, true, true, true, true, false, false, false, false, false,
            ],
            ..Default::default()
        }
    }
    pub(super) fn pending(&self) -> bool {
        self.staged.is_some()
    }
    pub(super) fn discard(&mut self) {
        self.staged = None
    }
    pub(super) fn commit(
        &mut self,
        s: &mut Console,
        cx: &mut Context<Console>,
    ) -> Result<(), &'static str> {
        let Some(t) = &self.staged else { return Ok(()) };
        if s.exiting
            || s.exit_dialog
            || s.columns_dialog.is_some()
            || s.log().entity_id() != t.id
            || s.offline.visible != t.offline
            || Extra::read(s, &t.mask, cx)? != t.before
        {
            return Err("会话或配置已变化，请重新导入");
        }
        if let Some(items) = &t.after.channels {
            let scope = if s.offline.visible {
                s.offline.view.as_mut().and_then(|v| v.scope.as_mut())
            } else {
                s.tabs[s.active].trice.scope.as_mut()
            }
            .ok_or("请先打开对应 Trice 通道")?;
            if !scope.view.edit.is_empty()
                || scope.view.channels.len() != items.len()
                || !items.iter().all(|i| {
                    scope
                        .view
                        .channels
                        .iter()
                        .any(|c| c.id == i.id && c.col == i.col)
                })
            {
                return Err("Trice 通道不匹配或正在编辑");
            }
        }
        if t.after.observations.is_some() {
            let log = s.log();
            let watch = &log.read(cx).sim().watch;
            if !watch.rules.is_empty() || !watch.trend.channels.is_empty() {
                return Err("请在空白观察列表导入，保留已有数据");
            }
        }
        if let Some(tp) = &t.after.trice_projects {
            let updated = crate::desktop::xlog::projects::update_registry(|reg| tp.merge(reg))
                .map_err(|e| {
                    s.offline.notice = format!("保存导入的 Trice 工程清单失败 · {e:#}");
                    "Trice 工程清单未保存，请检查工程数量、大小和写入权限"
                })?;
            s.project_watcher.registry = updated;
            s.project_watcher.mark_registry_saved();
            for tab in &mut s.tabs {
                if !tab.trice.trigger.armed() {
                    tab.trice.trigger.config = tp.trigger.clone();
                }
            }
        }
        if let Some(obs) = &t.after.observations {
            s.log().update(cx, |l, cx| {
                let watch = &mut l.sim_mut().watch;
                for r in &obs.rules {
                    watch.save(r.rule(), true);
                    if watch.worker.is_none() {
                        return Err("观察线程启动失败");
                    }
                }
                for (n, re) in obs.numeric.iter().zip(&t.patterns) {
                    watch.observe(
                        re.clone(),
                        n.tx,
                        n.codec,
                        vec![Mapping {
                            id: 0,
                            group: n.group.clone(),
                            name: n.name.clone(),
                            unit: n.unit.clone(),
                            scale: n.scale,
                            offset: n.offset,
                        }],
                    );
                    if watch.worker.is_none() {
                        return Err("观察线程启动失败");
                    }
                    if let Some(c) = watch.trend.channels.last_mut() {
                        c.visible = n.visible
                    }
                }
                let items=lanes::signals(&watch.trend);
                watch.trend.lanes.restore(&items,&obs.tracks);
                cx.notify();
                Ok(())
            })?;
        }
        if let Some(items) = &t.after.channels {
            let scope = if s.offline.visible {
                s.offline.view.as_mut().and_then(|v| v.scope.as_mut())
            } else {
                s.tabs[s.active].trice.scope.as_mut()
            };
            if let Some(q) = scope {
                q.view.channels.clone_from(items);
                let signals=lanes::wave_items(&q.view);
                q.view.lanes.restore(&signals,&t.after.scope_tracks);
                q.revision = q.revision.wrapping_add(1);
            }
        }
        if let Some(g) = &t.after.grids {
            let mut state = s.layout.get();
            state.grids = g.layout;
            s.layout.set(state);
            s.reset_trace_selection();
            s.log().update(cx, |l, cx| {
                let a = l.analysis_mut();
                a.columns = g.visible;
                a.delta = g.delta;
                a.pan.set(0.);
                cx.notify()
            });
        }
        if let Some(v) = &t.after.highlights {
            s.log().update(cx, |l, cx| {
                let a = l.analysis_mut();
                a.custom.clone_from(v);
                a.colors = true;
                cx.notify()
            })
        }
        if let Some(v) = &t.after.commands {
            s.persist(v.clone(), cx)
        }
        self.staged = None;
        cx.notify();
        Ok(())
    }
}
impl Settings {
    pub(super) fn groups(&self, p: Palette, cx: &Context<Self>) -> Div {
        let mut panel = div().ml(px(36.)).mt_2().flex().flex_col().gap_2();
        for range in [0..5, 5..GROUPS.len()] {
            let mut line = row().flex_wrap().gap_1();
            for i in range {
                line = line.child(
                    mark(
                        btn(("transfer-group", i), GROUPS[i].0),
                        self.backup.mask[i],
                        p,
                    )
                    .disabled(self.backup.busy || self.backup.pending())
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.backup.mask[i] = !s.backup.mask[i];
                        s.note = "";
                        cx.notify()
                    })),
                );
            }
            panel = panel.child(line);
        }
        panel.child(
            div()
                .text_color(p.sub)
                .whitespace_normal()
                .child(if self.backup.pending() {
                    "配置已暂存，应用后生效。取消请关闭并放弃草稿。"
                } else {
                    "指令与 Trice 工程均保留已有同名项、仅合并新增（编辑器与抓拍默认值同步更新），观察规则仅导入空列表。配置不包含串口连接、日志和发送任务。"
                }),
        )
    }
    pub(super) fn encode(&self, cx: &Context<Self>) -> Result<Vec<u8>, &'static str> {
        let mask = &self.backup.mask;
        let owner = self.owner.upgrade().ok_or("主窗口已关闭")?;
        let extra = Extra::read(owner.read(cx), mask, cx)?;
        if mask[9] && extra.channels.is_none() {
            return Err("请先开启 Trice 波形或取消勾选");
        }
        extra.validate()?;
        let mut data = json!({"format":VERSION,"session":extra,"preferences":{}});
        let prefs = json!(self.draft);
        if mask[0] {
            data["preferences"]["optics"] = prefs["optics"].clone();
            data["preferences"]["code_family"]=prefs["code_family"].clone();
            if self.draft.optics.media_key!=0 {
                data["preferences"]["optics"]["media_key"]=json!(0);
                if self.draft.optics.wallpaper==prism::WALLS.len() {
                    data["preferences"]["optics"]["wallpaper"]=json!(0);
                }
            }
        }
        for (i, (_, keys)) in GROUPS[..5].iter().enumerate() {
            if !mask[i] {
                continue;
            }
            for key in *keys {
                data["preferences"][*key] = prefs[*key].clone()
            }
        }
        serde_json::to_vec_pretty(&data).map_err(|_| "导出失败")
    }
    pub(super) fn stage(
        &mut self,
        data: &[u8],
        cx: &Context<Self>,
    ) -> Result<Appearance, &'static str> {
        let input: Value = serde_json::from_slice(data).map_err(|_| "导入失败，请检查文件")?;
        let (prefs, extra) = if let Some(tag) = input.get("format") {
            if tag != VERSION || !input["preferences"].is_object() || !input["session"].is_object()
            {
                return Err("导入失败，备份版本或格式无效");
            }
            (input["preferences"].clone(), input["session"].clone())
        } else {
            let mut legacy: Appearance =
                serde_json::from_value(input.clone()).map_err(|_| "导入失败，请检查旧版文件")?;
            legacy.migrate_prism(&input);
            if !legacy.valid() {
                return Err("旧版设置无效");
            }
            (json!(legacy), json!({}))
        };
        let mut changed = false;
        let mut draft = json!(self.draft);
        let mut incoming = json!({});
        let mut mask = self.backup.mask;
        for (i, (_, keys)) in GROUPS.iter().enumerate() {
            if !mask[i] {
                continue;
            }
            let (from, to) = if i < 5 {
                (&prefs, &mut draft)
            } else {
                (&extra, &mut incoming)
            };
            let present = keys.iter().filter(|k| from.get(**k).is_some()).count();
            if present == 0 {
                mask[i] = false;
                continue;
            }
            if present != keys.len() {
                return Err("导入失败，所选分组字段不完整");
            }
            for k in *keys {
                to[*k] = from[*k].clone();
            }
            changed = true;
        }
        if !changed {
            return Err("文件中没有选中的分组");
        }
        if mask[0] && let Some(optics) = prefs.get("optics") {
            draft["optics"] = optics.clone();
            if let Some(f)=prefs.get("code_family"){ draft["code_family"]=f.clone(); }
        }
        let mut appearance: Appearance = serde_json::from_value(draft).map_err(|_| "设置格式无效")?;
        if mask[0] {appearance.migrate_prism(&prefs);}
        if !appearance.valid() {
            return Err("设置数值越界");
        }
        if serde_json::to_vec_pretty(&appearance).map_or(true, |v| v.len() > 16384) {
            return Err("设置过大");
        }
        if mask[9] && let Some(tracks)=extra.get("scope_tracks"){
            incoming["scope_tracks"]=tracks.clone();
        }
        let mut after: Extra = serde_json::from_value(incoming).map_err(|_| "工作区配置无效")?;
        after.validate()?;
        let owner = self.owner.upgrade().ok_or("主窗口已关闭")?;
        let s = owner.read(cx);
        let before = Extra::read(s, &mask, cx)?;
        if let Some(commands) = &mut after.commands {
            let mut merged = s.library.clone();
            for item in commands.iter() {
                if !merged.contains(item) {
                    merged.push(item.clone())
                }
            }
            if merged.len() > 128
                || commands::has_conflicts(&merged)
                || serde_json::to_vec_pretty(&merged).map_or(true, |b| b.len() > 8 * 1024 * 1024)
            {
                return Err("指令重名、位置冲突或超过容量");
            }
            *commands = merged;
        }
        if let Some(v) = &mut after.highlights {
            let mut merged = s.log().read(cx).analysis().custom.clone();
            for item in v.iter() {
                if !merged.contains(item) {
                    if merged.iter().any(|i| i.0 == item.0) {
                        return Err("高亮规则同名冲突");
                    }
                    merged.push(item.clone())
                }
            }
            if merged.len() > 16 {
                return Err("高亮规则超过 16 条");
            }
            *v = merged;
        }
        if after.grids == before.grids {
            after.grids = None
        }
        if after.channels == before.channels && after.scope_tracks==before.scope_tracks {
            after.channels = None
        }
        if after.commands == before.commands {
            after.commands = None
        }
        if after.trice_projects == before.trice_projects {
            after.trice_projects = None
        }
        if after.highlights == before.highlights {
            after.highlights = None
        }
        if after.observations == before.observations
            || after.observations == Some(Observations::default())
        {
            after.observations = None
        }
        let patterns = match &after.observations {
            Some(obs) if before.observations == Some(Observations::default()) => obs.compile()?,
            Some(_) => return Err("请在空白观察列表导入，已有数据已保留"),
            None => vec![],
        };
        if after != Extra::default() {
            self.backup.staged = Some(Staged {
                id: s.log().entity_id(),
                offline: s.offline.visible,
                mask,
                before,
                after,
                patterns,
            });
        }
        Ok(appearance)
    }
}

#[cfg(test)]
mod trice_backup_tests {
    use super::{PortableProject, TriceBackup};
    use crate::desktop::xlog::projects::{ProjectEntry, Registry, SourceKind};
    use crate::desktop::xlog::source_jump::EditorPreset;
    use std::path::PathBuf;

    #[test]
    fn trice_backup_roundtrips_and_validates_limits() {
        let mut reg = Registry::default();
        reg.active = Some("DemoBoard".into());
        reg.editor.preset = EditorPreset::Custom;
        reg.editor.custom_command = "code -g \"{file}:{line}\"".into();
        reg.trigger.keyword = "HARDFAULT".into();
        reg.trigger.ids = "101, 202".into();
        reg.trigger.pre_secs = 20;
        reg.trigger.post_secs = 15;
        reg.upsert(ProjectEntry {
            name: "DemoBoard".into(),
            til_path: PathBuf::from("C:/fw/DemoBoard/til.json"),
            li_path: Some(PathBuf::from("C:/fw/DemoBoard/li.json")),
            source_root: Some(PathBuf::from("C:/fw/DemoBoard/src")),
            auto_load: true,
            watch: true,
            source: SourceKind::BuildAuto,
            last_build_sha: Some("deadbeef".into()),
            last_registered_ms: 12345,
        })
        .unwrap();

        let backup = TriceBackup::read(&reg);
        // Custom command must be stripped on export for security.
        assert_eq!(backup.editor.preset, EditorPreset::default());
        assert_ne!(backup.editor.preset, EditorPreset::Custom);
        assert!(backup.editor.custom_command.is_empty());
        assert!(backup.validate().is_ok());
        let json = serde_json::to_string(&backup).unwrap();
        let parsed: TriceBackup = serde_json::from_str(&json).unwrap();
        assert!(parsed == backup);
        assert_eq!(parsed.projects.len(), 1);
        assert_eq!(parsed.trigger.keyword, "HARDFAULT");

        // Importing Custom editor preset or command must be rejected.
        let mut bad_editor = backup.clone();
        bad_editor.editor.preset = EditorPreset::Custom;
        assert!(bad_editor.validate().is_err());

        let mut bad_cmd = backup.clone();
        bad_cmd.editor.custom_command = "cmd.exe /c calc".into();
        assert!(bad_cmd.validate().is_err());

        // UNC / traversal paths must be rejected.
        let mut bad_unc = backup.clone();
        bad_unc.projects[0].til_path = PathBuf::from(r"\\attacker\share\til.json");
        assert!(bad_unc.validate().is_err());

        let mut bad_trav = backup.clone();
        bad_trav.projects[0].source_root = Some(PathBuf::from(r"C:\fw\..\secret"));
        assert!(bad_trav.validate().is_err());

        let mut bad_name = backup.clone();
        bad_name.projects[0].name = "../escape".into();
        assert!(bad_name.validate().is_err());

        let mut too_long = backup.clone();
        too_long.trigger.keyword = "x".repeat(257);
        assert!(too_long.validate().is_err());

        let mut too_many = backup;
        too_many.projects = (0..65)
            .map(|i| PortableProject {
                name: format!("P{i}"),
                til_path: PathBuf::from("til.json"),
                li_path: None,
                source_root: None,
                auto_load: true,
                watch: true,
            })
            .collect();
        assert!(too_many.validate().is_err());
    }

    #[test]
    fn backup_union_rejects_partial_overflow_without_modifying_registry() {
        use crate::desktop::xlog::projects::{load_registry_at, update_registry_at};
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let path = dir.path().join("projects.json");
        let initial = update_registry_at(&path, |reg| {
            for i in 0..63 {
                reg.upsert(ProjectEntry::edited(None, format!("p{i}"), "til.json".into(), None, true, true))?;
            }
            Ok(())
        }).unwrap();
        let mut incoming = TriceBackup::read(&initial);
        incoming.projects.truncate(2);
        incoming.projects[0].name = "extra".into();
        incoming.projects[1].name = "overflow".into();
        incoming.active = Some("overflow".into());
        assert!(update_registry_at(&path, |reg| incoming.merge(reg)).is_err());
        assert_eq!(load_registry_at(&path).unwrap(), initial);
        incoming.projects[0].name = "P0".into();
        let merged = update_registry_at(&path, |reg| incoming.merge(reg)).unwrap();
        assert_eq!(merged.projects.len(), 64);
        assert_eq!(merged.get("p0"), initial.get("p0"));
        assert!(!merged.get("overflow").unwrap().watch);
    }

    #[test]
    fn observations_read_excludes_derived_and_binary_channels_for_compile() {
        use super::Observations;
        use crate::desktop::{trend, watch};
        use serial_core::dsp::DerivedOp;
        use serial_core::numeric::Mapping;

        let mut session = watch::Session::default();
        session.trend.channels.push(trend::Channel {
            source: std::sync::Arc::from(r"V=(?P<v>-?\d+(?:\.\d+)?)"),
            tx: false,
            codec: 0,
            map: Mapping {
                id: 1,
                name: "电压".into(),
                unit: "V".into(),
                scale: 1.0,
                offset: 0.0,
                group: "v".into(),
            },
            visible: true,
        });
        // Add a binary-protocol channel (empty regex pattern, tracked in binary_ids)
        session.binary_ids.push(2);
        session.trend.channels.push(trend::Channel {
            source: std::sync::Arc::from(""),
            tx: false,
            codec: 0,
            map: Mapping {
                id: 2,
                name: "电流".into(),
                unit: "A".into(),
                scale: 1.0,
                offset: 0.0,
                group: "bin".into(),
            },
            visible: true,
        });
        // Add a derived channel (tracked in derived)
        let derived_id = session
            .add_derived(DerivedOp::Ema { alpha: 0.2 }, 1, None, String::new())
            .unwrap();
        assert_eq!(session.trend.channels.len(), 3);
        assert!(session.derived.iter().any(|d| d.id == derived_id));

        let obs = Observations::read(&session);
        assert_eq!(obs.numeric.len(), 1);
        assert_eq!(obs.numeric[0].name, "电压");
        let json = serde_json::to_string(&obs).unwrap();
        let roundtrip: Observations = serde_json::from_str(&json).unwrap();
        assert!(roundtrip.compile().is_ok());
        super::Extra { observations: Some(roundtrip), ..Default::default() }.validate().unwrap();
    }
}
