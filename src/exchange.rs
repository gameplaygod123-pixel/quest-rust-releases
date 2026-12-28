//! Exchange farm loot for reward tokens only, never enter the recycle tab.
use crate::{frame::Frame, game::*, vision::*};
use anyhow::{ensure, Context, Result};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_secs(15 * 60);

#[derive(Default)]
pub struct Timer {
    started: bool,
    elapsed: Duration,
    last: Option<Instant>,
}
impl Timer {
    pub fn resume_field(&mut self) {
        self.started = true;
        self.last = None;
    }

    // A trade can be triggered by the next credited interval only if <= 4 s remain.
    pub fn needs_full_frame(&self) -> bool {
        !self.started || self.elapsed + Duration::from_secs(4) >= PERIOD
    }

    pub fn first_visit(&self) -> bool {
        !self.started
    }

    // Only credit short intervals bounded by two confirmed AUTO frames.
    pub fn due(&mut self, now: Instant, on: bool) -> bool {
        let previous = self.last.take();
        if !on {
            return false;
        }
        if !self.started {
            self.started = true;
            return true;
        }
        self.last = Some(now);
        if let Some(t) = previous {
            let dt = now.saturating_duration_since(t);
            if dt <= Duration::from_secs(4) {
                self.elapsed += dt;
            }
        }
        if self.elapsed < PERIOD {
            return false;
        }
        self.elapsed = Duration::ZERO;
        true
    }
}

const ICON: Region = (456, 575, 1660, 1799);
const MENU: Region = (0, 84, 1824, 1918);
const GENERAL_SHOP: Region = (333, 470, 1428, 1572);
const EXIT: Region = (0, 112, 1777, 1918);
const SELECT: Region = (528, 637, 764, 1062);
const SUBMIT: Region = (915, 1045, 340, 727);
// Closing the shop must not depend on the availability of the trade buttons.
fn shop_exit(v: &Templates, f: &Frame) -> Option<Point> {
    if !landscape(f)
        || !v.contains(f, "exchange/title", (0, 116, 91, 493), 0.94)
        || !v.contains(f, "exchange/tab", (110, 195, 246, 546), 0.95)
    {
        return None;
    }
    // The MuMu renderer can smooth the exit edges. Require the exact shop
    // header and tab above, and the expected button position for this case.
    v.find(f, "exchange/exit", EXIT, 0.94, false).or_else(|| {
        v.find(f, "exchange/exit", EXIT, 0.89, false)
            .filter(|&(x, y)| (x - 1848).abs() <= 5 && (y - 61).abs() <= 5)
    })
}

fn menu_exit(v: &Templates, f: &Frame) -> Option<Point> {
    if !landscape(f) || !v.contains(f, "exchange/icon", ICON, 0.92)
        || !v.contains(f, "supply/shop", GENERAL_SHOP, 0.92)
    {
        return None;
    }
    v.find(f, "supply/menux", MENU, 0.94, false)
}

fn reward_shop(v: &Templates, f: &Frame) -> bool {
    shop_exit(v, f).is_some()
        && v.contains(f, "exchange/select", SELECT, 0.94)
        && v.contains(f, "exchange/submit", SUBMIT, 0.94)
}
// The first item always fills the top-left slot. A lower empty slot
// remains visible even with selected items and cannot confirm a trade.
fn empty(f: &Frame) -> bool {
    let dark_blue = pixels(f, (226, 328, 108, 206))
        .filter(|p| {
            p[0] > 40 && p[0] < 110 && p[1] < 80 && p[2] < 50 && p[0].saturating_sub(p[2]) > 24
        })
        .count();
    dark_blue * 100 > 90 * 102 * 98
}
fn selected(v: &Templates, f: &Frame) -> bool {
    !empty(f)
        && v.contains(f, "exchange/mark", (205, 255, 174, 230), 0.92)
        && v.contains(f, "exchange/check", (190, 910, 1070, 1900), 0.95)
}
pub fn inspect(v: &Templates, f: &Frame) -> serde_json::Value {
    serde_json::json!({
        "exit_color":v.score(f,"exchange/exit",EXIT),
        "shop":reward_shop(v,f),"exit":shop_exit(v,f),"menu_exit":menu_exit(v,f),"empty":empty(f),"selected":selected(v,f),
        "icon":v.find(f,"exchange/icon",ICON,0.92,false),
        "mark":v.score(f,"exchange/mark",(205,255,174,230)),
        "check":v.score(f,"exchange/check",(190,910,1070,1900))
    })
}
fn tap(s: &Screen, f: &Frame, key: &str, r: Region, stop: Option<&Path>) -> Result<()> {
    let p = s
        .find(f, key, r, 0.92)
        .with_context(|| format!("แลกเปลี่ยน -> ไม่พบ {key}"))?;
    ensure!(!stopped(stop), "หยุดแลกเปลี่ยน");
    s.tap(p)?;
    wait(0.35);
    Ok(())
}
fn see(s: &Screen, stop: Option<&Path>, phase: &str, pred: impl Fn(&Frame) -> bool) -> Result<Frame> {
    let f = s
        .poll(10., 0.30, |f| (stopped(stop) || pred(f)).then(|| f.clone()))?
        .with_context(|| format!("แลกเปลี่ยน -> หมดเวลาที่ขั้น {phase} งดกดซ้ำ"))?;
    ensure!(!stopped(stop), "หยุดแลกเปลี่ยน");
    Ok(f)
}

