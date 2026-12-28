//! Native activity rewards. A badge selects a page; a separate reward control authorizes a tap.
use crate::{frame::Frame, game::*, vision::*};
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;

const NAV: Region = (249, 1017, 9, 198);
const TEXT_WIDTH: usize = 180;
const TEXT_HEIGHT: usize = 72;

#[derive(Clone)]
struct Badge {
    y: i32,
    text: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Standard,
    Online,
    Login,
    Tree,
    Level,
    Wheel,
    Sweet,
}

fn activity(v: &Templates, f: &Frame) -> bool {
    landscape(f)
        && v.find(f, "daily/activity_header", (12, 103, 115, 355), 0.92, true)
            .is_some()
}

fn badge_text(f: &Frame, y: i32) -> Vec<u8> {
    pixels(f, (y, y + TEXT_HEIGHT as i32, 15, 15 + TEXT_WIDTH as i32))
        .map(|p| u8::from(p[0] > 135 && p[1] > 150 && p[2] > 150))
        .collect()
}

fn same_tab(a: &[u8], b: &[u8]) -> bool {
    if a.len() != TEXT_WIDTH * TEXT_HEIGHT || a.len() != b.len() {
        return false;
    }
    let size: usize = a.iter().chain(b).map(|&p| usize::from(p)).sum();
    size > 180
        && (-2i32..=2).any(|shift| {
            let overlap: usize = a
                .chunks_exact(TEXT_WIDTH)
                .enumerate()
                .filter_map(|(y, row)| {
                    let other = y.checked_add_signed(shift as isize)?;
                    let dest = b.get(other * TEXT_WIDTH..(other + 1) * TEXT_WIDTH)?;
                    Some(
                        row.iter()
                            .zip(dest)
                            .map(|(&a, &b)| usize::from(a & b))
                            .sum::<usize>(),
                    )
                })
                .sum();
            overlap * 200 >= size * 78
        })
}

fn badges(v: &Templates, f: &Frame) -> Vec<Badge> {
    let mut badges: Vec<_> =
        color_blobs(v, f, (232, 1024, 198, 227), 0, true, |p| red(p, 195, 175))
            .into_iter()
            .filter(|b| {
                (11..=18).contains(&b.w)
                    && (11..=18).contains(&b.h)
                    && (95.0..=235.0).contains(&b.area)
            })
            .map(|b| b.center())
            .filter(|&(x, y)| (208..=217).contains(&x) && (242..=994).contains(&y))
            .map(|(_, y)| Badge {
                y,
                text: badge_text(f, y),
            })
            .filter(|b| b.text.iter().filter(|&&p| p != 0).count() >= 90)
            .collect();
    badges.sort_by_key(|b| b.y);
    badges
}

fn active_badge(v: &Templates, f: &Frame, badge: &Badge) -> bool {
    badges(v, f).iter().any(|b| same_tab(&b.text, &badge.text))
}

fn selected(v: &Templates, f: &Frame, badge: &Badge) -> bool {
    let orange = |p: &[u8]| (10..=30).contains(&p[0]) && p[1] > 170 && p[2] > 170;
    [(badge.y + 16, badge.y + 63, 5, 13)]
        .into_iter()
        .any(|r| color_ratio(v, f, r, orange) > 0.75)
        && same_tab(&badge.text, &badge_text(f, badge.y))
}

fn page(v: &Templates, f: &Frame) -> Page {
    [
        ("sweet_title", (123, 222, 450, 1100), Page::Sweet),
        ("wheel_title", (123, 238, 1320, 1790), Page::Wheel),
        ("online_title", (124, 197, 460, 975), Page::Online),
        ("xmas_title", (270, 375, 885, 1395), Page::Login),
        ("tree_title", (119, 222, 300, 759), Page::Tree),
        ("level_title", (125, 197, 760, 1030), Page::Level),
    ]
    .into_iter()
    .find_map(|(name, region, page)| {
        v.find(f, &format!("daily/{name}"), region, 0.88, true)
            .map(|_| page)
    })
    .unwrap_or_else(|| if wheel_visible(v, f) { Page::Wheel } else { Page::Standard })
}

fn button_color(v: &Templates, f: &Frame, (x, y): Point, purple: bool) -> bool {
    color_ratio(v, f, (y - 15, y + 15, x - 45, x + 45), |p| {
        if purple {
            (108..=143).contains(&p[0]) && p[1] >= 58 && p[2] >= 140
        } else {
            (32..=96).contains(&p[0]) && p[1] >= 74 && p[2] >= 112
        }
    }) >= 0.48
}

