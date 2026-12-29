use crate::{frame::Frame, game::*, vision::*};
use anyhow::{bail, ensure, Context, Result};

use std::time::{Duration, Instant};

const LIST: Region = (255, 859, 525, 1395);
const HEADER: Region = (205, 250, 700, 1260);

// Zone coordinates are always absolute. Only convert the pixels needed by each check.
enum ZoneShot<'a> {
    Full(&'a Frame),
    Renderer(&'a [u8]),
}

impl ZoneShot<'_> {
    fn area(&self, r: Region) -> Frame {
        match self {
            Self::Full(f) => crop(f, r),
            Self::Renderer(raw) => Frame::renderer_region(1920, 1080, raw, r)
                .expect("zone region must fit the validated landscape frame"),
        }
    }

    fn find(
        &self,
        v: &Templates,
        name: &str,
        r: Region,
        threshold: f32,
        gray: bool,
    ) -> Option<Point> {
        match self {
            Self::Full(f) => v.find(f, name, r, threshold, gray),
            Self::Renderer(_) => v
                .find(&self.area(r), name, WHOLE, threshold, gray)
                .map(|(x, y)| (x + r.2, y + r.0)),
        }
    }

    fn connection(&self, v: &Templates) -> bool {
        self.find(
            v,
            "channel/connection_info_title",
            (40, 150, 600, 1320),
            0.88,
            true,
        )
        .is_some()
    }

    fn list(&self, v: &Templates) -> bool {
        self.find(
            v,
            "channel/zone_list_title",
            (120, 205, 760, 1100),
            0.90,
            true,
        )
        .is_some()
            || self
                .find(v, "channel/zone_header", HEADER, 0.92, true)
                .is_some()
    }

    fn ready(&self, v: &Templates) -> bool {
        self.list(v) && header_number(v, &self.area(HEADER)).is_some()
    }

    fn close_button(&self, v: &Templates) -> Option<Point> {
        if !self.list(v) {
            return None;
        }
        self.find(v, "channel/zone_close", (120, 205, 1350, 1440), 0.88, false)
            .or_else(|| {
                // Announcements can obscure the upper half of X.
                let strip = self.area((181, 192, 1375, 1423));
                (ratio(&v.hsv(&strip), |p| red(p, 95, 85)) > 0.45).then_some((1398, 184))
            })
    }
}

// The AUTO button and menu can remain visible through navigation panels.
fn navigation_open(shot: ZoneShot<'_>, v: &Templates) -> bool {
    shot.list(v) || shot.connection(v)
        || shot.find(v, "channel/channel_list_title", (140, 250, 430, 1490), 0.88, true).is_some()
}

pub(crate) fn overlay(v: &Templates, f: &Frame) -> bool {
    navigation_open(ZoneShot::Full(f), v)
}

pub(crate) fn overlay_raw(v: &Templates, raw: &[u8]) -> bool {
    navigation_open(ZoneShot::Renderer(raw), v)
}

fn poll_zone<T>(
    s: &Screen,
    seconds: f64,
    interval: f64,
    mut check: impl FnMut(&ZoneShot) -> Option<T>,
) -> Result<Option<T>> {
    let deadline = Instant::now() + Duration::from_secs_f64(seconds);
    loop {
        let result = s.device.capture_with(s.v, |w, h, raw| {
            ensure!((w, h) == (1920, 1080), "ต้องใช้จอแนวนอน 1920×1080 หรือ 960×540");
            Ok(check(&ZoneShot::Renderer(raw)))
        });
        if let Ok(Some(value)) = result {
            return Ok(Some(value));
        }
        if Instant::now() >= deadline {
            return result;
        }
        wait(interval);
    }
}

fn zone_list(s: &Screen, f: &Frame) -> bool {
    ZoneShot::Full(f).list(s.v)
}

fn close_list(s: &Screen, f: &Frame) -> Result<()> {
    ensure!(zone_list(s, f), "รายการโซนไม่อยู่บนจอ");
    let p = poll_zone(s, 5.0, 0.15, |shot| shot.close_button(s.v))?.context("ไม่พบปุ่มปิดรายการโซน")?;
    s.tap(p)?;
    ensure!(
        poll_zone(s, 3.0, 0.15, |shot| (!shot.list(s.v)).then_some(()))?.is_some(),
        "ปิดรายการโซนไม่สำเร็จ"
    );
    Ok(())
}

