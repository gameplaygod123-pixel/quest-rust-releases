use crate::{
    frame::Frame,
    mumu::{self, Device, Runtime},
    vision::*,
};
use anyhow::{ensure, Result};
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

pub fn wait(seconds: f64) {
    thread::sleep(Duration::from_secs_f64(seconds.max(0.0)));
}
pub fn landscape(f: &Frame) -> bool {
    (f.width, f.height) == crate::viewport::FULL
}
pub fn event_popup_close(v: &Templates, f: &Frame) -> Option<Point> {
    // The activity banner has a red X above a separate "ตรวจสอบ" button.
    // Match both controls so other red X buttons in the game are ignored.
    let close = v.find(
        f,
        "quest/event_popup_close",
        (250, 360, 1480, 1590),
        0.92,
        false,
    )?;
    // The button's text and arrows are shared by banners with different button colors.
    let (x, y) = close;
    let check_region = (y + 180, y + 355, x - 410, x + 15);
    let check = [
        "quest/event_popup_check",
        "quest/event_popup_check_blue",
        "quest/event_popup_check_cyan",
    ]
    .iter()
    .any(|name| v.find(f, name, check_region, 0.94, true).is_some());
    check.then_some(close)
}
pub const PACKAGE: &str = "com.rgsonline.ghostsoulm";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum LoginStage {
    Disconnected,
    DuplicateConnection,
    FieldServerUnavailable,
    Announcement,
    Start,
    Character,
    AndroidHome,
}

