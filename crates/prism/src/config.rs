pub const WALLS: [&str; 8] = [
    "关闭",
    "极光湾",
    "晚霞",
    "月海",
    "雾岚",
    "暖沙",
    "碧湖",
    "极光流光",
];
pub const LOCAL: usize = WALLS.len();
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Optics {
    pub mode: usize,
    pub tone: usize,
    pub corner: usize,
    pub material: usize,
    pub ambient: bool,
    pub intensity: u8,
    pub ripple: usize,
    pub ripple_on_log: bool,
    pub alphabet: usize,
    pub glass: u8,
    pub liquid_glass: bool,
    pub wall_enabled: bool,
    pub rim: bool,
    pub highlight: bool,
    pub flow: bool,
    pub task_island: bool,
    pub high_refresh: bool,
    pub spectrum_video: bool,
    pub linked_glass: bool,
    pub caret: bool,
    pub wallpaper: usize,
    pub tint: bool,
    pub shade: u8,
    pub blur: u8,
    pub fit: usize,
    pub media_key: u64,
    pub companion: usize,
    pub party: usize,
    pub lineup: [usize; 3],
    pub pet_size: usize,
    pub pet_sleep: bool,
    pub pet_react: bool,
    pub pet_workbench: bool,
    pub winter: bool,
    pub coats: [bool; 4],
    pub snow: bool,
    pub ornament: usize,
    pub minis: bool,
    pub code_font: usize,
    pub reduce_host: bool,
    pub blur_saver: bool,
    pub pause_video: bool,
    pub deep_sleep: bool,
    pub pace: usize,
    pub adaptive: bool,
    pub title: usize,
    pub light_preset: usize,
    pub dark_preset: usize,
    pub position: usize,
    pub host_effects: bool,
    pub system_transparency: bool,
    pub input_priority: bool,
    pub freeze_scroll: bool,
    pub smart_video: bool,
    pub on_demand: bool,
    pub panel: u8,
    pub log_mask: u8,
    pub editor_opacity: u8,
}
impl Default for Optics {
    fn default() -> Self {
        Self {
            mode: 2,
            tone: 0,
            corner: 1,
            material: 0,
            ambient: true,
            intensity: 78,
            ripple: 1,
            ripple_on_log: false,
            alphabet: 0,
            glass: 58,
            liquid_glass: true,
            wall_enabled: true,
            rim: true,
            highlight: true,
            flow: true,
            task_island: true,
            high_refresh: true,
            spectrum_video: true,
            linked_glass: true,
            caret: true,
            wallpaper: 0,
            media_key: 0,
            tint: true,
            shade: 28,
            blur: 3,
            fit: 0,
            companion: 1,
            party: 1,
            lineup: [0; 3],
            pet_size: 1,
            pet_sleep: true,
            pet_react: true,
            pet_workbench: true,
            winter: false,
            coats: [true; 4],
            snow: false,
            ornament: 1,
            minis: false,
            code_font: 0,
            reduce_host: false,
            blur_saver: true,
            pause_video: true,
            deep_sleep: true,
            pace: 1,
            adaptive: true,
            title: 3,
            light_preset: 0,
            dark_preset: 0,
            position: 0,
            host_effects: false,
            system_transparency: true,
            input_priority: true,
            freeze_scroll: true,
            smart_video: true,
            on_demand: true,
            panel: 56,
            log_mask: 86,
            editor_opacity: 82,
        }
    }
}
impl Optics {
    pub fn moving(self) -> bool {
        self.mode != 0 && matches!(self.pace, 1 | 2)
    }
    pub fn wears(self, id: usize) -> bool {
        self.winter && id > 0 && self.coats[id - 1]
    }
    pub fn has_companions(self) -> bool {
        self.companion != 0 || self.minis
    }
    pub fn team(self) -> [usize; 4] {
        let lead = self.companion;
        let mut result = [lead, 0, 0, 0];
        if lead != 0 {
            let rest = match self.party {
                1 => [if lead == 2 { 1 } else { 2 }, 0, 0, 0],
                2 => [1, 2, 4, 3],
                3 => [self.lineup[0], self.lineup[1], self.lineup[2], 0],
                _ => [0; 4],
            };
            let mut slot = 1;
            for id in rest {
                if id != 0 && !result.contains(&id) && slot < 4 {
                    result[slot] = id;
                    slot += 1;
                }
            }
        }
        result
    }
    pub fn valid(self) -> bool {
        self.mode <= 2
            && self.tone <= 4
            && self.corner <= 2
            && self.material <= 2
            && self.intensity <= 100
            && self.ripple <= 2
            && self.alphabet <= 2
            && self.glass <= 100
            && self.wallpaper <= LOCAL
            && self.shade <= 90
            && self.blur <= 24
            && self.fit <= 1
            && self.companion <= 4
            && self.party <= 3
            && self.lineup.iter().all(|i| *i <= 4)
            && self.pet_size <= 2
            && self.ornament <= 12
            && self.code_font <= 6
            && self.pace <= 3
            && self.title <= 3
            && self.position <= 4
            && self.light_preset <= 1
            && self.dark_preset <= 1
            && self.panel <= 100
            && (78..=100).contains(&self.log_mask)
            && (65..=100).contains(&self.editor_opacity)
    }
    pub fn copy_group(&mut self, b: Self, i: usize) {
        macro_rules! fields {($($field:ident),*)=>{{ $(self.$field=b.$field;)* }}}
        match i {
            19 => fields!(
                mode,
                tone,
                corner,
                material,
                title,
                panel,
                log_mask,
                host_effects,
                system_transparency,
                light_preset,
                dark_preset
            ),
            20 => fields!(ambient, intensity, ripple, ripple_on_log, alphabet),
            21 => fields!(
                glass,
                liquid_glass,
                rim,
                highlight,
                flow,
                task_island,
                caret,
                code_font,
                editor_opacity,
                linked_glass
            ),
            22 => fields!(
                wallpaper,
                wall_enabled,
                spectrum_video,
                tint,
                shade,
                blur,
                fit,
                media_key,
                position
            ),
            23 => fields!(
                companion,
                party,
                lineup,
                pet_size,
                pet_sleep,
                pet_react,
                pet_workbench,
                winter,
                coats,
                snow,
                ornament,
                minis,
                reduce_host,
                blur_saver,
                pause_video,
                deep_sleep,
                pace,
                adaptive,
                high_refresh,
                input_priority,
                freeze_scroll,
                smart_video,
                on_demand
            ),
            _ => {}
        }
    }
    pub fn group_changed(self, b: &Self, i: usize) -> bool {
        let mut n = self;
        n.copy_group(*b, i);
        n != self
    }
    pub fn theme(self, choice: usize, dark: bool) -> usize {
        match (choice, dark) {
            (7, true) => 5 + self.dark_preset,
            (7, false) => 3 + self.light_preset,
            _ => choice,
        }
    }
    // Manual opacity remains authoritative for pre-existing configurations.
    pub fn transmission(self) -> f32 {
        let manual = 1. - self.editor_opacity as f32 / 100.;
        if self.material == 0 && (!self.liquid_glass || self.glass == 0 || self.mode == 1) {
            return manual;
        }

        match self.material {
            2 => 0.,
            1 => manual * 0.52,
            _ if self.linked_glass && self.wallpaper != 0 => 1. - self.panel as f32 / 100.,
            _ if self.linked_glass => 0.36 * self.glass as f32 / 100.,
            _ if self.wallpaper == 0 => (manual * 2. * self.glass as f32 / 100.).min(0.38),
            _ => manual,
        }
    }
    pub fn radius(self) -> f32 {
        [10., 18., 24.][self.corner]
    }
}