#[cfg(test)]
pub(super) fn live_preview(s: &Screen) -> Result<()> {
    let frame = open_list(s, None)?;
    let count = (1..=10).filter(|&i| card(s.v, &frame, i).is_some()).count();
    println!("zone cards visible: {count}");
    close_list(s, &frame)?;
    ensure!(count == 10, "expected all ten zone cards");
    Ok(())
}
fn open_list(s: &Screen, stop: Option<&std::path::Path>) -> Result<Frame> {
    ensure!(!stopped(stop), "หยุดย้ายโซน");
    let mut frame = s.ensure_landscape()?;
    if zone_list(s, &frame) {
        // Reopen to reset any zone the user had selected without moving.
        close_list(s, &frame)?;
        frame = s.ensure_landscape()?;
    }
    let button = |shot: &ZoneShot| {
        shot.find(
            s.v,
            "channel/change_zone_button",
            (315, 440, 980, 1300),
            0.90,
            false,
        )
    };
    let initial = ZoneShot::Full(&frame);
    let p = if initial.connection(s.v) {
        button(&initial)
    } else {
        if !s.in_field(&frame) {
            frame = s.poll(3., 0.2, |f| {
                (!stopped(stop) && s.in_field(f)).then(|| f.clone())
            })?.context("กรุณาอยู่ในสนามก่อนเปลี่ยนโซน")?;
        }
        let p =
            s.v.find(
                &frame,
                "channel/field_move",
                (65, 125, 1810, 1920),
                0.86,
                true,
            )
            .context("ไม่พบปุ่มย้ายที่มุมขวาจอ")?;
        ensure!(!stopped(stop), "หยุดย้ายโซน");
        s.tap(p)?;
        poll_zone(s, 3.0, 0.15, |shot| {
            if !shot.connection(s.v) {
                return None;
            }
            button(shot)
        })?
    }
    .context("เปิดหน้าข้อมูลการเชื่อมต่อหรือหาปุ่มเปลี่ยนโซนไม่สำเร็จ")?;
    ensure!(!stopped(stop), "หยุดย้ายโซน");
    s.tap(p)?;
    // The header can be visible before the game has rendered the current
    // zone number and card contents. Wait for the number, then a fresh frame.
    poll_zone(s, 4.0, 0.15, |shot| shot.ready(s.v).then_some(()))?
        .context("เปิดรายการโซนหรืออ่านหมายเลขโซนไม่สำเร็จ")?;
    wait(0.25);
    // Only expand the successful frame for destination and capacity checks.
    poll_zone(s, 2.0, 0.15, |shot| {
        shot.ready(s.v).then(|| shot.area((0, 1080, 0, 1920)))
    })?
    .context("รายการโซนยังแสดงข้อมูลไม่ครบ")
}

fn same_card(a: Point, b: Point) -> bool {
    (a.0 - b.0).abs() < 35 && (a.1 - b.1).abs() < 32
}

// Each available card has a bright green horizontal bar below the zone label.
fn free_cards(s: &Screen, f: &Frame) -> Vec<Point> {
    color_blobs(s.v, f, LIST, 0, true, |p| {
        in_range(p, [35, 160, 170], [95, 255, 255])
    })
    .into_iter()
    .filter(|b| (175..=255).contains(&b.w) && (8..=20).contains(&b.h) && b.area > 1500.0)
    .map(Blob::center)
    .collect()
}

// Match the magenta digits in the current-zone header separately from its fixed text.
fn header_number(v: &Templates, sub: &Frame) -> Option<Frame> {
    let mask = mask(&v.hsv(sub), |p| {
        in_range(p, [132, 70, 120], [175, 255, 255])
    });
    let (w, h) = (sub.width as usize, sub.height as usize);
    let (mut left, mut top, mut right, mut bottom, mut count) = (w, h, 0, 0, 0);
    for (i, &pixel) in mask.iter().enumerate() {
        if pixel == 0 {
            continue;
        }
        let (x, y) = (i % w, i / w);
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + 1);
        bottom = bottom.max(y + 1);
        count += 1;
    }
    if count < 12 || right <= left || bottom <= top {
        return None;
    }
    let full = gray_frame(mask, w as i32, h as i32);
    Some(crop(
        &full,
        (top as i32, bottom as i32, left as i32, right as i32),
    ))
}

