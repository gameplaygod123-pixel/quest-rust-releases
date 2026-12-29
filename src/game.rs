use crate::{
    frame::Frame,
    mumu::{self, Device, Runtime},
    vision::*,
};
use anyhow::{ensure, Context, Result};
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
mod account_login;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum LoginStage {
    AccountMethod,
    RgsChoice,
    RgsForm,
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
    if let Some(stage) = account_login::detect(v, f) {
        return Some(stage);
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

mod auto_button;
pub use auto_button::{farm_auto, field_auto_on, AUTO_REGION};
pub(crate) use auto_button::{inspect_auto, visible_auto};

#[cfg(test)]
#[test]
#[ignore = "offline AUTO dataset: AUTO_CASES contains On/Off/None subfolders"]
fn check_auto_samples() -> anyhow::Result<()> {
    let root = std::path::PathBuf::from(std::env::var_os("AUTO_CASES").expect("set AUTO_CASES"));
    let v = Templates::load(&std::env::current_dir()?.join("templates"))?;
    let mut half = Templates::load(&std::env::current_dir()?.join("templates"))?;
    half.prepare_half_ui();
    let mut errors = 0;
    for (mode, expected) in [("On", Some(true)), ("Off", Some(false)), ("None", None)] {
        let mut total = 0;
        for entry in std::fs::read_dir(root.join(mode))? {
            let path = entry?.path();
            if path.extension().is_none_or(|ext| ext != "png") {
                continue;
            }
            let mut frame = v.decode_image(&path)?;
            let reader = if (frame.width, frame.height) == crate::viewport::HALF {
                frame.bgr = crate::viewport::expand(&half, &frame.bgr, 3);
                (frame.width, frame.height) = crate::viewport::FULL;
                &half
            } else {
                ensure!(landscape(&frame), "unexpected resolution: {}", path.display());
                &v
            };
            let state = farm_auto(reader, &frame);
            let quick = field_auto_on(reader, &crop(&frame, AUTO_REGION)) && auto_button::auto_hud(reader, &frame);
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
                Err(error) if stop_file.is_none() || error.is::<account_login::NeedsAttention>() => return Err(error),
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
                    LoginStage::AccountMethod | LoginStage::RgsChoice | LoginStage::RgsForm => {
                        account_login::handle(self, stop_file, stage, point)
                            .context(account_login::NeedsAttention)?;
                        if stage == LoginStage::RgsForm {
                            // A server cooldown is independent of the normal loading timeout.
                            deadline = Instant::now() + Duration::from_secs_f64(timeout);
                            last_app_check = Instant::now();
                        }
                        continue;
                    }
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
