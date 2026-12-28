use crate::{game::*, vision::*};
use anyhow::{ensure, Result};
pub fn run(s: &Screen) -> Result<u64> {
    let target = s.device.info.index;
    ensure!((1..=14).contains(&target), "ไม่มี Channel {target} ในรายการ");
    let info = |f: &crate::frame::Frame| {
        s.v.find(
            f,
            "channel/connection_info_title",
            (40, 150, 600, 1320),
            0.88,
            true,
        )
        .is_some()
    };
    let list = |f: &crate::frame::Frame| {
        s.v.find(
            f,
            "channel/channel_list_title",
            (140, 250, 430, 1490),
            0.88,
            true,
        )
        .is_some()
    };
    let mut f = s.shot()?;
    if !list(&f) {
        if !info(&f) {
            if !s.in_field(&f) {
                s.enter_game(240.)?;
                f = s.shot()?;
                ensure!(s.in_field(&f), "เข้าเกมไม่สำเร็จ")
            }
            s.tap((1868, 95))?;
            ensure!(
                s.poll(3.0, 0.15, |f| info(f).then_some(()))?.is_some(),
                "เปิดหน้าข้อมูลการเชื่อมต่อไม่สำเร็จ"
            );
        }
        s.tap((780, 382))?;
        ensure!(
            s.poll(3.0, 0.15, |f| list(f).then_some(()))?.is_some(),
            "เปิดหน้าเปลี่ยนชาแนลไม่สำเร็จ"
        );
    }
    for _ in 0..2 {
        s.swipe((950, 310), (950, 700), 0.45)?;
        wait(0.18)
    }
    wait(0.35);
    let x = if target % 2 == 1 { 720 } else { 1200 };
    let y = if target <= 8 {
        320 + ((target - 1) / 2) * 126
    } else {
        s.swipe((950, 690), (950, 300), 0.5)?;
        wait(0.65);
        300 + ((target - 7) / 2) * 126
    };
    let mut selected = false;
    for _ in 0..2 {
        s.tap((x, y))?;
        if s.poll(1.2, 0.12, |f| {
            if !list(f) {
                return None;
            }
            let reg = crop(f, (y - 55, y + 55, x - 230, x + 230));
            let count =
                s.v.hsv(&reg)
                    .chunks_exact(3)
                    .filter(|p| red(p, 110, 130))
                    .count();
            (count >= 300).then_some(())
        })?
        .is_some()
        {
            selected = true;
            break;
        }
    }
    ensure!(selected, "เลือก Channel {target} ไม่สำเร็จ");
    s.tap((960, 795))?;
    if s.poll(6.0, 0.2, |f| (!list(f)).then_some(()))?.is_some() {
        s.say(format!("ย้ายไป Channel {target} สำเร็จ"));
        return Ok(1);
    }
    s.tap((1440, 195))?;
    ensure!(
        s.poll(2.0, 0.15, |f| (!list(f)).then_some(()))?.is_some(),
        "กดย้ายแล้ว popup ยังไม่ปิด"
    );
    s.say(format!("อยู่ Channel {target} อยู่แล้ว"));
    Ok(1)
}