// CH.x-ZN.y in the lower-left corner. Rows are white-pixel masks at 1920x1080.
// Keep the trailing slot so ZN.10 and higher zones cannot match ZN.1.
pub(crate) const HUD: Region = (1054, 1069, 215, 261);
const PREFIX: [u32; 15] = [
    0, 33435680, 33437744, 800816, 539696, 1584176, 3155504, 3154480, 6300464, 12592048, 12591536,
    25174256, 25174257, 33431667, 33300512,
];
// 10-bit glyphs. All digits sampled from field captures.
const DIGITS: [[u32; 15]; 10] = [
    [
        24, 124, 230, 195, 195, 131, 131, 131, 131, 131, 195, 194, 102, 60, 0,
    ],
    [0, 56, 120, 24, 24, 24, 24, 24, 24, 24, 24, 24, 24, 254, 124],
    [48, 252, 206, 6, 2, 2, 6, 14, 12, 24, 48, 112, 224, 255, 254],
    [56, 252, 142, 6, 6, 6, 60, 60, 14, 3, 3, 3, 390, 252, 16],
    [0, 14, 30, 30, 62, 102, 102, 198, 198, 511, 255, 6, 6, 6, 0],
    [0, 126, 124, 96, 192, 224, 254, 6, 3, 3, 3, 3, 134, 252, 16],
    [
        12, 62, 96, 96, 192, 192, 222, 231, 195, 193, 193, 195, 99, 62, 0,
    ],
    [0, 255, 255, 6, 6, 12, 12, 8, 24, 24, 24, 16, 16, 16, 16],
    [
        24, 62, 230, 195, 194, 98, 126, 126, 110, 131, 131, 131, 195, 126, 0,
    ],
    [
        56, 124, 198, 130, 131, 131, 131, 231, 127, 3, 2, 6, 142, 252, 16,
    ],
];

pub(crate) fn hud_zone(hud: &Frame) -> Option<i32> {
    if (hud.width, hud.height) != (46, 15) {
        return None;
    }
    let mut digits = [[0u32; 15]; 2];
    let mut prefix_errors = 0;
    for (y, row) in hud.bgr.chunks_exact(46 * 3).enumerate() {
        let bits = row.chunks_exact(3).fold(0u64, |bits, p| {
            (bits << 1) | u64::from(p.iter().all(|&c| c >= 200))
        });
        prefix_errors += ((bits >> 21) as u32 ^ PREFIX[y]).count_ones();
        digits[0][y] = (bits as u32 >> 10) & 1023;
        digits[1][y] = bits as u32 & 1023;
    }
    if prefix_errors > 20 {
        return half_size_zone(hud);
    }
    let read = |rows: &[u32; 15]| {
        let mut best = (u32::MAX, 0);
        let mut next = u32::MAX;
        for (n, pattern) in DIGITS.iter().enumerate() {
            let diff = rows
                .iter()
                .zip(pattern)
                .map(|(a, b)| (a ^ b).count_ones())
                .sum::<u32>();
            if diff < best.0 {
                next = best.0;
                best = (diff, n as i32);
            } else {
                next = next.min(diff);
            }
        }
        (best.0 <= 22 && next >= best.0 + 6).then_some(best.1)
    };
    let first = read(&digits[0])?;
    let trailing = digits[1].iter().map(|row| row.count_ones()).sum::<u32>();
    match first {
        1 if read(&digits[1]) == Some(0) => Some(10),
        1..=9 if trailing <= 3 => Some(first),
        _ => None,
    }
}

