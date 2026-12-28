use crate::{frame::Frame, game::*, vision::*};
use anyhow::{ensure, Result};
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub const EXHAUSTED: &str = "ทุกโซน (หน้าแรก) เควสเสร็จหมด";
const DIALOG: Region = (450, 720, 1180, 1850);
const ADVANCE: Point = (1500, 540);
const PAGE_EXIT: Region = (0, 130, 1770, 1920);
#[derive(Clone, Copy)]
pub struct Options {
    pub warp: bool,
    pub left: bool,
    pub npc_first: bool,
    pub trigger: bool,
    pub loops: i32,
    pub delay: f64,
    pub accept_only: bool,
}
#[derive(Default)]
pub struct State {
    tracker_tapped: Option<Instant>,
    warp_pending: Option<Instant>,
    warp_confirm: Option<Instant>,
    action_pending: Option<Instant>,
    reward: Option<Instant>,
    dialog_after: Option<Instant>,
    turnin_scan: Option<Instant>,
    menu_scan: Option<Instant>,
    menu_stop: Option<Point>,
    instant_since: Option<Instant>,
    shop_last: Option<Instant>,
    menu_after: Option<Instant>,
    region: Option<usize>,
    choice: Option<(Vec<u8>, usize, Instant)>,
    npc_after: Option<Instant>,
    reopen: Option<Instant>,
    last_npc: Option<Point>,
    reopen_count: u32,
    skill_save_sent: bool,
    skill_expect_max: bool,
}
fn after(sec: f64) -> Instant {
    Instant::now() + Duration::from_secs_f64(sec)
}
fn recent(t: Option<Instant>, secs: f64) -> bool {
    t.is_some_and(|t| t.elapsed().as_secs_f64() < secs)
}
fn waiting(t: Option<Instant>) -> bool {
    t.is_some_and(|t| Instant::now() < t)
}
fn green(p: &[u8]) -> bool {
    in_range(p, [38, 90, 120], [85, 255, 255])
}
fn solid(
    v: &Templates,
    f: &Frame,
    r: Region,
    k: i32,
    areas: (f64, f64),
    min_ratio: f64,
    min_fill: f64,
    p: impl Fn(&[u8]) -> bool,
    center: impl Fn(Point) -> bool,
) -> Option<Point> {
    color_blobs(v, f, r, k, false, p)
        .into_iter()
        .filter(|b| {
            b.area >= areas.0
                && b.area <= areas.1
                && b.w as f64 / b.h as f64 >= min_ratio
                && b.area / (b.w * b.h) as f64 >= min_fill
                && center(b.center())
        })
        .max_by(|a, b| a.area.total_cmp(&b.area))
        .map(Blob::center)
}
fn action(v: &Templates, f: &Frame) -> Option<Point> {
    solid(
        v,
        f,
        (560, 1080, 250, 1670),
        9,
        (50000., 250000.),
        2.,
        0.85,
        |p| green(p) || in_range(p, [18, 120, 150], [34, 255, 255]),
        |(x, y)| (650..=1270).contains(&x) && (720..=920).contains(&y),
    )
}
fn auto_move(v: &Templates, f: &Frame) -> Option<Point> {
    solid(
        v,
        f,
        (720, 920, 560, 1360),
        9,
        (55000., 250000.),
        1.8,
        0.85,
        green,
        |_| true,
    )
}
fn warp_button(v: &Templates, f: &Frame) -> Option<Point> {
    solid(
        v,
        f,
        (250, 380, 760, 1160),
        7,
        (8000., 20000.),
        3.,
        0.85,
        |p| in_range(p, [15, 100, 120], [40, 255, 255]),
        |_| true,
    )
}
fn warp_confirm(v: &Templates, f: &Frame) -> Option<Point> {
    solid(
        v,
        f,
        (600, 820, 880, 1320),
        7,
        (15000., 30000.),
        2.5,
        0.85,
        |p| in_range(p, [90, 80, 100], [115, 255, 255]),
        |_| true,
    )
}
pub fn inspect(v: &Templates, f: &Frame) -> serde_json::Value {
    let seen = |n, r, t| v.contains(f, n, r, t);
    serde_json::json!({
        "event_popup_close":event_popup_close(v,f),
        "running":seen("quest/running_x",(80,190,1080,1210),0.70)||seen("quest/running_banner",(60,240,400,1520),0.75)||seen("quest/running_next",(60,240,400,1520),0.8),
        "dialogue":seen("quest/npc_dialogue_close",(240,307,1847,1917),0.85),
        "action":action(v,f),
        "auto":auto_move(v,f),
        "instant":v.find(f,"quest/warp_instant_move",(736,850,969,1330),0.85,false),
        "warp_button":warp_button(v,f),
        "warp_confirm":warp_confirm(v,f),
        "field":seen("template_1",(0,90,1650,1920),0.9),
        "menu":seen("quest/qmenu_title",(0,110,100,340),0.85),
    })
}
fn instant(s: &Screen, f: &Frame) -> Option<Point> {
    s.find(f, "quest/warp_instant_move", (736, 850, 969, 1330), 0.85)
}
fn running(s: &Screen, f: &Frame) -> bool {
    s.seen(f, "quest/running_x", (80, 190, 1080, 1210), 0.70)
        || s.seen(f, "quest/running_banner", (60, 240, 400, 1520), 0.75)
        || s.seen(f, "quest/running_next", (60, 240, 400, 1520), 0.8)
}
fn field(s: &Screen, f: &Frame) -> bool {
    s.seen(f, "template_1", (0, 90, 1650, 1920), 0.9)
}
fn skill_page(s: &Screen, f: &Frame) -> bool {
    s.seen(f, "quest/skill_page", (0, 180, 400, 1450), 0.80)
}
fn skill_general(s: &Screen, f: &Frame) -> bool {
    skill_page(s, f)
        && s.seen(
            f,
            "quest/skill_general_header",
            (115, 215, 1158, 1920),
            0.88,
        )
}
fn light_skill_row(s: &Screen, f: &Frame) -> Option<Region> {
    if !skill_general(s, f) {
        return None;
    }
    let (_, y) = s.find(f, "quest/skill_light_icon", (205, 1080, 1160, 1330), 0.88)?;
    Some(((y - 85).max(205), (y + 85).min(1080), 1320, 1910))
}
struct SkillDraft {
    max: Point,
    save: Point,
    current: u8,
    increment: u8,
}