// Only the exit control may be retried. Recheck the screen before each
// attempt; a late trade result must never cause a second submission.
pub fn recover(s: &Screen, f: &Frame, stop: Option<&Path>) -> Result<bool> {
    if shop_exit(s.v, f).is_none() && menu_exit(s.v, f).is_none() {
        return Ok(false);
    }
    for attempt in 1..=3 {
        if stopped(stop) {
            return Ok(true);
        }
        let current = s.shot()?;
        let Some(exit) = shop_exit(s.v, &current).or_else(|| menu_exit(s.v, &current)) else {
            return Ok(true);
        };
        if stopped(stop) {
            return Ok(true);
        }
        s.say(format!("แลกเปลี่ยน -> ปิดร้านเพื่อกลับสนาม ({attempt}/3)"));
        s.tap(exit)?;
        let gone = s.poll(2.5, 0.25, |next| {
            (stopped(stop) || (landscape(next) && shop_exit(s.v, next).is_none() && menu_exit(s.v, next).is_none())).then_some(())
        })?;
        if gone.is_some() {
            return Ok(true);
        }
    }
    anyhow::bail!("แลกเปลี่ยน -> ร้านยังไม่ปิด พักก่อนตรวจใหม่")
}

fn open_shop(s: &Screen, stop: Option<&Path>) -> Result<Frame> {
    // Wait out combat effects on the translucent AUTO control.
    let f = see(s, stop, "ยืนยัน AUTO ในสนาม", |f| {
        matches!(farm_auto(s.v, f), Some(AutoState::On(_)))
    })?;
    if !s.seen(&f, "exchange/icon", ICON, 0.92) {
        tap(s, &f, "supply/menu", MENU, stop)?;
    }
    let menu = see(s, stop, "เปิดเมนู", |f| s.seen(f, "exchange/icon", ICON, 0.92))?;
    tap(s, &menu, "exchange/icon", ICON, stop)?;
    see(s, stop, "รอปุ่มเลือกอัตโนมัติ", |f| {
        shop_exit(s.v, f).is_some() && s.seen(f, "exchange/select", SELECT, 0.94)
    })
}

#[cfg(test)]
pub(super) fn live_preview(s: &Screen) -> Result<()> {
    let f = open_shop(s, None)?;
    ensure!(recover(s, &f, None)?, "shop did not close");
    Ok(())
}

fn trade(s: &Screen, stop: Option<&Path>) -> Result<()> {
    let shop = open_shop(s, stop)?;
    tap(s, &shop, "exchange/select", SELECT, stop)?;
    s.say("ฟาร์มแมพ -> กดเลือกอัตโนมัติแล้ว");
    wait(1.5);
    // Confirm the reward tab again after selection. Submit at most once,
    // even if the server response or the exit animation is delayed.
    let fresh = see(s, stop, "ยืนยันแท็บแลกป้าย", |f| reward_shop(s.v, f))?;
    tap(s, &fresh, "exchange/submit", SUBMIT, stop)?;
    s.say("ฟาร์มแมพ -> กดแลกเปลี่ยนแล้ว ออกจากร้าน");
    wait(0.8);
    Ok(())
}

fn leave(s: &Screen, stop: Option<&Path>) -> Result<()> {
    let start = Instant::now();
    loop {
        let f = see(s, stop, "รอปิดร้านหรือเมนู", |f| {
            shop_exit(s.v, f).is_some() || menu_exit(s.v, f).is_some()
                || farm_auto(s.v, f).is_some()
        })?;
        if !recover(s, &f, stop)? {
            break;
        }
        ensure!(start.elapsed() < Duration::from_secs(15), "แลกเปลี่ยน -> รอกลับสนามเกินเวลา");
        wait(0.5);
    }
    s.say("ฟาร์มแมพ -> กลับสนามแล้ว ตรวจ AUTO ต่อ");
    Ok(())
}