// Each row stores five 4-bit brightness samples of the 960x540 HUD font.
const SMALL_DIGITS: [[u32; 8]; 10] = [
    [0x7abb8, 0x9bcca, 0xbbabb, 0xca9ab, 0xca9ab, 0xbbabb, 0xabdda, 0x89ba8], // 0
    [0x79b85, 0x8bda6, 0x69db6, 0x58cb6, 0x58cb6, 0x79db7, 0xaceda, 0x9abb9], // 1
    [0x8aba8, 0x9bbba, 0x678bb, 0x469bb, 0x57bb9, 0x8acb8, 0xbddcb, 0xabba9], // 2
    [0x8aba8, 0x9bcca, 0x68abb, 0x7acca, 0x79bca, 0x899bc, 0xbcccb, 0x9aaa8], // 3
    [0x469a8, 0x58bca, 0x7abca, 0x9cbba, 0xbdccb, 0xbcddc, 0x88aba, 0x66798], // 4
    [0x7abb9, 0x9ccba, 0x9ca97, 0x9cbba, 0x8aacc, 0x898bc, 0xacccb, 0x9aaa8], // 5
    [0x69aba, 0x8bbba, 0xaca98, 0xacbba, 0xacbcc, 0xacabc, 0xacccc, 0x89aa9], // 6
    [0x9bbba, 0x9bcdb, 0x68aba, 0x57bb8, 0x58ca6, 0x68ca6, 0x89ca5, 0x78a96], // 7
    [0x9aba9, 0xacbcb, 0xacabb, 0x9ccca, 0x9bccb, 0xacabc, 0xbdccc, 0x9aaa9], // 8
    [0x8ab98, 0xacbba, 0xac9bc, 0xacbcc, 0x8bacc, 0x899bb, 0xaccba, 0x9aa97], // 9
];

// At 960x540 a stroke spans roughly one source pixel. Compare luminance
// against the existing glyph masks after the same 2:1 sampling and linear
// expansion as the field HUD. Do not relax the native binary-mask thresholds.
fn half_size_zone(hud: &Frame) -> Option<i32> {
    let light = |x: usize, y: usize| {
        let p = (46 * y + x) * 3;
        *hud.bgr[p..p+3].iter().min().unwrap() as f32
    };
    let score = |start: usize, width: usize, mask: &[u32; 15]| {
        let ink = |x: i32, y: i32| {
            if !(0..width as i32).contains(&x) || !(0..15).contains(&y) {
                return 0.0;
            }
            ((mask[y as usize] >> (width-1-x as usize)) & 1) as f32
        };
        let sample = |x, y| ink(x,y)+ink(x+1,y)+ink(x,y+1)+ink(x+1,y+1);
        let (mut a,mut b,mut aa,mut bb,mut ab)=(0.,0.,0.,0.,0.);
        for y in 0..15 {
            for x in 0..width {
                let dx = ((HUD.2 as usize + start + x) % 2) as i32;
                let dy = (y % 2) as i32;
                let (u,v) = (x as i32-dx, y as i32-dy);
                let (nx,ny) = (u+4*dx-2, v+4*dy-2);
                let glyph = 9.*sample(u,v)+3.*sample(nx,v)+3.*sample(u,ny)+sample(nx,ny);
                let pixel = light(start+x,y);
                a+=pixel;
                b+=glyph;
                aa+=pixel*pixel;
                bb+=glyph*glyph;
                ab+=pixel*glyph;
            }
        }
        let n = (15*width) as f32;
        if aa-a*a/n < n*15.*15. { return 0.; }
        (ab-a*b/n) / ((aa-a*a/n)*(bb-b*b/n)).sqrt()
    };
    if !hud.bgr.chunks_exact(3).any(|p| p.iter().all(|&c| c>=180))
        || score(0,25,&PREFIX)<0.68 { return None; }
    let mut best = (0.0, 0);
    let mut next: f32 = 0.0;
    for n in 1..=9 {
        let quality = score(26,10,&DIGITS[n]);
        if quality > best.0 {
            next=best.0;
            best=(quality,n);
        } else {
            next=next.max(quality);
        }
    }
    // The native small font differs from a downsampled desktop mask.
    // Only use the native shapes with a clear winner and a matching ZN prefix.
    let native = |offset: usize| {
        let mut winner = (0.0, 0);
        let mut runner_up: f32 = 0.0;
        for (n, digit) in SMALL_DIGITS.iter().enumerate() {
            let mut samples = [(0.0, 0.0); 40];
            for (row, bits) in digit.iter().enumerate() {
                for col in 0..5 {
                    let shade = (bits >> (4 * (4 - col))) & 15;
                    samples[row*5+col] = (light(offset + col*2, row*2), shade as f32);
                }
            }
            let quality = crate::vision::hud_similarity(&samples);
            if quality > winner.0 {
                runner_up = winner.0;
                winner = (quality, n);
            } else {
                runner_up = runner_up.max(quality);
            }
        }
        (winner.0 >= 0.90 && winner.0 - runner_up >= 0.06).then_some(winner.1)
    };
    if best.0 < 0.80 || best.0 - next < 0.08 {
        if best.0 < 0.72 || native(27) != Some(best.1) { return None; }
    }
    // A second digit can be dim after interpolation, even for zones 16 and 18.
    if best.1 == 1 && (score(36, 10, &DIGITS[0]) >= 0.80
        || (score(36, 10, &DIGITS[0]) >= 0.68 && native(37) == Some(0))) {
        return Some(10);
    }
    if DIGITS.iter().any(|digit| score(36, 10, digit) >= 0.50) {
        return None;
    }
    if (0..15).any(|y| (37..46).any(|x| light(x,y)>=180.)) { return None; }
    Some(best.1 as i32)
}