fn claim_all(v: &Templates, f: &Frame) -> Option<Point> {
    v.find(f, "daily/claim_all", (997, 1080, 1610, 1920), 0.89, true)
        // The white label covers most of the small button center. Check
        // the green fill on both sides; a disabled grey button must fail.
        .filter(|&(x, y)| {
            [-99, 99].iter().all(|dx| button_color(v, f, (x + dx, y), false))
        })
}

fn single_claims(v: &Templates, f: &Frame, page: Page) -> Vec<Point> {
    if page == Page::Wheel {
        return glowing_tickets(v, f);
    }
    if page == Page::Tree {
        // Only the illuminated mission-reward tile, separate from tree decorations.
        return v
            .find(f, "daily/claim_tree", (422, 948, 724, 858), 0.87, false)
            .or_else(|| v.find(f, "daily/tree_ready", (422, 948, 724, 858), 0.95, false))
            .into_iter()
            .collect();
    }
    let (name, region, purple) = match page {
        Page::Online => ("daily/claim_purple", (508, 991, 405, 1760), true),
        Page::Login => ("daily/claim_xmas", (923, 1067, 300, 1890), false),
        _ => ("daily/claim_green", (226, 1076, 1624, 1908), false),
    };
    let Some(template) = v.get(name) else {
        return vec![];
    };
    let mut points: Vec<Point> = Vec::new();
    for (_, p) in v.hits_with_mode(f, template, region, 0.88, true) {
        if points
            .iter()
            .all(|q| (q.0 - p.0).abs() > 45 || (q.1 - p.1).abs() > 32)
            && button_color(v, f, p, purple)
        {
            points.push(p);
        }
    }
    points.sort_by_key(|&(x, y)| (y / 24, x));
    points
}

fn loading(v: &Templates, f: &Frame) -> bool {
    v.find(f, "daily/loading", (490, 637, 1015, 1160), 0.90, true)
        .is_some()
}

fn nav_unchanged(v: &Templates, a: &Frame, b: &Frame) -> bool {
    v.best(b, &crop(a, NAV), NAV, true)
        .is_some_and(|(score, _)| score >= 0.982)
}

fn menu_activity(v: &Templates, f: &Frame) -> Option<Point> {
    let region = (696, 808, 1555, 1676);
    let t = v.get("daily/menu_activity")?;
    if let Some(p) = v.find(f, "daily/menu_activity", region, 0.88, true) {
        return Some(p);
    }
    // The translucent menu changes colour with the map. Check the horn
    // and caption independently, and require their centers to line up.
    let (icon, (ix, iy)) = v.best(f, &crop(t, (3, 44, 17, 61)), region, false)?;
    let (label, (tx, ty)) = v.best(f, &crop(t, (54, 76, 4, 74)), region, true)?;
    (icon >= 0.78 && label >= 0.86 && (ix - tx).abs() <= 5 && (ty - iy - 42).abs() <= 5)
        .then_some((tx, iy + 20))
}

pub fn open(s: &Screen, stop: Option<&Path>) -> Result<Frame> {
    for _ in 0..10 {
        ensure!(!stopped(stop), "หยุดกิจกรรมรายวันแล้ว");
        let f = s.ensure_landscape()?;
        if activity(s.v, &f) {
            return Ok(f);
        }
        if login_stage(s.v, &f).is_some() {
            ensure!(s.enter_game_cancellable(240., stop)?, "กลับเข้าเกมไม่สำเร็จ");
            continue;
        }
        if let Some(p) = event_popup_close(s.v, &f) {
            s.tap(p)?;
        } else if let Some(p) = menu_activity(s.v, &f) {
            s.say("กิจกรรมรายวัน -> เปิดหน้ากิจกรรม");
            s.tap(p)?;
            if let Some(next) = s.poll(3.5, 0.25, |next| {
                (stopped(stop) || activity(s.v, next)).then(|| next.clone())
            })? {
                ensure!(!stopped(stop), "หยุดกิจกรรมรายวันแล้ว");
                return Ok(next);
            }
        } else if let Some(p) = s.v.find(&f, "battle/menu", (0, 89, 1830, 1918), 0.90, true) {
            s.tap(p)?;
        }
        wait(0.65);
    }
    bail!("กิจกรรมรายวัน -> เปิดหน้ากิจกรรมไม่สำเร็จ");
}