/// The server-disconnect text must match before the generic blue confirm
/// button can be used. Other confirmation dialogs stay untouched.
pub fn login_stage(v: &Templates, f: &Frame) -> Option<(LoginStage, Option<Point>)> {
    if !landscape(f) {
        return None;
    }
    let confirm = || {
        v.find(
            f,
            "launch/disconnect_confirm",
            (650, 785, 795, 1125),
            0.91,
            false,
        )
    };
    if v.find(
        f,
        "launch/disconnect_message",
        (460, 575, 665, 1250),
        0.94,
        true,
    )
    .is_some()
    {
        return Some((LoginStage::Disconnected, confirm()));
    }
    if v.find(
        f,
        "launch/duplicate_connection",
        (455, 580, 590, 1330),
        0.94,
        true,
    )
    .is_some()
    {
        return Some((LoginStage::DuplicateConnection, confirm()));
    }
    if v.find(
        f,
        "launch/field_server_unavailable",
        (455, 580, 590, 1330),
        0.94,
        true,
    )
    .is_some()
    {
        return Some((LoginStage::FieldServerUnavailable, confirm()));
    }
    // Slideshow artwork rotates independently of its footer. Require both
    // controls before entering recovery, even when PRESS TO START is hidden.
    if let Some(close) = v.find(f, "launch/announce_close", (913, 1026, 1570, 1880), 0.90, false) {
        if v.find(f, "launch/announce_today", (912, 1026, 54, 360), 0.92, true).is_some() {
            return Some((LoginStage::Announcement, Some(close)));
        }
    }
    if let Some(point) = v
        .find(
            f,
            "launch/rejoin_press_start",
            (650, 930, 625, 1300),
            0.90,
            true,
        )
        .or_else(|| v.find(f, "launch/press_start", (570, 940, 550, 1370), 0.88, true))
    {
        return Some((LoginStage::Start, Some(point)));
    }
    v.find(
        f,
        "launch/charsel_start",
        (875, 1080, 1390, 1920),
        0.86,
        true,
    )
    .map(|point| (LoginStage::Character, Some(point)))
    .or_else(|| {
        v.find(f, "launch/game_icon", (120, 600, 0, 1920), 0.92, false)
            .map(|point| (LoginStage::AndroidHome, Some(point)))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum AutoState {
    On(Point),
    Off(Point),
}

// The HUD lettering is opaque even when the scene moves behind its disk.
// Compare the strokes and gaps at native scale, ignoring the background colour.
fn auto_letters(label: &Frame, f: &Frame, (x, y): Point) -> bool {
    let white = |c: &[u8]| {
        let hi = c[0].max(c[1]).max(c[2]);
        let lo = c[0].min(c[1]).min(c[2]);
        lo >= 148 && hi - lo < 45
    };
    let mut strokes = 0;
    let mut gaps = 0;
    let mut missing = 0;
    let mut extra = 0;
    for (i, p) in label.bgr.chunks_exact(3).enumerate() {
        let u = x + (i % label.width as usize) as i32 - label.width as i32 / 2;
        let w = y + (i / label.width as usize) as i32 - label.height as i32 / 2;
        let pos = ((w * f.width as i32 + u) * 3) as usize;
        let lit = white(&f.bgr[pos..pos + 3]);
        if white(p) {
            strokes += 1;
            missing += i32::from(!lit);
        } else {
            gaps += 1;
            extra += i32::from(lit);
        }
    }
    strokes > 0 && gaps > 0 && missing * 100 <= strokes * 7 && extra * 100 <= gaps * 6
}

// Dungeon UI can show the same letters on a disabled grey disk.
fn disabled_auto(f: &Frame, (x, y): Point) -> bool {
    // The disabled disk is opaque on both sides of the label. Grey sky
    // above an idle field button alone is not a disabled dungeon control.
    [-20, 11].into_iter().all(|dy| {
        pixels(f, (y + dy, y + dy + 9, x - 13, x + 13))
            .filter(|c| c[0] > 95 && c[0].abs_diff(c[1]) < 12 && c[0].abs_diff(c[2]) < 12)
            .count() > 175
    })
}

fn auto_ring(f: &Frame, (x, y): Point) -> (usize, usize, [usize; 4]) {
    let mut dark = 0;
    let mut green = 0;
    let mut quadrants = [0; 4];
    for dy in -27i32..=27 {
        for dx in -27i32..=27 {
            if !(400..=729).contains(&(dx * dx + dy * dy)) {
                continue;
            }
            let i = ((y + dy) as usize * f.width as usize + (x + dx) as usize) * 3;
            let c = &f.bgr[i..i + 3];
            dark += usize::from(c.iter().all(|&channel| channel < 90));
            if c[1] > 100 && c[1].saturating_sub(c[2]) > 23 && c[1].saturating_sub(c[0]) > 22 {
                green += 1;
                quadrants[usize::from(dx >= 0) + 2 * usize::from(dy >= 0)] += 1;
            }
        }
    }
    (dark, green, quadrants)
}

// Read-only shortcut for a previously confirmed field. Never infer OFF or
// produce a tap from a partial image. Fall back to farm_auto on any doubt.
pub const AUTO_REGION: Region = (640, 745, 1590, 1725);
pub fn field_auto_on(v: &Templates, button: &Frame) -> bool {
    let (top, bottom, left, right) = AUTO_REGION;
    if (button.width, button.height) != ((right - left) as u32, (bottom - top) as u32) {
        return false;
    }
    let center = v
        .find(
            button,
            "launch/farm_field_label",
            (674 - top, 703 - top, 1627 - left, 1690 - left),
            0.91,
            true,
        )
        .or_else(|| v.find(button, "launch/farm_label", WHOLE, 0.55, true))
        .or_else(|| {
            v.get("launch/farm_field_on")
                .and_then(|t| v.best(button, t, WHOLE, true))
                .filter(|(score, _)| *score >= 0.64)
                .map(|(_, p)| p)
        });
    let Some((x, y)) = center else {
        return false;
    };
    if x < 27 || y < 30 || x + 27 >= button.width as i32 || y + 30 >= button.height as i32 {
        return false;
    }
    let (_, green, quadrants) = auto_ring(button, (x, y));
    green >= 170 && quadrants.iter().all(|&n| n >= 16)
        && field_disk_state(auto_arcs(button, (x, y))) == Some(true)
}

// The upper green arc has a dark rim just outside it. The lower arc
// has a dark gap just inside it. Leaves behind the idle disk can be
// green throughout, but do not trace both of these curved edges.
fn auto_arcs(f: &Frame, (x, y): Point) -> (usize, usize) {
    let mut upper = 0;
    let mut lower = 0;
    for dx in -19i32..=19 {
        let dy = ((625 - dx * dx) as f32).sqrt().round() as i32;
        for sign in [-1, 1] {
            let mut peak = 0u8;
            let mut shade = u8::MAX;
            for offset in -5..=5 {
                let row = y + sign * (dy + offset);
                let i = (row as usize * f.width as usize + (x + dx) as usize) * 3;
                let c = &f.bgr[i..i + 3];
                if (sign < 0 && offset >= 0) || (sign > 0 && offset <= -2) {
                    shade = shade.min(c[1]);
                } else if c[1] > 138 && c[1].saturating_sub(c[2]) > 28
                    && c[1].saturating_sub(c[0]) > 22 {
                    peak = peak.max(c[1]);
                }
            }
            if peak.saturating_sub(shade) >= 52 {
                if sign < 0 { upper += 1; } else { lower += 1; }
            }
        }
    }
    (upper, lower)
}

fn field_disk_state((upper, lower): (usize, usize)) -> Option<bool> {
    if upper >= 22 && lower >= 10 {
        Some(true)
    } else if upper <= 3 && lower < 32 {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
#[test]
fn auto_rejects_incomplete_arcs() {
    assert_eq!(field_disk_state((39, 39)), Some(true));
    assert_eq!(field_disk_state((0, 0)), Some(false));
    assert_eq!(field_disk_state((0, 28)), Some(false));
    assert_eq!(field_disk_state((18, 21)), None);
    assert_eq!(field_disk_state((35, 0)), None);
    assert_eq!(field_disk_state((0, 39)), None);
}

#[cfg(test)]
#[test]
#[ignore = "offline AUTO dataset: AUTO_CASES contains On/Off/None subfolders"]
fn check_auto_samples() -> anyhow::Result<()> {
    let root = std::path::PathBuf::from(std::env::var_os("AUTO_CASES").expect("set AUTO_CASES"));
    let v = Templates::load(&std::env::current_dir()?.join("templates"))?;
    let mut errors = 0;
    for (mode, expected) in [("On", Some(true)), ("Off", Some(false)), ("None", None)] {
        let mut total = 0;
        for entry in std::fs::read_dir(root.join(mode))? {
            let path = entry?.path();
            if path.extension().is_none_or(|ext| ext != "png") {
                continue;
            }
            let frame = v.decode_image(&path)?;
            if !landscape(&frame) {
                println!("Skip non-native image: {}", path.display());
                continue;
            }
            let state = farm_auto(&v, &frame);
            let quick = field_auto_on(&v, &crop(&frame, AUTO_REGION));
            if quick && expected != Some(true) {
                errors += 1;
                println!("{}: unexpected fast AUTO confirmation", path.display());
            }
            if state.map(|a| matches!(a, AutoState::On(_))) != expected {
                errors += 1;
                println!("{} expected={mode}, got={state:?}", path.display());
            }
            total += 1;
        }
        println!("{mode}: {total} frames");
        assert!(total > 0);
    }
    assert_eq!(errors, 0);
    Ok(())
}

// A 960x540 capture has already been upscaled. Compare the native AUTO
// letter strokes and gaps at their fixed HUD position, independent of the map.
fn half_auto_label(f: &Frame) -> Option<Point> {
    const LABEL: [&[u8; 27]; 9] = [
        b"689999888746888999987899998",
        b"8aaaaaa9a95799aaabb979baaaa",
        b"8aaaaaaaa95899999ba87ab99aa",
        b"8aaaaaaaa958a9768b967aa779a",
        b"8abaaaaaa958a9658b966aa679a",
        b"8abaaaaaa968a9658b966aa679a",
        b"8aa78aaaaa79a9658b966aa88aa",
        b"8a968aaaababba658b956abaaba",
        b"788568989aaa9854697558aaaa9",
    ];
    let mut samples = [(0.0, 0.0); 27 * 9];
    for (y, row) in LABEL.iter().enumerate() {
        for (x, &level) in row.iter().enumerate() {
            let start = ((680 + 2*y) * f.width as usize + 1632 + 2*x) * 3;
            let p = &f.bgr[start..start+3];
            let brightness = p[0].min(p[1]).min(p[2]);
            let reference = (level as char).to_digit(16)?;
            samples[y * 27 + x] = (brightness as f32, reference as f32);
        }
    }
    (crate::vision::hud_similarity(&samples) >= 0.91).then_some((1658, 688))
}

pub fn farm_auto(v: &Templates, f: &Frame) -> Option<AutoState> {
    if !landscape(f) {
        return None;
    }
    let region = AUTO_REGION;
    // The field HUD has a translucent button. Combat effects behind the
    // lettering change its background, but the green ring remains visible.
    let active = v.best(f, v.get("launch/farm_field_on")?, region, true)?;
    let idle = v.best(f, v.get("launch/farm_field_off")?, region, true)?;
    let label = v.find(f, "launch/farm_label", region, 0.55, true);
    // The idle field font uses different antialiasing. Locate the letters
    // without including the translucent background or the green indicator.
    let field_label = v.find(f, "launch/farm_field_label", (674, 703, 1627, 1690), 0.91, true)
        .or_else(|| v.find(f, "launch/farm_dark_label", (674, 703, 1627, 1690), 0.91, true))
        .or_else(|| {
            // Bright scenery lowers correlation. Verify both glyphs and gaps
            // at the two native text baselines before considering a field tap.
            let text = v.get("launch/farm_label")?;
            (688..=689).map(|cy| (1658, cy)).find(|&p| auto_letters(text, f, p))
        });
    let field_label = field_label.or_else(|| {
        if v.half_ui() { half_auto_label(f) } else { None }
    });
    let (x, y) = field_label
        .or(label)
        .unwrap_or(if active.0 >= idle.0 { active.1 } else { idle.1 });
    let (_, green, quadrants) = auto_ring(f, (x, y));
    if let Some(center) = field_label {
        if disabled_auto(f, center) {
            return None;
        }
        // A bright map can hide the shadow used by the arc detector.
        // A complete green ring can only suppress a tap, never trigger one.
        if v.half_ui() && green >= 300 && quadrants.iter().all(|&n| n >= 40) {
            return Some(AutoState::On(center));
        }
        match field_disk_state(auto_arcs(f, center)) {
            Some(true) => return Some(AutoState::On(center)),
            Some(false) if (center.0 - 1658).abs() <= 2 && (center.1 - 689).abs() <= 2
                && v.find(f, "launch/ingame_menu", (0, 120, 1700, 1920), 0.88, false).is_some() =>
                return Some(AutoState::Off(center)),
            _ => return None,
        }
    }
    if green >= 170 && quadrants.iter().all(|&n| n >= 16) {
        return (label.is_some() || active.0 >= 0.64).then_some(AutoState::On((x, y)));
    }
    if idle.0 >= 0.83 && idle.0 - active.0 >= 0.04 && green < 60 {
        return Some(AutoState::Off(idle.1));
    }
    // A disabled dungeon button has an opaque grey disk around the letters.
    let on = v.best(f, v.get("launch/farm_auto_on")?, region, false)?;
    let off = v.best(f, v.get("launch/farm_auto_off")?, region, false)?;
    if on.0 >= 0.80 && on.0 - off.0 >= 0.07 {
        Some(AutoState::On(on.1))
    } else if off.0 >= 0.80 && off.0 - on.0 >= 0.07 {
        Some(AutoState::Off(off.1))
    } else {
        None
    }
}

pub fn loading_screen(v: &Templates, f: &Frame) -> bool {
    landscape(f)
        && [
            "launch/now_loading",
            "launch/now_loading_alt",
            "launch/now_loading_third",
        ]
        .iter()
        .any(|name| {
            v.find(f, name, (980, 1080, 1580, 1920), 0.85, true)
                .is_some()
        })
}

pub fn stopped(stop_file: Option<&Path>) -> bool {
    stop_file.is_some_and(Path::exists)
}

pub const FIELD_MARKERS: [(&str, Region, f32);3] = [
    ("launch/ingame_menu", (0,120,1700,1920),0.90),
    ("launch/ingame_autoicon", (630,730,1420,1540),0.85),
    ("launch/ingame_auto", (600,760,1540,1760),0.80),
];

pub struct Screen<'a> {
    pub device: &'a Device,
    pub runtime: &'a Runtime,
    pub v: &'a Templates,
}
impl Screen<'_> {
    pub fn shot(&self) -> Result<Frame> {
        self.device.capture(self.v)
    }
    pub fn tap(&self, (x, y): Point) -> Result<()> {
        self.device.tap(x, y, Duration::from_millis(35))
    }
    pub fn hold(&self, (x, y): Point, seconds: f64) -> Result<()> {
        self.device.tap(x, y, Duration::from_secs_f64(seconds))
    }
    pub fn back(&self) -> Result<()> {
        self.device.key(1, Duration::from_millis(50))
    }
    pub fn swipe(&self, a: Point, b: Point, seconds: f64) -> Result<()> {
        self.device
            .swipe(a, b, Duration::from_secs_f64(seconds), 12)
    }
    pub fn say(&self, msg: impl AsRef<str>) {
        println!("  [เครื่องที่ {:>2}] {}", self.device.info.index, msg.as_ref());
    }
    pub fn find(&self, f: &Frame, n: &str, r: Region, t: f32) -> Option<Point> {
        self.v.find(f, n, r, t, false)
    }
    pub fn seen(&self, f: &Frame, n: &str, r: Region, t: f32) -> bool {
        self.find(f, n, r, t).is_some()
    }
    pub fn poll<T>(
        &self,
        seconds: f64,
        interval: f64,
        mut check: impl FnMut(&Frame) -> Option<T>,
    ) -> Result<Option<T>> {
        let end = Instant::now() + Duration::from_secs_f64(seconds);
        loop {
            if let Ok(f) = self.shot() {
                if let Some(r) = check(&f) {
                    return Ok(Some(r));
                }
            }
            if Instant::now() >= end {
                return Ok(None);
            }
            wait(interval);
        }
    }
    pub fn ensure_landscape(&self) -> Result<Frame> {
        let f = self.shot()?;
        ensure!(landscape(&f), "ต้องใช้จอแนวนอน 1920×1080 หรือ 960×540");
        Ok(f)
    }
    pub fn app_running(&self) -> bool {
        mumu::app_state(&self.runtime.root, self.device.info.index, PACKAGE)
            .ok()
            .filter(|s| !s.is_empty())
            .map(|s| s == "running")
            .unwrap_or_else(|| self.shot().is_ok_and(|f| landscape(&f)))
    }
    pub fn launch(&self) -> Result<()> {
        mumu::control_app(
            &self.runtime.root,
            self.device.info.index,
            "launch",
            PACKAGE,
        )
    }
    pub fn in_field(&self, f: &Frame) -> bool {
        landscape(f)
            && FIELD_MARKERS.iter().any(|&(name,r,t)| self.seen(f,name,r,t))
    }
    pub fn enter_game(&self, timeout: f64) -> Result<bool> {
        self.enter_game_cancellable(timeout, None)
    }
    pub fn rejoin_if_needed(&self, f: &Frame, stop_file: Option<&Path>) -> Result<bool> {
        if login_stage(self.v, f).is_none() {
            return Ok(false);
        }
        self.say("รีจอย -> พบเกมหลุดหรือกลับหน้าเริ่มเกม");
        self.rejoin_until_ready(stop_file)?;
        Ok(true)
    }
    pub fn rejoin_until_ready(&self, stop_file: Option<&Path>) -> Result<bool> {
        let mut backoff = 15;
        loop {
            if stopped(stop_file) {
                return Ok(false);
            }
            let result = self.enter_game_cancellable(240., stop_file);
            if stopped(stop_file) {
                return Ok(false);
            }
            match result {
                Ok(true) => return Ok(true),
                Ok(false) if stop_file.is_none() => anyhow::bail!("รีจอยไม่สำเร็จภายในเวลาที่กำหนด"),
                Err(error) if stop_file.is_none() => return Err(error),
                Ok(false) => self.say("รีจอย -> หมดเวลารอเซิร์ฟเวอร์"),
                Err(error) => self.say(format!("รีจอย -> {error:#}")),
            }
            self.say(format!("รีจอย -> รอ {backoff} วินาทีแล้วลองใหม่"));
            let until = Instant::now() + Duration::from_secs(backoff);
            while Instant::now() < until && !stopped(stop_file) {
                wait(0.3);
            }
            backoff = (backoff * 2).min(60);
        }
    }
    pub fn enter_game_cancellable(&self, timeout: f64, stop_file: Option<&Path>) -> Result<bool> {
        if !self.app_running() {
            self.say("รีจอย -> สั่งเปิดเกมผ่าน MuMuManager");
            if self.launch().is_ok() {
                wait(8.0)
            }
        }
        let mut deadline = Instant::now() + Duration::from_secs_f64(timeout);
        let mut field_streak = 0;
        let mut duplicate_attempts = 0;
        let mut field_server_attempts = 0;
        let mut last_stage = None;
        let mut same_attempts = 0;
        let mut last_app_check = Instant::now();
        let mut loading_since = None;
        let mut restarts = 0;
        while Instant::now() < deadline && !stopped(stop_file) {
            let f = match self.shot() {
                Ok(f) => f,
                Err(_) => {
                    let _ = self.device.close();
                    let _ = self.device.connect();
                    wait(2.0);
                    continue;
                }
            };
            let stage = login_stage(self.v, &f);
            if stage.is_none() && loading_screen(self.v, &f) {
                field_streak = 0;
                let loading = *loading_since.get_or_insert_with(Instant::now);
                if loading.elapsed() >= Duration::from_secs(60) {
                    ensure!(restarts < 2, "รีจอย -> หน้า Loading ค้างหลายครั้ง");
                    restarts += 1;
                    self.say(format!(
                        "รีจอย -> Loading ค้าง 60 วินาที เปิดเกมใหม่ ({restarts}/2)"
                    ));
                    mumu::control_app(
                        &self.runtime.root,
                        self.device.info.index,
                        "close",
                        PACKAGE,
                    )?;
                    wait(2.0);
                    self.launch()?;
                    wait(8.0);
                    deadline = deadline.max(Instant::now() + Duration::from_secs(90));
                    loading_since = None;
                    last_stage = None;
                    same_attempts = 0;
                    last_app_check = Instant::now();
                }
                wait(1.0);
                continue;
            }
            if !landscape(&f) {
                if last_app_check.elapsed() >= Duration::from_secs(10) {
                    self.say("รีจอย -> จอเกมไม่พร้อม ลองเปิดแอป");
                    let _ = self.launch();
                    last_app_check = Instant::now();
                }
                wait(1.0);
                continue;
            }
            if let Some((stage, point)) = stage {
                loading_since = None;
                field_streak = 0;
                if last_stage != Some(stage) {
                    last_stage = Some(stage);
                    same_attempts = 0;
                }
                let Some(point) = point else {
                    wait(0.8);
                    continue;
                };
                same_attempts += 1;
                ensure!(same_attempts <= 5, "รีจอย -> หน้าจอ {stage:?} ยังไม่เปลี่ยน");
                let delay = match stage {
                    LoginStage::Disconnected => {
                        self.say("รีจอย -> ถูกตัดการเชื่อมต่อจากเซิร์ฟเวอร์ กดยืนยัน");
                        4.0
                    }
                    LoginStage::DuplicateConnection => {
                        duplicate_attempts += 1;
                        ensure!(duplicate_attempts <= 3, "รีจอย -> พบการเชื่อมต่อซ้ำซ้อนหลายครั้ง");
                        self.say(format!(
                            "รีจอย -> เชื่อมต่อซ้ำซ้อน ({duplicate_attempts}/3) กดยืนยันแล้วรอ"
                        ));
                        5.0 + f64::from(duplicate_attempts) * 3.0
                    }
                    LoginStage::FieldServerUnavailable => {
                        field_server_attempts += 1;
                        ensure!(field_server_attempts <= 3, "รีจอย -> เซิร์ฟเวอร์สนามยังไม่พร้อม");
                        self.say(format!(
                            "รีจอย -> เซิร์ฟเวอร์สนามยังไม่พร้อม ({field_server_attempts}/3) กดยืนยันแล้วรอ"
                        ));
                        8.0 + f64::from(field_server_attempts) * 4.0
                    }
                    LoginStage::Announcement => {
                        self.say("รีจอย -> ปิดประกาศก่อนเข้าเกม แล้วตรวจหน้าจอใหม่");
                        1.5
                    }
                    LoginStage::Start => {
                        self.say("รีจอย -> กด PRESS TO START");
                        5.0
                    }
                    LoginStage::Character => {
                        self.say("รีจอย -> กดเริ่มเกมจากตัวละครที่เลือกอยู่");
                        6.0
                    }
                    LoginStage::AndroidHome => {
                        self.say("รีจอย -> พบไอคอน Ghost Soul M ที่หน้า Android เปิดเกมใหม่");
                        8.0
                    }
                };
                self.tap(point)?;
                wait(delay);
                continue;
            }
            if let Some(p) = event_popup_close(self.v, &f) {
                self.say("พบ popup กิจกรรม -> กด X ปิด");
                self.tap(p)?;
                wait(0.55);
                continue;
            }
            if let Some(p) = self
                .find(&f, "quest/skip_confirm", (250, 850, 420, 1500), 0.88)
                .or_else(|| self.find(&f, "quest/skip_btn", (0, 340, 1400, 1920), 0.75))
            {
                self.tap(p)?;
                wait(1.5);
                continue;
            }
            if self.in_field(&f) || farm_auto(self.v, &f).is_some() {
                loading_since = None;
                field_streak += 1;
                if field_streak >= 2 {
                    self.say("รีจอย -> กลับถึงสนามแล้ว ✓");
                    return Ok(true);
                }
                wait(0.8);
                continue;
            }
            field_streak = 0;
            if last_app_check.elapsed() >= Duration::from_secs(15) {
                if !self.app_running() {
                    self.say("รีจอย -> เกมปิด เปิดแอปใหม่");
                    let _ = self.launch();
                }
                last_app_check = Instant::now();
            }
            // Loading and unrecognized dialogs may still be present.
            wait(0.8);
        }
        self.say("หมดเวลา — เข้าเกมไม่สำเร็จ");
        Ok(false)
    }
}
pub fn color_blobs(
    v: &Templates,
    f: &Frame,
    r: Region,
    k: i32,
    components: bool,
    pred: impl Fn(&[u8]) -> bool,
) -> Vec<Blob> {
    let sub = crop(f, r);
    if sub.width == 0 || sub.height == 0 {
        return vec![];
    }
    let m = mask(&v.hsv(&sub), pred);
    let mut b = v.blobs(&m, sub.width as i32, sub.height as i32, k, components);
    for item in &mut b {
        item.x += r.2.max(0);
        item.y += r.0.max(0);
    }
    b
}
pub fn color_ratio(v: &Templates, f: &Frame, r: Region, pred: impl Fn(&[u8]) -> bool) -> f64 {
    let sub = crop(f, r);
    if sub.width == 0 || sub.height == 0 {
        return 0.0;
    }
    ratio(&v.hsv(&sub), pred)
}
pub fn red(p: &[u8], s: u8, v: u8) -> bool {
    (p[0] <= 10 || p[0] >= 170) && p[1] >= s && p[2] >= v
}
pub fn fmt(n: u64) -> String {
    let s = n.to_string();
    let mut result = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            result.push(',')
        }
        result.push(c)
    }
    result
}

#[cfg(test)]
#[test]
fn half_field_auto_and_zone() -> anyhow::Result<()> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut v = Templates::load(&root.join("templates"))?;
    v.prepare_half_ui();
    let samples = root.join("auto_samples");
    if !samples.is_dir() { return Ok(()); }
    for prefix in ["", "b"] {
        for n in 1..=10 {
            let f = v.decode_image(&samples.join(format!("{prefix}{n}.png")))?;
            let expected = if n == 7 { AutoState::On((1658,688)) } else { AutoState::Off((1658,688)) };
            assert_eq!(farm_auto(&v, &f), Some(expected), "{prefix}{n}");
            assert_eq!(crate::zone::hud_zone(&crop(&f, crate::zone::HUD)), Some(n), "{prefix}{n}");
        }
    }
    Ok(())
}
