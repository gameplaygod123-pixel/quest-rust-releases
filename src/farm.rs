//! Keep the game's own AUTO combat running on the current map.
use crate::{frame::Frame, game::*, vision::*};
use anyhow::{bail, ensure, Result};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const MAP_NAME: Region = (76, 114, 1594, 1815);

// A partial check can only keep waiting. A tap, recovery, restock, or shop
// visit must be based on a fresh full check when the HUD is uncertain.
fn stable_field(v: &Templates, raw: &[u8]) -> Result<bool> {
    let area = |r| Frame::renderer_region(1920, 1080, raw, r);
    if !field_auto_on(v, &area(AUTO_REGION)?)
        || crate::zone::overlay_raw(v, raw)
        || crate::zone::hud_zone(&area(crate::zone::HUD)?).is_none()
        || v.find(
            &area((0, 120, 1700, 1920))?,
            "launch/ingame_menu",
            WHOLE,
            0.88,
            false,
        )
        .is_none()
    {
        return Ok(false);
    }
    for (key, rect, score) in [
        ("launch/disconnect_confirm", (650, 785, 795, 1125), 0.91),
        ("quest/event_popup_close", (250, 360, 1480, 1590), 0.92),
    ] {
        if v.find(&area(rect)?, key, WHOLE, score, false).is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn snapshot(s: &Screen, quick: bool) -> Result<Option<Frame>> {
    if !quick {
        return s.shot().map(Some);
    }
    s.device.capture_with(s.v, |w, h, raw| {
        if (w, h) == (1920, 1080) && stable_field(s.v, raw)? {
            return Ok(None);
        }
        Frame::from_renderer(w, h, raw).map(Some)
    })
}

fn visit_due(s: &Screen, exchange: &mut crate::exchange::Timer, stop_file: Option<&Path>) -> bool {
    let first_visit = exchange.first_visit();
    if exchange.due(Instant::now(), true) {
        if first_visit {
            s.say("ฟาร์มแมพ -> ตรวจ AUTO และยาแล้ว เข้าร้านแลกเปลี่ยนรอบแรก");
        } else {
            s.say("ฟาร์มแมพ -> ครบรอบ 15 นาที เข้าร้านแลกเปลี่ยน");
        }
        if let Err(err) = crate::exchange::run(s, stop_file) {
            if stopped(stop_file) {
                return true;
            }
            s.say(format!("ฟาร์มแมพ -> {err:#} รอตรวจหน้าจออีกครั้ง"));
        }
        return true;
    }
    false
}

fn reset_auto(s: &Screen, reader: &mut Option<crate::auto_ram::Reader>) {
    if let Some(r) = reader {
        if let Err(e) = r.reset() {
            s.say(format!("ฟาร์มแมพ -> รีเซ็ต RAM ไม่สำเร็จ ใช้ภาพตรวจ AUTO ({e})"));
            *reader = None;
        }
    }
}

fn auto_conflict(state: AutoState, image: Option<AutoState>) -> bool {
    matches!((state, image),
        (AutoState::On(_), Some(AutoState::Off(_))) |
        (AutoState::Off(_), Some(AutoState::On(_))))
}

fn field_auto(s: &Screen, frame: &Frame, source: &mut Option<crate::auto_ram::Reader>, stop_file: Option<&Path>) -> Result<Option<AutoState>> {
    // A dialog can obscure the field while the RAM flag stays set.
    let Some(button) = visible_auto(s.v, frame) else {
        return Ok(None);
    };
    let image = button.state();
    let Some(reader) = source else {
        return Ok(image);
    };
    // The zone digits can be obscured by effects. Check another HUD marker.
    if crate::zone::hud_zone(&crop(frame, crate::zone::HUD)).is_none()
        && !s.seen(frame, "launch/ingame_autoicon", (630,730,1420,1540), 0.85) {
        return Ok(None);
    }
    let started = Instant::now();
    let result = reader.read(stop_file);
    if stopped(stop_file) {
        return Ok(None);
    }
    if let Ok(Some(state)) = result {
        if started.elapsed() <= crate::auto_ram::HUD_MAX_AGE
            && !auto_conflict(state, image)
        {
            // An ambiguous frame can contain a partially occluded green ring.
            if matches!(state, AutoState::Off(_)) && image.is_none() {
                return Ok(None);
            }
            return Ok(Some(state));
        }
    }
    // Discard the old frame and any late reply. Start a new pair of observations.
    *source = None;
    s.say("ฟาร์มแมพ -> RAM ไม่ชัดเจนหรือไม่ตรงกับภาพ เปลี่ยนไปตรวจ AUTO จากภาพใหม่");
    Ok(None)
}

// A CLI worker and a dashboard worker can target the same screen. Hold this
// handle for the entire run, including character selection and the shop.
pub(crate) fn lock_device(root: &Path, index: i32) -> Result<std::fs::File> {
    let farm_lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join(format!("farm-{index}.lock")))?;
    farm_lock.try_lock().map_err(|e| anyhow::anyhow!(
        "จอ {index} มีงานฟาร์มแมพหรือดันทองต่อเนื่องอยู่แล้ว งดสั่งซ้ำ ({e})"
    ))?;
    Ok(farm_lock)
}

pub fn run(
    root: &Path,
    resume: bool,
    s: &Screen,
    once: bool,
    ram_auto: bool,
    stop_file: Option<&Path>,
) -> Result<u64> {
    let _guard = lock_device(root, s.device.info.index)?;
    let mut reader = if ram_auto {
        s.say("ฟาร์มแมพ -> ตรวจ AUTO จาก RAM รอบแรกพร้อมกันได้สูงสุด 2 จอ");
        match crate::auto_ram::Reader::start(root, s.device.info.index) {
            Ok(r) => Some(r),
            Err(e) => {
                s.say(format!("ฟาร์มแมพ -> เปิดตัวอ่าน RAM ไม่ได้ ใช้ภาพตรวจ AUTO ({e})"));
                None
            }
        }
    } else {
        None
    };
    s.v.require(&[
        "launch/farm_label",
        "launch/farm_field_label",
        "launch/ingame_menu",
        "channel/connection_info_title",
        "channel/channel_list_title",
        "channel/zone_list_title",
        "channel/zone_header",
    ])?;
    s.say("ฟาร์มแมพ -> เฝ้า AUTO และรีจอยเมื่อเกมหลุด");
    let mut map: Option<Frame> = None;
    let mut after_rejoin = false;
    let mut last_full = Instant::now();
    let mut attempts = 0;
    let mut refill = crate::supply::Refill::default();
    let mut unknown_since = Instant::now();
    let mut last_unknown_warning = None;
    let mut last_app_check = Instant::now() - Duration::from_secs(15);
    let mut reported_on = false;
    let mut exchange = crate::exchange::Timer::default();
    if resume {
        exchange.resume_field();
    }

    while !stopped(stop_file) {
        // The first observation and all recovery paths use full detection.
        let quick = reader.is_none() && reported_on
            && !after_rejoin
            && !refill.needs_full_frame()
            && !exchange.needs_full_frame()
            && last_full.elapsed() < Duration::from_secs(3);
        let frame = match snapshot(s, quick) {
            Ok(None) => {
                unknown_since = Instant::now();
                // A due visit always gets a full check before leaving the field.
                exchange.due(Instant::now(), true);
                wait(1.0);
                continue;
            }
            Ok(Some(frame)) => {
                last_full = Instant::now();
                frame
            }
            Err(error) => {
                s.say(format!("ฟาร์มแมพ -> อ่านภาพไม่ได้ ({error:#})"));
                reported_on = false;
                let _ = s.device.close();
                wait(2.0);
                if unknown_since.elapsed() > Duration::from_secs(30) {
                    ensure!(
                        s.rejoin_until_ready(stop_file)? || stopped(stop_file),
                        "ฟาร์มแมพ -> กลับเข้าเกมไม่สำเร็จ"
                    );
                    unknown_since = Instant::now();
                    after_rejoin = true;
                }
                continue;
            }
        };
        if s.rejoin_if_needed(&frame, stop_file)? {
            after_rejoin = true;
            reported_on = false;
            attempts = 0;
            unknown_since = Instant::now();
            continue;
        }
        if loading_screen(s.v, &frame) {
            ensure!(
                s.rejoin_until_ready(stop_file)? || stopped(stop_file),
                "ฟาร์มแมพ -> รอเข้าเกมไม่สำเร็จ"
            );
            after_rejoin = true;
            unknown_since = Instant::now();
            continue;
        }
        // Check for a stranded store before looking for a field-only AUTO.
        match crate::exchange::recover(s, &frame, stop_file) {
            Ok(false) => {}
            result => {
                if let Err(err) = result {
                    s.say(format!("ฟาร์มแมพ -> {err:#}"));
                    wait(2.0);
                }
                exchange.due(Instant::now(), false);
                reported_on = false;
                unknown_since = Instant::now();
                wait(0.5);
                continue;
            }
        }
        if let Some(point) = event_popup_close(s.v, &frame) {
            reported_on = false;
            s.tap(point)?;
            wait(0.6);
            continue;
        }
        if refill.recover(s, &frame, stop_file) {
            unknown_since = Instant::now();
            reported_on = false;
            continue;
        }
        // Zone recovery is independent of the translucent AUTO label.
        if after_rejoin && s.in_field(&frame) {
            unknown_since = Instant::now();
            if let Some(saved) = &map {
                if !s
                    .v
                    .best(&frame, saved, MAP_NAME, true)
                    .is_some_and(|(score, _)| score >= 0.78)
                {
                    let folder = root.join("shots");
                    std::fs::create_dir_all(&folder)?;
                    frame.save_png(
                        &folder.join(format!("rejoin_map_changed_{}.png", s.device.info.index)),
                    )?;
                    bail!("ฟาร์มแมพ -> กลับเข้าเกมแล้ว แต่ยังยืนยันแมพเดิมไม่ได้");
                }
            }
            if stopped(stop_file) {
                return Ok(0);
            }
            exchange.due(Instant::now(), false);
            s.say("ฟาร์มแมพ -> กลับเข้าเกมแล้ว ตรวจโซนตามเลขจอก่อนฟาร์มต่อ");
            if let Err(error) = crate::zone::restore(s, &frame, stop_file) {
                if stopped(stop_file) {
                    return Ok(0);
                }
                if once {
                    return Err(error);
                }
                s.say(format!(
                    "ฟาร์มแมพ -> {error:#} พัก AUTO รอยืนยันโซนใหม่ใน 15 วินาที"
                ));
                for _ in 0..30 {
                    if stopped(stop_file) {
                        return Ok(0);
                    }
                    wait(0.5);
                }
                continue;
            }
            after_rejoin = false;
            reported_on = false;
            attempts = 0;
            // Never act on the AUTO state from before the zone selection.
            wait(0.35);
            continue;
        }
        let read_started = Instant::now();
        let auto = if after_rejoin { None } else { field_auto(s, &frame, &mut reader, stop_file)? };
        if stopped(stop_file) {
            return Ok(0);
        }
        // Time spent queued for the initial scan is not time spent outside the field.
        if reader.is_some() && auto.is_some() && read_started.elapsed() > crate::auto_ram::HUD_MAX_AGE {
            unknown_since = Instant::now();
            s.say("ฟาร์มแมพ -> อ่าน RAM แล้ว ตรวจภาพสนามใหม่ก่อนใช้ผล AUTO");
            continue;
        }
        let Some(auto) = auto else {
            reported_on = false;
            exchange.due(Instant::now(), false);
            if last_app_check.elapsed() >= Duration::from_secs(15) {
                last_app_check = Instant::now();
                if !s.app_running() {
                    ensure!(
                        s.rejoin_until_ready(stop_file)? || stopped(stop_file),
                        "ฟาร์มแมพ -> เปิดเกมใหม่ไม่สำเร็จ"
                    );
                    after_rejoin = true;
                    unknown_since = Instant::now();
                    continue;
                }
            }
            if unknown_since.elapsed() > Duration::from_secs(30) {
                if once {
                    bail!("ฟาร์มแมพ -> ยืนยันสถานะ AUTO ไม่ได้ กรุณาเปิดสนามที่ต้องการฟาร์ม");
                }
                if last_unknown_warning
                    .is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(60))
                {
                    s.say("ฟาร์มแมพ -> ยังยืนยัน AUTO ไม่ได้ รอตรวจภาพสนามซ้ำ");
                    last_unknown_warning = Some(Instant::now());
                }
                wait(2.0);
                continue;
            }
            wait(1.0);
            continue;
        };
        unknown_since = Instant::now();
        last_unknown_warning = None;
        map = Some(crop(&frame, MAP_NAME));
        match auto {
            AutoState::On(_) => {
                if !reported_on {
                    s.say(if attempts == 0 {
                        "ฟาร์มแมพ -> AUTO เปิดอยู่แล้ว ข้ามการกด"
                    } else {
                        "ฟาร์มแมพ -> ยืนยันเปิด AUTO แล้ว"
                    });
                    reported_on = true;
                }
                attempts = 0;
                if once {
                    return Ok(1);
                }
                // Restock before spending time away from the combat HUD.
                if refill.monitor(root, s, stop_file)? {
                    reset_auto(s, &mut reader);
                    exchange.due(Instant::now(), false);
                    reported_on = false;
                    unknown_since = Instant::now();
                    continue;
                }
                if visit_due(s, &mut exchange, stop_file) {
                    reset_auto(s, &mut reader);
                    reported_on = false;
                    unknown_since = Instant::now();
                    continue;
                }
            }
            AutoState::Off(point) => {
                exchange.due(Instant::now(), false);
                reported_on = false;
                if reader.is_some() && attempts > 0 {
                    reader = None;
                    s.say("ฟาร์มแมพ -> หลังเปิด AUTO ยังอ่าน RAM ได้ OFF ตรวจซ้ำจากภาพ");
                    continue;
                }
                if !stopped(stop_file) {
                    // Never toggle a running AUTO on the strength of one combat frame.
                    wait(0.22);
                    let Ok(check) = s.shot() else { continue };
                    if stopped(stop_file)
                        || !matches!(field_auto(s, &check, &mut reader, stop_file)?,Some(AutoState::Off((x,y))) if (point.0-x).abs()<=3 && (point.1-y).abs()<=3)
                        || read_started.elapsed() > crate::auto_ram::HUD_MAX_AGE
                        || stopped(stop_file)
                    {
                        continue;
                    }
                    ensure!(attempts < 3, "ฟาร์มแมพ -> เปิด AUTO ไม่สำเร็จ");
                    attempts += 1;
                    if reader.is_some() {
                        s.say("ฟาร์มแมพ -> RAM ยืนยัน OFF สองครั้ง กดเปิด AUTO ครั้งเดียว");
                    } else {
                        s.say(format!("ฟาร์มแมพ -> ภาพยืนยัน OFF สองครั้ง เปิด AUTO ({attempts}/3)"));
                    }
                    s.tap(point)?;
                    if reader.is_some() {
                        wait(0.65);
                        reset_auto(s, &mut reader);
                    } else {
                        wait(1.2);
                    }
                    continue;
                }
            }
        }
        wait(if reader.is_some() { 0.35 } else { 1.0 });
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conflicting_auto_readings_require_fresh_images() {
        let on = AutoState::On((1658, 689));
        let off = AutoState::Off((1658, 688));
        assert!(auto_conflict(on, Some(off)));
        assert!(auto_conflict(off, Some(on)));
        assert!(!auto_conflict(on, Some(on)));
        assert!(!auto_conflict(off, None));
    }
    fn native_buffer(f: &Frame) -> Vec<u8> {
        let mut raw = Vec::with_capacity(1920 * 1080 * 4);
        for row in f.bgr.chunks_exact(1920 * 3).rev() {
            for p in row.chunks_exact(3) {
                raw.extend_from_slice(&[p[2], p[1], p[0], 255]);
            }
        }
        raw
    }

    #[test]
    fn partial_check_rejects_inactive_and_rejoin_screens() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let v = Templates::load(&root.join("templates"))?;
        for file in [
            "zone_hud_2",
            "zone_hud_8",
            "rejoin_popup_0",
            "rejoin_character_0",
            "zone_list_0",
            "rejoin_transition_0",
            "rejoin_after_restart_0",
            "rejoin_current_0",
        ] {
            let path = root.join(format!("shots/{file}.png"));
            if !path.exists() {
                continue;
            }
            let f = v.decode_image(&path)?;
            if !landscape(&f) {
                continue;
            }
            let fast = stable_field(&v, &native_buffer(&f))?;
            if login_stage(&v, &f).is_some()
                || loading_screen(&v, &f)
                || !matches!(farm_auto(&v, &f), Some(AutoState::On(_)))
            {
                assert!(!fast, "{file}");
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "read-only MuMu field timing"]
    fn live_field_watch() -> Result<()> {
        let rt = crate::mumu::Runtime::discover()?;
        let d = rt.device(
            crate::mumu::list_instances(&rt.root, true)?
                .into_iter()
                .find(|i| i.index == 0)
                .unwrap(),
        );
        let v = Templates::load(&std::env::current_dir()?.join("templates"))?;
        let s = Screen {
            device: &d,
            runtime: &rt,
            v: &v,
        };
        let verify = |f: &Frame| -> Result<()> {
            ensure!(
                login_stage(&v, f).is_none() && !loading_screen(&v, f),
                "not ready"
            );
            ensure!(
                !crate::exchange::recover(&s, f, Some(Path::new(env!("CARGO_MANIFEST_DIR"))))?,
                "shop"
            );
            ensure!(
                event_popup_close(&v, f).is_none() && !crate::supply::potion_dialog(&v, f),
                "overlay"
            );
            ensure!(
                matches!(farm_auto(&v, f), Some(AutoState::On(_))),
                "AUTO not active"
            );
            Ok(())
        };
        let initial = s.shot()?;
        ensure!(
            matches!(farm_auto(&v, &initial), Some(AutoState::On(_))),
            "requires AUTO"
        );
        println!(
            "ZN={:?} steady={}",
            crate::zone::hud_zone(&crop(&initial, crate::zone::HUD)),
            stable_field(&v, &native_buffer(&initial))?
        );
        let mode = std::env::var("FARM_MEASURE").unwrap_or_default();
        let mut quick = 0;
        let start = Instant::now();
        for i in 0..48 {
            if let Some(f) = snapshot(&s, mode == "roi" && i % 3 != 0)? {
                verify(&f)?;
            } else {
                quick += 1;
            }
        }
        println!("watch {mode} ROI={quick}/48 elapsed {:?}", start.elapsed());
        Ok(())
    }
}
