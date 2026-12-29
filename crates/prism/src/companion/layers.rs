// Adapted from Codex Prism 0.4.6 (efe7aea), ch10-rig, RMvdesi / XiGuaOhh.
// SPDX-License-Identifier: GPL-3.0-only
//! Clip-local and scene ticks are intentionally independent. The former resets on each transition.
use super::{Act::*, Expression};
#[derive(Default)]
pub(super) struct Layers {
    pub back: &'static str,
    pub shadow: &'static str,
    pub body: &'static str,
    pub eyes: &'static str,
    pub legs: &'static str,
    pub mouth: &'static str,
    pub left: &'static str,
    pub right: &'static str,
    pub ears: &'static str,
    pub paws: &'static str,
    pub tail: &'static str,
    pub first: &'static str,
    pub second: &'static str,
    pub symbol: &'static str,
    pub sink: i32,
    pub eye_dx: i32,
    pub eye_dy: i32,
}
pub(super) fn layers(p: &Expression, kind: usize, t: usize, blink: bool) -> Layers {
    let (cat, crab, whale, dragon) = (kind == 1, kind == 2, kind == 3, kind == 4);
    let (act, n) = match (p.act, p.tick as usize) {
        (YawnStretch, n) if n < 10 => (Yawn, n),
        (YawnStretch, n) => (Stretch, n - 10),
        (Rub, n) => (Groom, n),
        (Chroma, n) => (Happy, n),
        (Bump, n) => (Wow, n),
        pair => pair,
    };
    let mut s = Layers {
        body: "stand",
        shadow: "w12",
        eyes: match p.look {
            -1 => "openL",
            1 => "openR",
            _ => "open",
        },
        legs: if whale { "" } else { "stand" },
        symbol: p.symbol,
        ..Layers::default()
    };
    if crab {
        s.left = "stub";
        s.right = "stub"
    } else {
        s.ears = "stand";
        s.paws = "none";
        s.tail = ["up", "sway", "curl", "up"][t % 4];
    }
    let turn = if p.look < 0 { "turnL" } else { "turnR" };
    let glance = if p.look < 0 { "openL" } else { "openR" };
    let odd = n % 2 != 0;
    match act {
        Flat => {
            s.shadow = "w14";
            s.body = "flat";
            s.eyes = "flatEyes";
            s.legs = "";
            if crab {
                s.left = "flatLeft";
            }
            if crab {
                s.right = "flatRight";
            }
            if !crab {
                s.ears = "flat";
            }
            if !crab {
                s.paws = "";
            }
            if !crab {
                s.tail = "curl";
            }
        }
        Dangle => {
            s.shadow = "";
            s.eyes = "wide";
            s.legs = ["dangle", "flailA", "dangle2", "flailB"][t % 4];
            if crab {
                s.body = ["turnL", "turnR"][1 - t % 2];
            }
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "up";
            }
            if !crab {
                s.ears = "airplane";
            }
            if !crab {
                s.tail = "puff";
            }
        }
        TaskDesk => {
            s.legs = "crouch";
            s.first = ["terminalA", "terminalB"][1 - n % 2];
            s.second = ["keysL", "keysR"][1 - t % 2];
            if crab {
                s.left = "front";
            }
            if crab {
                s.right = ["write1", "write2"][1 - t % 2];
            }
            if !crab {
                s.ears = ["stand", "nod"][1 - t % 2];
            }
            if !crab {
                s.paws = ["write1", "write2"][1 - t % 2];
            }
            if !crab {
                s.tail = ["sway", "curl"][1 - t % 2];
            }
        }
        TaskLab => {
            s.eyes = "wide";
            s.first = "safetyGlasses";
            s.second = ["flaskA", "flaskB"][1 - n % 2];
            if !crab {
                s.ears = "stand";
            }
            if !crab {
                s.paws = "up";
            }
            if !crab {
                s.tail = "puff";
            }
            if crab {
                s.right = "up";
            }
        }
        TaskPermit => {
            s.first = "confirmSign";
            s.eyes = if n >= 14 { "open" } else { "half" };
            if crab {
                s.right = "up";
            }
            if crab {
                s.left = "front";
            }
            if !crab {
                s.ears = ["stand", "nod"][1 - n % 2];
            }
            if !crab {
                s.paws = "upR";
            }
            if !crab {
                s.tail = "sway";
            }
        }
        TaskKeys => {
            s.legs = "crouch";
            s.first = ["keysL", "keysR"][1 - t % 2];
            if crab {
                s.body = ["stand", "turnR"][1 - t % 2];
            }
            if crab {
                s.left = "front";
            }
            if crab {
                s.right = ["write1", "write2"][1 - t % 2];
            }
            if !crab {
                s.ears = ["stand", "nod"][1 - t % 2];
            }
            if !crab {
                s.paws = ["write1", "write2"][1 - t % 2];
            }
            if !crab {
                s.tail = ["sway", "curl"][1 - t % 2];
            }
        }
        TaskOops => {
            s.eyes = ["squint", "half"][1 - n % 2];
            s.legs = "tuck";
            s.first = "holdHead";
            if p.symbol.is_empty() {
                s.symbol = "sweat";
            }
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "up";
            }
            if !crab {
                s.ears = "airplane";
            }
            if !crab {
                s.tail = "curl";
            }
            if !crab {
                s.paws = "up";
            }
        }
        Write => {
            s.legs = "crouch";
            s.sink = 1;
            s.first = "sheet";
            s.second = ["quill1", "quill2"][1 - t % 2];
            if crab {
                s.body = ["stand", "turnR"][1 - t % 2];
            }
            if crab {
                s.right = ["write1", "write2"][1 - t % 2];
            }
            if !crab {
                s.ears = ["stand", "nod"][1 - t % 2];
            }
            if !crab {
                s.paws = ["write1", "write2"][1 - t % 2];
            }
            if !crab {
                s.tail = ["sway", "curl"][1 - t % 2];
            }
        }
        Happy => {
            s.eyes = "happy";
            if crab {
                s.body = ["squash", "stand"][1 - t % 2];
            }
            if crab {
                s.legs = ["crouch", "stand"][1 - t % 2];
            }
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "up";
            }
            if !crab {
                s.ears = ["nod", "stand"][1 - t % 2];
            }
            if !crab {
                s.paws = "cheer";
            }
            if !crab {
                s.tail = ["up", "puff"][1 - t % 2];
            }
        }
        Petting => {
            s.eyes = "happy";
            if crab {
                s.body = ["squash", "stand"][1 - t % 2];
            }
            if crab {
                s.legs = ["crouch", "stand"][1 - t % 2];
            }
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "up";
            }
            if !crab {
                s.ears = ["nod", "stand"][1 - t % 2];
            }
            if !crab {
                s.paws = "cheer";
            }
            if !crab {
                s.tail = ["up", "puff"][1 - t % 2];
            }
        }
        Jiggle => {
            s.legs = ["flailA", "flailB", "flailC"][t % 3];
            s.eyes = "happy";
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "up";
            }
            if !crab {
                s.ears = "stand";
            }
            if !crab {
                s.tail = "puff";
            }
        }
        Peek => {
            s.sink = 1;
            if !whale {
                s.legs = "crouch";
            }
            s.eyes = ["open", "open", "open", "half"][t % 4];
            if crab {
                s.left = "front";
            }
            if crab {
                s.right = "front";
            }
            if !crab {
                s.tail = "curl";
            }
            if whale {
                s.eyes = ["peekOpen", "peekOpen", "peekOpen", "loafHalf"][t % 4];
            }
            if whale {
                s.paws = "tuck";
            }
            if whale {
                s.tail = "loaf";
            }
        }
        Angry => {
            s.body = ["squash", "stand"][1 - t % 2];
            s.legs = ["walkA", "walkB"][1 - t % 2];
            if crab {
                s.eyes = "squint";
            }
            if !crab {
                s.ears = "airplane";
            }
            if !crab {
                s.eyes = "wide";
            }
            if !crab {
                s.tail = "puff";
            }
        }
        Groom => {
            if !crab {
                s.ears = "nod";
            }
            if !crab {
                s.eyes = "shut";
            }
            if !crab {
                s.paws = ["groom1", "groom2"][1 - t % 2];
            }
        }
        Tilt => {
            s.body = "turnL";
            s.eyes = "half";
            if !crab {
                s.ears = "nod";
            }
            if !crab {
                s.tail = "curl";
            }
        }
        Wow => {
            s.eyes = "wide";
            if crab {
                s.body = "tall";
            }
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "up";
            }
            if !crab {
                s.ears = "stand";
            }
            if !crab {
                s.paws = "up";
            }
            if !crab {
                s.tail = "puff";
            }
        }
        Sulk => {
            s.body = "turnL";
            s.eyes = ["squint", "shut"][1 - n % 2];
            s.legs = "tuck";
            if p.symbol.is_empty() {
                s.symbol = "vein";
            }
            if crab {
                s.left = "front";
            }
            if crab {
                s.right = "front";
            }
            if !crab {
                s.ears = "airplane";
            }
            if !crab {
                s.tail = "curl";
            }
        }
        Polish => {
            s.body = "turnR";
            s.eyes = ["open", "open", "happy", "open"][t % 4];
            s.first = "mug";
            s.second = ["cloth1", "cloth2"][1 - n % 2];
            if crab {
                s.right = "front";
            }
            if !crab {
                s.ears = "stand";
            }
        }
        ChaseDot => {
            if cat {
                s.ears = "airplane";
            }
            if cat {
                s.body = ["squash", "stretch"][1 - n % 2];
            }
            if cat {
                s.eyes = "wide";
            }
            if cat {
                s.legs = ["walkA", "stand"][1 - n % 2];
            }
            if cat {
                s.tail = "puff";
            }
            if cat {
                s.first = ["laser0", "laser1", "laser2"][n % 3];
            }
            if cat && p.symbol.is_empty() {
                s.symbol = "spark";
            }
        }
        Stretch => {
            s.eyes = "shut";
            if p.symbol.is_empty() {
                s.symbol = "tilde";
            }
            if crab {
                s.body = "tall";
            }
            if crab {
                s.legs = "stand";
            }
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "up";
            }
            if !crab {
                s.ears = "stand";
            }
            if !crab {
                s.body = "stretch";
            }
            if !crab {
                s.tail = "puff";
            }
        }
        Spin => {
            s.body = ["turnR", "stand", "turnL", "squash"][t % 4];
            s.eyes = ["open", "open", "open", "happy"][t % 4];
            s.legs = ["tuck", "tuck", "tuck", "crouch"][t % 4];
            if !crab {
                s.tail = "puff";
            }
        }
        Cheers => {
            s.body = ["squash", "stand"][1 - t % 2];
            s.legs = ["crouch", "stand"][1 - t % 2];
            s.eyes = "happy";
            s.first = ["stickLT", "stickUp", "stickRT", "stickUp"][t % 4];
            s.second = ["stickRTM", "stickUpM", "stickLTM", "stickUpM"][t % 4];
            if p.symbol.is_empty() {
                s.symbol = "note";
            }
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "up";
            }
            if !crab {
                s.ears = ["stand", "nod"][1 - n % 2];
            }
            if !crab {
                s.paws = "up";
            }
            if !crab {
                s.tail = "puff";
            }
        }
        Chat => {
            s.body = ["stand", "squash"][1 - n % 2];
            s.eyes = "happy";
            if p.symbol.is_empty() {
                s.symbol = ["heart", "note"][1 - n % 2];
            }
            if crab {
                s.left = ["up", "stub"][1 - n % 2];
            }
            if !crab {
                s.ears = "nod";
            }
            if !crab {
                s.tail = ["up", "puff"][1 - n % 2];
            }
        }
        Balance => {
            s.eyes = "wide";
            if crab {
                s.left = "open";
            }
            if crab {
                s.right = "open";
            }
            if !crab {
                s.ears = "airplane";
            }
            if !crab {
                s.paws = "cheer";
            }
            if !crab {
                s.tail = "puff";
            }
        }
        Worry => {
            s.eyes = ["half", "squint"][1 - n % 2];
            s.legs = "tuck";
            if p.symbol.is_empty() {
                s.symbol = "sweat";
            }
            if crab {
                s.left = "front";
            }
            if crab {
                s.right = "front";
            }
            if !crab {
                s.ears = "airplane";
            }
            if !crab {
                s.tail = "curl";
            }
        }
        Salute => {
            s.eyes = "happy";
            if p.symbol.is_empty() {
                s.symbol = "spark";
            }
            if crab {
                s.right = "up";
            }
            if !crab {
                s.ears = "stand";
            }
            if !crab {
                s.paws = "upR";
            }
            if !crab {
                s.tail = "up";
            }
        }
        Carry => {
            if crab {
                s.eyes = "up";
            }
            if crab {
                s.left = "open";
            }
            if crab {
                s.right = "open";
            }
        }
        Eat => {
            if crab {
                s.body = if n >= 23 { "stand" } else { "squash" };
            }
            if !crab {
                s.body = if n >= 21 { "stand" } else { "squash" };
            }
            if crab {
                s.legs = if n >= 23 { "stand" } else { "crouch" };
            }
            if !crab {
                s.legs = if n >= 21 { "stand" } else { "crouch" };
            }
            if crab {
                s.eyes = ["half", "open"][1 - n % 2];
            }
            if crab && n >= 23 {
                s.eyes = "happy";
            }
            if !crab {
                s.eyes = if n >= 21 { "happy" } else { "half" };
            }
            if crab {
                s.first = if n >= 21 { "bowlEmpty" } else { "bowl" };
            }
            if !crab {
                s.first = if n >= 19 { "bowlEmpty" } else { "bowl" };
            }
            s.second = ["chop2", "chop1"][1 - n % 2];
            if crab && n >= 21 {
                s.second = "";
            }
            if !crab && n >= 19 {
                s.second = "";
            }
            if crab && n >= 23 {
                s.symbol = "heart";
            }
            if !crab && n >= 21 {
                s.symbol = "heart";
            }
            if !crab {
                s.ears = "nod";
            }
        }
        Fish => {
            s.body = if n >= 21 { "stand" } else { "squash" };
            s.legs = if n >= 21 { "stand" } else { "crouch" };
            if crab {
                s.eyes = "half";
            }
            if !crab {
                s.eyes = ["half", "open"][1 - n % 2];
            }
            if n >= 21 {
                s.eyes = "happy";
            }
            s.first = if n >= 19 { "fishBone" } else { "fishDish" };
            if n >= 21 {
                s.symbol = "heart";
            }
            if !crab {
                s.ears = if n >= 21 { "stand" } else { "nod" };
            }
            if !crab {
                s.tail = ["sway", "up"][1 - n % 2];
            }
        }
        CatStretch => {
            if cat {
                s.ears = if n >= 18 { "loaf" } else { "nod" };
            }
            if cat {
                s.body = if n >= 18 { "loaf" } else { "stretch" };
            }
            if cat {
                s.eyes = if n >= 18 { "loafHalf" } else { "shut" };
            }
            if cat && n >= 18 {
                s.legs = "";
            }
            if cat {
                s.tail = if n >= 18 { "loaf" } else { "up" };
            }
            if cat {
                s.symbol = if n >= 18 { "z1" } else { "tilde" };
            }
        }
        Flame => {
            s.body = "turnR";
            s.eyes = ["happy", "happy", "happy", "happy", "squint", "squint"][n % 6];
            s.mouth = "small";
            s.first = ["dragonFlame0", "dragonFlame1", "dragonFlame2"][n % 3];
            if p.symbol.is_empty() {
                s.symbol = ["fireSpark0", "fireSpark1", "fireSpark2"][n % 3];
            }
            if !crab {
                s.ears = "airplane";
            }
            if !crab {
                s.paws = ["up", "cheer"][1 - n % 2];
            }
            if !crab {
                s.tail = "puff";
            }
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "front";
            }
        }
        Spout => {
            s.body = ["squash", "stand"][1 - n % 2];
            if !whale {
                s.legs = ["crouch", "stand"][1 - n % 2];
            }
            if whale {
                s.legs = "";
            }
            s.eyes = "happy";
            s.first = ["whaleSpout0", "whaleSpout1", "whaleSpout2"][n % 3];
            if !crab {
                s.ears = ["nod", "stand"][1 - n % 2];
            }
            if !crab {
                s.paws = ["cheer", "up"][1 - n % 2];
            }
            if !crab {
                s.tail = "puff";
            }
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "up";
            }
        }
        Letter => {
            s.body = "turnR";
            s.eyes = "open";
            if (10..19).contains(&n) {
                s.eyes = "half";
            }
            if n >= 19 {
                s.eyes = "happy";
            }
            s.first = if n < 6 { "envS" } else { "letter" };
            if (6..11).contains(&n) {
                s.first = "envSOpen";
            }
            if n >= 19 {
                s.symbol = "heart";
            }
            if !crab {
                s.ears = "nod";
            }
        }
        Dance => {
            s.body = ["leanR", "squash", "leanL", "stand"][t % 4];
            s.eyes = ["happy", "open"][1 - n % 2];
            s.first = if n < 31 { "micStand" } else { "micSink1" };
            if n >= 34 {
                s.first = "micSink2";
            }
            if p.symbol.is_empty() {
                s.symbol = "note";
            }
            if !crab {
                s.ears = ["stand", "nod"][1 - n % 2];
            }
            if !crab {
                s.paws = "cheer";
            }
            if crab {
                s.left = ["up", "stub"][1 - n % 2];
            }
            if crab {
                s.right = ["stub", "up"][1 - n % 2];
            }
        }
        Read => {
            s.eyes = ["open", "open", "half", "half"][n % 4];
            if n < 2 {
                s.eyes = "open";
            }
            if n >= 14 {
                s.eyes = "open";
            }
            s.sink = [0, 0, 1, 1][n % 4];
            if n < 2 {
                s.sink = 0;
            }
            if n >= 14 {
                s.sink = 0;
            }
            if !whale {
                s.legs = ["stand", "stand", "crouch", "crouch"][n % 4];
            }
            if !whale && n < 2 {
                s.legs = "stand";
            }
            if !whale && n >= 14 {
                s.legs = "stand";
            }
            if crab && p.symbol.is_empty() {
                s.symbol = "note";
            }
        }
        Yawn => {
            s.eyes = "half";
            if (2..9).contains(&n) {
                s.eyes = "shut";
            }
            if n < 2 {
                s.mouth = "small";
            }
            if (2..9).contains(&n) {
                s.mouth = "yawn";
            }
            if p.symbol.is_empty() && (4..9).contains(&n) {
                s.symbol = "tilde";
            }
            if !crab && n < 9 {
                s.ears = "nod";
            }
            if !crab && (2..9).contains(&n) {
                s.tail = "puff";
            }
            if !crab && n >= 9 {
                s.tail = "curl";
            }
            if crab && (2..9).contains(&n) {
                s.body = "tall";
            }
            if crab && (2..9).contains(&n) {
                s.left = "up";
            }
            if crab && (2..9).contains(&n) {
                s.right = "up";
            }
        }
        Wave => {
            s.eyes = "happy";
            if !crab {
                s.ears = "nod";
            }
            if !crab {
                s.paws = ["upR", "upR", "none", "none"][n % 4];
            }
            if !crab && n >= 12 {
                s.paws = "none";
            }
            if !crab && p.symbol.is_empty() {
                s.symbol = "note";
            }
            if crab {
                s.right = ["up", "up", "waveOut", "waveOut"][n % 4];
            }
            if crab && n >= 12 {
                s.right = "stub";
            }
            if crab && p.symbol.is_empty() {
                s.symbol = if n < 12 { "note" } else { "heart" };
            }
        }
        Plan => {
            s.body = "turnR";
            s.first = "blueprint";
            s.eyes = if n >= 14 { "happy" } else { "open" };
            if (8..11).contains(&n) {
                s.sink = 1;
            }
            if (8..11).contains(&n) {
                s.legs = "crouch";
            }
            if p.symbol.is_empty() {
                s.symbol = if n >= 14 { "spark" } else { "note" };
            }
            if !crab {
                s.ears = "nod";
            }
            if !crab {
                s.paws = "write1";
            }
            if !crab {
                s.tail = "sway";
            }
            if crab {
                s.right = "front";
            }
        }
        Goal => {
            s.back = ["goalFlame1", "goalFlame0"][1 - n % 2];
            s.body = if n < 8 { "squash" } else { "stand" };
            s.legs = if n < 8 { "crouch" } else { "stand" };
            s.eyes = if n >= 14 { "happy" } else { "squint" };
            s.first = "headband";
            if p.symbol.is_empty() {
                s.symbol = "spark";
            }
            if !crab {
                s.ears = if n < 8 { "nod" } else { "stand" };
            }
            if !crab {
                s.paws = if n < 8 { "cheer" } else { "up" };
            }
            if !crab {
                s.tail = "puff";
            }
            if crab {
                s.left = if n < 8 { "front" } else { "up" };
            }
            if crab {
                s.right = if n < 8 { "front" } else { "up" };
            }
        }
        Boost => {
            s.eyes = "wide";
            s.first = "goggles";
            s.second = [
                "iceCrystal",
                "iceCrystalSpin",
                "iceCrystalHi",
                "iceCrystalSpin",
            ][t % 4];
            if p.symbol.is_empty() {
                s.symbol = "spark";
            }
            if !crab {
                s.ears = "stand";
            }
            if !crab {
                s.paws = "up";
            }
            if !crab {
                s.tail = "puff";
            }
            if crab {
                s.left = "up";
            }
            if crab {
                s.right = "up";
            }
        }
        Team => {
            s.eyes = "happy";
            s.first = ["flag0", "flag1"][1 - n % 2];
            if p.symbol.is_empty() {
                s.symbol = "spark";
            }
            if crab {
                s.right = "up";
            }
            if !crab {
                s.ears = "stand";
            }
            if !crab {
                s.paws = "upR";
            }
            if !crab {
                s.tail = "puff";
            }
        }
        Browser => {
            s.back = ["waveSplash1", "waveSplash0"][1 - n % 2];
            s.body = ["leanR", "turnR"][1 - n % 2];
            s.first = "shadesProp";
            s.second = "surfboard";
            if p.symbol.is_empty() {
                s.symbol = "spark";
            }
            if !crab {
                s.ears = "airplane";
            }
            if !crab {
                s.tail = "puff";
            }
        }
        Compact => {
            s.body = ["squash", "leanR"][1 - n % 2];
            if n >= 16 {
                s.body = "stand";
            }
            s.legs = ["crouch", "stand"][1 - n % 2];
            if n >= 16 {
                s.legs = "stand";
            }
            s.eyes = if n >= 16 { "happy" } else { "squint" };
            s.first = if n < 9 { "cloudBig" } else { "cubeGlow" };
            if (9..16).contains(&n) {
                s.first = "cloudMid";
            }
            if p.symbol.is_empty() && n >= 16 {
                s.symbol = "spark";
            }
            if !crab {
                s.ears = if n >= 16 { "stand" } else { "nod" };
            }
            if !crab {
                s.paws = if n >= 16 { "up" } else { "cheer" };
            }
            if !crab {
                s.tail = if n >= 16 { "puff" } else { "sway" };
            }
            if crab {
                s.left = if n >= 16 { "up" } else { "front" };
            }
            if crab {
                s.right = if n >= 16 { "up" } else { "front" };
            }
        }
        Schedule => {
            s.first = ["hourglass1", "hourglass0"][1 - n % 2];
            s.second = "pocketWatch";
            s.eyes = ["half", "open"][1 - n % 2];
            if (10..14).contains(&n) {
                s.eyes = "happy";
            }
            if (10..14).contains(&n) {
                s.sink = 1;
            }
            if (10..14).contains(&n) {
                s.legs = "crouch";
            }
            if p.symbol.is_empty() {
                s.symbol = "note";
            }
            if !crab {
                s.ears = "nod";
            }
            if !crab {
                s.tail = "sway";
            }
            if crab {
                s.right = "front";
            }
        }
        Grill => {
            s.eyes = "squint";
            s.first = "spotlight";
            s.second = "micHand";
            if p.symbol.is_empty() {
                s.symbol = "q";
            }
            if crab {
                s.right = "front";
            }
            if !crab {
                s.ears = "nod";
            }
            if !crab {
                s.paws = "write1";
            }
            if !crab {
                s.tail = "curl";
            }
        }
        LearnBook => {
            s.eyes = ["half", "open"][1 - n % 2];
            s.first = ["book0", "book1"][1 - n % 2];
            if p.symbol.is_empty() {
                s.symbol = "note";
            }
            if crab {
                s.right = "front";
            }
            if !crab {
                s.ears = "nod";
            }
            if !crab {
                s.paws = "write1";
            }
            if !crab {
                s.tail = "sway";
            }
        }
        LearnBulb => {
            s.first = if n >= 9 { "bulbOn" } else { "bulbOff" };
            s.eyes = if n >= 9 { "happy" } else { "half" };
            if p.symbol.is_empty() {
                s.symbol = if n >= 9 { "spark" } else { "q" };
            }
            if !crab {
                s.ears = if n >= 9 { "stand" } else { "nod" };
            }
            if !crab {
                s.tail = if n >= 9 { "puff" } else { "curl" };
            }
            if crab && n >= 9 {
                s.right = "up";
            }
        }
        NightSip => {
            s.eyes = ["half", "happy"][1 - n % 2];
            s.first = ["hotCup0", "hotCup1"][1 - n % 2];
            if p.symbol.is_empty() {
                s.symbol = "tilde";
            }
            if crab {
                s.right = "front";
            }
            if !crab {
                s.ears = "nod";
            }
            if !crab {
                s.tail = "curl";
            }
        }
        Coffee => {
            s.eyes = "happy";
            s.first = ["hotCup0", "hotCup1"][1 - n % 2];
            if p.symbol.is_empty() {
                s.symbol = "heart";
            }
            if crab {
                s.right = "front";
            }
            if !crab {
                s.ears = ["nod", "stand"][1 - t % 2];
            }
            if !crab {
                s.tail = ["up", "puff"][1 - t % 2];
            }
        }
        Donut => {
            s.body = ["squash", "stand"][1 - n % 2];
            s.legs = ["crouch", "stand"][1 - n % 2];
            s.eyes = "happy";
            s.first = if n < 10 { "donut0" } else { "donut1" };
            if p.symbol.is_empty() {
                s.symbol = "heart";
            }
            if !crab {
                s.ears = ["nod", "stand"][1 - n % 2];
            }
            if !crab {
                s.tail = ["up", "puff"][1 - n % 2];
            }
            if crab {
                s.right = "front";
            }
        }

        Idle => {
            if p.breath {
                s.sink = 1;
                s.shadow = "w14";
                if !whale {
                    s.legs = "crouch"
                }
            }
            if whale && p.twitch {
                s.tail = "puff"
            }
            if p.snap != 0 {
                if crab {
                    if p.snap < 0 {
                        s.left = "open"
                    } else {
                        s.right = "open"
                    }
                } else if dragon {
                    s.paws = "cheer"
                } else if whale {
                    s.paws = "flap"
                }
            }
        }
        Squash => {
            s.shadow = "w14";
            s.body = "squash";
            s.legs = if whale { "" } else { "crouch" };
            if crab {
                s.eyes = "squint";
                s.eye_dy = 1
            } else {
                s.ears = "nod";
                s.eyes = "half";
                if whale {
                    s.paws = "tuck"
                }
            }
        }
        Sleep | Loaf => {
            if cat || whale {
                s.shadow = "w14";
                s.ears = "loaf";
                s.body = "loaf";
                s.legs = "";
                s.eyes = "loafShut";
                if whale {
                    s.paws = "tuck"
                }
                s.tail = if act == Sleep || whale || t / 4 % 2 != 0 {
                    "loaf"
                } else {
                    "curl"
                };
            } else if act == Sleep {
                s.body = "squash";
                s.eyes = "shut";
                s.legs = "tuck";
                if dragon {
                    s.shadow = "w14";
                    s.ears = "loaf";
                    s.paws = "tuck";
                    s.tail = "curl"
                }
            }
            if act == Sleep && s.symbol.is_empty() {
                s.symbol = if p.late {
                    ["sleepBubble0", "sleepBubble1"][(t + p.offset) % 12 / 6]
                } else {
                    let off = p.offset * 2
                        + if cat {
                            1
                        } else if whale {
                            3
                        } else {
                            0
                        };
                    ["dozeZ0", "dozeZ1", "dozeZ2", "", ""][(t + off) % 18 / 4]
                }
            }
        }
        Walk => {
            let b = t / 2 % 4;
            if !cat {
                s.body = turn
            }
            if whale {
                if b % 2 == 0 {
                    s.sink = -1
                }
                s.paws = if b < 2 { "flap" } else { "none" };
                s.tail = if b < 2 { "puff" } else { "sway" }
            } else {
                s.legs = ["walkA", "stand", "walkB", "stand"][b];
                if b % 2 == 0 {
                    s.sink = 1
                }
                if !crab {
                    s.tail = if b < 2 { "up" } else { "sway" }
                }
                if dragon {
                    s.paws = if b % 2 == 0 { "cheer" } else { "none" }
                }
            }
        }
        Plant => {
            s.legs = if n < 8 { "crouch" } else { "stand" };
            s.eyes = if (16..=24).contains(&n) {
                "happy"
            } else if crab && n > 24 {
                "half"
            } else {
                "open"
            };
            if crab {
                if n < 8 {
                    s.body = "squash2";
                    s.eye_dy = 3;
                    s.right = "low"
                }
                if n > 28 {
                    s.symbol = "sweat"
                }
            } else {
                s.ears = "nod";
                if n < 8 {
                    s.body = "squash"
                }
            }
            s.first = match n {
                0..5 => "seed",
                5..9 => "p1",
                9..13 => "p2",
                13..17 => "p3",
                17..23 => "p4",
                _ if !crab => "wilt2",
                23..27 => "wilt1",
                27..31 => "wilt2",
                _ => "wilt3",
            };
            s.second = match n {
                17..21 => "d1",
                21..23 if crab => "d2",
                _ => "",
            };
        }
        Butterfly => {
            let rest = (24..=30).contains(&n);
            let left = n % 16 >= 8;
            s.eyes = if rest {
                "happy"
            } else if left {
                "openL"
            } else {
                "openR"
            };
            s.first = if rest {
                "bfRest"
            } else if left {
                if odd { "bfLeftUp" } else { "bfLeftDn" }
            } else if odd {
                "bfUp"
            } else {
                "bfDn"
            };
            if rest {
                s.symbol = "spark"
            }
            if crab {
                s.right = if n % 10 < 5 { "reach1" } else { "stub" }
            } else {
                s.ears = if rest { "nod" } else { "stand" };
                s.tail = if odd { "sway" } else { "puff" }
            }
        }
        Fire => {
            if n < 30 {
                s.back = [
                    ["fire10", "fire11", "fire12", "fire13"],
                    ["fire20", "fire21", "fire22", "fire23"],
                    ["fire30", "fire31", "fire32", "fire33"],
                ][(n / 5).min(2)][n % 4];
                s.symbol = ["fireSpark0", "fireSpark1", "fireSpark2"][n % 3];
            } else {
                s.symbol = "smoke"
            }
            s.first = "mug";
            s.eyes = "open";
        }
        Siren => {
            let blue = n / 6 % 2;
            s.body = if odd { "squash" } else { "stand" };
            s.eyes = "wide";
            s.first = [
                ["sirenL", "sirenF", "sirenR", "sirenDim"],
                ["sirenLB", "sirenFB", "sirenRB", "sirenDimB"],
            ][blue][n % 4];
            s.second = [
                ["beamL", "beamF", "beamR", ""],
                ["beamLB", "beamFB", "beamRB", ""],
            ][blue][n % 4];
            s.symbol = if odd { "bang" } else { "sweat" };
            if !crab {
                s.ears = "airplane"
            }
        }
        Nod => {
            let at = p.nod_at.unwrap_or(if crab { 5 } else { 9 });
            let nod = (at..at + 2).contains(&n);
            s.body = turn;
            s.eyes = if nod { "happy" } else { glance };
            if nod {
                s.sink = 1;
                s.legs = "crouch"
            }
            if s.symbol.is_empty() && (at + 2..at + 8).contains(&n) {
                s.symbol = if crab { "note" } else { "heart" }
            }
        }
        Gaze => {
            s.body = turn;
            s.eyes = if p.up {
                if p.look < 0 { "upL" } else { "upR" }
            } else {
                glance
            }
        }
        YawnStretch | Rub | Bump | Chroma => unreachable!(),
    }
    if !crab && s.body == "squash" && s.ears == "stand" {
        s.ears = "nod"
    }
    if dragon && matches!(act, Happy | Petting) {
        s.paws = if t % 2 != 0 { "up" } else { "cheer" }
    }
    if dragon && act == Peek {
        s.paws = "tuck"
    }
    if whale && matches!(act, Happy | Petting) && s.first.is_empty() {
        s.first = if t % 2 != 0 {
            "whaleSpout1"
        } else {
            "whaleSpout0"
        }
    }
    if whale && act == Flat {
        s.tail = "loaf"
    }
    if !crab && matches!(act, Idle | Nod | Read | Gaze) && !(act == Idle && whale && p.twitch) {
        s.tail = if t / 3 % 2 != 0 { "sway" } else { "up" }
    }
    if (cat || dragon) && matches!(act, Idle | Gaze) && p.twitch {
        s.ears = if (if p.ear != 0 { p.ear } else { p.look }) < 0 {
            "twitchL"
        } else {
            "twitchR"
        }
    }
    if whale && s.sink > 0 {
        if s.body == "stand" {
            s.body = "squash"
        }
        s.sink = 0
    }
    if (blink || p.half)
        && matches!(act, Idle | Walk | Nod | Read | Gaze)
        && matches!(s.eyes, "open" | "openL" | "openR")
    {
        s.eye_dx = match s.eyes {
            "openL" => -1,
            "openR" => 1,
            _ => 0,
        };
        s.eyes = if p.half { "half" } else { "blink" };
    }
    s
}