fn ready(s: &Screen, stop: Option<&Path>) -> Result<Frame> {
    s.poll(6.0, 0.25, |f| {
        (!stopped(stop) && activity(s.v, f) && !loading(s.v, f)).then(|| f.clone())
    })?
    .context("กิจกรรมรายวัน -> หน้ากิจกรรมยังไม่พร้อม")
}

fn changed(v: &Templates, before: &Frame, after: &Frame, (x, y): Point) -> bool {
    let region = (y - 28, y + 28, x - 67, x + 67);
    v.best(after, &crop(before, region), region, false)
        .is_none_or(|(score, _)| score < 0.91)
}

const SPIN: Region = (950, 1049, 1320, 1760);
const STOCK: Region = (980, 1018, 1160, 1275);
const SKIP: Region = (932, 1070, 1770, 1912);

fn wheel_tab(v: &Templates, f: &Frame) -> Option<Point> {
    v.find(f, "daily/wheel_nav", (232, 1017, 0, 220), 0.9, false)
}

fn spin_button(v: &Templates, f: &Frame) -> Option<Point> {
    // The native HD lettering has a different shadow from the smaller UI.
    ["daily/wheel_spin", "daily/wheel_spin_hd"].iter()
        .find_map(|key| v.find(f, key, SPIN, 0.90, true))
}

fn wheel_visible(v: &Templates, f: &Frame) -> bool {
    // Fireworks and announcements can cover the title during a spin.
    // Check the two controls unique to this event in their own regions.
    activity(v, f)
        && v.find(
            f,
            "daily/wheel_currency",
            (932, 1050, 993, 1150),
            0.86,
            false,
        )
        .is_some()
        && spin_button(v, f).is_some()
}
fn checked(v: &Templates, f: &Frame) -> bool {
    v.find(f, "daily/wheel_checked", SKIP, 0.90, false)
        .is_some()
}
fn glowing_tickets(v: &Templates, f: &Frame) -> Vec<Point> {
    let mut hits = Vec::new();
    // Ready rewards have a moving yellow rim. The ticket itself is also
    // present on incomplete missions, so require both cues in the same tile.
    let Some(icon) = v.get("daily/wheel_icon") else {
        return hits;
    };
    let mut tiles = v.hits(f, icon, (311, 943, 1730, 1829), 0.86);
    tiles.sort_by_key(|&(_, (_, y))| y);
    for (_, (_, y)) in tiles {
        if hits.iter().any(|&(_, cy): &Point| (cy - y).abs() < 55) {
            continue;
        }
        let r = (y - 49, y + 49, 1729, 1831);
        let lit = pixels(f, r)
            .filter(|p| p[2] > 237 && p[1] > 220 && p[0] < 205)
            .count();
        if lit >= 200 {
            hits.push((1780, y));
        }
    }
    hits
}
#[derive(Debug, PartialEq, Eq)]
enum Stock {
    Empty,
    Tickets(Vec<bool>),
}
fn stock(v: &Templates, f: &Frame) -> Option<Stock> {
    if !wheel_visible(v, f) {
        return None;
    }
    if v.find(f, "daily/wheel_zero", STOCK, 0.94, false).is_some() {
        return Some(Stock::Empty);
    }
    // Zero is red. Require a white multiplier and a separate white digit
    // group on the ticket strip. A missing or dimmed label never authorizes a spin.
    let mask: Vec<bool> = pixels(f, (984, 1017, 1165, 1265))
        .map(|p| p.iter().all(|&c| c >= 183))
        .collect();
    let mut cols = [0u8; 100];
    for row in mask.chunks_exact(100) {
        for (col, &lit) in cols.iter_mut().zip(row) {
            *col += u8::from(lit);
        }
    }
    let x = cols.iter().position(|&n| n >= 2)?;
    let x_end = x + cols[x..].iter().position(|&n| n < 2)?;
    let digits_from = (x_end + 4).max(38);
    let digit = cols.get(digits_from..)?.iter().position(|&n| n >= 3)? + digits_from;
    let last = cols.iter().rposition(|&n| n >= 3)?;
    if !(1..=42).contains(&x)
        || !(11..=19).contains(&(x_end - x))
        || !(74..=82).contains(&last)
        || cols[digit..=last]
            .iter()
            .map(|&n| n as usize)
            .sum::<usize>()
            < 70
    {
        return None;
    }
    Some(Stock::Tickets(mask))
}

