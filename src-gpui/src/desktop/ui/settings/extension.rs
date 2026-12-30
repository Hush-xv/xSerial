use super::*;
use gpui_kit::component::switch::Switch;
type AdapterKey = (u32, u32, Option<u32>, Option<(u32, u32, u32)>);
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(in crate::desktop) struct DesktopPrefs {
    pub(in crate::desktop) workspace: bool,
    pub(in crate::desktop) position: bool,
    pub(in crate::desktop) start: u8,
    pub(in crate::desktop) tray: bool,
    #[serde(skip)]
    pub(in crate::desktop) autorun: bool,
    pub(in crate::desktop) bits: bool,
    pub(in crate::desktop) decimal: bool,
    pub(in crate::desktop) language: u8,
    pub(in crate::desktop) check: bool,
    pub(in crate::desktop) beta: bool,
}
impl Default for DesktopPrefs {
    fn default() -> Self {
        Self {
            workspace: true,
            position: true,
            start: 0,
            tray: false,
            autorun: false,
            bits: false,
            decimal: false,
            language: 0,
            check: false,
            beta: false,
        }
    }
}
impl DesktopPrefs {
    pub(super) fn valid(self) -> bool {
        self.start < 5 && self.language < 3
    }
}
pub(in crate::desktop) fn desktop_prefs() -> DesktopPrefs {
    CURRENT.with_borrow(|v| v.desktop)
}
pub(super) fn label(id: usize) -> &'static str {
    if !english() {
        return rail::ITEMS[id].0;
    }
    match id {
        24 => "Window transitions",
        25 => "Tray fade-in",
        26 => "Chart animation",
        27 => "Background interval",
        28 => "Release hidden chart cache",
        29 => "Hardware acceleration",
        30 => "Rendering GPU",
        31 => "Restore workspace",
        32 => "Restore window placement",
        33 => "Startup view",
        34 => "Close to tray",
        35 => "Start at sign-in",
        36 => "Transfer rate unit",
        37 => "Data size unit",
        38 => "Language",
        39 => "Clear send history",
        40 => "Check for updates",
        41 => "Update channel",
        _ => tr(rail::ITEMS[id].0),
    }
}
#[cfg(windows)]
pub(in crate::desktop) fn graphics_request() {
    use gpui_kit::gpui::{
        WindowsAdapterTarget, WindowsGraphicsRequest as Request, set_windows_graphics_request,
    };
    let p = Appearance::read().unwrap_or_default().performance;
    set_windows_graphics_request(if p.software {
        Request::Software
    } else if let Some((vendor_id, device_id, sub_sys_id, pci)) = p.adapter {
        Request::Adapter(WindowsAdapterTarget {
            vendor_id,
            device_id,
            sub_sys_id,
            pci,
        })
    } else {
        Request::Auto
    });
}
impl Settings {
    fn gpu_value(&self) -> Option<AdapterKey> {
        self.draft.performance.adapter
    }
    pub(super) fn toggle(
        &self,
        id: usize,
        name: &'static str,
        on: bool,
        p: Palette,
        cx: &Context<Self>,
        change: fn(&mut Appearance, bool),
    ) -> AnyElement {
        row()
            .gap_2()
            .child(if on { tr("开") } else { tr("关") })
            .child(
                Switch::new(name)
                    .checked(on)
                    .color(p.accent)
                    .accessibility_label(label(id))
                    .on_change(cx.listener(move |s, v: &bool, _, cx| {
                        change(&mut s.draft, *v);
                        s.note = "";
                        cx.notify()
                    })),
            )
            .into_any_element()
    }
    pub(super) fn gpu_choice(&self, cx: &Context<Self>) -> AnyElement {
        if self.draft.performance.software {
            return tr("软件渲染").into_any_element();
        }
        let mut names = vec![tr("自动").to_owned()];
        let mut values = vec![None];
        #[cfg(windows)]
        {
            thread_local! {static CARDS:Vec<gpui_kit::gpui::WindowsAdapterInfo>=gpui_kit::gpui::windows_graphics_adapters();}
            CARDS.with(|cards| {
                for c in cards {
                    let a = c.target;
                    names.push(c.name.clone());
                    values.push(Some((a.vendor_id, a.device_id, a.sub_sys_id, a.pci)));
                }
            });
        }
        let selected = values
            .iter()
            .position(|x| *x == self.gpu_value())
            .unwrap_or_else(|| {
                names.push(tr("不可用 · 自动回退").into());
                values.push(self.gpu_value());
                values.len() - 1
            });
        let owner = cx.weak_entity();
        let trigger = widgets::plain("adapter", Palette::settings(cx))
            .w(px(204.))
            .overflow_hidden()
            .label(names[selected].clone());
        select::picker(trigger, names, selected, 300., move |i, _, cx| {
            let _ = owner.update(cx, |s, cx| {
                s.draft.performance.adapter = values[i];
                s.note = "";
                cx.notify()
            });
        })
        .palette(Palette::settings(cx))
        .into_any_element()
    }
    pub(super) fn history_button(&self, cx: &Context<Self>) -> AnyElement {
        let count = self
            .owner
            .read_with(cx, |app, _| {
                (
                    app.tabs.iter().map(|t| t.history.len()).sum::<usize>(),
                    app.prefs
                        .borrow()
                        .history
                        .values()
                        .map(Vec::len)
                        .sum::<usize>(),
                )
            })
            .unwrap_or_default();
        let confirm = self.history_preview == Some(count);
        let text = if confirm {
            format!(
                "{} {} / {} · {}",
                tr("会话 / 已保存"),
                count.0,
                count.1,
                tr("确认清理")
            )
        } else {
            tr("预览范围").to_owned()
        };
        row()
            .gap_1()
            .when(confirm, |r| {
                r.child(
                    btn("cancel-history", tr("取消")).on_click(cx.listener(|s, _, _, cx| {
                        s.history_preview = None;
                        cx.notify()
                    })),
                )
            })
            .child(
                btn("wipe-history", text)
                    .disabled(count == (0, 0))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if confirm {
                            s.history_preview = None;
                            s.note = match s.owner.update(cx, |app, cx| {
                                let mut prefs = app.prefs.borrow_mut();
                                if count
                                    != (
                                        app.tabs.iter().map(|t| t.history.len()).sum(),
                                        prefs.history.values().map(Vec::len).sum(),
                                    )
                                {
                                    return false;
                                }
                                if !prefs.history.is_empty() && !prefs.clear_saved_history() {
                                    return false;
                                }
                                drop(prefs);
                                for t in &mut app.tabs {
                                    t.history.clear();
                                    t.opts.history_changed = false;
                                }
                                cx.notify();
                                true
                            }) {
                                Ok(true) => "已清理发送历史",
                                _ => "历史已变化或写入失败，请重新预览",
                            };
                        } else {
                            s.history_preview = Some(count)
                        }
                        cx.notify()
                    })),
            )
            .into_any_element()
    }
}