fn card(v: &Templates, f: &Frame, zone: i32) -> Option<Point> {
    card_in(v, f, LIST, zone)
}

fn card_in(v: &Templates, f: &Frame, region: Region, zone: i32) -> Option<Point> {
    let (x, y) = v.find(f, &format!("channel/zn_{zone}"), region, 0.96, true)?;
    // Anchor at the capacity bar, as for the selection marker.
    Some((x + 64, y + 81))
}

fn locate(
    s: &Screen,
    frame: &mut Frame,
    zone: i32,
    stop: Option<&std::path::Path>,
) -> Result<Point> {
    for step in 0..=5 {
        ensure!(!stopped(stop), "หยุดย้ายโซน");
        let label = card(s.v, frame, zone);
        if let Some(p) = label {
            if p.1 + 12 < LIST.1 {
                return Ok(p);
            }
        }
        if step == 5 {
            break;
        }
        // Return to the first row if the list opened scrolled down.
        if step == 0 && label.is_none() && card(s.v, frame, 1).is_none() {
            s.swipe((950, 350), (950, 790), 0.45)?;
        } else {
            s.swipe((950, 790), (950, 350), 0.45)?;
        }
        wait(0.45);
        *frame = s.ensure_landscape()?;
        ensure!(zone_list(s, frame), "รายการโซนหายระหว่างเลื่อน");
    }
    close_list(s, frame)?;
    bail!("ไม่พบป้าย ZN.{zone} พร้อมสถานะในรายการ")
}

fn selected_zone(s: &Screen, f: &Frame, zone: i32) -> bool {
    selected_in(s.v, f, LIST, zone)
}

fn selected_in(v: &Templates, f: &Frame, region: Region, zone: i32) -> bool {
    let Some((x, y)) = v.find(f, "channel/zone_selected", region, 0.88, false) else {
        return false;
    };
    // The selected tile turns grey. Match its label locally and reject ambiguous digits.
    let label = (x - 144, y - 18);
    let area = ((label.1 - 30).max(0), label.1 + 30, (label.0 - 60).max(0), label.0 + 60);
    let score = |n| {
        let template = v.get(&format!("channel/zn_{n}"))?;
        v.best(f, template, area, true)
    };
    let Some((confidence, p)) = score(zone) else { return false };
    confidence >= 0.93
        && same_card(p, label)
        && (1..=10).filter(|&n| n != zone).all(|n| {
            score(n).is_none_or(|(other, _)| confidence > other + 0.01)
        })
}

const MOVE_REGION: Region = (875, 970, 780, 1140);

fn enabled_move(v: &Templates, shot: &ZoneShot) -> Option<Point> {
    let button = shot.area(MOVE_REGION);
    let (x, y) = v.find(&button, "channel/zone_move_button", WHOLE, 0.85, false)?;
    // Check both yellow wings of the enabled button, away from the white label.
    for dx in [-100, 100] {
        let wing = (y - 10, y + 10, x + dx - 15, x + dx + 15);
        let yellow = pixels(&button, wing)
            .filter(|p| p[2] >= 200 && p[1] >= 145 && p[0] < 100)
            .count();
        if yellow < 450 {
            return None;
        }
    }
    Some((x + MOVE_REGION.2, y + MOVE_REGION.0))
}