fn wheel(s: &Screen, mut f: Frame, stop: Option<&Path>) -> Result<(Frame, u64)> {
    let mut claims = 0;
    let mut spins = 0;
    loop {
        if stopped(stop) {
            return Ok((f, claims + spins));
        }
        ensure!(wheel_visible(s.v, &f), "หมุนลุ้นโชค -> มองไม่เห็นหน้าวงล้อ");
        let first = glowing_tickets(s.v, &f).first().copied();
        if claims >= 32 && first.is_some() {
            s.say("หมุนลุ้นโชค -> รับครบขีดจำกัด 32 รายการ ข้ามวงล้อ");
            return Ok((f, claims + spins));
        }
        // The next ready mission takes the same spot. A glowing first row
        // authorizes a claim even if the ticket counter has not refreshed.
        if let Some(p) = first {
            let before = stock(s.v, &f);
            let mut confirmed = false;
            for attempt in 1..=3 {
                if stopped(stop) {
                    return Ok((f, claims + spins));
                }
                if attempt == 1 {
                    s.tap(p)?;
                } else {
                    s.say(format!(
                        "หมุนลุ้นโชค -> แถวแรกยังเรืองแสง ยอดยังไม่เปลี่ยน ลองรับครั้งที่ {attempt}"
                    ));
                    s.hold(p, 0.10)?;
                }
                // Wait for the list to reorder before checking the new top row.
                wait(1.35);
                f = s
                    .poll(5., 0.25, |next| {
                        (stopped(stop) || wheel_visible(s.v, next)).then(|| next.clone())
                    })?
                    .context("หมุนลุ้นโชค -> หน้าวงล้อยังไม่พร้อมหลังรับ")?;
                if stopped(stop) {
                    return Ok((f, claims + spins));
                }
                let after = stock(s.v, &f);
                if matches!((&before, &after), (Some(a), Some(b)) if a != b) {
                    confirmed = true;
                    break;
                }
                // Recheck before retrying, since a late reward may clear the glow.
                wait(0.55);
                f = s.ensure_landscape()?;
                ensure!(wheel_visible(s.v, &f), "หมุนลุ้นโชค -> หน้าวงล้อไม่พร้อม");
                if glowing_tickets(s.v, &f).is_empty()
                    || matches!((&before, stock(s.v, &f)), (Some(a), Some(b)) if *a != b)
                {
                    confirmed = true;
                    break;
                }
            }
            if !confirmed {
                s.say("หมุนลุ้นโชค -> แถวแรกยังเรืองแสงหลังแตะ 3 ครั้ง ข้ามวงล้อไปทำกิจกรรมอื่น");
                return Ok((f, claims + spins));
            }
            claims += 1;
            s.say(format!("หมุนลุ้นโชค -> รับตั๋วภารกิจครั้งที่ {claims}"));
            continue;
        }
        // A single dark frame can occur during the glow animation.
        wait(0.4);
        f = s.ensure_landscape()?;
        if stopped(stop) {
            return Ok((f, claims + spins));
        }
        if !glowing_tickets(s.v, &f).is_empty() {
            continue;
        }
        // The ticket count can darken during the claim animation.
        let Some((fresh, before)) = s.poll(3., 0.18, |next| {
            if stopped(stop) {
                return None;
            }
            stock(s.v, next).map(|n| (next.clone(), n))
        })? else {
            s.say("หมุนลุ้นโชค -> อ่านตั๋วไม่ชัด ข้ามวงล้อไปทำกิจกรรมอื่น");
            return Ok((s.ensure_landscape()?, claims + spins));
        };
        f = fresh;
        if stopped(stop) {
            return Ok((f, claims + spins));
        }
        if !glowing_tickets(s.v, &f).is_empty() {
            continue;
        }
        if before == Stock::Empty {
            s.say(format!(
                "หมุนลุ้นโชค -> ตั๋วหมด รับ {claims} รายการ หมุน {spins} ครั้ง"
            ));
            return Ok((f, claims + spins));
        }
        if !checked(s.v, &f) {
            // A missed tap leaves Skip unchecked. Never toggle again on an
            // unknown state or let this optional control abort other tabs.
            for _ in 0..2 {
                if stopped(stop) || checked(s.v, &f) || stock(s.v, &f).as_ref() != Some(&before) {
                    break;
                }
                let Some(p) = s.v.find(&f, "daily/wheel_unchecked", SKIP, 0.92, false) else {
                    break;
                };
                s.tap(p)?;
                if let Some(next) = s.poll(2.5, 0.2, |next| {
                    (stopped(stop) || checked(s.v, next)).then(|| next.clone())
                })? {
                    f = next;
                    break;
                }
                f = s.ensure_landscape()?;
            }
            if !checked(s.v, &f) {
                s.say("หมุนลุ้นโชค -> ยังยืนยัน Skip ไม่ได้ ข้ามวงล้อไปทำกิจกรรมอื่น");
                return Ok((f, claims + spins));
            }
            s.say("หมุนลุ้นโชค -> ยืนยัน Skip แล้ว");
            continue;
        }
        wait(0.28);
        f = s.ensure_landscape()?;
        if stopped(stop) {
            return Ok((f, claims + spins));
        }
        if stock(s.v, &f).as_ref() != Some(&before) || !checked(s.v, &f) {
            s.say("หมุนลุ้นโชค -> ยอดตั๋วหรือ Skip ยังไม่นิ่ง ข้ามวงล้อ");
            return Ok((f, claims + spins));
        }
        if !glowing_tickets(s.v, &f).is_empty() {
            continue;
        }
        let button =
            spin_button(s.v, &f)
                .filter(|&p| button_color(s.v, &f, p, false))
                .context("หมุนลุ้นโชค -> ปุ่มหมุนยังไม่พร้อม")?;
        if stopped(stop) {
            return Ok((f, claims + spins));
        }
        s.tap(button)?;
        wait(1.45);
        f = s
            .poll(7., 0.3, |next| {
                (stopped(stop) || stock(s.v, next).is_some_and(|n| n != before))
                    .then(|| next.clone())
            })?
            .context("หมุนลุ้นโชค -> ยอดตั๋วไม่เปลี่ยนหลังหมุน จึงไม่กดซ้ำ")?;
        if stopped(stop) {
            return Ok((f, claims + spins));
        }
        spins += 1;
        s.say(format!("หมุนลุ้นโชค -> หมุนสำเร็จ {spins} ครั้ง"));
    }
}

