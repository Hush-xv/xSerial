//! xSerial's settings search terms, draft reset and numeric inputs.
use super::*;
pub(super) const LOCATE_DURATION: Duration = Duration::from_millis(1800);
pub(super) const ICONS: [I; 10] = [
    I::Palette,
    I::Sparkles,
    I::ScrollText,
    I::ArrowLeftRight,
    I::Keyboard,
    I::Monitor,
    I::Info,
    I::Sparkles,
    I::Monitor,
    I::Download,
];
pub(super) const ITEMS: [(&str, usize, &str); 43] = [
    (
        "主题",
        0,
        "深色 浅色 系统 外观 琉璃 暖瓷 暖白 黑曜 暖碳 Prism",
    ),
    ("界面缩放", 0, "比例 DPI"),
    ("界面字体", 0, "菜单"),
    ("界面字号", 0, "字体 大小"),
    ("日志等宽字体", 2, "文本 HEX"),
    ("日志字号", 2, "字体 行高"),
    ("界面动画", 1, "动效 过渡"),
    ("日志刷新上限", 1, "FPS 帧率"),
    ("后台节能", 1, "失焦 刷新"),
    ("图形渲染", 5, "GPU 诊断 显卡"),
    (ACTIONS[0], 4, "快捷键"),
    (ACTIONS[1], 4, "快捷键"),
    (ACTIONS[2], 4, "快捷键"),
    (ACTIONS[3], 4, "快捷键"),
    ("日志行距", 2, "紧凑 标准 宽松"),
    ("发送快捷键", 3, "回车 Enter Ctrl"),
    ("xSerial", 6, "版本 软件许可 开源 关于"),
    ("通道与高亮配色", 2, "颜色 波形 HEX RGB 日志"),
    ("备份与恢复", 6, "设置 导出 导入 外观 快捷键"),
    ("Prism 模式", 7, "主题 黑曜 暖白 轻量 完整 强调色 圆角 深浅 系统透明效果 面板底色 日志底色"),
    ("环境与字符", 7, "环境光 强度 字符波纹 有日志 保持 HEX 二进制"),
    ("液态玻璃", 7, "折射 高光 棱镜边光 任务流光 发送框底色 平滑光标 字体 任务岛"),
    ("壁纸与取色", 7, "背景 动图 视频 导入 自动取色 智能取色 位置 收藏 最近使用 柔化"),
    ("伙伴与动效", 7, "像素 动画 节能 刷新 伙伴 输入优先 滚动 冻结 阅读 帧率 空闲 暂停背景 编队 冬装 落雪 互动 图鉴 摆件 喂食 咖啡 迷你蟹 工作台 成长 打盹 失焦 休眠"),
    (
        "窗口过渡动画",
        1,
        "Window transitions 显示、隐藏、最小化与还原时淡入淡出。",
    ),
    (
        "快捷入口淡入",
        1,
        "Tray fade-in 从托盘恢复时使用窗口过渡动画。",
    ),
    (
        "曲线动画",
        1,
        "Chart animation 通信速率曲线的刷新上限，受显示器刷新率限制。",
    ),
    (
        "后台刷新间隔",
        1,
        "Background interval 后台节能开启时生效，不改变串口收发。",
    ),
    (
        "隐藏后释放缓存",
        1,
        "Release hidden chart cache 只释放可重建的曲线贴图，不清除采集数据。",
    ),
    (
        "硬件加速",
        1,
        "Hardware acceleration 关闭时使用 CPU 软件渲染。重启生效。",
    ),
    ("渲染 GPU", 1, "Rendering GPU 不可用时自动回退。重启生效。"),
    (
        "恢复工作区",
        8,
        "Restore workspace 恢复上次面板与会话布局，不自动连接或恢复发送。",
    ),
    (
        "恢复窗口位置",
        8,
        "Restore window placement 启动时恢复上次的大小和位置。",
    ),
    ("启动页面", 8, "Startup view 启动时选择默认视图。"),
    (
        "关闭到托盘",
        8,
        "Close to tray 关闭主窗口时继续运行。右键托盘图标可退出。",
    ),
    (
        "开机自动启动",
        8,
        "Start at sign-in 当前用户登录 Windows 时启动，不自动连接。",
    ),
    ("通信速率单位", 2, "Transfer rate unit 用于通信速率显示。"),
    (
        "数据容量单位",
        2,
        "Data size unit 只改变显示，不改变缓存容量。",
    ),
    ("界面语言", 0, "Language 跟随系统或指定语言。"),
    (
        "清理发送历史",
        9,
        "Clear send history 只清理发送历史，保留指令库、日志和采集文件。",
    ),
    (
        "自动检查更新",
        9,
        "Check for updates 启动时自动检查 GitHub Releases 更新 24 小时节流",
    ),
    ("更新通道", 9, "Update channel 选择接收的版本范围 稳定版 测试版"),
    (
        "检查更新",
        9,
        "Check for updates now 版本 检查更新 手动检查 GitHub Releases",
    ),
];
fn different(i: usize, a: &Appearance, b: &Appearance) -> bool {
    match i {
        0 => a.theme != b.theme,
        1 => a.zoom != b.zoom,
        2 => a.ui != b.ui,
        3 => a.body != b.body,
        4 => a.mono != b.mono,
        5 => a.log != b.log,
        6 => a.performance.motion != b.performance.motion,
        7 => a.performance.rate != b.performance.rate,
        8 => a.performance.saving != b.performance.saving,
        10..=13 => a.keys[i - 10] != b.keys[i - 10],
        14 => a.spacing != b.spacing,
        15 => a.enter_send != b.enter_send,
        17 => a.colors != b.colors,
        19..=23 => a.optics.group_changed(&b.optics, i) || i == 21 && a.code_family != b.code_family || i == 22 && (a.gallery != b.gallery || a.saved_walls != b.saved_walls || a.recent_walls != b.recent_walls),
        24 => a.performance.window_motion != b.performance.window_motion,
        25 => a.performance.fade != b.performance.fade,
        26 => a.performance.charts != b.performance.charts,
        27 => a.performance.background != b.performance.background,
        28 => a.performance.release != b.performance.release,
        29 => a.performance.software != b.performance.software,
        30 => a.performance.adapter != b.performance.adapter,
        31 => a.desktop.workspace != b.desktop.workspace,
        32 => a.desktop.position != b.desktop.position,
        33 => a.desktop.start != b.desktop.start,
        34 => a.desktop.tray != b.desktop.tray,
        35 => a.desktop.autorun != b.desktop.autorun,
        36 => a.desktop.bits != b.desktop.bits,
        37 => a.desktop.decimal != b.desktop.decimal,
        38 => a.desktop.language != b.desktop.language,
        40 => a.desktop.check != b.desktop.check,
        41 => a.desktop.beta != b.desktop.beta,
        _ => false,
    }
}
pub(super) fn changes(a: &Appearance, b: &Appearance) -> usize {
    (0..ITEMS.len()).filter(|&i| different(i, a, b)).count()
}
pub(super) fn results(query: &str) -> Vec<usize> {
    let tokens = argus_gpui_logic::section_search::parse_query(query);
    let mut ids: Vec<_> = ITEMS
        .iter()
        .enumerate()
        .filter(|(id, (name, page, hint))| {
            argus_gpui_logic::section_search::card_matches(
                &tokens,
                PAGES[*page],
                &[
                    name.to_string(),
                    label(*id).to_owned(),
                    tr(PAGES[*page]).to_owned(),
                    hint.to_string(),
                ],
            )
        })
        .map(|(i, _)| i)
        .collect();
    ids.sort_by_key(|&id| {
        (
            page_slot(ITEMS[id].1),
            match id {
                24 => 0,
                25 => 1,
                26 => 7,
                29 => 8,
                30 => 9,
                7 => 10,
                8 => 11,
                27 => 12,
                28 => 13,
                2 => 3,
                3 => 2,
                _ => id,
            },
        )
    });
    ids
}
impl Settings {
    pub(super) fn clear_query(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |q, cx| q.set_value("", w, cx));
        // InputState::set_value is silent. Match explicit clear to keyboard editing.
        self.matches = results("");
        self.result = 0;
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub(super) fn locate(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.clear_query(w, cx);
        self.change_page(ITEMS[id].1, cx);
        let marker = (id, Instant::now());
        self.located = Some(marker);
        // A stationary highlight needs one expiry wakeup, even if motion is
        // disabled midway. Never clear a newer result from an older timer.
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(LOCATE_DURATION).await;
            let _ = weak.update(cx, |s, cx| {
                if s.located == Some(marker) {
                    s.located = None;
                    cx.notify();
                }
            });
        }).detach();
        self.rail.reveal = Some(id);
        self.rail.saved_offset = None;
    }

    pub(super) fn reset_field(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        let b = Appearance::default();
        let a = &mut self.draft;
        match id {
            0 => a.theme = b.theme,
            1 => a.zoom = b.zoom,
            2 => a.ui = b.ui,
            3 => a.body = b.body,
            4 => a.mono = b.mono,
            5 => a.log = b.log,
            6 => a.performance.motion = b.performance.motion,
            7 => a.performance.rate = b.performance.rate,
            8 => a.performance.saving = b.performance.saving,
            10..=13 => a.keys[id - 10] = b.keys[id - 10],
            14 => a.spacing = b.spacing,
            15 => a.enter_send = b.enter_send,
            17 => a.colors = b.colors,
            24 => a.performance.window_motion = b.performance.window_motion,
            25 => a.performance.fade = b.performance.fade,
            26 => a.performance.charts = b.performance.charts,
            27 => a.performance.background = b.performance.background,
            28 => a.performance.release = b.performance.release,
            29 => a.performance.software = b.performance.software,
            30 => a.performance.adapter = b.performance.adapter,
            31 => a.desktop.workspace = b.desktop.workspace,
            32 => a.desktop.position = b.desktop.position,
            33 => a.desktop.start = b.desktop.start,
            34 => a.desktop.tray = b.desktop.tray,
            35 => a.desktop.autorun = b.desktop.autorun,
            36 => a.desktop.bits = b.desktop.bits,
            37 => a.desktop.decimal = b.desktop.decimal,
            38 => a.desktop.language = b.desktop.language,
            40 => a.desktop.check = b.desktop.check,
            41 => a.desktop.beta = b.desktop.beta,
            _ => return,
        }
        if matches!(id, 1 | 3 | 5) {
            self.sync_numbers(w, cx);
        }
        self.capture = None;
        self.note = "";
        cx.notify()
    }
    pub(super) fn number_fields(w: &mut Window, cx: &mut Context<Self>) -> [Entity<InputState>; 3] {
        let d = current();
        std::array::from_fn(|i| {
            let val = [d.zoom, d.body, d.log][i];
            let field = cx.new(|cx| InputState::new(w, cx).default_value(val.to_string()));
            cx.subscribe_in(
                &field,
                w,
                move |s: &mut Settings, field, e: &InputEvent, w, cx| {
                    let val = field.read(cx).value();
                    let limits = [
                        &appearance::SCALE,
                        &appearance::UI_BODY,
                        &appearance::LOG_SIZE,
                    ][i];
                    let slot = match i {
                        0 => &mut s.draft.zoom,
                        1 => &mut s.draft.body,
                        _ => &mut s.draft.log,
                    };
                    match e {
                        InputEvent::Change => {
                            if let Ok(n) = val.trim().parse::<u8>()
                                && limits.contains(n)
                            {
                                *slot = n;
                                s.note = ""
                            } else {
                                s.note = "数值超出范围，完成编辑后将自动调整"
                            }
                        }
                        InputEvent::Blur | InputEvent::PressEnter { .. } => {
                            if val.trim().parse::<u8>().ok() != Some(*slot) {
                                if val.trim().parse::<f64>().is_ok_and(f64::is_finite) {
                                    *slot = limits.parse(&val) as u8
                                }
                                let text = slot.to_string();
                                field.update(cx, |state, cx| state.set_value(text, w, cx));
                                s.note = "";
                            }
                            if matches!(e, InputEvent::PressEnter { .. }) {
                                s.focus.focus(w, cx)
                            }
                        }
                        _ => return,
                    }
                    cx.notify();
                },
            )
            .detach();
            field
        })
    }
    pub(super) fn sync_numbers(&self, w: &mut Window, cx: &mut Context<Self>) {
        for (field, n) in
            self.numbers
                .iter()
                .zip([self.draft.zoom, self.draft.body, self.draft.log])
        {
            if field.read(cx).value().as_ref() != n.to_string() {
                field.update(cx, |s, cx| s.set_value(n.to_string(), w, cx));
            }
        }
    }
    pub(super) fn number(&self, index: usize, w: &Window, cx: &Context<Self>) -> Div {
        let field = &self.numbers[index];
        let limit = [
            &appearance::SCALE,
            &appearance::UI_BODY,
            &appearance::LOG_SIZE,
        ][index];
        row()
            .gap_2()
            .child(
                div()
                    .id(("number", index))
                    .w(widgets::font_size(70.).max(px(64.)))
                    .child(widgets::text_box(
                        field,
                        widgets::input(field),
                        Palette::settings(cx),
                        false,
                        w,
                        cx,
                    ))
                    .capture_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                        let up = match e.keystroke.key.as_str() {
                            "up" => true,
                            "down" => false,
                            _ => return,
                        };
                        let field = &s.numbers[index];
                        let next = limit.spin(&field.read(cx).value(), up);
                        if let Some(n) = next {
                            field.update(cx, |v, cx| v.set_value(n.to_string(), w, cx));
                            match index {
                                0 => s.draft.zoom = n as u8,
                                1 => s.draft.body = n as u8,
                                _ => s.draft.log = n as u8,
                            }
                            s.note = "";
                            cx.notify();
                        }
                        cx.stop_propagation();
                        w.prevent_default()
                    })),
            )
            .child(if index == 0 { "%" } else { "px" })
    }
}