fn skill_digit(s: &Screen, f: &Frame, region: Region) -> Option<u8> {
    let mut scores = Vec::with_capacity(4);
    for digit in 1..=4 {
        let template = s.v.get(&format!("quest/skill_digit_{digit}"))?;
        let (score, _) = s.v.best(f, template, region, true)?;
        scores.push((score, digit));
    }
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));
    (scores[0].0 >= 0.86 && scores[0].0 - scores[1].0 >= 0.10).then_some(scores[0].1)
}

fn skill_draft(s: &Screen, f: &Frame) -> Option<SkillDraft> {
    let row = light_skill_row(s, f)?;
    let max = s.find(f, "quest/skill_max_button", row, 0.90)?;
    let save = s.find(f, "quest/skill_save", row, 0.90)?;
    // Read the two digits relative to the MAX button so that the card can
    // be found at a different vertical position in the skill list.
    let (x, y) = max;
    let current = skill_digit(s, f, (y - 17, y + 22, x - 339, x - 311))?;
    let increment = skill_digit(s, f, (y - 17, y + 22, x - 287, x - 262))?;
    (current + increment <= 5).then_some(SkillDraft {
        max,
        save,
        current,
        increment,
    })
}
fn skill_normal(s: &Screen, f: &Frame) -> Option<Region> {
    let row = light_skill_row(s, f)?;
    s.find(f, "quest/skill_light_name", row, 0.90)?;
    Some(row)
}
fn skill_at_max(s: &Screen, f: &Frame) -> bool {
    skill_normal(s, f).is_some_and(|row| s.seen(f, "quest/skill_max_badge", row, 0.88))
}
fn skill_confirmation(s: &Screen, f: &Frame) -> Option<Point> {
    s.find(f, "quest/stat_confirm", (250, 940, 800, 1540), 0.83)
}
fn close_skill(s: &Screen, f: &Frame) -> Result<bool> {
    let mut frame = f.clone();
    for _ in 0..3 {
        if !skill_page(s, &frame) {
            return Ok(true);
        }
        if skill_confirmation(s, &frame).is_some() {
            return Ok(false);
        }
        let Some(p) = s.find(&frame, "quest/page_exit_door", PAGE_EXIT, 0.88) else {
            return Ok(false);
        };
        s.tap(p)?;
        if s.poll(2.0, 0.15, |f| {
            (!skill_page(s, f) && field(s, f)).then_some(())
        })?
        .is_some()
        {
            return Ok(true);
        }
        frame = s.shot()?;
    }
    Ok(!skill_page(s, &frame))
}
fn menu(s: &Screen, f: &Frame) -> bool {
    s.seen(f, "quest/qmenu_title", (0, 110, 100, 340), 0.85)
}
fn dialogue(s: &Screen, f: &Frame) -> bool {
    s.seen(f, "quest/npc_dialogue_close", (240, 307, 1847, 1917), 0.85)
}
fn stop(s: &Screen, f: &Frame) -> Option<Point> {
    s.find(f, "quest/npc_menu_stop", (700, 1080, 1100, 1920), 0.70)
}
fn npc_option(s: &Screen, f: &Frame) -> Option<Point> {
    for name in ["quest/quest_orange", "quest/quest_green"] {
        let Some(t) = s.v.get(name) else { continue };
        let hits = s.v.hits(f, t, (470, 980, 980, 1700), 0.8);
        if let Some((_, (x, y))) = hits.into_iter().min_by_key(|(_, p)| (p.1, p.0)) {
            return Some((x - t.width as i32 / 2 + 250, y));
        }
    }
    None
}
fn npc_completed(s: &Screen, f: &Frame) -> Option<Point> {
    s.find(f, "quest/npc_turnin_bang", (500, 980, 1180, 1860), 0.70)
        .or_else(|| {
            color_blobs(s.v, f, (500, 980, 1180, 1860), 0, true, |p| {
                in_range(p, [3, 140, 160], [35, 255, 255])
            })
            .into_iter()
            .filter(|b| {
                b.area >= 450.
                    && (20..=90).contains(&b.w)
                    && (60..=125).contains(&b.h)
                    && b.h as f64 / b.w as f64 >= 1.2
            })
            .min_by_key(|b| b.y)
            .map(Blob::center)
        })
        .map(|(x, y)| (x - 160, y))
}
fn marker(s: &Screen, f: &Frame) -> Option<Point> {
    if let Some(p) = s.find(f, "quest/quest_marker", (120, 650, 300, 1500), 0.70) {
        return Some(p);
    }
    let sub = crop(f, (300, 650, 300, 1500));
    let hsv = s.v.hsv(&sub);
    let w = sub.width as i32;
    let h = sub.height as i32;
    let m = mask(&hsv, |p| {
        (p[0] <= 15 || p[0] >= 165) && p[1] >= 100 && p[2] >= 70
    });
    let mut best = None;
    let mut signal = 0;
    for b in s.v.blobs(&m, w, h, 3, false) {
        if !(300.0..=1800.0).contains(&b.area)
            || !(38..=90).contains(&b.w)
            || !(18..=60).contains(&b.h)
        {
            continue;
        }
        let (mut white, mut blue) = (0, 0);
        for y in (b.y - 8).max(0)..(b.y + 110).min(h) {
            for x in (b.x - 8).max(0)..(b.x + b.w + 8).min(w) {
                let p = &hsv[((y * w + x) * 3) as usize..][..3];
                if p[1] <= 80 && p[2] >= 160 {
                    white += 1
                }
                if in_range(p, [85, 80, 80], [140, 255, 255]) {
                    blue += 1
                }
            }
        }
        if white >= 1800 && blue >= 300 && white + blue > signal {
            signal = white + blue;
            let (x, y) = b.center();
            best = Some((x + 300, y + 330))
        }
    }
    best
}
fn checked(s: &Screen, f: &Frame) -> bool {
    color_ratio(s.v, f, (1005, 1065, 270, 345), |p| red(p, 100, 90)) > 0.04
}
fn exit(s: &Screen, f: &Frame) -> Option<Point> {
    s.find(f, "quest/page_exit_door", PAGE_EXIT, 0.85)
}
fn close_page(s: &Screen, predicate: impl Fn(&Frame) -> bool) -> Result<bool> {
    for _ in 0..3 {
        let f = s.shot()?;
        if !predicate(&f) {
            return Ok(true);
        }
        let Some(p) = exit(s, &f) else {
            return Ok(false);
        };
        s.tap(p)?;
        if s.poll(1.2, 0.12, |f| (!predicate(f)).then_some(()))?
            .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}
fn monthly(s: &Screen, f: &Frame) -> bool {
    s.seen(f, "quest/monthly_checkin_title", (70, 210, 600, 1350), 0.85)
        || s.seen(f, "quest/monthly_checkin_nav_title", (0, 125, 0, 260), 0.85)
        || s.seen(f, "quest/online_daily_nav_title", (130, 260, 70, 260), 0.75)
}
fn close_monthly(s: &Screen) -> Result<bool> {
    for _ in 0..3 {
        let mut f = s.shot()?;
        if !monthly(s, &f) {
            return Ok(true);
        }
        if let Some(p) = s.find(
            &f,
            "quest/monthly_reward_popup_close",
            (120, 260, 1150, 1350),
            0.80,
        ) {
            s.tap(p)?;
            wait(0.3);
            f = s.shot()?
        }
        let Some(p) = s.find(&f, "quest/checkin_page_close", (0, 130, 1780, 1920), 0.85) else {
            return Ok(false);
        };
        s.tap(p)?;
        if s.poll(1.2, 0.12, |f| (!monthly(s, f)).then_some(()))?
            .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}
impl State {
    pub fn menu_quest(&mut self, s: &Screen) -> Result<String> {
        let mut f = s.ensure_landscape()?;
        if let Some(p) = event_popup_close(s.v, &f) {
            s.say("พบ popup กิจกรรม -> กด X ปิด");
            s.tap(p)?;
            let Some(next) = s.poll(1.5, 0.15, |f| {
                (landscape(f) && event_popup_close(s.v, f).is_none()).then(|| f.clone())
            })?
            else {
                return Ok("popup กิจกรรมยังค้าง -> รอปิด".into());
            };
            f = next;
        }
        if !menu(s, &f) {
            if !field(s, &f) {
                return Ok("ว่าง -> ไม่ได้อยู่ในสนาม -> รอกู้เข้าเกม".into());
            }
            s.tap(
                s.find(&f, "template_1", (0, 90, 1650, 1920), 0.8)
                    .unwrap_or((1792, 37)),
            )?;
            if s.poll(1.2, 0.1, |f| menu(s, f).then_some(()))?.is_none() {
                return Ok("ว่าง -> เปิดเมนูเควสไม่ติด".into());
            }
        }
        s.tap((470, 165))?;
        wait(0.25);
        if checked(s, &s.shot()?) {
            s.tap((305, 1035))?;
            wait(0.1);
            if s.poll(1.0, 0.1, |f| (!checked(s, f)).then_some(()))?
                .is_none()
            {
                return Ok("ซ่อนภารกิจที่สำเร็จแล้วไม่สำเร็จ".into());
            }
        }
        let tabs = [175, 275, 373, 474, 572, 670, 769];
        let mut order: Vec<usize> = (0..tabs.len()).collect();
        if let Some(i) = self.region {
            order.retain(|&x| x != i);
            order.insert(0, i)
        }
        for (tab_wait, row_wait, action_wait) in [(0.12, 0.18, 0.15), (0.30, 0.35, 0.55)] {
            for &i in &order {
                if !menu(s, &s.shot()?) {
                    return Ok("เมนูภารกิจหลุดระหว่างตรวจ".into());
                }
                s.tap((112, tabs[i]))?;
                wait(tab_wait);
                s.tap((685, 280))?;
                wait(row_wait);
                let found = s.poll(action_wait, 0.1, |f| {
                    if !menu(s, f) {
                        return None;
                    }
                    s.find(f, "quest/accept_quest", (960, 1080, 1150, 1920), 0.75)
                        .map(|p| (p, true))
                        .or_else(|| {
                            s.find(f, "quest/menu_proceed", (960, 1080, 1150, 1620), 0.80)
                                .map(|p| (p, false))
                        })
                })?;
                if let Some((p, accept)) = found {
                    self.region = Some(i);
                    s.tap(p)?;
                    if accept {
                        wait(0.5);
                        if menu(s, &s.shot()?) {
                            let _ = close_page(s, |f| menu(s, f));
                        }
                    }
                    return Ok(format!(
                        "ว่าง -> {} (โซน {})",
                        if accept {
                            "รับเควสใหม่"
                        } else {
                            "ไปทำเควสที่รับไว้"
                        },
                        i + 1
                    ));
                }
            }
        }
        let f = s.shot()?;
        if !menu(s, &f) || checked(s, &f) {
            return Ok("เมนูภารกิจหลุดระหว่างตรวจ -> ยังไม่ยืนยันว่าเควสหมด".into());
        }
        self.region = None;
        let closed = close_page(s, |f| menu(s, f))?;
        Ok(format!(
            "ว่าง -> {EXHAUSTED} -> {}",
            if closed {
                "ปิดเมนู"
            } else {
                "ไม่เห็นปุ่มประตูออก"
            }
        ))
    }
    fn response(&mut self, s: &Screen, f: &Frame) -> Option<(Point, bool)> {
        if let Some(p) = s.find(f, "template_8", DIALOG, 0.85) {
            self.choice = None;
            return Some((p, true));
        }
        let t = s.v.get("template_7")?;
        let mut pts: Vec<Point> = vec![];
        for (_, p) in s.v.hits(f, t, DIALOG, 0.85) {
            if pts.iter().all(|x| {
                (x.0 - p.0).abs() >= t.width as i32 || (x.1 - p.1).abs() >= t.height as i32
            }) {
                pts.push(p)
            }
        }
        pts.sort_by_key(|p| (p.1, p.0));
        if pts.is_empty() {
            return None;
        }
        let mut idx = 0;
        if pts.len() > 1 {
            let sub = crop(f, DIALOG);
            let m = mask(&s.v.hsv(&sub), |p| p[1] < 90 && p[2] > 150);
            let sign =
                s.v.resize(&m, sub.width as i32, sub.height as i32, 1, 168, 68, true)
                    .into_iter()
                    .map(|p| u8::from(p > 127))
                    .collect::<Vec<_>>();
            if let Some((old, oldi, time)) = &self.choice {
                if *old == sign && time.elapsed().as_secs_f64() <= 30.0 {
                    idx = (oldi + 1) % pts.len()
                }
            }
            self.choice = Some((sign, idx, Instant::now()));
        }
        Some((pts[idx], false))
    }
    fn accept_npc(&mut self, s: &Screen, option: Point, warp: bool) -> Result<String> {
        s.tap(option)?;
        let result = s.poll(if warp { 1.2 } else { 1.4 }, 0.1, |f| {
            s.find(f, "quest/npc_accept", (450, 720, 1300, 1720), 0.75)
                .map(|p| (p, 0))
                .or_else(|| {
                    self.response(s, f)
                        .map(|(p, correct)| (p, if correct { 1 } else { 2 }))
                })
        })?;
        if let Some((p, kind)) = result {
            s.tap(p)?;
            self.dialog_after = Some(after(0.45));
            if kind != 2 {
                self.action_pending = Some(Instant::now())
            }
            if kind == 0 && warp {
                if let Some((p, is_instant)) = s.poll(1.3, 0.15, |f| {
                    instant(s, f).map(|p| (p, true)).or_else(|| {
                        if auto_move(s.v, f).is_none() {
                            action(s.v, f).map(|p| (p, false))
                        } else {
                            None
                        }
                    })
                })? {
                    s.tap(p)?;
                    self.action_pending = None;
                    if is_instant {
                        self.warp_pending = Some(Instant::now())
                    }
                }
            }
            return Ok("คุย NPC -> รับเควส/กดข้อความจาก template".into());
        }
        Ok("คุย NPC -> เลือกเควสแล้ว (รอเดินบทสนทนา/ปุ่มไปทำ)".into())
    }
    fn finish_light_skill(&mut self, s: &Screen) -> Result<String> {
        let Some(f) = s.poll(3.5, 0.15, |f| {
            let confirmation = skill_confirmation(s, f);
            (confirmation.is_some() || skill_normal(s, f).is_some()).then(|| f.clone())
        })?
        else {
            return Ok("วิชาตัวเบา -> ส่งคำสั่งบันทึกแล้ว รอผล (ไม่กดเพิ่มซ้ำ)".into());
        };
        let f = if let Some(p) = skill_confirmation(s, &f) {
            s.tap(p)?;
            wait(0.60);
            let Some(updated) = s.poll(3.5, 0.15, |f| {
                (skill_confirmation(s, f).is_none() && skill_normal(s, f).is_some())
                    .then(|| f.clone())
            })?
            else {
                return Ok("วิชาตัวเบา -> กดยืนยันแล้ว รอผล (ไม่กดเพิ่มซ้ำ)".into());
            };
            updated
        } else {
            f
        };
        if self.skill_expect_max && !skill_at_max(s, &f) {
            let _ = s.poll(2.5, 0.15, |f| {
                (skill_confirmation(s, f).is_none() && skill_at_max(s, f)).then_some(())
            })?;
        }
        // Allow the confirmation animation to finish before pressing the exit door.
        wait(0.30);
        let f = s.shot()?;
        if !skill_page(s, &f) {
            self.skill_save_sent = false;
            self.skill_expect_max = false;
            return Ok("วิชาตัวเบา -> บันทึกแล้ว -> ออกจากหน้าวิชา".into());
        }
        let reached_max = skill_at_max(s, &f);
        if reached_max {
            s.say("วิชาตัวเบา -> ตรวจพบ MAX หลังบันทึก (Lv.5)");
        }
        if close_skill(s, &f)? {
            self.skill_save_sent = false;
            self.skill_expect_max = false;
            Ok(if reached_max {
                "หน้าวิชา -> วิชาทั่วไป -> วิชาตัวเบา MAX -> บันทึก -> ออกจากหน้าวิชา"
            } else {
                "หน้าวิชา -> วิชาทั่วไป -> กด MAX ตามแต้มที่มี -> บันทึก -> ออกจากหน้าวิชา"
            }
            .into())
        } else {
            Ok("วิชาตัวเบา -> บันทึกแล้ว รอปุ่มออกจากหน้าวิชา".into())
        }
    }

    fn upgrade_light_skill(&mut self, s: &Screen, f: &Frame) -> Result<String> {
        if self.skill_save_sent {
            return self.finish_light_skill(s);
        }
        if !skill_page(s, f) {
            return Ok("แต้มวิชา -> ยังไม่พบหน้าต่างวิชา".into());
        }
        let mut f = f.clone();
        // Resume an already-open editor on the same skill when available.
        if skill_draft(s, &f).is_none() {
            let Some(tab) = s.v.find(
                &f,
                "quest/skill_general_tab",
                (110, 590, 0, 240),
                0.76,
                true,
            ) else {
                return Ok("แต้มวิชา -> ไม่พบแท็บวิชาทั่วไป".into());
            };
            s.tap(tab)?;
            s.say("แต้มวิชา -> เลือกวิชาทั่วไป");
            let Some(general) = s.poll(2.5, 0.12, |f| skill_general(s, f).then(|| f.clone()))?
            else {
                return Ok("แต้มวิชา -> รอหน้าวิชาทั่วไป".into());
            };
            f = general;
            if light_skill_row(s, &f).is_none() {
                s.swipe((1500, 320), (1500, 880), 0.40)?;
                let Some(found) =
                    s.poll(2.0, 0.15, |f| light_skill_row(s, f).map(|_| f.clone()))?
                else {
                    return Ok("แต้มวิชา -> ไม่พบวิชาตัวเบา".into());
                };
                f = found;
            }
            // Cancel an unreadable draft before opening the editor again.
            if let Some(row) = light_skill_row(s, &f) {
                if skill_draft(s, &f).is_none() {
                    if let Some(p) = s.find(&f, "quest/skill_cancel", row, 0.90) {
                        s.tap(p)?;
                        let Some(normal) =
                            s.poll(2.0, 0.12, |f| skill_normal(s, f).map(|_| f.clone()))?
                        else {
                            return Ok("แต้มวิชา -> รอปิดแผงเดิม".into());
                        };
                        f = normal;
                    }
                }
            }
            if skill_draft(s, &f).is_none() {
                let Some(row) = skill_normal(s, &f) else {
                    return Ok("แต้มวิชา -> ไม่พบชื่อวิชาตัวเบาในรายการ".into());
                };
                if skill_at_max(s, &f) {
                    let closed = close_skill(s, &f)?;
                    return Ok(if closed {
                        "แต้มวิชา -> วิชาตัวเบา MAX อยู่แล้ว -> ออกจากหน้าวิชา"
                    } else {
                        "แต้มวิชา -> วิชาตัวเบา MAX อยู่แล้ว"
                    }
                    .into());
                }
                let Some(arrow) = s.find(&f, "quest/skill_upgrade_arrow", row, 0.90) else {
                    let closed = close_skill(s, &f)?;
                    return Ok(if closed {
                        "แต้มวิชา -> ไม่มีปุ่มอัพวิชาตัวเบา -> ออกจากหน้าวิชา"
                    } else {
                        "แต้มวิชา -> ไม่มีปุ่มอัพวิชาตัวเบา"
                    }
                    .into());
                };
                s.tap(arrow)?;
                let Some(draft) = s.poll(2.5, 0.12, |f| skill_draft(s, f).map(|_| f.clone()))?
                else {
                    return Ok("แต้มวิชา -> ยังไม่พบแผง MAX ของวิชาตัวเบา".into());
                };
                f = draft;
            }
        }
        let Some(mut draft) = skill_draft(s, &f) else {
            return Ok("แต้มวิชา -> รอแผง MAX และปุ่มบันทึก".into());
        };
        // The game chooses the highest affordable increment when MAX is tapped.
        // Retry once if it has not reached Lv.5, then use the amount it displays.
        for _ in 0..2 {
            s.tap(draft.max)?;
            wait(0.40);
            let Some(selected) = s.poll(2.0, 0.12, |f| {
                skill_draft(s, f).filter(|next| {
                    next.current == draft.current && next.increment >= draft.increment
                })
            })?
            else {
                return Ok("แต้มวิชา -> ยังไม่พบค่าที่เลือกหลังจากกด MAX".into());
            };
            draft = selected;
            if draft.current + draft.increment == 5 {
                break;
            }
        }
        s.say(format!(
            "วิชาตัวเบา -> กด MAX: Lv.{} (+{}) -> Lv.{}",
            draft.current,
            draft.increment,
            draft.current + draft.increment
        ));
        self.skill_expect_max = draft.current + draft.increment == 5;
        self.skill_save_sent = true;
        s.tap(draft.save)?;
        wait(0.45);
        self.finish_light_skill(s)
    }

    fn special(&mut self, s: &Screen, f: &Frame) -> Result<Option<String>> {
        if s.seen(f, "quest/shop_header", (0, 360, 0, 1620), 0.70) {
            let mut bought = vec![];
            if !recent(self.shop_last, 20.) {
                for name in s.v.names("quest/buy_") {
                    if let Some((x, y)) = s.v.top(f, name, WHOLE, 0.70) {
                        s.tap((x + 307, y + 93))?;
                        wait(1.2);
                        s.tap((1140, 945))?;
                        wait(1.2);
                        bought.push(name);
                    }
                }
            }
            for _ in 0..3 {
                s.back()?;
                wait(1.0);
                if !s.seen(&s.shot()?, "quest/shop_header", (0, 360, 0, 1620), 0.70) {
                    break;
                }
            }
            self.shop_last = Some(Instant::now());
            return Ok(Some(format!("ในร้าน -> ซื้อ {:?} 1 ครั้ง + ปิดร้าน", bought)));
        }
        if s.seen(f, "quest/stat_page", (0, 760, 0, 1120), 0.75) {
            s.hold((687, 848), 4.0)?;
            wait(0.8);
            s.tap((525, 1022))?;
            wait(1.2);
            if let Some(p) = s.find(&s.shot()?, "quest/stat_confirm", WHOLE, 0.75) {
                s.tap(p)?;
                wait(1.2)
            }
            s.tap((697, 54))?;
            wait(1.2);
            return Ok(Some("หน้าสเตตัส -> อัพ CON ทั้งหมด + ยืนยัน + ปิด".into()));
        }
        Ok(None)
    }
    fn step(&mut self, s: &Screen, o: Options, f: Frame) -> Result<(String, bool)> {
        if !landscape(&f) {
            return Ok(("ไม่ได้อยู่ในสนาม".into(), false));
        }
        macro_rules! done {
            ($msg:expr,$acted:expr) => {
                return Ok(($msg.into(), $acted))
            };
        }
        macro_rules! tap {
            ($p:expr,$msg:expr) => {{
                s.tap($p)?;
                done!($msg, true)
            }};
        }
        if let Some(p) = event_popup_close(s.v, &f) {
            tap!(p, "พบ popup กิจกรรม -> กด X ปิด")
        }
        let now = Instant::now();
        for (name, r, th, label) in [
            ("A (115, 8, 390, 95)", (8, 95, 115, 390), 0.9, "ร้านค้าแคช"),
            (
                "quest/activity_page_title",
                (0, 125, 70, 390),
                0.9,
                "หน้ากิจกรรม",
            ),
            ("quest/arena_page_title", (0, 125, 70, 350), 0.9, "หน้าอารีน่า"),
        ] {
            if s.seen(&f, name, r, th) {
                let ok = close_page(s, |f| s.seen(f, name, r, th))?;
                if label == "หน้าอารีน่า" {
                    self.menu_after = Some(after(12.))
                }
                done!(
                    format!(
                        "หลงเข้า{label} -> {}",
                        if ok {
                            "กลับหน้าตัวเกม"
                        } else {
                            "หน้ายังค้าง (จะลองใหม่)"
                        }
                    ),
                    true
                )
            }
        }
        if monthly(s, &f) {
            let ok = close_monthly(s)?;
            done!(
                if ok {
                    "ปิดหน้าเช็คชื่อรายเดือน"
                } else {
                    "หน้าเช็คชื่อรายเดือนยังค้าง"
                },
                true
            )
        }
        if let Some(p) = s.find(&f, "quest/skip_confirm", (250, 850, 420, 1500), 0.88) {
            tap!(p, "ยืนยันข้ามคัตซีน (ออกโหมดสอน)")
        }
        if let Some(p) = s.find(&f, "quest/skip_btn", (0, 340, 1400, 1920), 0.75) {
            tap!(p, "กดข้ามคัตซีน (SKIP)")
        }
        if skill_page(s, &f) {
            done!(self.upgrade_light_skill(s, &f)?, true)
        }
        if self.skill_save_sent {
            if skill_confirmation(s, &f).is_some() {
                done!(self.finish_light_skill(s)?, true)
            }
            if !field(s, &f) {
                done!("วิชาตัวเบา -> รอผลบันทึกหรือกลับสนาม", false)
            }
            self.skill_save_sent = false;
            self.skill_expect_max = false;
        }
        if s.seen(&f, "quest/skill_points_quest", (180, 300, 620, 1320), 0.90) {
            if let Some(p) = s.find(&f, "quest/skill_points_open", (725, 935, 690, 1230), 0.90) {
                self.action_pending = None;
                self.warp_pending = None;
                self.reward = None;
                s.tap(p)?;
                s.say("เควสแต้มวิชา -> เปิดหน้าต่างวิชา");
                let Some(page) = s.poll(3.0, 0.15, |f| skill_page(s, f).then(|| f.clone()))? else {
                    done!("แต้มวิชา -> รอเปิดหน้าต่างวิชา", true)
                };
                done!(self.upgrade_light_skill(s, &page)?, true)
            }
        }
        // Some maps transfer immediately and go straight to an NPC.
        if self.warp_pending.is_some() && dialogue(s, &f) {
            self.warp_pending = None;
            self.warp_confirm = Some(now);
        }
        if o.warp && self.warp_pending.is_some() {
            if let Some(p) = warp_confirm(s.v, &f) {
                self.warp_pending = None;
                self.warp_confirm = Some(now);
                tap!(p, "ยืนยันใช้ตั๋ววาร์ป 1 ใบ")
            }
            if recent(self.warp_pending, 5.) {
                done!("กดวาร์ปแล้ว (รอป๊อปยืนยัน)", false)
            }
            self.warp_pending = None;
        }
        if self.action_pending.is_some() {
            if o.warp {
                if let Some(p) = instant(s, &f) {
                    self.warp_pending = Some(now);
                    self.action_pending = None;
                    tap!(p, "รับเควสแล้ว: กด 'ย้ายทันที'")
                }
            }
            if (!o.warp || !recent(self.action_pending, 1.5)) && auto_move(s.v, &f).is_some() {
                let p = auto_move(s.v, &f).unwrap();
                self.action_pending = None;
                tap!(p, "รับเควสแล้ว: กดเดินอัตโนมัติ")
            }
            if recent(self.action_pending, 4.) {
                done!("รับเควสแล้ว: รอ popup เดิน/วาร์ป", false)
            }
            self.action_pending = None;
        }
        let is_dialogue = dialogue(s, &f);
        if self.reward.is_some() {
            if is_dialogue && (stop(s, &f).is_some() || npc_option(s, &f).is_some()) {
                self.reward = None
            } else if !recent(self.reward, 0.8) && !is_dialogue && field(s, &f) {
                self.reward = None;
                if let Some((x, y)) = marker(s, &f) {
                    tap!((x, y + 160), "ส่งเควสแล้ว: รางวัลหาย -> แตะ NPC รับเควสใหม่")
                }
            } else if recent(self.reward, 8.) {
                if is_dialogue && !waiting(self.dialog_after) {
                    self.dialog_after = Some(after(0.45));
                    tap!(ADVANCE, "ส่งเควสแล้ว: เดินบทจน popup รางวัลแสดง")
                }
                done!("ส่งเควสแล้ว: รอ popup รางวัลหาย", false)
            } else {
                self.reward = None
            }
        }
        if running(s, &f) {
            self.tracker_tapped = None;
            if o.warp && !recent(self.warp_confirm, 4.) {
                if let Some(p) = warp_button(s.v, &f) {
                    self.warp_pending = Some(now);
                    tap!(p, "กดปุ่มวาร์ประหว่างวิ่ง")
                }
            }
            done!("กำลังวิ่งไปเควส (รอ)", false)
        }
        if s.seen(&f, "template_4", (630, 730, 1420, 1540), 0.85)
            || color_ratio(s.v, &f, (665, 715, 1450, 1625), |p| {
                in_range(p, [45, 140, 140], [80, 255, 255])
            }) >= 0.15
        {
            done!("AUTO กำลังตีมอน (รอ)", false)
        }
        if let Some(msg) = self.special(s, &f)? {
            done!(msg, true)
        }
        if !is_dialogue {
            self.dialog_after = None;
            self.choice = None;
            self.turnin_scan = None;
            self.menu_scan = None;
            self.menu_stop = None
        }
        let opt = if is_dialogue { npc_option(s, &f) } else { None };
        let stop_point = if is_dialogue { stop(s, &f) } else { None };
        if opt.is_some() || stop_point.is_some() {
            if let Some(p) = npc_completed(s, &f) {
                self.turnin_scan = None;
                self.menu_scan = None;
                self.menu_stop = None;
                self.dialog_after = None;
                if o.npc_first {
                    self.npc_after = Some(after(2.));
                    self.last_npc.get_or_insert((960, 640));
                    self.reopen = Some(after(0.7));
                    self.reopen_count = 0
                }
                tap!(p, "เมนู NPC: เจอแสง ! -> ส่งเควสที่ทำเสร็จก่อน")
            }
            if self.turnin_scan.is_none() {
                self.turnin_scan = Some(after(if o.npc_first { 1.4 } else { 0.55 }))
            }
            if waiting(self.turnin_scan) {
                done!("เมนู NPC: สแกนแสง ! ก่อนเลือกเควสใหม่", false)
            }
            // Retain a completed scan during the menu's animation.
        }
        if let Some(p) = opt {
            self.turnin_scan = None;
            self.menu_scan = None;
            self.menu_stop = None;
            self.dialog_after = None;
            if o.npc_first {
                self.npc_after = None;
                self.reopen = None;
                self.last_npc = None;
                self.reopen_count = 0
            }
            done!(self.accept_npc(s, p, o.warp)?, true)
        }
        if is_dialogue {
            if let Some(p) = stop_point {
                if o.npc_first {
                    self.reopen = None;
                    self.last_npc = None;
                    self.reopen_count = 0;
                    self.turnin_scan = None;
                    self.npc_after = Some(after(1.2));
                    tap!(p, "ทดสอบ NPC-first: NPC ไม่มีเควสเหลือ -> หยุดสนทนา")
                }
                self.menu_stop = Some(p);
                if self.menu_scan.is_none() {
                    self.menu_scan = Some(after(1.2))
                }
            }
            if self.menu_scan.is_some() {
                if waiting(self.menu_scan) {
                    done!("เมนู NPC: รอสแกนม้วนเควสส้ม/เขียว", false)
                }
                self.menu_scan = None;
                self.turnin_scan = None;
                self.dialog_after = None;
                if let Some(p) = stop_point.or(self.menu_stop.take()) {
                    tap!(p, "เมนู NPC: ไม่พบเควสส้ม/เขียว -> หยุดสนทนา")
                }
            }
        }
        if o.warp {
            if let Some(p) = instant(s, &f) {
                self.instant_since = None;
                self.warp_pending = Some(now);
                tap!(p, "โหมดวาร์ป: กด 'ย้ายทันที' (รอยืนยัน)")
            }
            if let Some(p) = auto_move(s.v, &f) {
                self.instant_since.get_or_insert(now);
                if recent(self.instant_since, 1.5) {
                    done!("โหมดวาร์ป: รอปุ่ม 'ย้ายทันที' แสดงครบ", false)
                }
                self.instant_since = None;
                tap!(p, "โหมดวาร์ป: ไม่พบปุ่ม 'ย้ายทันที' -> ใช้เคลื่อนที่อัตโนมัติ")
            }
            self.instant_since = None;
        }
        if let Some(p) = auto_move(s.v, &f) {
            tap!(p, "กดปุ่มเขียว (เคลื่อนที่อัตโนมัติ/ดำเนินการ)")
        }
        if let Some(p) = action(s.v, &f) {
            tap!(p, "กดปุ่มดำเนินการ (ป๊อปเควส)")
        }
        if s.seen(&f, "quest/eat_quest", (120, 820, 320, 1600), 0.75) {
            s.tap((1315, 163))?;
            wait(1.0);
            s.tap((628, 1022))?;
            wait(1.2);
            done!("เควสพิเศษ -> ดื่มน้ำศักดิ์สิทธิ์", true)
        }
        if is_dialogue {
            if !waiting(self.dialog_after) {
                if s.seen(&f, "template_9", DIALOG, 0.85) {
                    self.reward = Some(now);
                    self.dialog_after = Some(after(0.45));
                    tap!(ADVANCE, "บทสนทนา: พบ template_9 -> ส่งเควสแล้ว รอรางวัล")
                }
                if let Some((p, correct)) = self.response(s, &f) {
                    self.dialog_after = Some(after(0.45));
                    if correct {
                        self.action_pending = Some(now)
                    }
                    tap!(p, "บทสนทนา: กดคำตอบจาก template")
                }
            }
            if self.dialog_after.is_none() {
                self.dialog_after = Some(after(0.9));
                done!("บทสนทนา: รอ UI เมนู/เควสแสดง", false)
            }
            if waiting(self.dialog_after) {
                done!("บทสนทนา: รอ UI เมนู/เควสแสดง", false)
            }
            if o.npc_first {
                self.npc_after = Some(after(2.));
                if self.reopen.is_some() {
                    self.reopen = Some(after(0.7))
                }
            }
            self.dialog_after = Some(after(0.9));
            tap!(ADVANCE, "เดินบทสนทนา")
        }
        if !o.trigger {
            done!("ว่าง (รอ)", false)
        }
        if o.npc_first {
            if let Some((x, y)) = s.find(
                &f,
                "quest/quest_complete_marker",
                (180, 650, 300, 1500),
                0.75,
            ) {
                let p = (x, y + 160);
                self.last_npc = Some(p);
                self.reopen = None;
                self.reopen_count = 0;
                self.npc_after = Some(after(2.));
                tap!(p, "ทดสอบ NPC-first: เจอ ! -> แตะ NPC เพื่อส่งเควส")
            }
            if self.reopen.is_some() {
                if waiting(self.reopen) {
                    done!("ทดสอบ NPC-first: รอจบบทส่งเควสก่อนเปิด NPC เดิม", false)
                }
                if let Some(p) = self.last_npc.filter(|_| self.reopen_count < 5) {
                    self.reopen_count += 1;
                    self.reopen = Some(after(1.2));
                    self.npc_after = Some(after(2.));
                    tap!(p, "ทดสอบ NPC-first: แตะ NPC เดิม")
                }
                self.reopen = None;
                self.last_npc = None;
                self.reopen_count = 0
            }
            if let Some((x, y)) = marker(s, &f) {
                let p = (x, y + 160);
                self.last_npc = Some(p);
                self.reopen = None;
                self.reopen_count = 0;
                self.npc_after = Some(after(2.));
                tap!(p, "ทดสอบ NPC-first: เจอ ? -> แตะ NPC เพื่อรับเควส")
            }
            self.npc_after.get_or_insert_with(|| after(1.2));
            if waiting(self.npc_after) {
                done!("ทดสอบ NPC-first: รอเควสใหม่จาก NPC", false)
            }
            self.npc_after = None;
        }
        if o.left {
            if menu(s, &f) {
                let ok = close_page(s, |f| menu(s, f))?;
                done!(
                    if ok {
                        "ว่าง -> ปิดเมนูภารกิจที่ค้าง"
                    } else {
                        "ว่าง -> ไม่เห็นรูปประตูออก"
                    },
                    ok
                )
            }
            if !field(s, &f) {
                done!("ว่าง -> ไม่ได้อยู่ในสนาม", true)
            }
            // Repeated taps while the game responds can cancel the route.
            if recent(self.tracker_tapped, 3.0) {
                done!("เควสซ้าย -> รอหน้าข้อมูลภารกิจหรือเริ่มเดิน", false)
            }
            self.tracker_tapped = Some(now);
            tap!((250, 232), "ว่าง -> กดเควสแถวแรกจากแผงซ้าย")
        }
        if !menu(s, &f) && !field(s, &f) {
            done!("ว่าง -> ไม่ได้อยู่ในสนาม", true)
        }
        if waiting(self.menu_after) {
            done!("ว่าง (รอเปิดเมนูเควสรอบถัดไป)", false)
        }
        let msg = self
            .menu_quest(s)
            .unwrap_or_else(|e| format!("จัดการเมนูเควสผิดพลาด ({e})"));
        let retry = [
            "popup กิจกรรมยังค้าง",
            "เปิดเมนูเควสไม่ติด",
            "ไม่ได้อยู่ในสนาม",
            "เมนูภารกิจหลุดระหว่างตรวจ",
            "ซ่อนภารกิจที่สำเร็จแล้วไม่สำเร็จ",
            "จัดการเมนูเควสผิดพลาด",
        ]
        .iter()
        .any(|x| msg.contains(x));
        self.menu_after = Some(after(if retry { 0.4 } else { 12. }));
        done!(msg, true)
    }
}
pub fn run(s: &Screen, o: Options, stop_file: Option<&Path>) -> Result<u64> {
    let mut state = State::default();
    if o.accept_only {
        let frame = s.shot()?;
        s.rejoin_if_needed(&frame, stop_file)?;
        if stopped(stop_file) {
            return Ok(0);
        }
        s.say(state.menu_quest(s)?);
        return Ok(0);
    }
    if !s.app_running() {
        ensure!(
            s.rejoin_until_ready(stop_file)? || stopped(stop_file),
            "เควส -> เปิดเกมไม่สำเร็จ"
        );
    }
    let (mut round, mut off_field, mut failures, mut exhausted) = (0, 0, 0, 0);
    while !stopped(stop_file) && (o.loops <= 0 || round < o.loops) {
        if round > 0 && round % 20 == 0 && !s.app_running() {
            s.say("เกมเด้ง -> เปิดใหม่");
            ensure!(
                s.rejoin_until_ready(stop_file)? || stopped(stop_file),
                "เควส -> รีจอยไม่สำเร็จ"
            );
            state = State::default();
            off_field = 0;
            continue;
        }
        let step = match s.shot() {
            Ok(frame) => {
                if s.rejoin_if_needed(&frame, stop_file)? {
                    if stopped(stop_file) {
                        return Ok(0);
                    }
                    state = State::default();
                    off_field = 0;
                    exhausted = 0;
                    failures = 0;
                    s.say("เควส -> รีจอยแล้ว ทำเควสโหมดเดิมต่อ");
                    continue;
                }
                round += 1;
                state.step(s, o, frame)
            }
            Err(error) => Err(error),
        };
        let (msg, acted) = match step {
            Ok(v) => v,
            Err(e) => {
                failures += 1;
                s.say(format!("แคปจอ/ควบคุมไม่ได้ ({e})"));
                wait((0.5 + 0.3 * failures as f64).min(3.0));
                let _ = s.device.close();
                if s.device.connect().is_ok() {
                    failures = 0
                } else {
                    if failures % 10 == 0 {
                        let _ = s.enter_game_cancellable(240., stop_file);
                    }
                    wait((2. + failures as f64).min(8.));
                }
                continue;
            }
        };
        failures = 0;
        s.say(format!("รอบ {round:>3}: {msg}"));
        if msg.contains(EXHAUSTED) {
            exhausted += 1;
            s.say(format!("ยืนยันเควสหมด {exhausted}/2 รอบ"));
            if exhausted >= 2 {
                s.say("เควสหมดจริงครบทุกโซน -> หยุดบอทจอนี้");
                break;
            }
        }
        if msg.contains("ไม่ได้อยู่ในสนาม") {
            off_field += 1;
            if off_field >= 5 {
                let joined = s.enter_game_cancellable(240., stop_file)?;
                if joined {
                    state = State::default();
                }
                off_field = 0;
                continue;
            }
        } else {
            off_field = 0
        }
        wait(if acted {
            0.55
        } else if msg.contains("สแกน")
            || msg.contains("รอ UI")
            || msg.contains("รอเควสใหม่")
            || msg.contains("รอจบบท")
        {
            0.25
        } else {
            o.delay
        });
    }
    Ok(0)
}