fn sweet_left(v: &Templates, f: &Frame) -> Option<u8> {
    if !activity(v, f)
        || page(v, f) != Page::Sweet
        || v.find(f, "daily/sweet_prizes", (126, 213, 1400, 1760), 0.93, true)
            .is_none()
        || v.find(f, "daily/sweet_daily", (966, 1025, 1410, 1750), 0.94, true)
            .is_none()
    {
        return None;
    }
    // Only the three free daily counters authorize a tap. Unknown and
    // exhausted counters are never interpreted as permission to play.
    ["zero", "one", "two", "three"]
        .iter()
        .enumerate()
        .find_map(|(i, key)| {
            v.find(
                f,
                &format!("daily/sweet_{key}"),
                (915, 975, 1455, 1710),
                0.991,
                false,
            )
            .map(|_| i as u8)
        })
}

fn sweet_tile(v: &Templates, f: &Frame) -> Option<Point> {
    for row in 0..5 {
        for col in 0..6 {
            let x = 369 + col * 156;
            let y = 391 + row * 131;
            if let Some(p) = v.find(
                f,
                "daily/sweet_star",
                (y - 60, y + 60, x - 68, x + 68),
                0.93,
                false,
            ) {
                return Some(p);
            }
        }
    }
    None
}

pub fn sweet(s: &Screen, mut f: Frame, stop: Option<&Path>) -> Result<(Frame, u64)> {
    let mut count = 0;
    while count < 3 && !stopped(stop) {
        let Some(left) = sweet_left(s.v, &f) else {
            s.say("ป้ายหรรษาของหวาน -> ไม่พบสิทธิ์ฟรีที่ยืนยันได้ ข้าม");
            break;
        };
        if left == 0 {
            s.say("ป้ายหรรษาของหวาน -> สิทธิ์วันนี้หมดแล้ว");
            break;
        }
        let Some(p) = sweet_tile(s.v, &f) else { break };
        wait(0.35);
        let fresh = s.ensure_landscape()?;
        if stopped(stop)
            || sweet_left(s.v, &fresh) != Some(left)
            || sweet_tile(s.v, &fresh) != Some(p)
        {
            return Ok((fresh, count));
        }
        s.tap(p)?;
        wait(1.1);
        let next = s.poll(5., 0.3, |next| {
            if stopped(stop) {
                return Some(next.clone());
            }
            if !activity(s.v, next) || page(s.v, next) != Page::Sweet {
                return None;
            }
            let gone =
                s.v.find(
                    next,
                    "daily/sweet_star",
                    (p.1 - 60, p.1 + 60, p.0 - 68, p.0 + 68),
                    0.90,
                    false,
                )
                .is_none();
            let decreased = sweet_left(s.v, next) == Some(left - 1);
            (gone && decreased).then(|| next.clone())
        })?;
        if stopped(stop) {
            return Ok((f, count));
        }
        let Some(next) = next else {
            s.say("ป้ายหรรษาของหวาน -> ยืนยันผลไม่ได้ ข้ามโดยไม่กดซ้ำ");
            return Ok((s.ensure_landscape()?, count));
        };
        count += 1;
        s.say(format!(
            "ป้ายหรรษาของหวาน -> เปิดป้ายที่ {p:?} แล้ว เหลือ {} สิทธิ์",
            left - 1
        ));
        f = next;
        if left == 1 {
            break;
        }
    }
    Ok((f, count))
}