pub fn run(s: &Screen, stop: Option<&Path>) -> Result<()> {
    let result = trade(s, stop);
    if stopped(stop) {
        return Ok(());
    }
    // Run cleanup on errors too. The main farm loop handles a late shop
    // frame after this bounded cleanup and never replays the transaction.
    let cleanup = leave(s, stop);
    match (result, cleanup) {
        (Err(error), Err(exit)) => Err(error.context(format!("ปิดร้านไม่สำเร็จ: {exit:#}"))),
        (Err(error), Ok(())) => Err(error),
        (Ok(()), exited) => exited,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_count_confirmed_farm_time() {
        let mut timer = Timer::default();
        let launch = Instant::now();
        assert!(!timer.due(launch, false));
        assert!(timer.due(launch, true));
        assert!(!timer.due(launch + Duration::from_secs(2), false));
        let start = launch + Duration::from_secs(5);
        for t in 0..900 {
            assert!(!timer.due(start + Duration::from_secs(t), true));
        }
        assert!(timer.due(start + Duration::from_secs(900), true));
        assert!(!timer.due(start + Duration::from_secs(901), true));
        assert!(!timer.due(start + Duration::from_secs(902), false));
        assert!(!timer.due(start + Duration::from_secs(2000), true));
        assert_eq!(timer.elapsed, Duration::from_secs(1));
        assert_eq!(PERIOD, Duration::from_secs(900));
    }

    fn stamp(f: &mut Frame, image: &Frame, x: usize, y: usize) {
        let width = image.width as usize * 3;
        for (row, data) in image.bgr.chunks_exact(width).enumerate() {
            let pos = ((y + row) * f.width as usize + x) * 3;
            f.bgr[pos..pos + width].copy_from_slice(data);
        }
    }

    #[test]
    fn exit_without_trade_controls_and_ignore_unrelated_pages() -> Result<()> {
        let v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        stamp(&mut f, v.get("exchange/exit").unwrap(), 1805, 24);
        assert_eq!(shop_exit(&v, &f), None);
        stamp(&mut f, v.get("exchange/title").unwrap(), 124, 14);
        assert_eq!(shop_exit(&v, &f), None);
        stamp(&mut f, v.get("exchange/tab").unwrap(), 276, 121);
        assert_eq!(shop_exit(&v, &f), Some((1848, 61)));
        assert!(!reward_shop(&v, &f));
        let mut smooth = v.get("exchange/exit").unwrap().clone();
        for (i, pixel) in smooth.bgr.chunks_exact_mut(3).enumerate() {
            if i % 13 == 0 {
                pixel.fill(235);
            }
        }
        stamp(&mut f, &smooth, 1805, 24);
        let score = v.score(&f, "exchange/exit", EXIT).unwrap();
        assert!((0.89..0.94).contains(&score), "score {score}");
        assert_eq!(shop_exit(&v, &f), Some((1848, 61)));
        stamp(&mut f, v.get("exchange/select").unwrap(), 800, 540);
        assert!(!reward_shop(&v, &f));
        stamp(&mut f, v.get("exchange/submit").unwrap(), 387, 940);
        assert!(reward_shop(&v, &f));
        let mut half = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        half.prepare_half_ui();
        // The native tab and buttons differ from the HD renderer.
        let small = v.resize(&f.bgr, 1920, 1080, 3, 960, 540, true);
        f.bgr = crate::viewport::expand(&v, &small, 3);
        stamp(&mut f, half.get("exchange/tab").unwrap(), 275, 122);
        stamp(&mut f, half.get("exchange/select").unwrap(), 800, 549);
        assert!(!reward_shop(&half, &f));
        stamp(&mut f, half.get("exchange/submit").unwrap(), 387, 951);
        assert!(reward_shop(&half, &f), "{:?}", inspect(&half, &f));
        Ok(())
    }

    #[test]
    #[ignore = "requires a captured reward shop"]
    fn captured_shop_exit() -> Result<()> {
        let v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        let f = read_png(Path::new(&std::env::var("QUEST_SHOP_FRAME")?))?;
        println!("{}", inspect(&v, &f));
        assert!(shop_exit(&v, &f).is_some());
        Ok(())
    }

    #[test]
    fn failed_visit_does_not_repeat_submit_or_count_waiting_time() {
        let mut resumed = Timer::default();
        resumed.resume_field();
        assert!(!resumed.due(Instant::now(), true));
        let mut t = Timer::default();
        let launch = Instant::now();
        assert!(t.due(launch, true));
        let start = launch + Duration::from_secs(10);
        for sec in 0..900 { assert!(!t.due(start + Duration::from_secs(sec), true)); }
        assert!(t.due(start + PERIOD, true));
        assert!(!t.due(start + PERIOD + Duration::from_secs(1), false));
        for sec in 1300..2200 { assert!(!t.due(start + Duration::from_secs(sec), true)); }
        assert!(t.due(start + Duration::from_secs(2200), true));
    }
}