pub(in crate::desktop) fn english() -> bool {
    match desktop_prefs().language {
        1 => false,
        2 => true,
        _ => {
            static SYSTEM: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            *SYSTEM.get_or_init(|| {
                #[cfg(windows)]
                {
                    unsafe {
                        windows::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff != 4
                    }
                }
                #[cfg(not(windows))]
                {
                    std::env::var("LANG").is_ok_and(|v| !v.starts_with("zh"))
                }
            })
        }
    }
}
pub(in crate::desktop) fn tr(s: &'static str) -> &'static str {
    if !english() {
        return s;
    }
    match s {
        "极光湾" => "Aurora",
        "晚霞" => "Dusk",
        "月海" => "Moon",
        "雾岚" => "Mist",
        "暖沙" => "Dunes",
        "碧湖" => "Lake",
        "增加" => "Increase",
        "减少" => "Decrease",
        "增加 1" => "Increase by 1",
        "减少 1" => "Decrease by 1",
        "普通主题叠加 Prism 光效" => "Apply Prism to other themes",
        "系统浅色" => "System light",
        "系统深色" => "System dark",
        "光效模式" => "Effects",
        "轻量 · 保留壁纸和伙伴" => "Lite · Wallpaper and pets",
        "完整 · 交互" => "Full · Interactive",
        "强调色" => "Accent",
        "跟随主题或壁纸" => "Theme or wallpaper",
        "钴蓝" => "Cobalt",
        "鸢尾" => "Iris",
        "琥珀" => "Amber",
        "中性" => "Neutral",
        "材质" => "Material",
        "玻璃" => "Glass",
        "柔和" => "Soft",
        "素面" => "Solid",
        "跟随系统透明效果" => "Use system transparency setting",
        "圆角" => "Corners",
        "小" => "Small",
        "大" => "Large",
        "标题栏" => "Title bar",
        "实色" => "Solid",
        "磨砂" => "Frosted",
        "通透" => "Clear",
        "沉浸" => "Immersive",
        "面板底色" => "Panel opacity",
        "日志底色" => "Log opacity",
        "选择 Prism 主题后预览，应用后更新主窗口。" => "Select a Prism theme to preview it. Apply to update the main window.",
        "环境光" => "Ambient light",
        "光效强度" => "Light intensity",
        "空白区字符波纹" => "Character ripples",
        "轻柔" => "Subtle",
        "鲜明" => "Vivid",
        "字符集" => "Characters",
        "混合" => "Mixed",
        "十六进制" => "Hex",
        "二进制" => "Binary",
        "仅在空白文本区显示字符，移入或点击产生波纹。" => "Move or click in the empty log to create ripples.",
        "折射强度" => "Refraction",
        "发送框透光随面板和折射强度变化" => "Link opacity to panel and refraction",
        "发送框底色" => "Editor opacity",
        "棱镜边光" => "Prism rim",
        "指针高光" => "Pointer light",
        "任务流光" => "Task glow",
        "标题栏任务进度" => "Title bar progress",
        "平滑光标" => "Smooth caret",
        "发送框字体" => "Editor font",
        "跟随界面" => "Interface font",
        "跟随日志" => "Log font",
        "本机字体" => "Installed font",
        "本地演示" => "Local demo",
        "完成" => "Complete",
        "停止" => "Stop",
        "失败" => "Fail",
        "发送框预览   AT+INFO  0x7E" => "Editor preview   AT+INFO  0x7E",
        "演示仅更新预览，不会发送数据。" => "The demo sends no data.",
        "显示壁纸" => "Show wallpaper",
        "精选" => "Featured",
        "本地" => "Local",
        "收藏" => "Favorites",
        "最近使用" => "Recent",
        "极光流光" => "Spectrum",
        "✓ 极光流光" => "✓ Spectrum",
        "本机双码流 · 12 秒循环" => "Dual tracks · 12 s loop",
        "轻量流光" => "Lightweight animation",
        "优先使用本机 Prism 极光视频" => "Prefer local Prism Spectrum video",
        "本地壁纸" => "Local wallpaper",
        "场景" => "Scene",
        "本地图片、GIF 或视频" => "Local image or video",
        "读取中…" => "Reading…",
        "当前壁纸" => "Current wallpaper",
        "取消收藏" => "Unfavorite",
        "暂无壁纸" => "No wallpapers yet",
        "确认移除" => "Confirm removal",
        "移除" => "Remove",
        "仅从列表移除，保留本地文件" => "Remove from list and keep the file",
        "自动取色" => "Automatic colors",
        "图片适配" => "Image size",
        "填充" => "Cover",
        "完整显示" => "Contain",
        "壁纸位置" => "Position",
        "居中" => "Center",
        "靠左" => "Left",
        "靠右" => "Right",
        "靠上" => "Top",
        "靠下" => "Bottom",
        "遮罩" => "Shade",
        "壁纸柔化" => "Blur",
        "导入时保存本地副本，移除仅清除列表项。动图和视频静音循环播放。" => "Imports keep a local copy. Removing only clears the list entry. Animations and videos loop silently.",
        "像素伙伴" => "Pixel companion",
        "猫" => "Cat",
        "螃蟹" => "Crab",
        "鲸" => "Whale",
        "小龙" => "Dragon",
        "伙伴编队" => "Team",
        "单独" => "Solo",
        "搭档" => "Pair",
        "全员" => "All",
        "自由编队" => "Custom",
        "空位" => "Empty",
        "伙伴尺寸" => "Size",
        "中" => "Medium",
        "空闲打盹" => "Sleep when idle",
        "响应任务状态" => "React to tasks",
        "伙伴工作台" => "Pet workbench",
        "冬装" => "Winter clothes",
        "迷你蟹" => "Mini crabs",
        "打字落雪" => "Snow while typing",
        "舞台摆件" => "Stage props",
        "昼夜自动" => "Day and night",
        "台灯" => "Lamp",
        "灯笼" => "Lantern",
        "蜡烛" => "Candle",
        "篝火" => "Campfire",
        "水晶" => "Crystal",
        "星光瓶" => "Star jar",
        "仙人掌" => "Cactus",
        "沙漏" => "Hourglass",
        "咖啡" => "Coffee",
        "书堆" => "Books",
        "黑胶" => "Vinyl",
        "伙伴互动" => "Interactions",
        "收起舞台" => "Hide stage",
        "展开舞台和图鉴" => "Show stage and collection",
        "任务反应" => "Task reactions",
        "摸摸" => "Pet",
        "甜甜圈" => "Donut",
        "叠叠乐" => "Stack",
        "抛高高" => "Toss",
        "小剧场" => "Play",
        "做计划" => "Plan",
        "换班" => "Switch",
        "打个盹" => "Nap",
        "需要两只以上伙伴" => "Requires two companions",
        "轻触、长按或拖动伙伴。互动进度即时保存，外观设置需点击应用。" => "Tap, hold or drag. Progress saves immediately. Apply to save appearance.",
        "猫冬装" => "Cat outfit",
        "螃蟹冬装" => "Crab outfit",
        "鲸冬装" => "Whale outfit",
        "小龙冬装" => "Dragon outfit",
        "光效动画" => "Motion",
        "静止" => "Still",
        "均衡" => "Balanced",
        "流畅" => "Fluid",
        "轻微" => "Minimal",
        "高刷新率光效" => "High refresh rate",
        "负载自适应" => "Adapt to load",
        "输入优先" => "Prioritize input",
        "滚动时冻结背景" => "Freeze while scrolling",
        "阅读时降低壁纸帧率" => "Lower video rate while reading",
        "空闲时暂停背景" => "Pause when idle",
        "简化界面过渡，保留 Prism 动效" => "Reduce interface motion only",
        "切换窗口时暂停光效" => "Pause effects when inactive",
        "失焦时暂停视频" => "Pause video when inactive",
        "最小化时释放光效资源" => "Release effects when minimized",
        "允许后台播放需同时关闭两个失焦暂停开关。伙伴只在空白区活动。" => "Turn off both pause options for background playback. Companions stay in the empty log.",
        "选择本地壁纸" => "Choose wallpaper",
        "打开文件选择器失败" => "Could not open file picker",
        "设置已变化，请重新选择壁纸" => "Settings changed. Select a wallpaper again.",
        "已加载壁纸，点击应用保存" => "Wallpaper loaded. Apply to save.",
        "壁纸丢失或已变化，已回到主题背景" => "Wallpaper changed or missing. Using the theme background.",
        "外观与阅读" => "Appearance",
        "动画与性能" => "Motion",
        "日志显示" => "Log display",
        "收发设置" => "Transfer",
        "快捷键" => "Shortcuts",
        "图形渲染" => "Graphics",
        "关于" => "About",
        "Prism 光效" => "Prism",
        "启动与窗口" => "Startup",
        "数据与更新" => "Data & updates",
        "自动" => "Automatic",
        "不可用 · 自动回退" => "Missing · automatic",
        "跟随系统" => "System",
        "简体中文" => "简体中文",
        "开启" => "On",
        "关闭" => "Off",
        "软件渲染" => "Software",
        "默认" => "Default",
        "串口会话" => "Serial",
        "模拟会话" => "Simulator",
        "通信监视器" => "Monitor",
        "Trice 设置" => "Trice settings",
        "稳定版" => "Stable",
        "测试版" => "Beta",
        "会话 / 已保存" => "Open / saved",
        "确认清理" => "Clear",
        "预览范围" => "Preview",
        "取消" => "Cancel",
        "主题" => "Theme",
        "界面缩放" => "Scale",
        "界面字体" => "UI font",
        "界面字号" => "UI font size",
        "日志等宽字体" => "Log font",
        "日志字号" => "Log size",
        "界面动画" => "Interface motion",
        "日志刷新上限" => "Log refresh limit",
        "后台节能" => "Background saving",
        "窗口置顶" => "Always on top",
        "上次使用的会话" => "Previous session",
        "高亮设置" => "Highlighting",
        "日志行距" => "Line spacing",
        "发送快捷键" => "Send shortcut",
        "通道与高亮配色" => "Channel colors",
        "备份与恢复" => "Backup and restore",
        "Prism 模式" => "Prism mode",
        "环境与字符" => "Ambient effects",
        "液态玻璃" => "Liquid glass",
        "壁纸与取色" => "Wallpaper",
        "伙伴与动效" => "Companions",
        "从不" => "Never",
        "1 分钟" => "1 min",
        "5 分钟" => "5 min",
        "15 分钟" => "15 min",
        "流畅 · 120 FPS" => "Smooth · 120 FPS",
        "节能 · 15 FPS" => "Eco · 15 FPS",
        "常规 · 30 FPS" => "Normal · 30 FPS",
        "均衡 · 60 FPS" => "Balanced · 60 FPS",
        "显示、隐藏、最小化与还原时淡入淡出。" => {
            "Fade when showing, hiding, minimizing or restoring the window."
        }
        "从托盘恢复时使用窗口过渡动画。" => {
            "Use the window transition when restoring from the tray."
        }
        "通信速率曲线的刷新上限，受显示器刷新率限制。" => {
            "Rate chart limit, capped by the display refresh rate."
        }
        "后台节能开启时生效，不改变串口收发。" => {
            "Applies to background drawing only."
        }
        "只释放可重建的曲线贴图，不清除采集数据。" => {
            "Release chart textures only. Captured data is retained."
        }
        "关闭时使用 CPU 软件渲染。重启生效。" => {
            "Turn off to use software rendering. Restart required."
        }
        "不可用时自动回退。重启生效。" => {
            "Falls back automatically if unavailable. Restart required."
        }
        "恢复上次面板与会话布局，不自动连接或恢复发送。" => {
            "Restore panels and tabs without connecting or sending."
        }
        "启动时恢复上次的大小和位置。" => {
            "Restore the previous window size and position."
        }
        "启动时选择默认视图。" => "Choose the initial view.",
        "关闭主窗口时继续运行。右键托盘图标可退出。" => {
            "Keep running on close. Right-click the tray icon to quit."
        }
        "当前用户登录 Windows 时启动，不自动连接。" => {
            "Start at Windows sign-in without connecting."
        }
        "用于通信速率显示。" => "Display unit for transfer rates.",
        "只改变显示，不改变缓存容量。" => {
            "Display only. Buffer limits are unchanged."
        }
        "跟随系统或指定语言。" => "Use the system language or choose a language.",
        "只清理发送历史，保留指令库、日志和采集文件。" => {
            "Keep commands, logs and captures."
        }
        "启动时检查，未配置更新源时不联网。" => {
            "Check on launch. No connection without a configured source."
        }
        "选择接收的版本范围。" => "Choose which versions to check.",
        "整体调整文字、图标与控件，范围 80%–150%。" => {
            "Scale text, icons and controls from 80% to 150%."
        }
        "用于菜单、面板和工具栏。" => "Menus, panels and toolbars.",
        "基础字号 12–15 px，缩放前生效。" => "Base size before scaling, 12–15 px.",
        "用于实时日志、HEX 与离线日志。" => "For live, HEX and offline logs.",
        "字号 12–18 px，行高与折行同步调整。" => {
            "12–18 px. Line height and wrapping follow the font."
        }
        "控制页面切换、导航标记和面板过渡。" => {
            "Animate page changes, navigation and panels."
        }
        "自动模式按数据积压调整，最高 60 FPS。收发周期保持不变。" => {
            "Auto adapts to pending data up to 60 FPS."
        }
        "失焦时使用下方的后台刷新间隔。" => {
            "Use the background interval when inactive."
        }
        "查看渲染设备、加速模式与当前会话的刷新统计。" => {
            "View the renderer, GPU and session refresh statistics."
        }
        "实时与离线日志的行距。" => "Line spacing in live and offline logs.",
        "选择 Enter 发送时，使用 Shift+Enter 换行。" => {
            "When Enter sends, Shift+Enter inserts a new line."
        }
        "选择色块后输入 HEX 或选择色调，前五色也用于关键词高亮" => {
            "Enter HEX or select a hue. The first five also highlight keywords."
        }
        "选择导入或导出的分组" => "Select groups to import or export.",
        "串口调试助手 · Rust / GPUI Kit · Reasonix Desktop" => {
            "Serial console · Rust / GPUI Kit · Argus-GPUI"
        }
        "恢复默认" => "Reset",
        "重试保存" => "Retry",
        "关闭设置中心？" => "Close settings?",
        "放弃并关闭" => "Discard",
        "应用并关闭" => "Apply and close",
        "有未应用的修改，关闭前是否保存？" => "Save changes before closing?",
        "应用" => "Apply",
        "搜索设置" => "Search",
        "已应用并保存" => "Saved",
        "已清理发送历史" => "History cleared",
        "设置" => "Settings",
        "新建" => "New",
        "设置中心…    Ctrl+," => "Settings…    Ctrl+,",
        "快捷键    Ctrl+/" => "Shortcuts    Ctrl+/",
        "外观未保存" => "Unsaved",
        "主题与快捷键" => "Theme & shortcuts",
        "串口设置" => "Port settings",
        "模拟回环" => "Loopback",
        "虚拟对连" => "Virtual pair",
        "真实串口" => "Serial",
        "管理设备" => "Devices",
        "已连接" => "Connected",
        "已断开" => "Offline",
        "发送的字节由另一端接收。" => "Data is sent to the other endpoint.",
        "发送内容在本会话原样返回。" => "Data loops back to this session.",
        "数据源" => "Source",
        "本地回环" => "Loopback",
        "日志行数" => "Rows",
        "待显示" => "Pending",
        "断开后请新建虚拟对连。" => "Create a new pair after disconnecting.",
        "离线模拟，不访问真实串口。" => "Simulation only.",
        "断开连接" => "Disconnect",
        "重新连接" => "Reconnect",
        "正在断开…" => "Closing…",
        "正在打开…" => "Opening…",
        "未发现串口" => "No ports",
        "选择串口" | "请选择串口" => "Select port",
        "串口设备" => "Port",
        "管理" => "Manage",
        "通信参数" => "Connection",
        "波特率" => "Baud",
        "数据位" => "Data",
        "停止位" => "Stop",
        "校验位" => "Parity",
        "流控" => "Flow",
        "控制信号" => "Signals",
        "自动重连" => "Retry",
        "打开串口" => "Open",
        "确认打开" => "Confirm",
        "通信速率" => "Rates",
        "通信统计" => "Statistics",
        "累计接收" => "Received",
        "累计发送" => "Sent",
        "通信错误" => "Errors",
        "发送" => "Send",
        "清空日志" => "Clear log",
        "文本" => "Text",
        "发送格式" => "Format",
        "结束符" => "Ending",
        "校验" => "Check",
        "发送文件" => "Send file",
        "启动定时" => "Repeat",
        "暂停显示" => "Pause",
        "恢复显示" => "Resume",
        "发送历史" => "History",
        "指令库" => "Commands",
        "存为指令" => "Save command",
        "添加常用指令" => "Add shortcut",
        "常用" => "Favorites",
        "打开日志…" => "Open log…",
        "查找" => "Find",
        "录制" => "Record",
        "导出" => "Export",
        "更多" => "More",
        "全部" => "All",
        "过滤" => "Filter",
        "高亮" => "Highlight",
        "会话" => "Session",
        "正在跟随" => "Following",
        "暂无收发数据" => "No data",
        "串口未连接" => "Port closed",
        "会话已断开" => "Disconnected",
        "在左侧选择串口，确认参数后连接" => {
            "Choose a port and check the parameters before connecting."
        }
        "输入发送内容…" => "Type a message…",
        "标准" => "Normal",
        "紧凑" => "Compact",
        "宽松" => "Relaxed",
        "查看诊断" => "Details",
        "收起诊断" => "Collapse",
        "恢复默认快捷键" => "Reset keys",
        "导入…" => "Import…",
        "导出…" => "Export…",
        "开" => "On",
        "关" => "Off",
        "浅色" => "Light",
        "深色" => "Dark",
        "琉璃浅" => "Crystal",
        "暖白" => "Warm white",
        "黑曜深" => "Obsidian",
        "暖碳深" => "Carbon",
        "关闭会话" => "Close tab",
        "关闭其他会话" => "Close others",
        "关闭右侧会话" => "Close to right",
        "退出专注" => "Exit focus",
        "未配置更新源" => "Update source not configured",
        "已请求默认浏览器打开发布页" => "Asked the default browser to open the releases page",
        "正在请求系统打开发布页…" => "Requesting the releases page…",
        "运行环境受限，已请求系统打开发布页" => "Restricted environment. Asked Windows to open the releases page.",
        "打开浏览器失败，请点击「复制链接」后手动打开" => "Couldn’t open the browser. Use Copy link to open the page manually.",
        "复制链接" => "Copy link",
        "已复制发布页链接" => "Release link copied.",
        _ => s,
    }
}

pub(in crate::desktop) fn startup_check(cx: &mut Context<Console>) {
    if !desktop_prefs().check || super::super::update::auto_check_suppressed_by_args() {
        return;
    }
    cx.spawn(async move |owner, cx| {
        cx.background_executor()
            .timer(super::super::update::FIRST_CHECK_DELAY)
            .await;
        // Re-check live preferences on the UI thread in case the user toggled
        // Card 40 off or switched channels during the initial 60 s grace window.
        let mut beta = None;
        let _ = owner.update(cx, |_, _| {
            let prefs = desktop_prefs();
            if prefs.check {
                beta = Some(prefs.beta);
            }
        });
        let Some(include_prerelease) = beta else {
            return;
        };
        let Some(generation) = super::super::update::begin_auto_check(include_prerelease) else {
            return;
        };
        let _ = owner.update(cx, |_, cx| {
            super::notify_open_settings(cx);
        });
        let res = cx
            .background_spawn(async move {
                super::super::update::check_latest(VERSION, include_prerelease)
            })
            .await;
        super::super::update::finish_check(generation, res);
        let _ = owner.update(cx, |_, cx| {
            super::notify_open_settings(cx);
            cx.notify();
        });
    })
    .detach();
}

pub(super) fn update_hint(options: DesktopPrefs) -> &'static str {
    if !options.check {
        return if english() {
            "Off · Checks GitHub Releases only when clicked below."
        } else {
            "已关闭 · 仅手动点击下方「检查更新」时联网。"
        };
    }
    let snap = super::super::update::snapshot();
    match snap.status {
        super::super::update::UpdateStatus::Checking => {
            if english() {
                "Checking GitHub Releases…"
            } else {
                "正在连接 GitHub Releases 检查更新…"
            }
        }
        super::super::update::UpdateStatus::Available(_) => {
            if english() {
                "Update available · Review details and download below."
            } else {
                "发现新版本 · 请在下方查看更新说明并前往下载。"
            }
        }
        super::super::update::UpdateStatus::Failed(_) => {
            if english() {
                "On · Last check failed; retries in 6 h or retry manually below."
            } else {
                "已开启 · 上次检查失败，6 小时后自动重试或点击下方手动重试。"
            }
        }
        _ => {
            if english() {
                "On · Checks GitHub Releases 60 s after launch (24 h throttle, no auto-download)."
            } else {
                "已开启 · 启动 60 秒后自动检查（24 小时节流，不自动下载）。"
            }
        }
    }
}