fn collect(s: &Screen, mut f: Frame, badge: &Badge, stop: Option<&Path>) -> Result<(Frame, u64)> {
    let kind = page(s.v, &f);
    if kind == Page::Sweet {
        return sweet(s, f, stop);
    }
    if kind == Page::Wheel {
        return wheel(s, f, stop);
    }
    let mut presses = 0;
    let mut used_all = false;
    let mut content_scrolls = 0;
    let mut unavailable = Vec::<Point>::new();
    for _ in 0..32 {
        if stopped(stop)
            || !selected(s.v, &f, badge)
            || page(s.v, &f) != kind
            || !active_badge(s.v, &f, badge)
        {
            return Ok((f, presses));
        }
        let bulk = (!used_all).then(|| claim_all(s.v, &f)).flatten();
        let point = bulk.or_else(|| {
            single_claims(s.v, &f, kind).into_iter().find(|p| {
                unavailable
                    .iter()
                    .all(|q| (q.0 - p.0).abs() > 30 || (q.1 - p.1).abs() > 28)
            })
        });
        if let Some(point) = point {
            used_all |= bulk.is_some();
            s.tap(point)?;
            wait(0.85);
            let mut next = ready(s, stop)?;
            for _ in 0..6 {
                if stopped(stop)
                    || !selected(s.v, &next, badge)
                    || !active_badge(s.v, &next, badge)
                    || (bulk.is_none() && changed(s.v, &f, &next, point))
                {
                    break;
                }
                wait(0.35);
                next = ready(s, stop)?;
            }
            if !selected(s.v, &next, badge) {
                return Ok((next, presses));
            }
            if !active_badge(s.v, &next, badge)
                || changed(s.v, &f, &next, point)
                || s.v
                    .find(
                        &next,
                        "daily/claimed_toast",
                        (205, 303, 565, 1360),
                        0.9,
                        true,
                    )
                    .is_some()
            {
                presses += 1;
                s.say(if bulk.is_some() {
                    "กิจกรรมรายวัน -> รับทั้งหมด"
                } else {
                    "กิจกรรมรายวัน -> รับรางวัลทีละรายการ"
                });
            } else {
                unavailable.push(point);
            }
            f = next;
        } else if content_scrolls < 6 && matches!(kind, Page::Level | Page::Login) {
            let (from, to, region) = if kind == Page::Login {
                ((1720, 808), (654, 808), (710, 920, 350, 1880))
            } else {
                ((1390, 925), (1390, 397), (288, 988, 270, 918))
            };
            s.swipe(from, to, 0.45)?;
            wait(0.6);
            let next = ready(s, stop)?;
            let same =
                s.v.best(&next, &crop(&f, region), region, true)
                    .is_some_and(|(score, _)| score >= 0.98);
            f = next;
            if same {
                break;
            }
            content_scrolls += 1;
            unavailable.clear();
        } else {
            break;
        }
    }
    Ok((f, presses))
}