// The game lays out consecutive numbers in three columns. Only wrap when
// the remaining slots show the empty grey background, not unreadable cards.
fn destination(v: &Templates, f: &Frame, index: i32) -> Option<i32> {
    // Instance 0 shares ZN.1 with instance 1. Keep the original ID for logging.
    let index = index.max(1);
    let first = card(v, f, 1)?;
    if !same_card(first, (660, 397)) {
        return None;
    }
    for n in 2..=index {
        let expected = (660 + 300 * ((n - 1) % 3), 397 + 165 * ((n - 1) / 3));
        if card(v, f, n).is_some_and(|p| same_card(p, expected)) {
            continue;
        }
        for slot in n..=10 {
            let x = first.0 + 300 * ((slot - 1) % 3);
            let y = first.1 + 165 * ((slot - 1) / 3) - 81;
            let r = (y - 17, y + 17, x - 108, x + 103);
            let gray = pixels(f, r)
                .filter(|p| p.iter().all(|c| (201..=220).contains(c)))
                .count();
            if gray * 100 < 95 * 34 * 211 {
                return None;
            }
        }
        return Some((index - 1) % (n - 1) + 1);
    }
    Some(index)
}

pub fn run(s: &Screen) -> Result<u64> {
    change(s, None)
}

// Only the list can determine the wrapped destination on smaller maps.
pub fn restore(s: &Screen, field: &Frame, stop: Option<&std::path::Path>) -> Result<()> {
    let index = s.device.info.index;
    ensure!(
        (0..=10).contains(&index),
        "จอ {index} อยู่นอกช่วงที่กำหนดไว้ (0–10)"
    );
    if stopped(stop) {
        return Ok(());
    }
    let requested = index.max(1);
    if hud_zone(&crop(field, HUD)) == Some(requested)
        && poll_zone(s, 0.7, 0.15, |shot| {
            (stopped(stop) || hud_zone(&shot.area(HUD)) == Some(requested)).then_some(())
        })?
        .is_some()
    {
        if stopped(stop) {
            return Ok(());
        }
        s.say(format!("รีจอย -> จอ {index} อยู่ ZN.{} แล้ว", index.max(1)));
        return Ok(());
    }
    if stopped(stop) {
        return Ok(());
    }
    change(s, stop)?;
    Ok(())
}