pub fn run(root: &Path, s: &Screen, stop: Option<&Path>, wheel_only: bool) -> Result<u64> {
    let mut f = open(s, stop)?;
    if wheel_only {
        if !wheel_visible(s.v, &f) {
            let p = wheel_tab(s.v, &f).context("เปิดหน้าหมุนลุ้นโชคก่อนเริ่มทดสอบ")?;
            if stopped(stop) {
                return Ok(0);
            }
            s.tap(p)?;
            wait(1.15);
            f = ready(s, stop)?;
        }
        return wheel(s, f, stop).map(|(_, count)| count);
    }
    let mut wheel_seen = false;
    let (mut total, mut unresolved) = (0, 0);
    let mut reached_end = false;
    for pass in 0..2 {
        s.say("กิจกรรมรายวัน -> เลื่อนรายการซ้ายขึ้นบนสุด");
        for _ in 0..14 {
            if stopped(stop) {
                return Ok(0);
            }
            s.swipe((105, 335), (105, 961), 0.48)?;
            wait(0.6);
            let next = ready(s, stop)?;
            let at_top = nav_unchanged(s.v, &f, &next);
            f = next;
            if at_top {
                break;
            }
        }
        let mut handled: Vec<Badge> = Vec::new();
        unresolved = 0;
        reached_end = false;
        for _ in 0..48 {
            if stopped(stop) {
                return Ok(total);
            }
            // The game can clear the red dot while tickets are still held.
            if !wheel_seen {
                if let Some(p) = wheel_tab(s.v, &f) {
                    s.tap(p)?;
                    wait(1.15);
                    f = ready(s, stop)?;
                }
                if wheel_visible(s.v, &f) {
                    let (next, count) = wheel(s, f, stop)?;
                    wheel_seen = true;
                    total += count;
                    f = next;
                    continue;
                }
            }
            if let Some(badge) = badges(s.v, &f)
                .into_iter()
                .find(|b| handled.iter().all(|old| !same_tab(&old.text, &b.text)))
            {
                for _ in 0..2 {
                    if stopped(stop) || !active_badge(s.v, &f, &badge) {
                        break;
                    }
                    s.tap((99, badge.y + 29))?;
                    wait(1.15);
                    f = ready(s, stop)?;
                    if selected(s.v, &f, &badge) {
                        break;
                    }
                }
                if selected(s.v, &f, &badge) {
                    s.say(format!("กิจกรรมรายวัน -> ตรวจ {:?} แถว y={}", page(s.v, &f), badge.y));
                    if page(s.v, &f) == Page::Wheel {
                        wheel_seen = true;
                    }
                    let (next, count) = collect(s, f, &badge, stop)?;
                    f = next;
                    total += count;
                }
                if active_badge(s.v, &f, &badge) {
                    unresolved += 1;
                    if pass == 1 {
                        let dir = root.join("shots");
                        std::fs::create_dir_all(&dir)?;
                        f.save_png(&dir.join(format!(
                            "daily_review_{}_{}.png",
                            s.device.info.index, unresolved
                        )))?;
                    }
                    s.say("กิจกรรมรายวัน -> หัวข้อนี้ยังมีจุดแดง แต่ไม่พบรางวัลที่ยืนยันว่ารับได้");
                }
                handled.push(badge);
            } else {
                s.swipe((105, 951), (105, 421), 0.52)?;
                wait(0.65);
                let next = ready(s, stop)?;
                reached_end = nav_unchanged(s.v, &f, &next);
                f = next;
                if reached_end {
                    break;
                }
            }
        }
        if handled.is_empty() && reached_end {
            break;
        }
    }
    if !reached_end {
        let dir = root.join("shots");
        std::fs::create_dir_all(&dir)?;
        f.save_png(&dir.join(format!("daily_review_{}.png", s.device.info.index)))?;
    }
    if let Some(p) = s.v.find(&f, "daily/exit", (5, 109, 1779, 1910), 0.91, true) {
        if !stopped(stop) {
            s.tap(p)?;
        }
    }
    s.say(format!(
        "กิจกรรมรายวัน -> ตรวจพบการรับรางวัล {total} ครั้ง เหลือ {unresolved} หัวข้อให้ตรวจ{}",
        if reached_end {
            ""
        } else {
            " (ถึงขีดจำกัดการสแกน)"
        }
    ));
    ensure!(stopped(stop) || (reached_end && unresolved == 0),
        "กิจกรรมรายวัน -> ยังตรวจไม่ครบหรือมีจุดแดงค้าง {unresolved} หัวข้อ ตรวจภาพใน shots");
    Ok(total)
}

pub fn inspect(v: &Templates, f: &Frame) -> serde_json::Value {
    let kind = page(v, f);
    let badges = badges(v, f);
    serde_json::json!({
        "wheel_tab":wheel_tab(v,f),
        "wheel":if kind==Page::Wheel {Some(serde_json::json!({"tickets":stock(v,f).map(|n|n!=Stock::Empty),"skip":checked(v,f),"button":spin_button(v, f).is_some_and(|p|button_color(v,f,p,false))}))}else{None},
        "sweet":if kind == Page::Sweet {Some(serde_json::json!({"left":sweet_left(v,f),"tile":sweet_tile(v,f)}))}else{None},
        "menu_activity":menu_activity(v,f),
        "activity": activity(v, f),
        "page": format!("{kind:?}"),
        "badges": badges.iter().map(|b| (b.y, selected(v, f, b))).collect::<Vec<_>>(),
        "claim_all": claim_all(v, f),
        "individual": single_claims(v, f, kind),
        "loading": loading(v, f),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_activity_rewards() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let load = |key: &str| -> Result<Frame> {
            let path = root.join(format!("tests/fixtures/daily_540/{key}.png"));
            let raw = v.decode_image(&path)?;
            assert_eq!((raw.width, raw.height), crate::viewport::HALF);
            Ok(Frame {
                width: 1920,
                height: 1080,
                bgr: crate::viewport::expand(&v, &raw.bgr, 3),
            })
        };
        let mut wheel = load("wheel_ticket")?;
        assert_eq!(page(&v, &wheel), Page::Wheel);
        let ticket = stock(&v, &wheel);
        assert!(matches!(ticket, Some(Stock::Tickets(_))));
        assert!(!checked(&v, &wheel));
        let skip = v.find(&wheel, "daily/wheel_unchecked", SKIP, 0.92, false).unwrap();
        let (x, y) = crate::viewport::input(crate::viewport::HALF, skip)?;
        assert!((x - 915).abs() <= 5 && (y - 489).abs() <= 5);
        let enabled = load("wheel_skip")?;
        assert!(checked(&v, &enabled));
        assert_eq!(stock(&v, &enabled), ticket);
        assert_eq!(stock(&v, &load("wheel_empty")?), Some(Stock::Empty));
        let other = load("wheel_nav")?;
        assert!(wheel_tab(&v, &other).is_some());
        assert!(!wheel_visible(&v, &other));
        assert_eq!(stock(&v, &other), None);
        // Removing the balance, ticket icon or button must not authorize a spin.
        let original = wheel.clone();
        for (top, bottom, left, right) in [STOCK, SPIN, (932, 1050, 993, 1150)] {
            wheel.bgr.copy_from_slice(&original.bgr);
            for y in top..bottom {
                let offset = (y * 1920 + left) as usize * 3;
                wheel.bgr[offset..offset + (right - left) as usize * 3].fill(0);
            }
            assert!(stock(&v, &wheel).is_none());
        }

        for (file, expected, all, singles) in [
            ("online", Page::Online, true, 8),
            ("standard", Page::Standard, true, 0),
            ("green", Page::Standard, true, 3),
            ("missions", Page::Standard, true, 5),
            ("login", Page::Login, false, 1),
            ("tree", Page::Tree, false, 1),
            ("wheel", Page::Wheel, false, 3),
            ("level", Page::Level, false, 0),
        ] {
            let f = load(file)?;
            assert!(activity(&v, &f), "{file}");
            assert_eq!(page(&v, &f), expected, "{file}");
            assert_eq!(claim_all(&v, &f).is_some(), all, "{file}");
            assert_eq!(single_claims(&v, &f, expected).len(), singles, "{file}");
            if expected == Page::Wheel {
                assert!(wheel_visible(&v, &f));
                assert_eq!(stock(&v, &f), Some(Stock::Empty));
                assert!(!checked(&v, &f));
            }
        }
        for (file, left) in [("sweet", 3), ("left2", 2), ("left1", 1), ("left0", 0)] {
            let f = load(file)?;
            assert_eq!(sweet_left(&v, &f), Some(left), "{file}");
        }
        Ok(())
    }
}