fn change(s: &Screen, stop: Option<&std::path::Path>) -> Result<u64> {
    let index = s.device.info.index;
    ensure!(
        (0..=10).contains(&index),
        "จอ {index} อยู่นอกช่วงที่กำหนดไว้ (0–10)"
    );
    let mut frame = open_list(s, stop)?;
    if card(s.v, &frame, 1).is_none() {
        ensure!(!stopped(stop), "หยุดย้ายโซน");
        s.swipe((950, 350), (950, 790), 0.45)?;
        wait(0.45);
        frame = s.ensure_landscape()?;
        ensure!(zone_list(s, &frame), "รายการโซนหายระหว่างเลื่อนกลับ");
    }
    let Some(zone) = destination(s.v, &frame, index) else {
        close_list(s, &frame)?;
        bail!("อ่านรายการโซนไม่ครบสำหรับจอ {index}");
    };
    s.say(format!("จอ {index} -> ZN.{zone}"));

    let target = locate(s, &mut frame, zone, stop)?;
    if selected_zone(s, &frame, zone) {
        close_list(s, &frame)?;
        s.say(format!("อยู่ ZN.{zone} แล้ว"));
        return Ok(0);
    }
    if !free_cards(s, &frame).iter().any(|&p| same_card(p, target)) {
        close_list(s, &frame)?;
        bail!("ZN.{zone} เต็มหรือไม่พบแถบว่าง");
    }
    ensure!(!stopped(stop), "หยุดย้ายโซน");
    s.tap((target.0, target.1 - 50))?;
    let mut selection_seen = false;
    let move_button = poll_zone(s, 3.0, 0.15, |shot| {
        if stopped(stop) || !shot.list(s.v) {
            return None;
        }
        let cards = shot.area(LIST);
        if !selected_in(s.v, &cards, WHOLE, zone) {
            return None;
        }
        selection_seen = true;
        enabled_move(s.v, shot)
    })?;
    ensure!(!stopped(stop), "หยุดย้ายโซน");
    ensure!(selection_seen, "ไม่พบรอยเท้าตรงเลข ZN.{zone} หลังเลือก");
    let move_button = move_button.with_context(|| format!("เลือก ZN.{zone} แล้ว แต่ปุ่มย้ายยังไม่พร้อม"))?;
    ensure!(!stopped(stop), "หยุดย้ายโซน");
    s.say(format!("ยืนยัน ZN.{zone} แล้ว กดปุ่มย้ายที่ {move_button:?}"));
    s.tap(move_button)?;
    let mut matches = 0;
    let confirmed = poll_zone(s, 12.0, 0.25, |shot| {
        if stopped(stop) {
            return Some(());
        }
        if hud_zone(&shot.area(HUD)) == Some(zone)
            && !shot.list(s.v)
            && FIELD_MARKERS
                .iter()
                .any(|&(name, r, t)| shot.find(s.v, name, r, t, false).is_some())
        {
            matches += 1;
        } else {
            matches = 0;
        }
        (matches >= 2).then_some(())
    })?;
    if stopped(stop) {
        return Ok(0);
    }
    ensure!(
        confirmed.is_some(),
        "ยืนยัน ZN.{zone} จากมุมซ้ายล่างไม่ได้ภายใน 12 วินาที"
    );
    s.say(format!("จอ {index} ย้ายไป ZN.{zone} สำเร็จ"));
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hud_masks() {
        for n in 1..=10 {
            let mut hud = Frame {
                width: 46,
                height: 15,
                bgr: vec![0; 46 * 15 * 3],
            };
            for (y, row) in hud.bgr.chunks_exact_mut(46 * 3).enumerate() {
                let (a, b) = if n == 10 { (1, Some(0)) } else { (n, None) };
                let bits = ((PREFIX[y] as u64) << 21)
                    | ((DIGITS[a][y] as u64) << 10)
                    | b.map_or(0, |i: usize| DIGITS[i][y] as u64);
                for (x, p) in row.chunks_exact_mut(3).enumerate() {
                    if bits & (1u64 << (45 - x)) != 0 {
                        p.fill(255);
                    }
                }
            }
            assert_eq!(hud_zone(&hud), Some(n as i32));
            hud.bgr.fill(0);
            assert_eq!(hud_zone(&hud), None);
        }
    }

    #[test]
    fn read_field_zone() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let v = Templates::load(&root.join("templates"))?;
        for (file, expected) in [
            ("battle_mapped_fg_test_0", Some(1)),
            ("zone_hud_2", Some(2)),
            ("zone_result_0", Some(3)),
            ("zone_hud_4", Some(4)),
            ("zone_hud_5", Some(5)),
            ("zone_hud_6", Some(6)),
            ("zone_hud_7", Some(7)),
            ("zone_hud_8", Some(8)),
            ("zone_hud_9", Some(9)),
            ("zone_hud_10", Some(10)),
            ("battle_combo_0", None),
            ("battle/0_life_change_2", None),
            ("battle/0_life_change_6", None),
            ("zone_list_0", None),
        ] {
            let path = root.join(format!("shots/{file}.png"));
            if path.exists() {
                let full = v.decode_image(&path)?;
                assert_eq!(hud_zone(&crop(&full, HUD)), expected, "{file}");
                let small = v.resize(&full.bgr, 1920, 1080, 3, 960, 540, true);
                let expanded = Frame {
                    width: 1920,
                    height: 1080,
                    bgr: v.resize(&small, 960, 540, 3, 1920, 1080, false),
                };
                assert_eq!(hud_zone(&crop(&expanded, HUD)), expected, "960x540: {file}");
            }
        }
        Ok(())
    }

    fn compare(v: &Templates, f: &Frame, raw: &[u8]) {
        let full = ZoneShot::Full(f);
        let roi = ZoneShot::Renderer(raw);
        assert_eq!(full.list(v), roi.list(v));
        assert_eq!(full.ready(v), roi.ready(v));
        assert_eq!(full.connection(v), roi.connection(v));
        assert_eq!(full.close_button(v), roi.close_button(v));
        for (name, r, t) in [
            ("channel/change_zone_button", (315, 440, 980, 1300), 0.90),
            ("channel/zone_move_button", (875, 970, 780, 1140), 0.90),
        ]
        .into_iter()
        .chain(FIELD_MARKERS)
        {
            assert_eq!(
                full.find(v, name, r, t, false),
                roi.find(v, name, r, t, false),
                "{name}"
            );
        }
        for r in [HEADER, LIST, (0, 120, 1700, 1920), (181, 192, 1375, 1423)] {
            assert_eq!(full.area(r).bgr, roi.area(r).bgr);
        }
        let cards = roi.area(LIST);
        for n in 1..=10 {
            assert_eq!(selected_in(v, f, LIST, n), selected_in(v, &cards, WHOLE, n));
        }
    }

    #[test]
    fn zone_regions() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let v = Templates::load(&root.join("templates"))?;
        for name in ["connection", "list", "selected", "result", "verified"] {
            let path = root.join(format!("shots/zone_{name}_0.png"));
            if !path.exists() {
                continue;
            }
            let f = v.decode_image(&path)?;
            let mut raw = Vec::new();
            for row in f.bgr.chunks_exact(1920 * 3).rev() {
                for p in row.chunks_exact(3) {
                    raw.extend_from_slice(&[p[2], p[1], p[0], 255]);
                }
            }
            compare(&v, &f, &raw);
            println!("verified {name}");
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires a running MuMu instance"]
    fn live_regions() -> Result<()> {
        let rt = crate::mumu::Runtime::discover()?;
        let device = rt.device(crate::mumu::list_instances(&rt.root, true)?.remove(0));
        let v = Templates::load(&std::env::current_dir()?.join("templates"))?;
        for _ in 0..5 {
            device.capture_with(&v, |w, h, raw| {
                ensure!((w, h) == (1920, 1080), "unexpected size");
                compare(&v, &Frame::from_renderer(w, h, raw)?, raw);
                Ok(())
            })?;
        }
        Ok(())
    }

    #[test]
    fn zone_labels() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let v = Templates::load(&root.join("templates"))?;
        let sample = root.join("shots/zone_list_0.png");
        if !sample.exists() {
            // Local MuMu captures are excluded from portable packages.
            return Ok(());
        }
        let f = v.decode_image(&sample)?;
        assert_eq!(destination(&v, &f, 0), Some(1));
        let small = v.resize(&f.bgr, 1920, 1080, 3, 960, 540, true);
        let expanded = Frame {
            width: 1920,
            height: 1080,
            bgr: v.resize(&small, 960, 540, 3, 1920, 1080, false),
        };
        for n in 1..=10 {
            assert_eq!(destination(&v, &f, n), Some(n));
            assert_eq!(destination(&v, &expanded, n), Some(n), "960x540: {n}");
            let p = card(&v, &f, n).unwrap();
            assert!(
                same_card(p, (660 + 300 * ((n - 1) % 3), 397 + 165 * ((n - 1) / 3))),
                "{n} {p:?}"
            );
        }
        for count in 1..10 {
            let mut partial = f.clone();
            for slot in count + 1..=10 {
                let x = 525 + 300 * ((slot - 1) % 3);
                let y = 274 + 165 * ((slot - 1) / 3);
                for row in y..y + 80 {
                    let start = (row * 1920 + x) * 3;
                    partial.bgr[start..start + 269 * 3].fill(210);
                }
            }
            assert_eq!(destination(&v, &partial, 0), Some(1));
            for index in 1..=10 {
                assert_eq!(
                    destination(&v, &partial, index),
                    Some((index - 1) % count as i32 + 1)
                );
            }
        }
        let mut bottom = f.clone();
        for y in 255..755 {
            let i = (y * 1920 + 525) * 3;
            bottom.bgr[i..i + 870 * 3].fill(210);
        }
        assert!(card(&v, &bottom, 1).is_none());
        assert!(card(&v, &bottom, 10).is_some());
        Ok(())
    }

    #[test]
    fn selected_zone_and_enabled_move() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let v = Templates::load(&root.join("templates"))?;
        for n in 2..=5 {
            let path = root.join(format!("shots/index{n}.png"));
            if !path.exists() {
                continue;
            }
            let f = v.decode_image(&path)?;
            let small = v.resize(&f.bgr, 1920, 1080, 3, 960, 540, true);
            let expanded = Frame {
                width: 1920,
                height: 1080,
                bgr: v.resize(&small, 960, 540, 3, 1920, 1080, false),
            };
            for field in [&f, &expanded] {
                let shot = ZoneShot::Full(field);
                assert!(shot.list(&v));
                let cards = shot.area(LIST);
                assert!(selected_in(&v, &cards, WHOLE, n), "ZN.{n}");
                assert!(!selected_in(&v, &cards, WHOLE, n + 1));
                assert!(enabled_move(&v, &shot).is_some_and(|(x,y)| {
                    (x - 960).abs() <= 4 && (y - 921).abs() <= 6
                }));
                let mut disabled = field.clone();
                for p in disabled.bgr.chunks_exact_mut(3) {
                    let grey = p[1];
                    p.fill(grey);
                }
                assert_eq!(enabled_move(&v, &ZoneShot::Full(&disabled)), None);
            }
        }
        Ok(())
    }
}
