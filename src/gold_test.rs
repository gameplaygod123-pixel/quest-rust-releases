//! Gold Dungeon farming flow, adapted to the Quest Rust Native renderer.
mod combat;
mod confirm;
mod finisher;
mod footing;
mod landing;
mod original;
mod pin_track;
mod recovery;
mod skills;
mod terrain;
use footing::{Limits, Step};
use crate::{frame::Frame, game::*, vision::*};
use anyhow::{bail, ensure, Context, Result};
use std::{
    path::Path,
    time::{Duration, Instant},
};

// The Gold Dungeon reference measured these on a 1920×1080 game frame.
const JOY: Point = (191, 901);
const REACH: i32 = 100;
const HOP: Point = (1852, 1006);
const SKILLS: [Point; 3] = [(1531, 793), (1639, 792), (1747, 792)];
const EXIT: Point = (960, 765);
const EXIT_AREA: Region = (740, 795, 830, 1090);
const MINIMAP: Region = (128, 246, 1556, 1906);
const MAP_EXPANDED: Region = (128, 360, 1556, 1906);
const JUMP_POINTS: [f64; 2] = [139.9, 214.0];
const JUMP_TOLERANCE: f64 = 6.0;
const MAP_SPEED: f64 = 90.0;
const MAP_SCALE: f64 = 4.6;
const FLOOR_HEIGHT: f64 = 190.0;
const SAME_FLOOR: i32 = 90;
const CLEAR_FRAMES: u32 = 4;
const CROSSING_FRAMES: u32 = 2;
const REOPEN_FRAMES: u32 = 3;
const EMPTY_LIMIT: u32 = 40; // Legacy hunter only.
// The jump pads are too close together to see both ends of the bottom floor.
const BOTTOM_SWEEP: [f64; 2] = [98., 253.];
const JUMP_SETTLE: f64 = 1.2;
const UPPER_WAIT: Duration = Duration::from_secs(12);

const HUD: &[Region] = &[
    (0, 200, 0, 560),
    (120, 640, 0, 75),
    (0, 95, 780, 1450),
    (0, 330, 1500, 1920),
    // The expanded map's buttons include a two-line, plate-like icon at
    // (1629,390). Exclude it for initial detection, fallback and tracking.
    (350, 438, 1530, 1920),
    (640, 1080, 1450, 1920),
    (862, 1080, 760, 1180),
    (950, 1070, 560, 780),
    (1030, 1080, 0, 330),
];

fn in_hud((x, y): Point) -> bool {
    HUD.iter()
        .any(|&(y1, y2, x1, x2)| (x1..=x2).contains(&x) && (y1..=y2).contains(&y))
}

// A weak [Lv. match can be the outline of a ledge, a prop or HUD text.
// A real label has pale letters on a dark strip, even with an empty HP bar.
fn mob_plate(f: &Frame, (x, y): Point) -> bool {
    if !(0..1920).contains(&x) || !(26..1079).contains(&y) {
        return false;
    }
    let mut ink = 0;
    let mut dark = 0;
    let mut area = 0;
    for p in pixels(f, (y - 23, y - 3, x - 48, x + 44)) {
        let hi = p[0].max(p[1]).max(p[2]);
        let lo = p[0].min(p[1]).min(p[2]);
        ink += i32::from(lo > 155);
        dark += i32::from(hi < 110);
        area += 1;
    }
    area > 0 && ink * 100 >= area * 6 && dark * 100 >= area * 18
}

// Bands describe template origins (not centers). Keep the whole middle strip:
// labels can enter at either edge of the camera. Include the template's last
// pixels in each search, but never score the same origin in two bands.
fn level_hits(v: &Templates, f: &Frame, t: &Frame, threshold: f32) -> Vec<(f32, Point)> {
    // The point used by both hunters is 50 px right and 22 px below [Lv.
    // Allow extra space near the HUD for matching adjacent player names.
    let bands = [
        (0, 179, 500, 1480),
        (179, 309, 0, 1480),
        (309, 619, 0, 1920),
        (619, 1080, 0, 1430),
    ];
    let mut hits = Vec::new();
    for (top, bottom, left, right) in bands {
        let search = (
            top,
            bottom + t.height as i32 - 1,
            left,
            right + t.width as i32 - 1,
        );
        hits.extend(v.hits_with_mode(f, t, search, threshold, true));
    }
    // The native-font detector suppresses nearby duplicates in score order.
    hits.sort_by(|a, b| b.0.total_cmp(&a.0));
    hits
}

fn level_marks(v: &Templates, frame: &Frame) -> Result<Vec<Point>> {
    let mut marks: Vec<Point> = Vec::new();
    // Prefer a clean Native capture of the current game's level-name font.
    // Keep the archived dungeon image as a fallback for the older font variant.
    for (name, threshold) in [("gold/lv_native", 0.82), ("gold/lv_prefix", 0.79)] {
        let template = v.get(name).context("ไม่พบภาพป้าย [Lv. ของดันทอง")?;
        for (_, (x, y)) in level_hits(v, frame, template, threshold) {
            let point = (
                x - template.width as i32 / 2,
                y - template.height as i32 / 2,
            );
            if marks
                .iter()
                .all(|&(px, py)| (px - point.0).abs() >= 25 || (py - point.1).abs() >= 10)
            {
                marks.push(point);
            }
        }
        if !marks.is_empty() {
            break;
        }
    }
    Ok(marks)
}

fn dungeon_cleared(frame: &Frame) -> bool {
    let region = crop(frame, EXIT_AREA);
    if region.bgr.is_empty() {
        return false;
    }
    let (mut blue, mut red, mut button_pixels) = (0u64, 0u64, 0usize);
    let (mut left_blue, mut right_blue, mut white_label) = (0, 0, 0);
    let width = region.width as usize;
    for (i, p) in region.bgr.chunks_exact(3).enumerate() {
        blue += u64::from(p[0]);
        red += u64::from(p[2]);
        let x = i % width;
        let y = i / width;
        if p[0] > 180 && i16::from(p[0]) - i16::from(p[2]) > 45 {
            button_pixels += 1;
            if x < width / 3 {
                left_blue += 1;
            }
            if x >= width - width / 3 {
                right_blue += 1;
            }
        }
        if (width / 3..width - width / 3).contains(&x)
            && (6..region.height as usize - 6).contains(&y)
            && p.iter().all(|&channel| channel > 215)
        {
            white_label += 1;
        }
    }
    let count = region.bgr.len() / 3;
    let side_size = width / 3 * region.height as usize;
    // Blue fog or combat effects can satisfy the archived mean-color test.
    // Require a broad button-colored area on both sides and a white center label.
    blue > 180 * count as u64
        && blue > red + 60 * count as u64
        && button_pixels * 2 > count
        && left_blue * 10 >= side_size * 7
        && right_blue * 10 >= side_size * 7
        && white_label >= 40
}

const MAP_TOGGLE: Region = (120, 166, 1556, 1600);

fn map_plus(v: &Templates, f: &Frame) -> Option<Point> {
    let (score, (x, y)) = v.best(f, v.get("gold/map_plus")?, MAP_TOGGLE, true)?;
    if score >= 0.90 {
        return Some((x, y));
    }
    // A ledge showing through the 960x540 map can lower a real plus to 0.898.
    // Require the fixed toggle location and both ends of its vertical stroke.
    if !v.half_ui() || score < 0.88 || (x - 1572).abs() > 3 || (y - 140).abs() > 3 {
        return None;
    }
    let stroke = |top| {
        pixels(f, (top, top + 5, x - 3, x + 2))
            .filter(|p| p.iter().all(|&c| c > 215))
            .count() >= 12
    };
    (stroke(y - 9) && stroke(y + 4)).then_some((x, y))
}

fn expanded(v: &Templates, f: &Frame) -> bool {
    let white = |r| pixels(f, r).filter(|p| p.iter().all(|&c| c > 215)).count();
    let minus = v.get("gold/map_minus").and_then(|t| v.best(f, t, MAP_TOGGLE, true));
    if minus.is_some_and(|(score, _)| score >= 0.90)
        || (white((139, 143, 1558, 1587)) > 65 && white((129, 138, 1566, 1577)) < 18)
    {
        return true;
    }
    // The dimmed 960x540 toggle can lose all white pixels. Require a pin
    // and independent lower-map evidence before accepting a weaker minus.
    let dim_minus = || {
        v.half_ui()
            && minus.is_some_and(|(score, (x, y))| {
                score >= 0.88 && (x - 1572).abs() <= 3 && (y - 140).abs() <= 3
            })
            && yellow_stem(f, true, true).is_some()
    };
    if (white((138, 144, 1558, 1587)) < 40 && !dim_minus())
        || v.find(f, "gold/map_plus", MAP_TOGGLE, 0.80, true).is_some()
        || !on_gold_map(v, f)
    {
        return false;
    }
    // On the bottom floor the marker itself is below the compact map.
    let lower_pin = pixels(f, (254, 281, 1556, 1906))
        .filter(|p| p[0] < 85 && p[1] >= 182 && p[2] >= 210 && p[2].abs_diff(p[1]) < 36)
        .count()
        >= 33;
    let anchor = v
        .get("gold/floor_anchor")
        .and_then(|template| v.best(f, template, (129, 350, 1625, 1840), true));
    anchor.is_some_and(|(score, (_, y))| score >= 0.73 && (y >= 248 || (lower_pin && y >= 155)))
        || (lower_pin
            && v.find(f, "gold/upper_ledge", (208, 283, 1625, 1840), 0.82, true)
                .is_some())
        || v.find(f, "gold/upper_ledge", (248, 360, 1625, 1840), 0.85, true)
            .is_some()
}

// Keep the main loop in control of disconnects, completion and stop requests.
#[derive(Default)]
struct MapRecovery {
    since: Option<Instant>,
    taps: u8,
}
impl MapRecovery {
    fn retry(&mut self, root: &Path, s: &Screen, frame: &Frame, stop: Option<&Path>) -> Result<()> {
        if self.since.is_none() {
            s.say("ดันทอง -> อ่านแผนที่ไม่ชัด พักจอยรอภาพนิ่ง");
        }
        let elapsed = self.since.get_or_insert_with(Instant::now).elapsed();
        if elapsed >= Duration::from_secs(20) {
            let dir = root.join("shots");
            std::fs::create_dir_all(&dir)?;
            let path = dir.join(format!("gold_map_{}.png", s.device.info.index));
            frame.save_png(&path)?;
            bail!(
                "ดันทอง -> รอแผนที่ 20 วินาที แตะขยาย {} ครั้ง ยังไม่พร้อม ดูภาพ {}",
                self.taps,
                path.display()
            );
        }
        if elapsed >= Duration::from_millis(500) && self.taps < 4 {
            if let Some(p) = map_plus(s.v, frame) {
                wait(0.2);
                let next = s.ensure_landscape()?;
                if !stopped(stop)
                    && !dungeon_cleared(&next)
                    && on_gold_map(s.v, &next)
                    && !expanded(s.v, &next)
                    && hp_ratio(s.v, &next) >= 0.025
                    && map_plus(s.v, &next).is_some()
                {
                    self.taps += 1;
                    s.say(format!("ดันทอง -> พบแผนที่ย่อ กดขยาย {}/4", self.taps));
                    s.tap(p)?;
                    wait(1.6);
                }
                return Ok(());
            }
        }
        wait(0.35);
        Ok(())
    }
}

// Calibration runs outside the farming loop.
fn expand_map(s: &Screen, stop: Option<&Path>) -> Result<()> {
    let mut recovery = MapRecovery::default();
    loop {
        let frame = s.ensure_landscape()?;
        if stopped(stop) || dungeon_cleared(&frame) || expanded(s.v, &frame) {
            return Ok(());
        }
        ensure!(on_gold_map(s.v, &frame), "ไม่พบแผนที่ดันทองขณะทดสอบ");
        recovery.retry(Path::new("."), s, &frame, stop)?;
    }
}
fn yellow_stem(frame: &Frame, large: bool, half_ui: bool) -> Option<Point> {
    find_stem(frame, large, half_ui, false).or_else(|| {
        // A ledge visible through the pin can tint its outside columns.
        // Only accept this second pass with a continuous, denser stem.
        if large && half_ui { find_stem(frame, true, true, true) } else { None }
    })
}

fn find_stem(frame: &Frame, large: bool, half_ui: bool, tinted: bool) -> Option<Point> {
    let region = if large { MAP_EXPANDED } else { MINIMAP };
    // Match the solid yellow stem. Floor edges can touch the outline and merge
    // it with the scenery when connected components are used on the whole map.
    let width = frame.width as usize;
    let yellow = |x: usize, y: usize, tinted: bool| {
        let i = (y * width + x) * 3;
        let p = &frame.bgr[i..i + 3];
        let (blue, spread) = if tinted { (100, 50) } else { (85, 36) };
        p[0] < blue && p[1] >= 182 && p[2] >= 210 && p[2].abs_diff(p[1]) < spread
    };
    let mut best = None;
    let minimum = if tinted { 35 } else if half_ui { 28 } else { 33 };
    let mut best_count = 0;
    for y in region.0 + 5..region.1 - 6 {
        for x in region.2 + 3..region.3 - 3 {
            if !yellow(x as usize, y as usize, tinted) {
                continue;
            }
            let mut count = 0;
            let mut solid = 0;
            let mut continuous = true;
            for row in y - 5..=y + 5 {
                let mut hits = 0;
                for col in x - 2..=x + 2 {
                    hits += i32::from(yellow(col as usize, row as usize, tinted));
                    if tinted {
                        solid += i32::from(yellow(col as usize, row as usize, false));
                    }
                }
                continuous &= hits >= 2;
                count += hits;
            }
            if count < minimum || count <= best_count {
                continue;
            }
            // A short patch of scenery cannot substitute for a narrow stem.
            if (tinted || count <= 32) && !continuous {
                continue;
            }
            // A ledge can leave exactly 35 tinted pixels in several windows.
            // Require a solid core so we lock onto the pin, not the ledge above.
            if tinted && count == minimum && solid < 25 {
                continue;
            }
            let normalized = y - region.0 - 3 - if large { 60 } else { 0 };
            if (-18..=85).contains(&normalized) {
                best_count = count;
                best = Some((x - region.2, normalized));
            }
        }
    }
    best
}
// At half resolution the summit's shallow notch can leave only one
// uninterrupted column of the marker. Reject short, wide and ambiguous
// highlights. The caller must also verify the height against both ledges.
fn thin_top_stem(f: &Frame) -> Option<Point> {
    if (f.width,f.height) != crate::viewport::FULL || f.bgr.len() != 1920*1080*3 { return None; }
    let yellow = |x: i32, y: i32| {
        let i = (y*1920 + x) as usize * 3;
        let p = &f.bgr[i..i+3];
        // Half-size interpolation can dim the thin core against the summit notch.
        p[0] < 85 && p[1] >= 182 && p[2] >= 200 && p[2].abs_diff(p[1]) < 36
    };
    let mut found: Option<Point> = None;
    for x in MAP_EXPANDED.2+87..=MAP_EXPANDED.2+264 {
        for y in 188..=240 {
            if !yellow(x,y) || !(y-8..=y+5).all(|r| yellow(x,r)) { continue; }
            let mut total = 0;
            let mut dense = 0;
            for row in y-5..=y+5 {
                let n = (x-2..=x+2).filter(|&col| yellow(col,row)).count();
                total += n;
                dense += usize::from(n>=2);
            }
            if total < 28 || dense < 9 { continue; }
            let p = (x-MAP_EXPANDED.2, y-MAP_EXPANDED.0-63);
            if found.is_some_and(|q| q.0.abs_diff(p.0)>2 || q.1.abs_diff(p.1)>3) {
                return None;
            }
            found = Some(p);
        }
    }
    found
}

// At the inner edge of a split ledge its colour can show through two rows
// of the pin. Require two unbroken neighbouring columns, a narrow solid core
// and one unambiguous location. Only use this on the expanded half-size UI.
fn split_stem(f: &Frame) -> Option<Point> {
    if (f.width, f.height) != crate::viewport::FULL || f.bgr.len() != 1920 * 1080 * 3 {
        return None;
    }
    let yellow = |x: i32, y: i32, tinted: bool| {
        let i = (y * 1920 + x) as usize * 3;
        let c = &f.bgr[i..i + 3];
        let (blue, spread) = if tinted { (100, 50) } else { (85, 36) };
        c[0] < blue && c[1] >= 182 && c[2] >= 210 && c[2].abs_diff(c[1]) < spread
    };
    let mut found: Option<Point> = None;
    for dx in (120..=166).chain(187..=233) {
        let x = MAP_EXPANDED.2 + dx;
        for y in 232..=268 {
            if !(y - 10..=y + 5).all(|r| yellow(x, r, true) && yellow(x + 1, r, true)) {
                continue;
            }
            // A vertical edge of a broad yellow patch can also fill the window.
            if (y - 5..=y + 5).filter(|&r| yellow(x - 3, r, true) || yellow(x + 3, r, true)).count() > 3 {
                continue;
            }
            let mut solid = 0;
            let mut total = 0;
            for r in y - 5..=y + 5 {
                for col in x - 2..=x + 2 {
                    solid += i32::from(yellow(col, r, false));
                    total += i32::from(yellow(col, r, true));
                }
            }
            if solid < 29 || !(32..=43).contains(&total) {
                continue;
            }
            let p = (dx, y - MAP_EXPANDED.0 - 63);
            if found.is_some_and(|q| q.0.abs_diff(p.0) > 2 || q.1.abs_diff(p.1) > 3) {
                return None;
            }
            found = Some(p);
        }
    }
    found
}

// Only a previously locked upper pin permits its narrow-stem fallback
// when querying footing or a proposed landing.
fn locked_stem(f: &Frame, pin: Point, half_ui: bool) -> Option<Point> {
    yellow_stem(f, true, half_ui).or_else(|| {
        match (half_ui, floor_band(pin.1)) {
            (true, 5) => thin_top_stem(f),
            (true, 4) => split_stem(f),
            _ => None,
        }
    })
}

fn map_pin(v: &Templates, frame: &Frame) -> Option<Point> {
    let large = expanded(v, frame);
    let best = yellow_stem(frame, large, v.half_ui());
    if large {
        if best.is_none() && v.half_ui() {
            let (upper, (_, uy)) = v.best(frame, v.get("gold/upper_ledge")?, (208,283,1625,1840), true)?;
            let (floor, (_, fy)) = v.best(frame, v.get("gold/floor_anchor")?, (129,350,1625,1840), true)?;
            if upper < 0.86 || floor < 0.84 || (fy - uy - 84).abs() > 4 {
                return None;
            }
            let normalize = |(x, y): Point| (x, y + 96 - uy);
            return thin_top_stem(frame).map(normalize).filter(|p| (-115..=-99).contains(&p.1))
                .or_else(|| split_stem(frame).map(normalize).filter(|p| (-86..=-70).contains(&p.1)));
        }
        let (x, y) = best?;
        if let Some((_, ledge)) = v
            .best(
                frame,
                v.get("gold/upper_ledge")?,
                (208, 283, 1625, 1840),
                true,
            )
            .filter(|(score, _)| *score > 0.82)
        {
            // Secondary ledge aligns with the primary ledge 64 map pixels below it.
            return Some((x, y + 96 - ledge.1));
        }
        let (_, anchor) = v
            .best(
                frame,
                v.get("gold/floor_anchor")?,
                (129, 350, 1625, 1840),
                true,
            )
            .filter(|(score, _)| *score >= 0.73)?;
        // Camera follows the player. The long central ledge is at y=191 on floor two.
        return Some((x, y + (191 - anchor.1) - 31));
    }
    best
}

// 25x3 closing on binary masks. A 25-bit sliding window avoids rescanning
// each horizontal neighbourhood. Process vertical neighbours in row order.
fn horizontal(row: &[u8], out: &mut [u8], dilate: bool) {
    const WINDOW: u32 = (1 << 25) - 1;
    let pad = if dilate { 0 } else { 255 };
    let mut bits = if dilate { 0 } else { WINDOW };
    let data = row.iter().copied().chain(std::iter::repeat(pad).take(12));
    for (i, pixel) in data.enumerate() {
        bits = ((bits << 1) | u32::from(pixel != 0)) & WINDOW;
        if i >= 12 {
            let on = if dilate { bits != 0 } else { bits == WINDOW };
            out[i - 12] = if on { 255 } else { 0 };
        }
    }
}

fn vertical(src: &[u8], dst: &mut [u8], width: usize, dilate: bool) {
    let last = src.len() - width;
    for (y, row) in dst.chunks_exact_mut(width).enumerate() {
        let i = y * width;
        let above = &src[i.saturating_sub(width)..][..width];
        let mid = &src[i..][..width];
        let below = &src[(i + width).min(last)..][..width];
        for x in 0..width {
            row[x] = if dilate {
                above[x] | mid[x] | below[x]
            } else {
                above[x] & mid[x] & below[x]
            };
        }
    }
}

fn join_text(mask: &[u8], width: usize) -> Vec<u8> {
    let mut scratch = vec![0; mask.len()];
    let mut output = vec![0; mask.len()];
    for dilate in [true, false] {
        let src = if dilate { mask } else { &output };
        for (row, out) in src.chunks_exact(width).zip(scratch.chunks_exact_mut(width)) {
            horizontal(row, out, dilate);
        }
        vertical(&scratch, &mut output, width, dilate);
    }

    output
}

fn label_blobs(v: &Templates, mask: &[u8], width: usize) -> Vec<Blob> {
    // Player labels can move with the camera, even during a jump. Keep all
    // pixels here so connected components touching the HUD are not split.
    let joined = join_text(mask, width);
    v.blobs(&joined, width as i32, (mask.len() / width) as i32, 0, true)
}

fn dark_ratio(frame: &Frame, region: Region) -> f64 {
    let (mut dark, mut total) = (0, 0);
    for pixel in pixels(frame, region) {
        total += 1;
        dark += usize::from(pixel.iter().all(|&channel| channel < 130));
    }
    if total == 0 {
        0.0
    } else {
        dark as f64 / total as f64
    }
}

fn plate_uniformity(frame: &Frame, (y1, y2, x1, x2): Region) -> f64 {
    let mut flat = 0;
    let mut count = 0;
    for y in y1..y2 {
        let mut row = pixels(frame, (y, y + 1, x1, x2));
        let Some(mut previous) = row.next() else {
            continue;
        };
        for pixel in row {
            count += 1;
            flat += usize::from(
                pixel
                    .iter()
                    .zip(previous)
                    .all(|(&a, &b)| a.abs_diff(b) <= 14),
            );
            previous = pixel;
        }
    }
    if count == 0 {
        0.0
    } else {
        flat as f64 / count as f64
    }
}

fn tracking_bonus(center: Point, previous: Option<Point>) -> f64 {
    previous.map_or(0., |(px, py)| {
        let distance = f64::from((center.0 - px).pow(2) + (center.1 - py).pow(2)).sqrt();
        (1.0 - distance / 240.0).max(0.0) * 0.40
    })
}

// Lava can be red below the player. A mob HP bar forms a horizontal line,
// whereas a title is made of coloured glyphs on both sides above the name.
fn paired_name(frame: &Frame, title: &[u8], x: i32, top: i32, bottom: i32) -> bool {
    let width = frame.width as usize;
    if x < 30 || x + 30 >= frame.width as i32 || top < 30 || bottom + 13 >= frame.height as i32 {
        return false;
    }
    let mut rows = 0;
    for y in top - 29..top - 4 {
        let mid = y as usize * width + x as usize;
        if title[mid - 60.min(x as usize)..mid]
            .iter()
            .filter(|&&c| c != 0)
            .count()
            >= 5
            && title[mid..mid + 60.min(width - x as usize)]
                .iter()
                .filter(|&&c| c != 0)
                .count()
                >= 5
        {
            rows += 1;
        }
    }
    if rows < 7 {
        return false;
    }
    !(bottom..bottom + 13).any(|y| {
        pixels(frame, (y, y + 1, x - 30, x + 30))
            .filter(|p| p[2] > 160 && p[1] < 80 && p[0] < 80)
            .count()
            >= 34
    })
}

// At 960x540 a bright ledge or the stone statue can resemble a one-line
// nameplate. Verify two aligned rows instead. The title can be green or
// blue, and the white name beneath it must have its own dark backing.
// Effects and overlapping monster labels can merge the white name into
// another blob. Anchor on the green title and check the name underneath.
fn titled_name(f: &Frame, neutral: &[u8], marks: &[Point]) -> Option<Point> {
    let w = f.width as usize;
    let mut best = None;
    for row in 190..930 {
        let mut start = None;
        let mut last = 0;
        let mut strokes = 0;
        for (x, p) in f.bgr[row*w*3..(row+1)*w*3].chunks_exact(3).enumerate() {
            if p[1] >= 60 && p[1].saturating_sub(p[2]) >= 12 && p[1].saturating_sub(p[0]) >= 22 {
                start.get_or_insert(x);
                last = x;
                strokes += 1;
                continue;
            }
            // Bridge spaces between words but keep separate titles apart.
            if x < last + 26 { continue; }
            let Some(left) = start.take() else { continue };
            let width = last + 1 - left;
            let cx = (left + last) / 2;
            let ink_width = std::mem::take(&mut strokes);
            if !(120..=190).contains(&width) || ink_width < 88 || !(480..1440).contains(&cx) {
                continue;
            }
            let x = cx as i32;
            let y = row as i32;
            if in_hud((x,y)) || dark_ratio(f, (y-2,y+3,x-55,x+55)) < 0.35 { continue; }
            let mut rows = 0;
            let mut bottom = 0;
            let mut score = 0;
            for r in row+14..row+35 {
                let mid = r*w+cx;
                let ink = |s: &[u8]| s.iter().filter(|&&b| b != 0).count();
                let a = ink(&neutral[mid-42..mid]);
                let b = ink(&neutral[mid..mid+42]);
                if a >= 9 && b >= 9 {
                    rows += 1;
                    score += a+b;
                    bottom = r as i32 + 1;
                } else if rows > 0 { break; }
            }
            if !(5..=17).contains(&rows) || score < rows*30 || in_hud((x,bottom))
                || dark_ratio(f, (bottom-rows as i32-5,bottom-rows as i32,x-36,x+36)) < 0.7
                || marks.iter().any(|&(mx,my)| (mx+50-x).abs() <= 65 && (my+22-bottom).abs() <= 22)
                || enemy_bar(f, (x,bottom), 10) {
                continue;
            }
            if best.is_none_or(|(s,_)| score > s) {
                best = Some((score,(x,bottom)));
            }
        }
    }
    best.map(|(_,p)| p)
}

fn small_plate(v: &Templates, f: &Frame, previous: Option<Point>, marks: &[Point]) -> Option<Point> {
    let w = f.width as usize;
    let neutral: Vec<u8> = f.bgr.chunks_exact(3).map(|p| {
        let low = p[0].min(p[1]).min(p[2]);
        let high = p[0].max(p[1]).max(p[2]);
        if low >= 135 && high - low < 44 { 255 } else { 0 }
    }).collect();
    if let Some(p) = titled_name(f, &neutral, marks) { return Some(p); }
    let mut labels = Vec::new();
    let blobs = label_blobs(v, &neutral, w);
    for b in &blobs {
        let x = b.x + b.w / 2;
        let y = b.y + b.h;
        if !(35..=260).contains(&b.w) || !(9..=24).contains(&b.h)
            || b.area < 120. || b.y < 182 || y >= 960
            || x < 105 || x >= 1815 || in_hud((x, y)) {
            continue;
        }
        let half = (b.w / 2).clamp(18, 42);
        let mut ink_rows = 0;
        for row in b.y..y {
            let start = row as usize * w + (x - half) as usize;
            if neutral[start..start + (half * 2) as usize].iter().filter(|&&n| n != 0).count() >= 9 {
                ink_rows += 1;
            }
        }
        if ink_rows < 8 || dark_ratio(f, (b.y - 5, b.y, x - half, x + half)) < 0.48 {
            continue;
        }
        let mut letters = 0;
        let mut backed = 0;
        for row in b.y - 34..b.y - 2 {
            let mut strokes = [0, 0];
            let mut dark = 0;
            for dx in -61..61 {
                let i = (row as usize * w + (x + dx) as usize) * 3;
                let (blue, green, red) = (f.bgr[i] as i16, f.bgr[i+1] as i16, f.bgr[i+2] as i16);
                if green >= 60 && green - red >= 12
                    && (green - blue >= 22 || blue - green >= 53) {
                    strokes[usize::from(dx >= 0)] += 1;
                }
                dark += i32::from(blue.max(green).max(red) < 132);
            }
            letters += i32::from(strokes[0] >= 5 && strokes[1] >= 5);
            backed += i32::from(dark >= 62);
        }
        // The name can be just above the chat HUD and its guild line
        // inside it. Only use that line to corroborate a coloured title.
        let guild = || blobs.iter().any(|g| {
            (32..=235).contains(&g.w) && (8..=24).contains(&g.h) && g.area >= 105.
                && (g.x + g.w/2 - x).abs() <= 20
                && (19..=33).contains(&(g.y + g.h - y))
                && dark_ratio(f, (g.y - 5, g.y, g.x, g.x+g.w)) >= 0.48
        });
        if (letters >= 7 && backed >= 11) || (letters >= 8 && backed >= 6 && guild()) {
            labels.push((x,y));
        }
    }
    labels.into_iter().min_by_key(|&(x,y)| {
        let (px,py) = previous.unwrap_or((960,650));
        (x-px).abs() + (y-py).abs()
    }).or_else(|| plain_name(f, &neutral, marks))
        .or_else(|| {
            let p = short_bottom_name(f, &neutral, &blobs, marks)?;
            (on_gold_map(v, f) && expanded(v, f)
                && matches!(map_pin(v, f), Some((_, 65..=78)))).then_some(p)
        })
}

// At 540p the letters just above the chat can be only four native pixels
// tall. Keep the normal nine-row minimum elsewhere. A shorter label needs
// its own dark plate and an aligned green title on a separate dark strip.
fn short_bottom_name(f: &Frame, neutral: &[u8], blobs: &[Blob], marks: &[Point]) -> Option<Point> {
    let mut found = None;
    for b in blobs {
        let x = b.x + b.w / 2;
        let y = b.y + b.h;
        if b.h != 8 || !(48..=88).contains(&b.w) || !(480..1440).contains(&x)
            || !BOTTOM_PLATE_Y.contains(&y) || in_hud((x, y))
            || marks.iter().any(|&(mx, my)| (mx + 50 - x).abs() <= 65 && (my + 22 - y).abs() <= 22)
            || enemy_bar(f, (x, y), 10)
            || dark_ratio(f, (b.y - 4, b.y, b.x, b.x + b.w)) < 0.85
            || dark_ratio(f, (y, y + 4, b.x, b.x + b.w)) < 0.80
        {
            continue;
        }
        let dense = (b.y..y).filter(|&r| {
            let mid = r as usize * f.width as usize + x as usize;
            let ink = |s: &[u8]| s.iter().filter(|&&c| c != 0).count();
            ink(&neutral[mid - 32..mid]) >= 12 && ink(&neutral[mid..mid + 32]) >= 12
        }).count();
        if dense < 7 || (y..y + 10).any(|r| {
            pixels(f, (r, r + 1, x - 35, x + 35)).filter(|p| health_pixel(p)).count() >= 8
        }) {
            continue;
        }
        let title = (b.y - 24..b.y - 9).filter(|&r| {
            let mut green = [0, 0];
            let mut dark = 0;
            for (i, p) in pixels(f, (r, r + 1, x - 60, x + 60)).enumerate() {
                if p[1] >= 60 && p[1].saturating_sub(p[2]) >= 12 && p[1].saturating_sub(p[0]) >= 22 {
                    green[usize::from(i >= 60)] += 1;
                }
                dark += usize::from(p.iter().all(|&c| c < 132));
            }
            dark >= 60 && green[0] >= 10 && green[1] >= 10
        }).count();
        if title >= 7 {
            if found.is_some() { return None; }
            found = Some((x, y));
        }
    }
    found
}

// An untitled character can have just one white line. Nearby effects often
// join the name to a sprite in the full connected-component mask. Look for
// dense lettering bounded above and below by the dark edges of its plate.
fn plain_name(f: &Frame, neutral: &[u8], marks: &[Point]) -> Option<Point> {
    let w = f.width as usize;
    let mut candidates = Vec::new();
    let mut last = vec![0u8; w];
    for y in 380..870usize {
        let row = &neutral[y*w..(y+1)*w];
        let mut ink = row[444..516].iter().filter(|&&v| v != 0).count();
        for x in (480..1440usize).step_by(2) {
            let prev = std::mem::replace(&mut last[x], ink as u8);
            let start = ink >= 18 && prev <= 15;
            ink -= usize::from(row[x-36] != 0) + usize::from(row[x-35] != 0);
            ink += usize::from(row[x+36] != 0) + usize::from(row[x+37] != 0);
            if !start { continue; }
            let count = |r: usize, a: usize, b: usize| {
                neutral[r*w+a..r*w+b].iter().filter(|&&v| v != 0).count()
            };
            let second = count(y+1, x-36, x+36);
            if second < 23 { continue; }
            let cx = x as i32;
            let top = y as i32;
            let upper = dark_ratio(f, (top-3, top, cx-36, cx+36));
            if upper < 0.62 { continue; }
            let (mut h, mut dense, mut total, mut margins) = (0usize, 0, 0, 0);
            let mut compact_rows = 0;
            while h < 17 {
                let r = y+h;
                let n = count(r, x-36, x+36);
                if n < 15 { break; }
                dense += usize::from(n >= 32);
                compact_rows += usize::from(n >= 27);
                total += n;
                margins += count(r, x-55, x-41) + count(r, x+41, x+55);
                h += 1;
            }
            let cy = (y+h) as i32;
            let lower = dark_ratio(f, (cy, cy+4, cx-36, cx+36));
            let regular = second >= 30 && upper >= 0.75 && lower >= 0.67
                && (9..=16).contains(&h) && dense >= 8 && total >= h*35 && margins <= h*6;
            // Short unguilded names have no second line. Require the
            // tighter, dark four-sided border instead of a wider text run.
            let compact = (11..=15).contains(&h) && compact_rows >= 8 && total >= h*28
                && dark_ratio(f, (top-3,top,cx-28,cx+28)) >= 0.84
                && dark_ratio(f, (cy,cy+4,cx-28,cx+28)) >= 0.84
                && dark_ratio(f, (top,cy,cx-30,cx-26)) >= 0.66
                && dark_ratio(f, (top,cy,cx+26,cx+30)) >= 0.66;
            if (!regular && !compact) || in_hud((cx,cy))
                || dark_ratio(f, (top,cy,cx-36,cx+36)) < 0.055
                || marks.iter().any(|&(mx,my)| (mx+50-cx).abs() <= 65 && (my+22-cy).abs() <= 22)
                || (cy..cy+14).any(|r| pixels(f, (r,r+1,cx-55,cx+45))
                    .filter(|p| p[2] >= 195 && p[1] < 74 && p[0] < 80).count() > 22)
            {
                continue;
            }
            let score = total as i32 + (216.0*upper + 288.0*lower) as i32 - 4*margins as i32;
            candidates.push((score, (cx,cy)));
        }
    }
    // A second aligned white line is the guild. Distinct plausible names
    // elsewhere on screen need another observation before choosing one.
    let (_, (x,y)) = *candidates.iter().max_by_key(|c| c.0)?;
    if candidates.iter().any(|&(_, (a,b))| (x-a).abs() > 45 || (y-b).abs() > 36) {
        return None;
    }
    candidates.into_iter().filter(|&(_, (_,b))| b <= y-19)
        .max_by_key(|c| c.0).map(|(_,p)| p).or(Some((x,y)))
}

fn player(v: &Templates, frame: &Frame, marks: &[Point], previous: Option<Point>) -> Option<Point> {
    if v.half_ui() {
        if let Some(p) = small_plate(v, frame, previous, marks) {
            return Some(p);
        }
    }
    let (width, height) = (frame.width as usize, frame.height as usize);
    let quest_tracker = v
        .find(
            frame,
            "gold/quest_tracker_icon",
            (205, 290, 0, 65),
            0.85,
            true,
        )
        .is_some();
    let text: Vec<u8> = frame
        .bgr
        .chunks_exact(3)
        .map(|p| {
            let (b, g, r) = (i16::from(p[0]), i16::from(p[1]), i16::from(p[2]));
            if [b, g, r].into_iter().min().unwrap() >= 150
                && (b - g).abs() < 28
                && (g - r).abs() < 28
                && (b - r).abs() < 28
            {
                255
            } else {
                0
            }
        })
        .collect();
    let excluded = |x, y| {
        in_hud((x, y)) || (quest_tracker && (0..380).contains(&x) && (200..490).contains(&y))
    };
    let mut candidates = Vec::new();

    // A title followed by a centered dark nameplate can locate the character
    // even if adjacent monster labels overlap the sides of the name.
    // The title is optional, and no specific title or name is matched.
    let title_mask: Vec<u8> = frame
        .bgr
        .chunks_exact(3)
        .enumerate()
        .map(|(i, p)| {
            let (b, g, r) = (i16::from(p[0]), i16::from(p[1]), i16::from(p[2]));
            let green = (95..=225).contains(&g) && r >= 55 && g - r >= 14 && g - b >= 30;
            let blue = (72..=155).contains(&g) && b >= 155 && g - r >= 25 && b - g >= 62;
            if !green && !blue {
                return 0;
            }
            // Keep the lettering on the nameplate separate from blue skill
            // effects or a green background touching the plate's edges.
            let y = i / width;
            if y < 14 || y + 14 >= height {
                return 0;
            }
            let dark = |row: usize| {
                let start = (row * width + i % width) * 3;
                frame.bgr[start..start + 3].iter().all(|&c| c < 130)
            };
            if (6..=14).any(|dy| dark(y - dy)) && (6..=14).any(|dy| dark(y + dy)) {
                255
            } else {
                0
            }
        })
        .collect();
    for b in label_blobs(v, &title_mask, width) {
        let x = b.x + b.w / 2;
        let end = b.y + b.h;
        if !(30..=300).contains(&b.w)
            || !(8..=24).contains(&b.h)
            || b.area < 100.
            || x < 30
            || x >= frame.width as i32 - 30
            || end + 25 >= frame.height as i32
            || excluded(x, b.y)
        {
            continue;
        }
        if dark_ratio(frame, (b.y - 3, b.y, b.x, b.x + b.w)) < 0.50
            || dark_ratio(frame, (b.y, end, b.x, b.x + b.w)) < 0.30
        {
            continue;
        }
        // Look for bright neutral lettering below the center of the title in
        // a narrow strip so that neighbouring enemies do not merge into it.
        let rows: Vec<i32> = (end + 2..end + 25)
            .filter(|&y| {
                let start = y as usize * width + (x - 15) as usize;
                text[start..start + 30].iter().filter(|&&p| p != 0).count() >= 4
            })
            .collect();
        let (Some(&top), Some(&bottom)) = (rows.first(), rows.last()) else {
            continue;
        };
        if !(8..=21).contains(&(bottom - top + 1))
            || rows.len() < 8
            || dark_ratio(frame, (top, bottom + 1, x - 15, x + 15)) < 0.22
            || dark_ratio(frame, (bottom + 1, bottom + 4, x - 15, x + 15)) < 0.55
            || !paired_name(frame, &title_mask, x, top, bottom + 1)
                && color_ratio(v, frame, (bottom + 1, bottom + 12, x - 15, x + 15), |p| {
                    red(p, 150, 150)
                }) > 0.20
        {
            continue;
        }
        let p = (x, bottom + 1);
        candidates.push((p, 1.7 + tracking_bonus(p, previous)));
    }

    for b in label_blobs(v, &text, width) {
        if !(12..=300).contains(&b.w) || !(8..=28).contains(&b.h) || b.area < 65. {
            continue;
        }
        let center = (b.x + b.w / 2, b.y + b.h);
        if excluded(center.0, b.y)
            || marks.iter().any(|&(x, y)| {
                (b.x - 8..=b.x + 34).contains(&x) && (b.y - 8..=b.y + 10).contains(&y)
            })
        {
            continue;
        }
        let (mut gray, mut dark) = (0, 0);
        for y in b.y as usize..(b.y + b.h) as usize {
            for x in b.x as usize..(b.x + b.w) as usize {
                let i = y * width + x;
                gray += usize::from(text[i] != 0);
                dark += usize::from(frame.bgr[i * 3..i * 3 + 3].iter().all(|&p| p < 125));
            }
        }
        let size = (b.w * b.h) as f64;
        let gray_ratio = gray as f64 / size;
        if gray_ratio < 0.13 || dark as f64 / size < 0.22 {
            continue;
        }
        // Player names are rendered on a dark backing plate. Check its top
        // and bottom edges, regardless of the letters or character class.
        let plate_edge = |y1, y2| dark_ratio(frame, (y1, y2, b.x, b.x + b.w));
        let top = plate_edge(b.y - 3, b.y);
        let bottom = plate_edge(center.1, center.1 + 3);
        if top < 0.55 || bottom < 0.55 {
            continue;
        }
        let uniformity = (plate_uniformity(frame, (b.y - 3, b.y, b.x, b.x + b.w))
            + plate_uniformity(frame, (center.1, center.1 + 3, b.x, b.x + b.w)))
            / 2.0;
        let supported = paired_name(frame, &title_mask, center.0, b.y, center.1);
        if uniformity < 0.72 && !supported {
            continue;
        }
        // A visible red HP strip beneath a name is extra evidence of a mob.
        // The level-prefix template remains the primary monster detector.
        let health = (center.1, center.1 + 13, b.x - 6, b.x + b.w + 6);

        if !supported && color_ratio(v, frame, health, |p| red(p, 150, 150)) > 0.20 {
            continue;
        }
        // A character title in green, when present, helps choose the player
        // name over other gray text during the initial observation.
        let title = (b.y - 28, b.y - 3, center.0 - 85, center.0 + 85);
        let title_bonus = color_ratio(v, frame, title, |p| {
            in_range(p, [34, 85, 95], [78, 255, 255])
        });
        let plate_score = (top + bottom) / 2.0;
        let score =
            gray_ratio * 0.5 + plate_score * 0.4 + uniformity * 0.55 + title_bonus.min(0.12) * 3.0;
        if supported || (!v.half_ui() && score >= 1.05) {
            candidates.push((
                center,
                score + if supported { 0.65 } else { 0.0 } + tracking_bonus(center, previous),
            ));
        }
    }
    candidates.retain(|&(p, _)| !in_hud(p));
    candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (position, score) = *candidates.first()?;
    // Two similarly plausible labels may belong to other players or mobs.
    // With no reliable location, leave movement decisions to the next frame.
    if candidates.iter().skip(1).any(|&(other, value)| {
        score - value < 0.09
            && ((position.0 - other.0).abs() > 60 || (position.1 - other.1).abs() > 28)
    }) {
        return None;
    }
    Some(position)
}

fn gold_field(v: &Templates, frame: &Frame) -> bool {
    // During the entry countdown, the exit icon is hidden. The jump
    // control stays visible even with the disabled AUTO label in combat.
    if v.find(frame, "gold/inside_exit", (0, 82, 1660, 1785), 0.90, false).is_some() {
        return true;
    }
    v.find(frame, "gold/field_jump", (947, 1066, 1780, 1916), 0.90, true).is_some()
        && (hp_ratio(v, frame) >= 0.025
            || color_ratio(v, frame, (40, 60, 80, 300), |p| {
                in_range(p, [95, 100, 110], [135, 255, 255])
            }) > 0.10)
}

fn hp_ratio(v: &Templates, frame: &Frame) -> f64 {
    if v.half_ui() {
        // The white numbers obscure a large part of the red fill. Estimate
        // its length on both edges instead of subtracting those letters.
        // The floating controller may cover the first 24 pixels.
        const WIDTH: usize = 206;
        let mut lengths = [20, 21, 22, 34, 35, 36].map(|y| {
            let mut end = 0;
            let mut hits = 0;
            for (i, p) in pixels(frame, (y, y + 1, 80, 80 + WIDTH as i32)).enumerate() {
                if p[2] >= 170 && p[2].saturating_sub(p[0].max(p[1])) >= 95
                    && p[0].abs_diff(p[1]) <= 36
                {
                    end = i + 1;
                    hits += 1;
                } else if (end == 0 && i >= 28) || (end != 0 && i >= end + 6) {
                    break;
                }
            }
            if hits >= 4 { end } else { 0 }
        });
        lengths.sort_unstable();
        return (lengths[2] + lengths[3]) as f64 / (2 * WIDTH) as f64;
    }
    color_ratio(v, frame, (20, 37, 80, 300), |p| red(p, 110, 100))
}

struct Observation {
    mobs: Vec<Point>,
    player: Option<Point>,
    marker: Option<Point>,
    cleared: bool,
}

// The player's name is above the monster HP baseline. On slopes a monster
// beside the player can be over 90 pixels lower, even on the same platform.
fn platform_range(pin: Option<Point>) -> std::ops::RangeInclusive<i32> {
    // The two staircases have three connected steps. The outside step
    // can put a same-floor bar 150px below the name on the centre step.
    match pin.map(|p| floor_band(p.1)) {
        Some(1 | 2) => -125..=180,
        _ => -SAME_FLOOR..=124,
    }
}

#[derive(Default)]
struct ClearWindow {
    anchor: Option<(Point, Point)>,
    frames: u32,
    across_frames: u32,
    below: u32,
    no_lower: u32,
    lower_target: Option<Point>,
    consistent: u32,
}

impl ClearWindow {
    // Only count clear views of one stationary position. The second sample
    // at the launch pad must also pass the full enemy check.
    fn observe(&mut self, pin: Point, player: Point, mobs: &[Point]) -> bool {
        if !self.anchor.is_some_and(|(p, a)| {
            floor_band(p.1) == floor_band(pin.1)
                && (p.0 - pin.0).abs() <= 4 && (p.1 - pin.1).abs() <= 3
                && (a.0 - player.0).abs() <= 36 && (a.1 - player.1).abs() <= 25
        }) {
            *self = Self { anchor: Some((pin, player)), ..Self::default() };
        }
        self.frames += 1;
        let lower_edge = *platform_range(Some(pin)).end();
        let below = mobs.iter().copied()
            .filter(|&(_, y)| (lower_edge+1..=400).contains(&(y - player.1)))
            .min_by_key(|&(x, _)| x.abs_diff(player.0));
        self.below = if below.is_some() { self.below + 1 } else { 0 };
        self.no_lower = if below.is_none() { self.no_lower + 1 } else { 0 };
        self.consistent = match (self.lower_target, below) {
            (Some(a), Some(b)) if a.0.abs_diff(b.0) <= 65 && a.1.abs_diff(b.1) <= 28 =>
                self.consistent + 1,
            (_, Some(_)) => 1,
            _ => 0,
        };
        self.lower_target = below;
        self.frames >= CLEAR_FRAMES && self.below != 1
    }
}

fn enemy_bar(frame: &Frame, (x, y): Point, depth: i32) -> bool {
    if x < 60 || x > 1810 || !(52..=1022).contains(&y) {
        return false;
    }
    let bar = |p: &[u8]| {
        p[2] > 190 && p[1] < 145 && p[0] < 155
            && p[2] - p[1] > 90 && p[1].abs_diff(p[0]) < 32
    };
    (y + 2..y + depth).any(|r| {
        (r..r + 2).all(|row| {
            pixels(frame, (row, row + 1, x - 60, x - 36)).filter(|p| bar(p)).count() >= 8
                && pixels(frame, (row, row + 1, x - 70, x - 60)).filter(|p| bar(p)).count() < 3
        })
    })
}

fn health_pixel(p: &[u8]) -> bool {
    p[2] >= 155 && p[1] < 90 && p[0] < 105
        && p[2] - p[1] >= 112 && p[1].abs_diff(p[0]) < 32
}

// A 540p level prefix is only a few pixels high. Find the thin, horizontal
// health bar first and verify the text immediately above it. A skill effect
// or lava can contain red pixels but usually continues well past the bar.
fn small_enemies(frame: &Frame) -> Vec<Point> {
    let w = frame.width as usize;
    let mut candidates = Vec::new();
    for y in 32..frame.height as usize - 10 {
        let mut start = 0;
        for (x, p) in frame.bgr[y*w*3..(y+1)*w*3].chunks_exact(3).enumerate() {
            if health_pixel(p) { continue; }
            let left = start;
            start = x+1;
            let width = x-left;
            if !(3..=245).contains(&width) || left < 2 || left + 105 >= w {
                continue;
            }
            let point = (left as i32 + 55, y as i32 - 4);
            // The strip above the first skill button can contain a real
            // plate on the right ledge. The AUTO icon is farther right.
            let above_skills = (1450..=1575).contains(&point.0) && (640..=738).contains(&point.1);
            if in_hud(point) && !above_skills { continue; }
            let n = width.min(60);
            let filled = |row: usize| {
                let i = row*w + left;
                frame.bgr[i*3..(i+n)*3].chunks_exact(3).filter(|p| health_pixel(p)).count()
            };
            let core = |row: usize| {
                let i = row*w + left;
                frame.bgr[i*3..(i+n)*3].chunks_exact(3)
                    .filter(|p| p[2] >= 195 && p[2].saturating_sub(p[1]) >= 150 && p[0] < 80).count()
            };
            // Dim lava can touch the bottom of a real bar. Only count
            // its saturated core when checking vertical thickness.
            if filled(y+1)*4 < n*3 || core(y-3)*4 > n || core(y+8)*4 > n
                || !(y..=y+3).any(|row| core(row)*2 >= n) {
                continue;
            }
            if !mob_plate(frame, point) { continue; }
            let mut rows = 0;
            let mut thirds = [0; 3];
            let mut dark = 0;
            for row in y-24..y-5 {
                let i = row*w + left + 5;
                let mut letters = 0;
                for (col,p) in frame.bgr[i*3..(i+95)*3].chunks_exact(3).enumerate() {
                    let lo = p[0].min(p[1]).min(p[2]);
                    let hi = p[0].max(p[1]).max(p[2]);
                    dark += usize::from(hi < 136);
                    if lo >= 142 && hi - lo <= 48 {
                        letters += 1;
                        thirds[col/32] += 1;
                    }
                }
                rows += usize::from(letters >= 9);
            }
            // A broken bar can leave a second fragment under the tail of
            // the same name. Check for text across the plate, not one end.
            let spread = thirds.iter().filter(|&&n| n >= 20).count() >= 2;
            let confirmed = match width {
                3..=4 => (9..=14).contains(&rows) && filled(y+2) >= n-1
                    && dark >= 1050 && thirds.iter().all(|&n| n >= 80),
                5..=17 => rows >= 9 && dark >= 800 && thirds.iter().all(|&n| n >= 50),
                _ => rows >= 7 && spread,
            };
            if confirmed {
                candidates.push((width, point));
            }
        }
    }
    candidates.sort_unstable_by(|a,b| b.0.cmp(&a.0));
    let mut result: Vec<Point> = Vec::new();
    for (_, p) in candidates {
        if result.iter().all(|&(x,y)| (p.0-x).abs() >= 50 || (p.1-y).abs() >= 12) {
            result.push(p);
        }
    }
    result
}

// At 540p a guild tag can match the level prefix. Only suppress the
// aligned lower line of the player label, never a confirmed enemy HP bar.
fn remove_guild_tag(frame: &Frame, obs: &mut Observation) {
    let Some((px, py)) = obs.player else { return };
    // The lava below the tag also passes a red-pixel check at +8..14.
    // Only the strip immediately below the letters can be a health bar.
    obs.mobs.retain(|&(x, y)| {
        (px - x).abs() > 32 || !(22..=38).contains(&(y - py)) || enemy_bar(frame, (x, y), 7)
            // small_enemies has verified the letters and bar shape. Preserve a
            // nearly empty bar even if it lines up exactly with the guild tag.
            || (y + 4..=y + 6).all(|r| {
                let run = pixels(frame, (r, r + 1, x - 55, x - 46))
                    .take_while(|p| health_pixel(p)).count();
                (2..=7).contains(&run)
            })
    });
}

fn observe(v: &Templates, frame: &Frame, previous: Option<Point>) -> Result<Observation> {
    ensure!(landscape(frame), "ดันทองต้องใช้ภาพ 1920×1080 หรือ 960×540");
    if dungeon_cleared(frame) {
        return Ok(Observation {
            mobs: vec![],
            player: None,
            marker: None,
            cleared: true,
        });
    }
    if v.half_ui() {
        let mobs = small_enemies(frame);
        let marks: Vec<_> = mobs.iter().map(|&(x,y)| (x-50, y-22)).collect();
        let player = player(v, frame, &marks, previous).filter(|&(x,y)| {
            mobs.iter().all(|&(mx,my)| (mx-x).abs() > 40 || (my-y).abs() > 18)
        });
        return Ok(Observation { mobs, player, marker: map_pin(v, frame), cleared: false });
    }
    let mut marks = level_marks(v, frame)?;
    // Bright effects can wash out the level prefix. Only accept weaker
    // matches if a thin red health strip corroborates the nameplate.
    // A clear nameplate upstairs must not suppress weak matches next to the player.
    {
        for key in ["gold/lv_native", "gold/lv_prefix"] {
            let t = v.get(key).context("missing gold level template")?;
            for (_, (cx, cy)) in level_hits(v, frame, t, 0.50) {
                let x = cx - t.width as i32 / 2;
                let y = cy - t.height as i32 / 2;
                if x < 10 || x > 1760 || y < 30 || y > 1000 || in_hud((x+50,y+22)) {
                    continue;
                }
                // A nearly defeated mob may have just 10 coloured pixels
                // remaining. Require a left-aligned start and two matching rows.
                let strip = enemy_bar(frame, (x + 50, y + 22), 14);
                if strip && mob_plate(frame, (x+50,y+22)) && marks.iter()
                    .all(|&(mx,my)| (mx-x).abs() >= 25 || (my-y).abs() >= 10) {
                    marks.push((x,y));
                }
            }
        }
    }
    let mobs = marks
        .iter()
        .map(|&(x, y)| (x + 50, y + 22))
        .filter(|&p| !in_hud(p) && mob_plate(frame, p))
        .collect();
    Ok(Observation {
        mobs,
        player: player(v, frame, &marks, previous),
        marker: map_pin(v, frame),
        cleared: false,
    })
}

// The bright lava shows through the player's name and guild plates.
// Require two aligned rows of neutral lettering with dark backing, and
// use the upper row for floor comparisons. Never target the guild tag.
fn stacked_player(v: &Templates, frame: &Frame) -> Option<Point> {
    let mask: Vec<u8> = frame.bgr.chunks_exact(3).map(|p| {
        let low = p[0].min(p[1]).min(p[2]);
        let high = p[0].max(p[1]).max(p[2]);
        if low >= 145 && high - low < 32 { 255 } else { 0 }
    }).collect();
    let labels: Vec<_> = label_blobs(v, &mask, frame.width as usize)
        .into_iter()
        .filter(|b| (42..=245).contains(&b.w) && (10..=24).contains(&b.h)
            && b.area >= 150. && b.y > 175 && b.y < 940
            && b.x > 55 && b.x+b.w < 1860 && !in_hud((b.x+b.w/2,b.y))
            && dark_ratio(frame,(b.y,b.y+b.h,b.x,b.x+b.w)) > 0.25)
        .map(|b| (b.x+b.w/2,b.y+b.h))
        .collect();
    labels.iter().copied().filter(|&(x,y)| {
        labels.iter().any(|&(gx,gy)| (gx-x).abs() <= 30 && (22..=38).contains(&(gy-y)))
    }).min_by_key(|&(x,y)| (x-960).abs() + (y-640).abs())
}

// A short single-line plate can be too narrow to distinguish from a
// partial monster label. Keep its own lettering from the pre-entry frame.
// Only use a centred plate with dark borders and visible neutral text.
fn name_reference(frame: &Frame) -> Option<Frame> {
    if (frame.width, frame.height) != (1920, 1080) { return None; }
    let ink = |p: &&[u8]| {
        let lo = p[0].min(p[1]).min(p[2]);
        lo >= 135 && p[0].max(p[1]).max(p[2]) - lo < 44
    };
    let letters = pixels(frame, (650, 666, 934, 986)).filter(ink).count();
    let sides = pixels(frame, (650, 666, 927, 934)).filter(ink).count()
        + pixels(frame, (650, 666, 986, 993)).filter(ink).count();
    ((280..=540).contains(&letters) && sides < 18
        && dark_ratio(frame, (646, 650, 934, 986)) > 0.80
        && dark_ratio(frame, (666, 670, 934, 986)) > 0.80)
        .then(|| crop(frame, (646, 670, 932, 988)))
}

fn locate_name(v: &Templates, f: &Frame, plate: &Frame, pin: Point) -> Option<Point> {
    // Search only legal centres on the bottom floor. Rejecting a winner
    // on the skill buttons afterwards would hide the real runner-up.
    let area = if pin.1 >= 65 { (655, 866, 340, 1449 + plate.width as i32 / 2) } else { (312, 880, 340, 1580) };
    let (score, (x,y)) = v.best(f, plate, area, true)?;
    let p = (x, y + 7);
    (score >= 0.76 && !in_hud(p)).then_some(p)
}

#[derive(Default)]
pub struct Tracker {
    map: pin_track::Track,
    plate: Option<Frame>,
    last: Option<Point>,
    marker: Option<Point>,
    misses: u8,
    pending: Option<Point>,
    finisher: finisher::Guard,
}

// On 960x540 the bottom floor nameplate can reach y=853..854 in
// normalized coordinates. The chat overlay starts at y=862.
const BOTTOM_PLATE_Y: std::ops::Range<i32> = 680..862;

impl Tracker {
    // Called only after locating the player and checking the expanded map.
    // The fallback never overrides a reachable enemy with a real red bar.
    fn finish_check(&mut self, f: &Frame, half: Option<&Templates>, pin: Point, player: Point, mobs: &[Point]) -> finisher::Decision {
        let range = platform_range(Some(pin));
        if half.is_none() || mobs.iter().any(|&(x, y)| {
            range.contains(&(y - player.1)) && !Survey::across(pin, x - player.0)
        }) {
            self.finisher = finisher::Guard::default();
            return finisher::Decision::None;
        }
        let target = finisher::detect(f, pin, player)
            .or_else(|| finisher::dark_plate(half?, f, pin, player));
        self.finisher.observe(pin, target)
    }

    fn update(&mut self, v: &Templates, frame: &Frame, obs: &mut Observation) -> Result<bool> {
        // A bad seed can stick to the stationary HUD while the pin moves.
        let plausible = |p: Point| !in_hud(p)
            && (!v.half_ui() || !matches!(obs.marker, Some((_, 65..))) || BOTTOM_PLATE_Y.contains(&p.1));
        obs.player = obs.player.filter(|&p| plausible(p));
        let hint = self.last.map(|(x, y)| {
            let delta = self.marker.zip(obs.marker).map_or(0, |(a, b)| b.0 - a.0);
            (x + (f64::from(delta) * MAP_SCALE).round() as i32, y)
        });
        if let (Some(plate), Some((x, y))) = (&self.plate, hint) {
            // Search around the predicted label, not the entire scene. A scrolling
            // camera can leave the label stationary even while the map pin moves.
            let r = (
                (y - 245).max(150),
                (y + 245).min(1000),
                (x - 305).max(75),
                (x + 305).min(1840),
            );
            if r.1 - r.0 > plate.height as i32 && r.3 - r.2 > plate.width as i32 {
                if let Some((score, (cx, cy))) = v.best(frame, plate, r, true) {
                    let p = (cx, cy + 10);
                    if score >= 0.82
                        && plausible(p)
                        && !obs
                            .mobs
                            .iter()
                            .any(|&(mx, my)| (mx - cx).abs() < 48 && (my - p.1).abs() < 23)
                    {
                        obs.player = Some(p);
                    }
                }
            }
        }
        if let (Some((x, y)), Some((px, py))) = (obs.player, hint) {
            if (x - px).abs() > 305 || (y - py).abs() > 245 {
                obs.player = None;
            }
        }
        let mut recovered = false;
        if self.misses >= 2 && obs.player.is_none() && obs.marker.is_some() && !obs.cleared {
            // Prefer the camera centre over distant monster labels on lava.
            let backup = original::detect(v, frame, self.pending.or(Some((960, 640))))?;
            let candidate = stacked_player(v, frame).or(backup.player).filter(|&(x, y)| {
                plausible((x, y)) && !obs.mobs.iter().chain(&backup.mobs)
                    .any(|&(mx, my)| (-65..=110).contains(&(x-mx)) && (my-y).abs() < 28)
            });
            if let (Some((x,y)), Some((cx,cy))) = (self.pending, candidate) {
                if (cx-x).abs() <= 48 && (cy-y).abs() <= 24 {
                    obs.player = candidate;
                    self.plate = None;
                    recovered = true;
                }
            }
            self.pending = candidate;
            for mob in backup.mobs.into_iter().filter(|_| !v.half_ui()) {
                if obs.mobs.iter().all(|&(x,y)| (x-mob.0).abs() > 45 || (y-mob.1).abs() > 25) {
                    obs.mobs.push(mob);
                }
            }
        } else {
            self.pending = None;
        }
        if let Some((x, y)) = obs.player {
            self.pending = None;
            if self.plate.is_none() && x > 50 && x < 1870 && y > 25 {
                self.plate = Some(crop(frame, (y - 22, y + 2, x - 39, x + 39)));
            }
            self.last = obs.player;
            self.marker = obs.marker;
            self.misses = 0;
        } else {
            self.misses = self.misses.saturating_add(1);
            if self.misses >= 4 {
                self.plate = None;
                self.last = None;
                self.marker = None;
            }
        }
        if v.half_ui() {
            remove_guild_tag(frame, obs);
        }
        Ok(recovered)
    }
}

// Floor values are relative to the minimap ledge, not screen coordinates.
// Cross the split ledges on bands 1 and 4 via the continuous floor below.
const LEFT: f64 = 145.;
const RIGHT: f64 = 208.;
// Land away from the middle gap even if the character drifts during takeoff.
const BOTTOM_PADS: [f64; 2] = [128., 225.];
fn floor_band(y: i32) -> usize {
    match y {
        58.. => 0,
        // Floor 2's outer stairs reach y=20 (x=73). Walking back to the
        // inner step must not look like a fall from the floor above.
        18..=57 => 1,
        -28..=17 => 2,
        -60..=-29 => 3,
        -91..=-61 => 4,
        _ => 5,
    }
}
fn side(x: i32) -> usize {
    usize::from(x >= 175)
}
fn point_for(side: usize) -> f64 {
    [LEFT, RIGHT][side]
}

// A flying enemy can dip below the stairs on floor 3, then rise back into
// attack range. Only reconsider a previously completed sweep of floor 2.
struct LowerRecheck {
    pin: Point,
    offset: Point,
    seen: Instant,
    engaged: bool,
}

impl LowerRecheck {
    fn candidate(pin: Point, player: Point, target: Point) -> Option<Self> {
        // On the raised middle stair the same flying mob appears lower
        // relative to the player. Compare its height to floor 3 at pin y=0
        // as well as the current step. Never widen actual attack range.
        let offset = (target.0 - player.0, target.1 - player.1);
        let at_base = offset.1 + pin.1 * pin_track::PIXELS_PER_PIN_Y;
        let edge = *platform_range(Some(pin)).end();
        (floor_band(pin.1) == 2 && offset.1 > edge && offset.1 <= 260 && at_base <= edge)
            .then(|| Self { pin, offset, seen: Instant::now(), engaged: false })
    }

    fn projected(&self, pin: Point, player: Point) -> Point {
        (player.0 + self.offset.0 + (self.pin.0 - pin.0) * pin_track::PIXELS_PER_PIN_X,
         player.1 + self.offset.1 + (self.pin.1 - pin.1) * pin_track::PIXELS_PER_PIN_Y)
    }

    fn direct_attack(&mut self, pin: Point, player: Point, mob: Point) {
        if floor_band(pin.1) == 2 && self.seen.elapsed() <= Duration::from_secs(2)
            && self.projected(pin, player).0.abs_diff(mob.0) <= 80
            && (0..=*platform_range(Some(pin)).end()).contains(&(mob.1 - player.1))
        {
            self.engaged = true;
        }
    }

    fn visible_again(&self, pin: Point, player: Point) -> bool {
        let p = self.projected(pin, player);
        self.engaged && self.pin.0.abs_diff(pin.0) <= 16 && self.pin.1.abs_diff(pin.1) <= 3
            && (160..=1760).contains(&p.0) && (180..=965).contains(&p.1) && !in_hud(p)
    }
}

#[derive(Default)]
struct Survey {
    seen: [[bool; 2]; 6],
    // A cleared summit without a victory can mean a missed enemy below
    // the split platforms. Do not bounce back up at the floor 4 pads.
    search_lower: bool,
    upper_empty: Option<Instant>,
    bottom_sample: Option<(Point, u8)>,
    // Only both ends of a completed sweep can enter this cache.
    cleared: [bool; 6],
    pending_walk: Option<(Point, f64)>,
    cross_to: Option<usize>,
    // A lower monster can scroll offscreen en route to the second end or pad.
    return_from: Option<usize>,
    recheck: Option<LowerRecheck>,
    previous: Option<Point>,
    stalled: u8,
}
#[derive(Debug, PartialEq)]
enum Route {
    Walk(f64),
    Jump(bool),
}
impl Survey {
    // Only verified upper platforms can start the timer. It is independent
    // of reaching both sweep endpoints, which can be blocked by an edge.
    fn upper_timeout(&mut self, pin: Point, empty: bool, now: Instant) -> bool {
        if self.search_lower || floor_band(pin.1) < 4 || !empty {
            self.upper_empty = None;
            return false;
        }
        let since = *self.upper_empty.get_or_insert(now);
        if now.duration_since(since) < UPPER_WAIT {
            return false;
        }
        self.descend();
        true
    }

    fn descend(&mut self) {
        *self = Self { search_lower: true, ..Self::default() };
    }

    fn missed_jump(&mut self) {
        *self = Self {
            search_lower: self.search_lower,
            return_from: self.return_from,
            ..Self::default()
        };
    }

    // A natural drop or a temporarily obscured landing can bypass JumpCheck.
    // Require four steady floor-one observations before resuming the sweep.
    fn bottom_recovered(&mut self, p: Point) -> bool {
        if !self.search_lower || floor_band(p.1) != 0 {
            self.bottom_sample = None;
            return false;
        }
        let (first, count) = self.bottom_sample
            .filter(|(q, _)| q.1.abs_diff(p.1) <= 3 && q.0.abs_diff(p.0) <= 4)
            .unwrap_or((p, 0));
        self.bottom_sample = Some((first, count + 1));
        if count + 1 < 4 {
            return false;
        }
        self.landed(p);
        true
    }

    // Only the next ledge matters. A monster two floors higher must not
    // send us back across the gap we just cleared.
    fn aim_above(&mut self, pin: Point, (px, py): Point, mobs: &[Point]) {
        if self.cross_to.is_some() || !matches!(floor_band(pin.1), 0 | 3) { return; }
        let nearest = mobs.iter()
            .filter(|&&(_, y)| (125..=310).contains(&(py-y)))
            .min_by_key(|&&(x, _)| (x-px).abs());
        if let Some(&(x, _)) = nearest {
            let dest = side(pin.0 + ((x-px) as f64 / MAP_SCALE).round() as i32);
            self.cross_to = Some(dest);
        }
    }
    // On the split ledge the nearest label in screen space can be across
    // the gap. Prefer reachable enemies, then cross via the floor below.
    fn across(p: Point, dx: i32) -> bool {
        if !matches!(floor_band(p.1), 1 | 4) || dx.abs() <= 160 {
            return false;
        }
        // On floor 2 the outer steps can be far from a monster at the
        // inner end of the same ledge. Use the observed label spacing,
        // retaining the conservative crossing test near the central gap.
        if floor_band(p.1) == 1 {
            let projected = p.0 + dx / pin_track::PIXELS_PER_PIN_X;
            if (p.0 < 175 && projected <= 152) || (p.0 >= 175 && projected >= 198) {
                return false;
            }
        }
        let enemy = p.0 as f64 + dx as f64 / MAP_SCALE;
        side(p.0) != side(enemy.round() as i32)
    }
    fn enemy(&mut self, pin: Point, dx: i32) {
        let band = floor_band(pin.1);
        let enemy_side = if matches!(band, 1 | 4) {
            side(pin.0) ^ usize::from(Self::across(pin, dx))
        } else {
            side(pin.0 + (f64::from(dx) / MAP_SCALE).round() as i32)
        };
        self.seen[band][enemy_side] = false;
        self.cleared[band] = false;
    }
    // The only shortened check is a planned transfer between the two
    // halves of floor 2 via the already cleared interior of floor 1.
    fn bottom_transfer(&self, pin: Point) -> bool {
        floor_band(pin.1) == 0 && footing::fast_lane(pin)
            && self.cleared[0] && self.seen[0] == [true; 2]
            && self.return_from.is_none()
            && self.cross_to.is_some_and(|dest| {
                self.seen[1][1 - dest] && !self.seen[1][dest]
            })
    }
    fn transfer_ready(&self, pin: Point, window: &ClearWindow, scan_floor: bool) -> bool {
        !scan_floor && self.bottom_transfer(pin) && window.below == 0
            && window.frames >= CROSSING_FRAMES
    }
    fn clear_view(&mut self, window: &mut ClearWindow, pin: Point, player: Point, mobs: &[Point]) -> bool {
        let ready = window.observe(pin, player, mobs);
        let band = floor_band(pin.1);
        if matches!(band, 1 | 4) {
            // Only an already checked side needs confirmation. A moving
            // monster can change coordinates, but it must stay across the
            // same gap for successive observations from this viewpoint.
            let other = 1 - side(pin.0);
            let range = platform_range(Some(pin));
            if self.seen[band][other] && mobs.iter().any(|&(x, y)| {
                range.contains(&(y - player.1)) && Self::across(pin, x - player.0)
            }) {
                window.across_frames += 1;
                if window.across_frames >= REOPEN_FRAMES {
                    self.seen[band][other] = false;
                    self.cleared[band] = false;
                }
            } else {
                window.across_frames = 0;
            }
        }
        if band > 0 {
            if self.cleared[band - 1] {
                // Do not carry a transient lower label all the way to the
                // far pad. A persistent target can reopen a cleared floor.
                if window.consistent >= CLEAR_FRAMES {
                    if band == 2 && self.seen[1] == [true; 2] {
                        self.recheck = window.lower_target
                            .and_then(|target| LowerRecheck::candidate(pin, player, target));
                    }
                    self.return_from = Some(band);
                    self.cleared[band - 1] = false;
                    self.seen[band - 1] = [false; 2];
                }
            } else if window.below >= 2 {
                self.return_from = Some(band);
                // A second sustained sighting after combat is independent
                // evidence. Keep the return even if we walk out of view.
                if self.recheck.as_ref().is_some_and(|r| r.engaged) {
                    self.recheck = None;
                }
            } else if band == 2 && self.return_from == Some(2) && window.no_lower >= CLEAR_FRAMES
                && self.recheck.as_ref().is_some_and(|r| r.visible_again(pin, player))
            {
                // Restore only the sweep invalidated by this sighting. The
                // normal current-floor sweep and launch checks still apply.
                self.cleared[1] = true;
                self.seen[1] = [true; 2];
                self.return_from = None;
                self.recheck = None;
            }
        }
        // A fresh sighting just before takeoff must also be resolved.
        ready && !(1..REOPEN_FRAMES).contains(&window.across_frames)
    }
    fn next_step(&mut self, p: Point, player: Point, mobs: &[Point]) -> Route {
        let band = floor_band(p.1);
        // The caller still checks all visible enemies, a fresh clear window,
        // footing and landing on each floor. Do not mark skipped floors clear.
        if self.search_lower && band > 0 {
            return Route::Jump(false);
        }
        // No upper target, empty frame or planned crossing may bypass a sweep.
        if let Some(target) = self.scan(p) {
            if matches!(band, 1 | 4) && side(p.0) != side(target as i32) {
                self.cross_to = Some(side(target as i32));
                return Route::Jump(false);
            }
            return Route::Walk(target);
        }
        self.cleared[band] = true;
        if band == 5 || self.return_from == Some(band) {
            if band == 5 {
                // The next tick must continue down even if the first one
                // only moved to the launch pad.
                self.descend();
            }
            self.cross_to = None;
            return Route::Jump(false);
        }
        self.aim_above(p, player, mobs);
        if let Some(dest) = self.cross_to.filter(|_| matches!(band, 0 | 3)) {
            if side(p.0) != dest {
                return Route::Walk(point_for(dest));
            }
        }
        Route::Jump(true)
    }
    fn scan(&mut self, p: Point) -> Option<f64> {
        let band = floor_band(p.1);
        let row = &mut self.seen[band];
        let ends = if matches!(band, 0 | 2) { BOTTOM_SWEEP } else { [LEFT, RIGHT] };
        let x = f64::from(p.0);
        if x <= ends[0] + JUMP_TOLERANCE {
            row[0] = true;
        }
        if x >= ends[1] - JUMP_TOLERANCE {
            row[1] = true;
        }
        if !row[0] || !row[1] {
            let dest = if row[0] { 1 } else if row[1] { 0 } else { side(p.0) };
            return Some(ends[dest]);
        }
        None
    }
    fn landed(&mut self, pin: Point) {
        let band = floor_band(pin.1);
        if self.search_lower && band == 0 {
            *self = Self::default();
            return;
        }
        self.recheck = None;
        self.pending_walk = None;
        if self.return_from.is_some_and(|from| band < from) {
            self.return_from = None;
        }
        if matches!(band, 1 | 4) && self.cross_to == Some(side(pin.0)) {
            // Preserve the other ledge, which was checked before dropping.
            self.seen[band][side(pin.0)] = false;
            self.cross_to = None;
        } else if !self.cleared[band] && (!matches!(band, 0 | 3) || self.cross_to.is_none()) {
            self.rescan(pin);
        }
        self.previous = None;
        self.stalled = 0;
    }
    fn rescan(&mut self, pin: Point) {
        let band = floor_band(pin.1);
        self.cleared[band] = false;
        self.pending_walk = None;
        if matches!(band, 1 | 4) {
            self.seen[band][side(pin.0)] = false;
        } else {
            self.seen[band] = [false; 2];
        }
        self.previous = None;
        self.stalled = 0;
    }
    // Continue a *previously approved* sweep. This method may never count
    // an endpoint as checked, clear a floor or cause a jump.
    fn continuation(&mut self, p: Point, window: &ClearWindow) -> Option<f64> {
        let (from, target) = self.pending_walk.take()?;
        let dir = (target - f64::from(from.0)).signum();
        (floor_band(from.1) == floor_band(p.1)
            && footing::fast_lane(p)
            && window.below == 0 && window.frames == 1
            && f64::from(p.0 - from.0) * dir >= 3.
            && (target - f64::from(p.0)) * dir > JUMP_TOLERANCE)
            .then_some(target)
    }
    fn walk(&mut self, s: &Screen, p: Point, target: f64, limits: Limits) -> Result<()> {
        if self
            .previous
            .is_some_and(|q| (q.0 - p.0).abs() < 3 && (q.1 - p.1).abs() < 5)
        {
            self.stalled += 1;
        } else {
            self.stalled = 0;
        }
        if self.stalled >= 6 {
            self.rescan(p);
            s.say("ดันทอง -> หมุดนิ่ง พักแล้วเดินออกจากขอบเพื่อตรวจซ้ำ");
            let retreat = if matches!(floor_band(p.1), 1 | 4) {
                // Back off on this side, never try to walk across the split.
                f64::from(p.0) - (target - f64::from(p.0)).signum() * 10.
            } else {
                point_for(1 - side(p.0))
            };
            walk_on_floor(s, limits, p.0, retreat, JUMP_TOLERANCE)?;
            wait(0.5);
            return Ok(());
        }
        self.previous = Some(p);
        let step = walk_on_floor(s, limits.approach_stairs(p, target), p.0, target, JUMP_TOLERANCE)?;
        self.pending_walk = matches!(step, Step::Walk(_)).then_some((p, target));
        wait(if footing::fast_lane(p) { 0.14 } else { 0.22 });
        Ok(())
    }
}

#[derive(Default)]
struct JumpCheck {
    blocked: u8,
    gap_reads: u8,
    uncertain: bool,
    launch_pin: Option<(Point, bool)>,
    pending: Option<(Point, bool)>,
    failures: u8,
    last_target: f64,
    missing: u8,
    sample: Option<i32>,
    stable: u8,
}

impl JumpCheck {
    fn upper_pad(&self, x: i32) -> f64 {
        // The four inner ledges are too low. Use the raised outer steps,
        // keeping all retries on the same side of the central gap.
        let left = [66., 59., 73.][usize::from(self.failures.min(2))];
        if side(x) == 0 { left } else { 353. - left }
    }
    fn target(&self, x: f64) -> f64 {
        match self.failures {
            0 => nearest_jump(x),
            1 => self.last_target + if self.last_target < 175. { 16. } else { -16. },
            2 => {
                if self.last_target < 175. {
                    JUMP_POINTS[1]
                } else {
                    JUMP_POINTS[0]
                }
            }
            _ => nearest_jump(x),
        }
    }
    fn check(&mut self, marker: Option<Point>) -> Option<&'static str> {
        let (before, up) = self.pending?;
        let Some(after) = marker else {
            self.stable = 0;
            self.missing += 1;
            if self.missing >= 12 {
                self.pending = None;
                self.sample = None;
                self.failures = 3;
            }
            return Some("รออ่านหมุดหลังโดด");
        };
        self.missing = 0;
        if self.sample.is_none_or(|y| (y - after.1).abs() > 3) {
            self.sample = Some(after.1);
            self.stable = 0;
        }
        self.stable += 1;
        if self.stable < 4 {
            return Some("รอยืนยันลงพื้น 4 ภาพ");
        }
        self.sample = None;
        self.stable = 0;
        self.pending = None;
        let progress = if up {
            before.1 - after.1
        } else {
            after.1 - before.1
        };
        if progress >= 13 && floor_band(before.1) != floor_band(after.1) {
            self.failures = 0;
            Some("ยืนยันเปลี่ยนชั้นจากหมุดแล้ว")
        } else {
            self.failures += 1;
            Some("ยังไม่ยืนยันการเปลี่ยนชั้น -> ปรับจุดโดด")
        }
    }
    fn launch_plan(&self, marker: Point, up: bool) -> (f64, f64) {
        let band = floor_band(marker.1);
        // The last split floor has short ledges. The outer stairs exist only on band 1.
        if band == 4 {
            let retry = usize::from(self.failures.min(2));
            return ([JUMP_POINTS, [134., 219.], [144., 209.]][retry][side(marker.0)], 4.);
        }
        if band == 1 {
            if up {
                return (self.upper_pad(marker.0), 4.);
            }
            let left = [145., 139., 133.][usize::from(self.failures.min(2))];
            return (if side(marker.0) == 0 { left } else { 353. - left }, 4.);
        }
        let target = if matches!(band, 0 | 3) && up {
            let retry = usize::from(self.failures.min(2));
            let pads = if band == 0 {
                [BOTTOM_PADS, JUMP_POINTS, [120., 233.]]
            } else {
                [[LEFT, RIGHT], JUMP_POINTS, [133., 220.]]
            };
            pads[retry][side(marker.0)]
        } else if self.failures == 0 && band <= 4 {
            point_for(side(marker.0))
        } else {
            self.target(marker.0 as f64)
        };
        (target, JUMP_TOLERANCE)
    }
    fn attempt(&mut self, s: &Screen, marker: Point, up: bool, limits: Limits, frame: &Frame) -> Result<()> {
        let (target, margin) = self.launch_plan(marker, up);
        let step = walk_on_floor(s, limits.approach_stairs(marker, target), marker.0, target, margin)?;
        if step != Step::Blocked {
            self.blocked = 0;
        }
        if step != Step::AtTarget {
            self.launch_pin = None;
            self.uncertain = false;
            self.gap_reads = 0;
            if step == Step::Blocked {
                self.blocked += 1;
                if self.blocked >= 3 {
                    // Never treat a clipped walk as reaching the launch pad.
                    // Try another known pad and check the view again.
                    self.last_target = target;
                    self.failures = (self.failures + 1) % 3;
                    self.blocked = 0;
                    s.say("ดันทอง -> พบขอบก่อนถึงจุดโดด ตรวจจุดสำรอง");
                }
            }
            // Recheck enemies after moving, before committing to the jump.
            wait(0.18);
            return Ok(());
        }
        let landing = landing::inspect(frame, marker, up, s.v.half_ui());
        if landing == landing::Landing::Gap {
            self.launch_pin = None;
            self.uncertain = false;
            self.gap_reads += 1;
            if self.gap_reads >= 2 {
                self.last_target = target;
                self.failures = (self.failures + 1) % 3;
                self.gap_reads = 0;
                s.say(format!("ดันทอง -> พบร่องว่างที่จุดลงจาก {marker:?} เลือกจุดสำรอง"));
            }
            wait(0.14);
            return Ok(());
        }
        self.gap_reads = 0;
        if self.launch_pin.is_some_and(|(p, dir)| {
            dir == up && floor_band(p.1) == floor_band(marker.1)
                && (p.0 - marker.0).abs() <= 4 && (p.1 - marker.1).abs() <= 3
        }) {
            if landing == landing::Landing::Unknown && !self.uncertain {
                // Require one more fresh observation on calibrated pads if
                // the landing is obscured. Never launch on a positive gap.
                self.uncertain = true;
                wait(0.12);
                return Ok(());
            }
            s.say(format!("ดันทอง -> จุดลง {landing:?} จากหมุด {marker:?} เป้าหมาย {target:.1}"));
            self.launch_pin = None;
            self.uncertain = false;
            self.last_target = target;
            self.pending = Some((marker, up));
            jump(s, up)?;
        } else {
            self.launch_pin = Some((marker, up));
            self.uncertain = false;
            wait(0.14);
        }
        Ok(())
    }
}

pub fn inspect_original(v: &Templates, f: &Frame) -> Result<serde_json::Value> {
    let obs = original::detect(v, f, None)?;
    Ok(
        serde_json::json!({"mobs":obs.mobs,"player":obs.player,"x":original::marker(v,f),"cleared":obs.cleared,"in_gold":on_gold_map(v,f)}),
    )
}

pub fn inspect(v: &Templates, frame: &Frame, tracker: &mut Tracker) -> Result<serde_json::Value> {
    if revival(v, frame) {
        return Ok(serde_json::json!({"lowest":lowest_open(v,frame), "no_free_entries":gold_exhausted(v,frame).is_some()}));
    }
    let mut obs = observe(v, frame, tracker.last)?;
    let raw = obs.player;
    let on_map = on_gold_map(v, frame);
    if on_map {
        tracker.update(v, frame, &mut obs)?;
    } else {
        *tracker = Tracker::default();
    }

    let hud = gold_field(v, frame);
    let large = expanded(v, frame);
    let scene = !obs.cleared && on_map && hud;
    let pin = obs.marker.filter(|_| scene && large);
    let finish = if let Some((p, a)) = pin.zip(obs.player) {
        tracker.finish_check(frame, v.half_ui().then_some(v), p, a, &obs.mobs)
    } else {
        tracker.finisher.interrupt();
        finisher::Decision::None
    };
    if let finisher::Decision::Strike(p) = finish {
        obs.mobs.push(p);
    }
    let ground = obs.player.filter(|_| scene).map(|a| terrain::assess(frame, a));
    let span = pin.and_then(|p| footing::top_span(frame, p, v.half_ui()));
    let limits = pin.zip(ground).map(|(p,g)| {
        let motion = if footing::fast_lane(p) { terrain::Ground::default() } else { g };
        Limits::new(motion, p).with_span(p, span)
    });
    let destination = |up| pin.map(|p| format!("{:?}", landing::inspect(frame, p, up, v.half_ui())));
    Ok(
        serde_json::json!({"skills":skills::read(frame), "low_hp_check":finish, "ground":ground, "step_limits":limits, "top_span":span, "band":pin.map(|p|floor_band(p.1)),
            "fast_lane":pin.map(footing::fast_lane), "landing_up":destination(true), "landing_down":destination(false),
            "expanded":large,"plus":map_plus(v, frame),"mobs": obs.mobs, "player": obs.player, "pin":obs.marker,"raw":raw,"map_x": obs.marker.map(|p|p.0), "cleared": obs.cleared,
            "on_gold_map":on_map, "gold_hud":hud, "hp_ratio":hp_ratio(v,frame)}),
    )
}

fn save_look(root: &Path, s: &Screen, mut frame: Frame, obs: &Observation) -> Result<()> {
    let mut mark = |(x, y): Point, color: [u8; 3], radius: i32| {
        for dx in -radius..=radius {
            for dy in -radius..=radius {
                if dx.abs() != radius && dy.abs() != radius {
                    continue;
                }
                let (px, py) = (x + dx, y + dy);
                if px >= 0 && py >= 0 && px < frame.width as i32 && py < frame.height as i32 {
                    let i = (py as usize * frame.width as usize + px as usize) * 3;
                    frame.bgr[i..i + 3].copy_from_slice(&color);
                }
            }
        }
    };
    for &mob in &obs.mobs {
        mark(mob, [0, 255, 0], 14);
    }
    if let Some(p) = obs.player {
        mark(p, [255, 0, 255], 16);
    }
    let folder = root.join("shots");
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(format!("gold_look_{}.png", s.device.info.index));
    frame.save_png(&path)?;
    s.say(format!(
        "ดันทอง -> มอน {} ตัว, ผู้เล่น {:?}, หมุด {:?}, HUD {}, HP {:.1}%; ภาพ {}",
        obs.mobs.len(),
        obs.player,
        obs.marker.map(|p| f64::from(p.0)),
        gold_field(s.v, &frame),
        hp_ratio(s.v, &frame) * 100.,
        path.display()
    ));
    Ok(())
}

fn attack(s: &Screen, skill: &mut usize) -> Result<()> {
    s.tap(SKILLS[*skill])?;
    *skill = (*skill + 1) % SKILLS.len();
    Ok(())
}

// Losing the nameplate is one episode, even when a minimap projection
// briefly permits stationary combat or the movement probe restarts.
#[derive(Default)]
struct PlayerSearch {
    frames: u8,
    combo_used: bool,
}

impl PlayerSearch {
    fn observe(&mut self, reading: pin_track::Read) {
        use pin_track::Read::*;
        match reading {
            Direct(_) => *self = Self::default(),
            Missing => self.frames = (self.frames + 1).min(30),
            Verify | Standing { .. } => self.frames = 0,
        }
    }

    fn attack_once(&mut self, mut press: impl FnMut(Point) -> Result<bool>) -> Result<Option<usize>> {
        if self.frames < 3 || self.combo_used {
            return Ok(None);
        }
        // A partially sent combo must not start again on the next frame.
        self.combo_used = true;
        let mut sent = 0;
        for point in SKILLS {
            if !press(point)? {
                break;
            }
            sent += 1;
        }
        Ok(Some(sent))
    }
}

fn search_attack_ready(v: &Templates, frame: &Frame) -> bool {
    !dungeon_cleared(frame) && inside_dungeon(v, frame) && hp_ratio(v, frame) >= 0.025
        && expanded(v, frame) && map_pin(v, frame).is_some()
}

fn press_search_skill(s: &Screen, point: Point, stop: Option<&Path>, deadline: Instant) -> Result<bool> {
    let cancelled = || stopped(stop) || Instant::now() >= deadline;
    if cancelled() || !search_attack_ready(s.v, &s.ensure_landscape()?) || cancelled() {
        return Ok(false);
    }
    s.tap(point)?;
    wait(0.14);
    Ok(true)
}

// A character already at the jump point cannot get a fresh view by walking
// toward it. On the two continuous floors, take one short step inward.
fn name_rescan_step(pin: Point, already_moved: bool) -> Option<i32> {
    let x = f64::from(pin.0);
    if already_moved || !footing::fast_lane(pin)
        || !matches!(floor_band(pin.1), 0 | 2)
        || (x - nearest_jump(x)).abs() > JUMP_TOLERANCE
    {
        return None;
    }
    Some(if pin.0 < 175 { 8 } else { -8 })
}

fn nearest_jump(position: f64) -> f64 {
    if (position - JUMP_POINTS[0]).abs() <= (position - JUMP_POINTS[1]).abs() {
        JUMP_POINTS[0]
    } else {
        JUMP_POINTS[1]
    }
}

fn toward_jump(s: &Screen, position: f64, target: f64) -> Result<bool> {
    toward_jump_with_margin(s, position, target, JUMP_TOLERANCE)
}

fn walk_on_floor(s: &Screen, limits: Limits, x: i32, target: f64, margin: f64) -> Result<Step> {
    let step = limits.step(x, target, margin);
    match step {
        Step::Walk(end) => { toward_jump_with_margin(s, f64::from(x), end, 0.)?; }
        Step::Blocked => s.say(format!("ดันทอง -> ชะลอที่ขอบ X={x} ตรวจพื้นก่อนเดินต่อ")),
        Step::AtTarget => {}
    }
    Ok(step)
}

fn toward_jump_with_margin(s: &Screen, position: f64, target: f64, margin: f64) -> Result<bool> {
    let difference = target - position;
    if difference.abs() <= margin {
        return Ok(true);
    }
    let direction = if difference > 0. { 1 } else { -1 };
    let pulse = Duration::from_secs_f64((difference.abs() / MAP_SPEED).min(0.5));
    s.device.joystick_taps(
        JOY,
        (JOY.0 + direction * REACH, JOY.1),
        Duration::ZERO,
        &[],
        pulse,
    )?;
    Ok(false)
}

fn jump(s: &Screen, up: bool) -> Result<()> {
    if up {
        s.device.tap(HOP.0, HOP.1, Duration::from_millis(50))?;
        // Start the second jump 400 ms after the first press (50 ms held).
        wait(0.35);
        s.device.tap(HOP.0, HOP.1, Duration::from_millis(50))?;
    } else {
        s.device.joystick_taps(
            JOY,
            (JOY.0, JOY.1 + REACH),
            Duration::from_millis(250),
            &[HOP],
            Duration::from_millis(255),
        )?;
    }
    wait(JUMP_SETTLE);
    Ok(())
}

fn on_gold_map(v: &Templates, f: &Frame) -> bool {
    let title = (65, 125, 1580, 1830);
    if v.find(f, "gold/map_name", title, 0.88, true).is_some() {
        return true;
    }
    let exit = v.find(f, "gold/inside_exit", (0, 82, 1660, 1785), 0.90, false).is_some();
    // The bright ledge behind the translucent title reduces correlation
    // as the camera moves. Confirm the exit, pin and dungeon geometry too.
    if exit && v.half_ui()
        && v.find(f, "gold/map_name", (76, 115, 1610, 1738), 0.76, true).is_some()
        && yellow_stem(f, true, true).is_some()
        && (v.find(f, "gold/floor_anchor", (129, 350, 1625, 1840), 0.73, true).is_some()
            || v.find(f, "gold/upper_ledge", (208, 283, 1625, 1840), 0.82, true).is_some())
    {
        return true;
    }
    // The exit icon can disappear during combat. Require the HUD and
    // overlapping title and floor labels when the exit is hidden.
    let name = v.find(f, "gold/map_name", title, 0.82, true);
    ["gold/map_one", "gold/map_two"].iter().any(|key| {
        let Some((x, y)) = v.find(f, key, title, if exit { 0.76 } else { 0.81 }, true) else {
            return false;
        };
        exit || (name.is_some_and(|(tx, ty)| (tx - x).abs() <= 20 && (ty - y).abs() <= 5)
            && gold_field(v, f))
    })
}
fn directory(v: &Templates, f: &Frame) -> bool {
    v.find(f, "gold/dungeon_header", (0, 115, 90, 355), 0.91, true)
        .is_some()
}
fn revival(v: &Templates, f: &Frame) -> bool {
    directory(v, f)
        && v.find(f, "gold/revival_heading", (125, 235, 395, 857), 0.9, true)
            .is_some()
}

fn confirm_entry(v: &Templates, f: &Frame) -> Option<Point> {
    v.find(
        f,
        "gold/confirm_question",
        (506, 583, 770, 1150),
        0.95,
        true,
    )?;
    // The long title reference includes the numeral 1. Check the
    // digit-free heading here, then verify the selected number separately.
    v.find(f, "gold/confirm_gold", (461, 525, 832, 1090), 0.94, true)?;
    v.find(f, "gold/confirm_button", (660, 764, 990, 1270), 0.94, false)
}

// The game can shift the entire list vertically. Locate each label before
// checking its padlock, background and selected outline on this screen.
fn lowest_open(v: &Templates, f: &Frame) -> Option<(usize, Point, bool)> {
    if !revival(v, f) {
        return None;
    }
    let mut target = None;
    let mut locked = false;
    for i in 0..4 {
        let top = 118 + i * 204;
        let (_, y) = v.find(
            f,
            "gold/floor_label",
            (top, top + 116, 876, 1080),
            0.87,
            true,
        )?;
        let r = (y - 24, y + 112, 1068, 1210);
        if v.find(f, "gold/floor_lock", r, 0.91, true).is_some() {
            locked = true;
            continue;
        }
        if locked || v.find(f, "gold/floor_free", r, 0.84, true).is_none() {
            return None;
        }
        let active = v
            .find(
                f,
                "gold/floor_border",
                (y - 38, y + 146, 850, 907),
                0.86,
                false,
            )
            .is_some();
        target = Some(((i + 1) as usize, (1020, y + 47), active));
    }
    target
}

#[derive(Debug)]
pub(super) struct NoGoldEntries;

impl std::fmt::Display for NoGoldEntries {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("ดันทอง -> รอบเข้าฟรีหมดแล้ว")
    }
}
impl std::error::Error for NoGoldEntries {}

// Normalized template matching also accepts the disabled button. Sample both
// margins, away from the label, and leave ambiguous images undecided.
#[derive(Debug, PartialEq, Eq)]
enum EnterColor {
    Bright,
    Dim,
}

fn enter_color(f: &Frame) -> Option<EnterColor> {
    let margin = |left| {
        let mut bright = 0;
        let mut dim = 0;
        for c in pixels(f, (925, 962, left, left + 50)) {
            if c[0] < 70 && c[1] >= 155 && c[2] >= 210 {
                bright += 1;
            } else if c[0] < 50 && (82..=150).contains(&c[1]) && (115..=180).contains(&c[2]) {
                dim += 1;
            }
        }
        match (bright, dim) {
            (1550.., _) => Some(EnterColor::Bright),
            (_, 1550..) => Some(EnterColor::Dim),
            _ => None,
        }
    };
    let left = margin(1560)?;
    (margin(1750)? == left).then_some(left)
}

pub(super) fn gold_exhausted(v: &Templates, f: &Frame) -> Option<Point> {
    if enter_color(f) != Some(EnterColor::Dim) {
        return None;
    }
    // Reject locked floors, overlays and loading frames. The gem offer is
    // evidence only. The only actionable point here is the page exit.
    lowest_open(v, f)?;
    let white = pixels(f, (200, 230, 365, 403))
        .filter(|c| c.iter().all(|&channel| channel >= 241))
        .count();
    if white < 1000 || v.find(f, "gold_chain/fire_loading", (545, 630, 818, 1100), 0.78, true).is_some() {
        return None;
    }
    v.find(f, "gold/enter", (883, 1010, 1470, 1880), 0.90, false)?;
    v.find(f, "gold_chain/fire_paid", (765, 883, 1480, 1880), 0.87, false)?;
    v.find(f, "daily/exit", (0, 110, 1770, 1920), 0.91, true)
}

fn enter_gold(s: &Screen, mut frame: Frame, stop: Option<&Path>, preview: bool) -> Result<bool> {
    let mut target = None;
    let mut checked = None;
    let mut requested = false;
    let mut opened = false;
    let mut picked = false;
    let mut tapped_menu = false;
    let start = Instant::now();
    while start.elapsed().as_secs() < 15 {
        if stopped(stop) {
            return Ok(false);
        }
        if on_gold_map(s.v, &frame) || dungeon_cleared(&frame) {
            return Ok(true);
        }
        if let Some(p) = confirm_entry(s.v, &frame) {
            if stopped(stop) {
                return Ok(false);
            }
            let (floor, title) = target
                .as_ref()
                .context("ดันทอง -> หน้ายืนยันเดิม กรุณายกเลิกแล้วเริ่มอีกครั้ง")?;
            ensure!(
                s.v.find(
                    &frame,
                    "gold/confirm_gold",
                    (457, 534, 798, 1100),
                    0.92,
                    true
                )
                .is_some()
                    && s.v
                        .best(&frame, title, (160, 301, 1445, 1900), true)
                        .is_some_and(|(score, _)| score > 0.90),
                "ดันทอง -> ชื่อดันในหน้าต่างไม่ตรงกับรายการที่เลือก"
            );
            if *floor <= 2 {
                ensure!(
                    confirm::matches(s.v, &frame, *floor),
                    "ดันทอง -> เลขชั้นไม่ตรง"
                );
            }
            if preview {
                s.say(format!("ทดสอบเลือกชั้น {floor} -> หยุดก่อนยืนยัน"));
                return Ok(false);
            }
            s.say(format!("ดันทอง -> ยืนยันเข้าดันเจี้ยนทอง {floor}"));
            s.tap(p)?;
            let arrived = s.poll(40., 0.35, |f| {
                (stopped(stop) || on_gold_map(s.v, f)).then_some(())
            })?;
            if stopped(stop) {
                return Ok(false);
            }
            ensure!(arrived.is_some(), "ดันทอง -> ยังไม่พบชื่อแผนที่หลังยืนยัน");
            return Ok(true);
        }
        if gold_exhausted(s.v, &frame).is_some() {
            wait(0.35);
            if stopped(stop) {
                return Ok(false);
            }
            frame = s.ensure_landscape()?;
            if gold_exhausted(s.v, &frame).is_some() {
                return Err(NoGoldEntries.into());
            }
            continue;
        }
        if requested {
            wait(0.3);
            frame = s.ensure_landscape()?;
            continue;
        }
        if directory(s.v, &frame) {
            if !picked && !revival(s.v, &frame) {
                if let Some(p) =
                    s.v.find(&frame, "gold/revival_tab", (240, 600, 0, 340), 0.90, true)
                {
                    s.say("ดันทอง -> เลือกดันเจี้ยนทองฟื้นคืนชีพ");
                    s.tap(p)?;
                    picked = true;
                }
            } else if revival(s.v, &frame) {
                let Some((floor, point, active)) = lowest_open(s.v, &frame) else {
                    checked = None;
                    wait(0.35);
                    frame = s.ensure_landscape()?;
                    continue;
                };
                if !active {
                    if checked != Some(floor) && !stopped(stop) {
                        s.say(format!("ดันทอง -> เลือกแถวล่างสุดที่ปลดล็อก ชั้น {floor}"));
                        s.tap(point)?;
                        checked = Some(floor);
                    }
                    wait(0.35);
                    frame = s.ensure_landscape()?;
                    continue;
                }
                if checked != Some(floor) {
                    checked = Some(floor);
                    wait(0.35);
                    frame = s.ensure_landscape()?;
                    continue;
                }
                if let Some(p) =
                    s.v.find(&frame, "gold/enter", (883, 1010, 1470, 1880), 0.94, false)
                        .filter(|_| enter_color(&frame) == Some(EnterColor::Bright))
                {
                    if stopped(stop) {
                        return Ok(false);
                    }
                    target = Some((floor, crop(&frame, (175, 290, 1480, 1880))));
                    s.say(format!("ดันทอง -> ตรวจกรอบเลือกชั้น {floor} แล้ว กดเข้า"));
                    s.tap(p)?;
                    requested = true;
                }
            }
        } else if !opened {
            if let Some(p) = s.v.find(
                &frame,
                "gold/menu_dungeon",
                (345, 475, 1750, 1919),
                0.89,
                true,
            ) {
                s.say("ดันทอง -> เปิดดันเจี้ยน");
                s.tap(p)?;
                opened = true;
            } else if !tapped_menu && s.in_field(&frame) {
                if let Some(p) =
                    s.v.find(&frame, "battle/menu", (0, 90, 1830, 1919), 0.90, true)
                {
                    s.say("ดันทอง -> เปิดเมนูสามขีด");
                    s.tap(p)?;
                    tapped_menu = true;
                }
            }
        }
        wait(0.5);
        frame = s.ensure_landscape()?;
    }
    bail!("ดันทอง -> ไม่พบเมนูหรือปุ่มเข้าดันเจี้ยนทองฟื้นคืนชีพที่พร้อมใช้งาน")
}

// Perform one floor transition in the current dungeon, without combat or entry.
pub fn test_jump(s: &Screen, down: bool, left: bool) -> Result<u64> {
    expand_map(s, None)?;
    let read = || -> Result<Point> {
        let f = s.ensure_landscape()?;
        ensure!(
            on_gold_map(s.v, &f) && expanded(s.v, &f) && hp_ratio(s.v, &f) > 0.20,
            "ตรวจสนามหรือ HP ไม่ผ่าน"
        );
        map_pin(s.v, &f).context("หมุดไม่ชัด")
    };
    let start = read()?;
    let (target, margin) = if floor_band(start.1) == 4 {
        JumpCheck::default().launch_plan(start, !down)
    } else if left {
        (JUMP_POINTS[0], JUMP_TOLERANCE)
    } else {
        (nearest_jump(start.0 as f64), JUMP_TOLERANCE)
    };
    for _ in 0..6 {
        let pin = read()?;
        s.say(format!("หมุดก่อนโดด {pin:?}"));
        ensure!((pin.1 - start.1).abs() < 5, "ชั้นเปลี่ยนแล้ว");
        if toward_jump_with_margin(s, pin.0 as f64, target, margin)? {
            jump(s, !down)?;
            let mut landed = None;
            for _ in 0..4 {
                let p = read()?;
                s.say(format!("หมุดหลังโดด {p:?}"));
                if let Some(last) = landed {
                    ensure!(i32::abs(last - p.1) <= 3, "ยังไม่ยืนบนพื้น");
                }
                landed = Some(p.1);
                wait(0.25);
            }
            let dy = landed.context("ยังไม่เห็นพื้น")? - pin.1;
            ensure!(if down { dy >= 13 } else { dy <= -13 }, "ตกกลับชั้นเดิม");
            return Ok(1);
        }
        wait(0.35);
    }
    bail!("ยังไม่ถึงจุดโดด")
}

pub(super) fn inside_dungeon(v: &Templates, f: &Frame) -> bool {
    on_gold_map(v, f) && gold_field(v, f)
}

pub fn run(
    root: &Path,
    s: &Screen,
    look: bool,
    minutes: f64,
    bottom_test: bool,
    route_test: bool,
    preview: bool,
    original_mode: bool,
    in_dungeon: bool,
    single_entry: bool,
    combat_log: bool,
    name_frame: Option<&Path>,
    stop_file: Option<&Path>,
) -> Result<u64> {
    ensure!(
        minutes.is_finite() && (0.01..=1440.).contains(&minutes),
        "เวลาฟาร์มต้องอยู่ระหว่าง 0.01–1440 นาที"
    );
    s.v.require(&["gold/lv_prefix"])?;
    if look {
        let frame = s.ensure_landscape()?;
        let obs = if original_mode {
            original::detect(s.v, &frame, None)?
        } else {
            observe(s.v, &frame, None)?
        };
        save_look(root, s, frame, &obs)?;
        return Ok(0);
    }
    s.v.require(&[
        "gold/floor_label",
        "gold/floor_border",
        "gold/floor_free",
        "gold/floor_lock",
        "gold/confirm_gold",
        "gold/confirm_one",
        "gold/confirm_two",
    ])?;
    s.say("ฟาร์มดันทอง -> ตรวจแผนที่ก่อนเริ่ม | MuMu Native Touch");
    let initial = s.ensure_landscape()?;
    let mut reference = if let Some(path) = name_frame {
        ensure!(in_dungeon && single_entry && s.v.half_ui(), "ใช้ภาพชื่อได้เฉพาะทดสอบต่อในดัน");
        let mut f = s.v.decode_image(path)?;
        ensure!((f.width, f.height) == crate::viewport::HALF, "ภาพเริ่มต้นต้องเป็น 960×540");
        f.bgr = crate::viewport::expand(s.v, &f.bgr, 3);
        (f.width, f.height) = crate::viewport::FULL;
        Some(pin_track::Reference::read(&f).context("ไม่พบป้ายชื่อตรงกลางภาพเริ่มต้น")?)
    } else if s.v.half_ui() && !in_dungeon && !on_gold_map(s.v, &initial) {
        pin_track::Reference::read(&initial)
    } else { None };
    if reference.is_some() { s.say("ดันทอง -> จำป้ายชื่อสั้นก่อนเข้าดัน"); }
    if route_test {
        ensure!(
            !bottom_test && on_gold_map(s.v, &initial),
            "ทดสอบเส้นทางได้เฉพาะขณะอยู่ในดันทอง"
        );
        s.say("ทดสอบเส้นทาง -> หยุดก่อนขึ้นชั้นบนสุด");
    }
    if in_dungeon {
        ensure!(on_gold_map(s.v, &initial) && gold_field(s.v, &initial),
            "ทดสอบในดันเท่านั้น ไม่พบสนามดันทอง");
    } else if !single_entry && s.rejoin_if_needed(&initial, stop_file)? && stopped(stop_file) {
        return Ok(0);
    }
    if (!in_dungeon && !enter_gold(s, s.ensure_landscape()?, stop_file, preview)?) || preview {
        return Ok(0);
    }
    let mut recovery = MapRecovery::default();
    s.say("ดันทอง -> พร้อมฟาร์ม");
    let mut hunter = original_mode.then(original::Hunter::default);
    let finished = |f: &Frame| {
        if original_mode {
            original::cleared(f)
        } else {
            dungeon_cleared(f)
        }
    };
    if original_mode {
        s.say("ดันทองต้นฉบับ -> ใช้การล่าแบบ hunter.py | กระโดดคู่ 400 ms");
    } else {
        s.say("ดันทอง -> Route Pass 4.3.3 ตรวจป้ายกิลด์เมื่อชื่อถูกบัง และกลับชั้น 1 ถ้าไม่พบมอนบนยอด");
    }
    let deadline = Instant::now() + Duration::from_secs_f64(minutes * 60.0);
    let mut skill = 0;
    let mut clear = ClearWindow::default();
    let mut lock = combat::PinGuard::default();
    let mut fight = combat::Fight::default();
    let mut tracker = Tracker::default();
    let mut spawn = pin_track::Spawn::default();
    let mut survey = Survey::default();
    let mut edges = footing::EdgeMemory::default();
    let mut climb = recovery::Recovery::default();
    let mut returning = route_test;
    let mut unread = 0;
    let mut jumps = JumpCheck::default();
    let mut lost = 0;
    let mut search = PlayerSearch::default();
    let mut moved_for_name = false;
    let mut last_status = Instant::now() - Duration::from_secs(5);
    while Instant::now() < deadline {
        if stop_file.is_some_and(Path::exists) {
            s.say("ดันทอง -> หยุดและปล่อยจอยแล้ว");
            return Ok(0);
        }
        let frame = s.ensure_landscape()?;
        if route_test
            && (!on_gold_map(s.v, &frame)
                || dungeon_cleared(&frame)
                || hp_ratio(s.v, &frame) < 0.20)
        {
            s.say("ทดสอบเส้นทาง -> หยุดเพราะสนามหรือ HP ไม่พร้อม");
            return Ok(0);
        }
        if !single_entry && !in_dungeon && s.rejoin_if_needed(&frame, stop_file)? {
            if stopped(stop_file) {
                return Ok(0);
            }
            if !enter_gold(s, s.ensure_landscape()?, stop_file, false)? {
                return Ok(0);
            }
            recovery = MapRecovery::default();
            hunter = original_mode.then(original::Hunter::default);
            spawn = pin_track::Spawn::default();
            tracker = Tracker::default();
            search = PlayerSearch::default();
            moved_for_name = false;
            survey = Survey::default();
            edges = footing::EdgeMemory::default();
            climb = recovery::Recovery::default();
            jumps = JumpCheck::default();
            clear = ClearWindow::default();
            lock = combat::PinGuard::default();
            fight = combat::Fight::default();
            jumps.launch_pin = None;
            lost = 0;
            s.say("ดันทอง -> รีจอยแล้ว ฟาร์มต่อ");
            continue;
        }
        if finished(&frame) {
            // A second fresh frame guards against a passing blue combat effect.
            wait(0.12);
            let next = s.ensure_landscape()?;
            if finished(&next) {
                if in_dungeon {
                    s.say("ดันทอง -> พิชิตสำเร็จ จบการทดสอบในดัน");
                    return Ok(1);
                }
                s.tap(EXIT)?;
                s.say("ดันทอง -> พบปุ่มออกหลังพิชิตสำเร็จ กดออกแล้ว");
                return Ok(1);
            }
            continue;
        }
        // If the HUD disappears or the HP bar empties, keep inputs released.
        let gold = on_gold_map(s.v, &frame);
        let hud = gold_field(s.v, &frame);
        let field = gold && hud;
        let hp = hp_ratio(s.v, &frame);
        if !field || hp < 0.025 {
            search.frames = 0;
            survey.upper_empty = None;
            survey.bottom_sample = None;
            edges = footing::EdgeMemory::default();
            climb = recovery::Recovery::default();
            survey.pending_walk = None;
            tracker = Tracker::default();
            clear = ClearWindow::default();
            lock = combat::PinGuard::default();
            fight = combat::Fight::default();
            jumps.launch_pin = None;
            lost += 1;
            if lost >= 5 {
                let obs = observe(s.v, &frame, None)?;
                save_look(root, s, frame, &obs)?;
                bail!("ดันทอง -> หยุดฟาร์ม: แผนที่ {} HUD {} HP {:.1}%",
                    gold, hud, hp * 100.);
            }
            wait(0.5);
            continue;
        }
        lost = 0;
        if let Some(hunter) = hunter.as_mut() {
            let obs = original::detect(s.v, &frame, hunter.previous())?;
            if stopped(stop_file) {
                return Ok(0);
            }
            let x = original::marker(s.v, &frame);
            if x.is_none() && (obs.mobs.is_empty() || !expanded(s.v, &frame)) {
                recovery.retry(root, s, &frame, stop_file)?;
                continue;
            }
            recovery = MapRecovery::default();
            let Some(message) = hunter.step_live(s, &obs, x, stop_file)? else {
                let folder = root.join("shots");
                std::fs::create_dir_all(&folder)?;
                let path = folder.join(format!("gold_original_clear_{}.png", s.device.info.index));
                frame.save_png(&path)?;
                s.say(format!(
                    "ดันทองต้นฉบับ -> ไม่พบมอน 40 ภาพ หยุดตรวจที่ {}",
                    path.display()
                ));
                return Ok(0);
            };
            if last_status.elapsed() >= Duration::from_millis(800) {
                s.say(format!("ดันทองต้นฉบับ -> {message}"));
                last_status = Instant::now();
            }
            continue;
        }
        if !expanded(s.v, &frame) {
            search.frames = 0;
            survey.upper_empty = None;
            survey.bottom_sample = None;
            tracker.finisher.interrupt();
            tracker.map = pin_track::Track::default();
            edges = footing::EdgeMemory::default();
            climb = recovery::Recovery::default();
            survey.pending_walk = None;
            clear = ClearWindow::default();
            fight = combat::Fight::default();
            jumps.launch_pin = None;
            recovery.retry(root, s, &frame, stop_file)?;
            continue;
        }
        if recovery.since.is_some() {
            s.say("ดันทอง -> พบแผนที่ขยายอีกครั้ง ฟาร์มต่อ");
            recovery = MapRecovery::default();
        }
        let mut obs = observe(s.v, &frame, tracker.last)?;
        if !in_dungeon && !route_test && !bottom_test {
            if let Some(inside) = spawn.verify(s.v, &frame, &obs) {
                reference = Some(inside.confirmed(s.v, reference.take()));
                tracker = Tracker::default();
                clear = ClearWindow::default();
                s.say("ดันทอง -> ยืนยันป้ายชื่อในดันสองภาพที่จุดเกิดแล้ว");
            }
        }
        let raw_player = obs.player;
        if let Some(plate) = &reference {
            obs.player = obs.marker.and_then(|pin| tracker.map.name(s.v, &frame, plate, pin));
            tracker.last = obs.player;
            remove_guild_tag(&frame, &mut obs);
        } else if tracker.update(s.v, &frame, &mut obs)? {
            s.say(format!("ดันทอง -> พบผู้เล่นสำรอง {:?} หมุด {:?}", obs.player, obs.marker));
        }
        if in_dungeon {
            s.say(format!("ดันทอง -> หมุด {:?} ผู้เล่น {:?} มอน {:?} HP {:.0}%",
                obs.marker, obs.player, obs.mobs, hp*100.));
        }
        if route_test {
            let Some(pin) = obs.marker else {
                unread += 1;
                ensure!(unread < 6, "ทดสอบเส้นทาง -> อ่านหมุดไม่ได้");
                wait(0.2);
                continue;
            };
            unread = 0;
            s.say(format!(
                "ตรวจเส้นทาง {pin:?} ผู้เล่น {:?} มอน {} ฝั่ง {:?}",
                obs.player,
                obs.mobs.len(),
                survey.seen[floor_band(pin.1)]
            ));
            if floor_band(pin.1) >= 3 {
                s.say("จบทดสอบ -> ถึงขอบเขตชั้นบน");
                return Ok(0);
            }
            if returning && jumps.pending.is_none() {
                if floor_band(pin.1) == 0 {
                    returning = false;
                } else {
                    let ground = obs.player.map(|a| terrain::assess(&frame, a)).unwrap_or_default();
                    jumps.attempt(s, pin, false, edges.update(ground, pin), &frame)?;
                    if jumps.pending.is_some() { climb.planned_jump(false); }
                    wait(0.25);
                    continue;
                }
            }
        }
        if bottom_test {
            if !matches!(obs.marker, Some((_, 70..=78))) || !expanded(s.v, &frame) {
                s.say("จบทดสอบ -> ยืนยันชั้นล่างไม่ได้");
                return Ok(0);
            }
            if let Some((x, y)) = obs.player {
                if obs.mobs.iter().any(|&(_, my)| platform_range(obs.marker).contains(&(my - y))) {
                    attack(s, &mut skill)?;
                }
                s.say(format!("ทดสอบชั้นล่าง -> ผู้เล่น {x},{y} หมุด {:?}", obs.marker));
            }
            wait(0.65);
            continue;
        }
        if let Some(status) = jumps.check(obs.marker) {
            search.frames = 0;
            edges = footing::EdgeMemory::default();
            if jumps.pending.is_none() {
                tracker = Tracker::default();
                if let Some(pin) = obs.marker.filter(|_| jumps.failures == 0) {
                    if survey.cleared[floor_band(pin.1)] {
                        s.say(format!("ดันทอง -> กลับชั้นที่ตรวจครบแล้ว {pin:?} ตรวจมอนก่อนผ่าน"));
                    }
                    if survey.search_lower && floor_band(pin.1) == 0 {
                        s.say("ดันทอง -> ลงถึงชั้น 1 แล้ว เริ่มค้นมอนใหม่ทั้งซ้ายและขวา");
                    }
                    survey.landed(pin);
                } else {
                    climb = recovery::Recovery::default();
                }
            }
            clear = ClearWindow::default();
            lock = combat::PinGuard::default();
            fight = combat::Fight::default();
            jumps.launch_pin = None;
            s.say(format!("ดันทอง -> {status}"));
            if jumps.failures >= 3 {
                let Some(pin) = obs.marker else {
                    // No movement until the map marker is visible again.
                    jumps = JumpCheck::default();
                    survey.missed_jump();
                    wait(0.5);
                    continue;
                };
                survey.missed_jump();
                jumps = JumpCheck::default();
                s.say(format!("ดันทอง -> โดดพลาด 3 ครั้ง เดินตรวจมอนใหม่ทั้งสองฝั่งจาก {pin:?}"));
            }
            wait(0.12);
            continue;
        }
        let pin = match lock.read(&obs, s.v, &frame) {
            combat::Location::Locked(pin) => pin,
            unavailable => {
                search.frames = 0;
                survey.upper_empty = None;
                survey.bottom_sample = None;
                tracker.map = pin_track::Track::default();
                if combat_log && clear.frames > 0 && survey.cross_to.is_some() {
                    s.say(format!("ดันทอง -> เริ่มตรวจทางข้ามใหม่ หมุดไม่ชัด หลัง {} ภาพ", clear.frames));
                }
                tracker.finisher.interrupt();
                survey.pending_walk = None;
                clear = ClearWindow::default();
                fight = combat::Fight::default();
                jumps.launch_pin = None;
                if lock.timed_out() {
                    save_look(root, s, frame, &obs)?;
                    bail!("ดันทอง -> อ่านหมุดไม่ได้ 20 วินาที หยุดฟาร์มและบันทึกภาพแล้ว");
                }
                if let combat::Location::Nudge(hint, dx) = unavailable {
                    // PinGuard only permits this small inward recovery on
                    // band 4. A missing pin cannot authorize any other step.
                    let ground = obs.player.map(|a| terrain::assess(&frame, a)).unwrap_or_default();
                    let delta = edges.update(ground, hint).delta(dx);
                    if delta != 0 {
                        s.say(format!("ดันทอง -> หมุดไม่ชัด ขยับบนแท่นเดิม {delta:+} แล้วอ่านใหม่"));
                        combat::walk_delta(s, delta)?;
                    }
                    wait(0.35);
                } else if !lock.refresh(s, &frame, stop_file)? {
                    if last_status.elapsed() >= Duration::from_secs(2) {
                        s.say("ดันทอง -> อ่านหมุดไม่ได้ พักโจมตีและตรวจตำแหน่งใหม่");
                        last_status = Instant::now();
                    }
                    wait(0.16);
                }
                continue;
            }
        };
        if !route_test && survey.upper_timeout(pin, obs.mobs.is_empty(), Instant::now()) {
            s.say(format!("ดันทอง -> ไม่พบมอนชั้นบน {} วินาที ลงไปเริ่มค้นใหม่จากชั้น 1", UPPER_WAIT.as_secs()));
            jumps = JumpCheck::default();
            clear = ClearWindow::default();
            fight = combat::Fight::default();
            edges = footing::EdgeMemory::default();
        }
        if survey.search_lower {
            // Planned downward movement must not trigger the fall recovery.
            climb = recovery::Recovery::default();
            if survey.bottom_recovered(pin) {
                s.say("ดันทอง -> ยืนยันชั้น 1 แล้ว เริ่มค้นมอนใหม่ทั้งสองฝั่ง");
                jumps = JumpCheck::default();
                clear = ClearWindow::default();
                tracker = Tracker::default();
                edges = footing::EdgeMemory::default();
                continue;
            }
            if floor_band(pin.1) == 0 {
                wait(0.12);
                continue;
            }
        }
        let climbing = climb.active();
        if !survey.search_lower {
            climb.observe(pin);
        }
        if !climbing && climb.active() {
            s.say(format!("ดันทอง -> ตรวจพบการตกที่ {pin:?} คำนวณทางกลับจากจุดลงจริง"));
            survey.pending_walk = None;
            survey.cross_to = None;
            survey.return_from = None;
            survey.recheck = None;
            jumps = JumpCheck::default();
            clear = ClearWindow::default();
        }
        // A minimap projection is only useful for a verified, stationary
        // attack. Keep it out of the movement and clearance observations.
        let reading = tracker.map.read(s.v, &frame, reference.as_ref(), pin, &obs, raw_player);
        search.observe(reading);
        let (player, stationary) = match reading {
            pin_track::Read::Direct(p) => (Some(p), None),
            pin_track::Read::Missing => (None, None),
            pin_track::Read::Verify | pin_track::Read::Standing { .. } => {
                tracker.finisher.interrupt();
                clear = ClearWindow::default();
                survey.pending_walk = None;
                jumps.launch_pin = None;
                fight = combat::Fight::default();
                let pin_track::Read::Standing { player, mob } = reading else {
                    if combat_log {
                        let source = if tracker.map.using_backup() { "ป้ายสำรอง" } else { "มินิแมพ" };
                        s.say(format!("ดันทอง -> ป้ายซ้อน ตรวจมอนซ้ำจาก{source} หมุด {pin:?}"));
                    }
                    wait(0.10);
                    continue;
                };
                (Some(player), Some(mob))
            }
        };
        // Missing observations must never be interpreted as a cleared floor.
        let Some((mx, my)) = player else {
            if combat_log && clear.frames > 0 && survey.bottom_transfer(pin) {
                s.say(format!("ดันทอง -> เริ่มตรวจทางข้ามใหม่ ป้ายผู้เล่นไม่ชัด หมุด {pin:?} หลัง {} ภาพ", clear.frames));
            }
            tracker.finisher.interrupt();
            survey.pending_walk = None;
            clear = ClearWindow::default();
            fight = combat::Fight::default();
            // An obscured name never proves a floor clear. During an already
            // authorized descent only, the locked pin can guide us to the
            // down pad. Keep JumpCheck's repeated observations and gap guard.
            if survey.search_lower && obs.mobs.is_empty() && floor_band(pin.1) > 0 {
                search.frames = 0;
                let ground = raw_player.map(|a| terrain::assess(&frame, a)).unwrap_or_default();
                let limits = edges.update(ground, pin)
                    .with_span(pin, footing::top_span(&frame, pin, s.v.half_ui()));
                if stopped(stop_file) { return Ok(0); }
                jumps.attempt(s, pin, false, limits, &frame)?;
                if jumps.pending.is_some() {
                    climb.planned_jump(false);
                    s.say(format!("ดันทอง -> ป้ายถูกบัง ใช้หมุด {pin:?} โดดลงเพื่อค้นชั้น 1"));
                }
                continue;
            }
            jumps.launch_pin = None;
            if search.frames == 3 {
                s.say("ดันทอง -> พักจอยและค้นหาตัวละครใหม่");
                save_look(root, s, frame, &obs)?;
                // Keep the normal skill cursor intact and read a fresh frame
                // before any combat, movement or clearance decision.
                if !route_test {
                    if let Some(sent) = search.attack_once(|p| press_search_skill(s, p, stop_file, deadline))? {
                        if sent == SKILLS.len() {
                            s.say(format!("ดันทอง -> ไม่พบตัวละคร หมุด {pin:?} กดสกิล 1 → 2 → 3 ครบหนึ่งชุด อ่านตำแหน่งใหม่"));
                        } else {
                            s.say(format!("ดันทอง -> ยุติชุดค้นหาตัวละครหลังส่ง {sent}/3 สกิล ตรวจจอใหม่"));
                        }
                    }
                }
                wait(0.22);
                continue;
            }
            if search.frames == 30 {
                // The map is still usable even if an effect obscures the name.
                // Rescan after moving. Never infer a jump or a clear from a missing name.
                if let Some((x, _)) = obs.marker.filter(|_| expanded(s.v, &frame)) {
                    let target = nearest_jump(f64::from(x));
                    if (f64::from(x) - target).abs() > JUMP_TOLERANCE {
                        let limits = edges.update(terrain::Ground::default(), pin)
                            .with_span(pin, footing::top_span(&frame, pin, s.v.half_ui()));
                        let probe = Limits { left: limits.left.min(9), right: limits.right.min(9) };
                        walk_on_floor(s, probe, x, target, JUMP_TOLERANCE)?;
                        tracker = Tracker::default();
                        search.frames = 0;
                        wait(0.35);
                        continue;
                    }
                    if obs.marker == Some(pin) && s.v.half_ui() {
                        if let Some(dx) = name_rescan_step(pin, moved_for_name) {
                            let delta = edges.update(terrain::Ground::default(), pin).delta(dx);
                            if delta != 0 {
                                s.say(format!("ดันทอง -> ขยับเข้ากลาง {delta:+} เพื่ออ่านป้ายตัวละครใหม่"));
                                combat::walk_delta(s, delta)?;
                                moved_for_name = true;
                                tracker = Tracker::default();
                                search.frames = 0;
                                wait(0.35);
                                continue;
                            }
                        }
                    }
                }
                if last_status.elapsed() >= Duration::from_secs(10) {
                    s.say("ดันทอง -> รอป้ายตัวละคร สแกนซ้ำ");
                    last_status = Instant::now();
                }
                wait(0.5);
                continue;
            }
            wait(0.22);
            continue;
        };
        moved_for_name = false;
        let scan_floor = stationary.is_none() && (edges.needs_scan(pin) || climb.active());
        let ground = if scan_floor {
            terrain::assess(&frame, (mx, my))
        } else {
            terrain::Ground::default()
        };
        let span = footing::top_span(&frame, pin, s.v.half_ui());
        let limits = if stationary.is_some() {
            Limits { left: 0, right: 0 }
        } else {
            edges.update(ground, pin).with_span(pin, span)
        };
        if scan_floor && (in_dungeon || last_status.elapsed() >= Duration::from_millis(800)) {
            s.say(format!("ดันทอง -> ชั้น {} หมุด {pin:?} พื้น {:?} ขอบ {:?}/{:?} แท่นสูงสุด {span:?} ก้าวซ้าย {} ขวา {}",
                floor_band(pin.1) + 1, ground.foot, ground.left, ground.right, limits.left, limits.right));
        }
        let finish = if stationary.is_some() { finisher::Decision::None } else {
            tracker.finish_check(&frame, s.v.half_ui().then_some(s.v), pin, (mx, my), &obs.mobs)
        };
        match finish {
            finisher::Decision::Verify(p) => {
                survey.upper_empty = None;
                // Block both a fast walk and the last frame of an armed jump.
                clear = ClearWindow::default();
                survey.pending_walk = None;
                jumps.launch_pin = None;
                jumps.uncertain = false;
                s.say(format!("ดันทอง -> ยังเห็นป้ายมอน {p:?} แม้แถบแดงหาย ตรวจซ้ำก่อนเดินหรือโดด"));
                wait(0.10);
                continue;
            }
            finisher::Decision::Strike(p) => {
                obs.mobs.push(p);
                s.say(format!("ดันทอง -> ยืนยันป้ายมอนเลือดต่ำ {p:?} ตีซ้ำบนชั้นเดิม"));
            }
            finisher::Decision::None => {}
        }
        let same = if let Some(mob) = stationary { vec![mob] } else {
            combat::reachable(&mut survey, pin, (mx, my), &obs.mobs)
        };
        let message = if let Some(mob) = same.iter().copied().min_by_key(|&(x, _)| (x - mx).abs()) {
            clear = ClearWindow::default();
            jumps.launch_pin = None;
            jumps.failures = 0;
            jumps.blocked = 0;
            jumps.gap_reads = 0;
            survey.pending_walk = None;
            survey.previous = None;
            survey.stalled = 0;
            survey.upper_empty = None;
            let dx = mob.0 - mx;
            let follow_up = matches!(finish, finisher::Decision::Strike(_));
            let remaining = if follow_up { 0 } else { combat::fill(&frame, mob) };
            let action = if stationary.is_some() { combat::Strike::Attack } else {
                fight.grounded(pin, dx, remaining, limits)
            };
            let label = match action {
                combat::Strike::Reposition(step) => {
                    s.say(format!("ดันทอง -> ขยับหามุมตีใหม่ {step:+} หมุด {pin:?} มอน {mob:?}"));
                    combat::walk_delta(s, step)?;
                    tracker = Tracker::default();
                    wait(0.3);
                    continue;
                }
                combat::Strike::Approach(target) => {
                    toward_jump_with_margin(s, f64::from(pin.0), target, 0.)?;
                    "เดินเข้าจุดและตี"
                }
                combat::Strike::Face(step) => {
                    combat::walk_delta(s, step)?;
                    if step > 0 { "หันขวาตี" } else { "หันซ้ายตี" }
                }
                combat::Strike::Attack if stationary.is_some() && tracker.map.using_backup() => "ยืนตีจากป้ายสำรอง",
                combat::Strike::Attack if stationary.is_some() => "ยืนตีจากมินิแมพ",
                combat::Strike::Attack => "ยืนตี",
            };
            if stopped(stop_file) {return Ok(0);}
            let first = skill;
            attack(s, &mut skill)?;
            if stationary.is_none() {
                if let Some(r) = &mut survey.recheck {
                    let was_engaged = r.engaged;
                    r.direct_attack(pin, (mx, my), mob);
                    if combat_log && !was_engaged && r.engaged {
                        s.say(format!("ดันทอง -> พบมอนกลับเข้าแนวโจมตีชั้น 3 {mob:?} หมุด {pin:?} รอตรวจพื้นที่ด้านล่าง"));
                    }
                }
            }
            if combat_log {
                let hold = action == combat::Strike::Attack && fight.holding_for_damage();
                s.say(format!("ดันทอง -> วนสกิล {} พิกัด {:?} หมุด {pin:?} มอน {mob:?} แถบ {remaining} ยืนต่อ {hold} {label} ผู้เล่น ({mx}, {my})",
                    first+1, SKILLS[first]));
            }
            if follow_up {
                wait(0.20);
            }
            format!("{label} หมุด {pin:?} ระยะ {dx:+} | มอนชั้นนี้ {} ตัว",same.len())
        } else {
            fight = combat::Fight::default();
            let band = floor_band(pin.1);
            let seen_before = survey.seen[band];
            let previous_return = survey.return_from;
            let checked = survey.clear_view(&mut clear, pin, (mx, my), &obs.mobs);
            if previous_return.is_some() && survey.return_from.is_none() {
                jumps.launch_pin = None;
                jumps.uncertain = false;
                s.say(format!("ดันทอง -> ยกเลิกย้อนชั้น 2 หลังตีมอนชั้น 3 และตรวจไม่พบมอนล่าง {CLEAR_FRAMES} ภาพ หมุด {pin:?}"));
            } else if combat_log && previous_return != survey.return_from {
                s.say(format!("ดันทอง -> ยืนยันมอนชั้นล่าง {:?} หมุด {pin:?} ผู้เล่น ({mx}, {my})", clear.lower_target));
            }
            let transfer = survey.transfer_ready(pin, &clear, scan_floor);
            let ready = checked || transfer;
            if combat_log && seen_before != survey.seen[band] {
                s.say(format!("ดันทอง -> ยืนยันมอนฝั่งเดิม {REOPEN_FRAMES} ภาพ หมุด {pin:?} ตรวจใหม่"));
            }
            if combat_log && transfer && clear.frames == CROSSING_FRAMES {
                s.say(format!("ดันทอง -> ยืนยันทางข้ามชั้น 1 หมุด {pin:?} ด้วย {CROSSING_FRAMES} ภาพ"));
            }
            let onward = survey.continuation(pin, &clear);
            if let Some(target) = onward.filter(|_| !scan_floor && !climb.active() && survey.return_from.is_none()) {
                jumps.launch_pin = None;
                clear = ClearWindow::default();
                survey.walk(s, pin, target, limits)?;
                s.say(format!("ดันทอง -> ทางโล่ง เดินต่อจาก {pin:?} ไป X={target}"));
                continue;
            }
            if !ready {
                jumps.launch_pin = None;
                wait(0.10);
                let required = if !scan_floor && survey.bottom_transfer(pin) && clear.below == 0 {
                    CROSSING_FRAMES
                } else { CLEAR_FRAMES };
                format!("ตรวจมอนชั้นเดิม {}/{required} หมุด {pin:?}", clear.frames)
            } else {
                if survey.return_from.is_some() && climb.active() {
                    climb = recovery::Recovery::default();
                }
                let back = climb.next(pin);
                if let Some(action) = &back {
                    s.say(format!("ดันทอง -> ทางกลับจาก {pin:?} เลือก {action:?}"));
                }
                let searching = survey.search_lower;
                let route = back.unwrap_or_else(|| survey.next_step(pin, (mx, my), &obs.mobs));
                if !searching && survey.search_lower {
                    s.say("ดันทอง -> ตรวจยอดครบแล้วยังไม่ชนะ ลงชั้น 1 เพื่อเริ่มค้นมอนใหม่");
                }
                match route {
                    Route::Walk(target) => {
                        clear = ClearWindow::default();
                        jumps.launch_pin = None;
                        survey.walk(s, pin, target, limits)?;
                        format!("เดินตรวจมอน ไปที่ X={target} ตรวจซ้ายขวา {:?}", survey.seen[band])
                    }
                    Route::Jump(up) => {
                        if route_test && band == 2 && up {
                            s.say("จบทดสอบ -> ตรวจครบทั้งสองฝั่งก่อนชั้นบนสุดแล้ว");
                            return Ok(1);
                        }
                        jumps.attempt(s, pin, up, limits, &frame)?;
                        // A walk to the launch point invalidates the previous viewpoint.
                        if jumps.launch_pin.is_none() {
                            clear = ClearWindow::default();
                        }
                        if jumps.pending.is_some() {
                            climb.planned_jump(up);
                            s.say(format!("ดันทอง -> โดด{}จากหมุด {pin:?} ตรวจซ้ายขวา {:?} ข้ามไป {:?}",
                                if up { "ขึ้น" } else { "ลง" }, survey.seen[band], survey.cross_to));
                            continue;
                        }
                        format!("เข้าจุดโดด ตรวจมอนซ้ำ หมุด {pin:?}")
                    }
                }
            }
        };
        if last_status.elapsed() >= Duration::from_millis(800) {
            s.say(format!("ดันทอง -> {message}"));
            last_status = Instant::now();
        }
    }
    s.say("ดันทอง -> ครบเวลาที่กำหนด หยุดฟาร์ม");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint(f: &mut Frame, (top, bottom, left, right): Region, color: [u8; 3]) {
        for y in top..bottom {
            for x in left..right {
                let pos = (y as usize * f.width as usize + x as usize) * 3;
                f.bgr[pos..pos + 3].copy_from_slice(&color);
            }
        }
    }

    #[test]
    fn player_search_casts_once_until_direct_reacquisition() -> Result<()> {
        use pin_track::Read::*;
        let mut search = PlayerSearch::default();
        let mut taps = Vec::new();
        let mut press = |p| { taps.push(p); Ok(true) };
        for i in 1..=40 {
            search.observe(Missing);
            assert_eq!(search.attack_once(&mut press)?, (i == 3).then_some(3));
        }
        assert_eq!(search.frames, 30);
        search.frames = 0; // The movement probe cannot rearm the combo.
        for sample in [Missing, Missing, Missing, Verify,
            Standing { player: (980, 600), mob: (1000, 640) }, Missing, Missing, Missing]
        {
            search.observe(sample);
            assert_eq!(search.attack_once(&mut press)?, None);
        }
        search.observe(Direct((990, 600)));
        assert_eq!(search.frames, 0);
        for i in 1..=3 {
            search.observe(Missing);
            assert_eq!(search.attack_once(&mut press)?, (i == 3).then_some(3));
        }
        assert_eq!(taps, SKILLS.repeat(2));
        let half = taps[..3].iter().map(|&p| crate::viewport::input(crate::viewport::HALF, p))
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(half, [(765, 396), (819, 396), (873, 396)]);
        Ok(())
    }

    #[test]
    fn player_search_cancellation_never_replays_a_partial_combo() -> Result<()> {
        for stop_after in 0..3 {
            let mut search = PlayerSearch::default();
            for _ in 0..3 { search.observe(pin_track::Read::Missing); }
            let mut taps = Vec::new();
            let sent = search.attack_once(|p| {
                if taps.len() == stop_after { return Ok(false); }
                taps.push(p);
                Ok(true)
            })?;
            assert_eq!(sent, Some(stop_after));
            assert_eq!(taps, SKILLS[..stop_after]);
            search.observe(pin_track::Read::Missing);
            assert_eq!(search.attack_once(|_| panic!("unexpected repeat"))?, None);
        }
        Ok(())
    }

    #[test]
    #[ignore = "local 960x540 gold_look captures"]
    fn replay_player_search_guard() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let mut count = 0;
        for index in 1..=10 {
            let path = root.join(format!("shots/gold_look_{index}.png"));
            if !path.exists() { continue; }
            let f = v.decode_image(&path)?;
            let obs = observe(&v, &f, None)?;
            if obs.player.is_some() || obs.marker.is_none() || obs.cleared { continue; }
            let mut search = PlayerSearch::default();
            let mut track = pin_track::Track::default();
            let mut taps = Vec::new();
            for _ in 0..6 {
                search.observe(track.read(&v, &f, None, obs.marker.unwrap(), &obs, None));
                search.attack_once(|p| {
                    if !search_attack_ready(&v, &f) { return Ok(false); }
                    taps.push(p);
                    Ok(true)
                })?;
            }
            assert_eq!(taps, SKILLS, "screen {index}");
            for area in [MAP_EXPANDED, (0, 60, 0, 310)] {
                let mut masked = f.clone();
                paint(&mut masked, area, [0; 3]);
                assert!(!search_attack_ready(&v, &masked));
            }
            println!("screen {index}: {} mobs, sent {taps:?}", obs.mobs.len());
            count += 1;
        }
        assert!(count > 0);
        Ok(())
    }

    #[test]
    fn enter_button_needs_two_consistent_margins() {
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        assert_eq!(enter_color(&f), None);
        paint(&mut f, (900, 990, 1500, 1850), [7, 120, 149]);
        assert_eq!(enter_color(&f), Some(EnterColor::Dim));
        paint(&mut f, (900, 990, 1500, 1650), [13, 208, 254]);
        assert_eq!(enter_color(&f), None);
        paint(&mut f, (900, 990, 1650, 1850), [13, 208, 254]);
        assert_eq!(enter_color(&f), Some(EnterColor::Bright));
    }

    #[test]
    #[ignore = "local screen 2 dungeon directory capture"]
    fn replay_exhausted_gold_entries() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let f = v.decode_image(&root.join("shots/directory2.png"))?;
        assert_eq!(enter_color(&f), Some(EnterColor::Dim));
        assert!(gold_exhausted(&v, &f).is_some());
        for region in [
            (125, 235, 395, 857),   // another dungeon
            (200, 230, 365, 403),   // overlay
            (765, 883, 1480, 1880), // missing gem offer
            (0, 110, 1770, 1920),   // no exit
            (118, 235, 876, 1080),  // floor not loaded
        ] {
            let mut changed = f.clone();
            paint(&mut changed, region, [0; 3]);
            assert!(gold_exhausted(&v, &changed).is_none(), "{region:?}");
        }
        let mut ready = f.clone();
        for x in [1560, 1750] {
            paint(&mut ready, (925, 962, x, x + 50), [13, 208, 254]);
        }
        assert_eq!(enter_color(&ready), Some(EnterColor::Bright));
        assert!(gold_exhausted(&v, &ready).is_none());
        Ok(())
    }

    #[test]
    fn name_rescan_stays_on_the_continuous_floor_and_never_repeats_blindly() {
        assert_eq!(name_rescan_step((141, 71), false), Some(8));
        assert_eq!(name_rescan_step((212, -13), false), Some(-8));
        assert_eq!(name_rescan_step((212, -13), true), None);
        for p in [(141, 40), (141, -75), (141, -108), (243, 71), (88, 0)] {
            assert_eq!(name_rescan_step(p, false), None);
        }
    }

    #[test]
    #[ignore = "local screen 8 captures"]
    fn replay_dimmed_gold_map() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        for (name, pin) in [
            ("04-second-fight", (150, -74)),
            ("05-minimap", (150, -74)),
            ("06-minimap", (141, -76)),
        ] {
            let mut f = v.decode_image(&root.join(format!("shots/gold-chain-8/{name}.png")))?;
            assert!(expanded(&v, &f), "{name}");
            assert_eq!(map_pin(&v, &f), Some(pin), "{name}");
            // Keep the same minus and pin but remove the lower map.
            for y in 246..360 {
                f.bgr[(y * 1920 + 1556) * 3..(y * 1920 + 1906) * 3].fill(0);
            }
            assert!(!expanded(&v, &f), "{name}");
        }
        Ok(())
    }

    #[test]
    fn short_bottom_name_needs_one_backed_title_and_no_enemy_bar() {
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        let mut neutral = vec![0; 1920 * 1080];
        let b = Blob { x: 791, y: 843, w: 61, h: 8, area: 473.0 };
        for y in 843..851 {
            neutral[y * 1920 + 791..y * 1920 + 852].fill(255);
        }
        let read = |f: &Frame| short_bottom_name(f, &neutral, &[b], &[]);
        assert_eq!(read(&f), None);
        for y in 822..831 {
            for x in 763..879 {
                if x % 6 < 4 {
                    let i = (y * 1920 + x) * 3;
                    f.bgr[i..i + 3].copy_from_slice(&[42, 110, 78]);
                }
            }
        }
        assert_eq!(read(&f), Some((821, 851)));
        assert_eq!(short_bottom_name(&f, &neutral, &[b], &[(771, 829)]), None);
        for y in 855..858 {
            for x in 766..880 {
                f.bgr[(y * 1920 + x) * 3 + 2] = 245;
            }
        }
        assert_eq!(read(&f), None);
        for y in 851..858 {
            f.bgr[(y * 1920 + 766) * 3..(y * 1920 + 880) * 3].fill(220);
        }
        assert_eq!(read(&f), None);
    }

    #[test]
    #[ignore = "local screen 5 dungeon captures"]
    fn replay_short_bottom_name() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let mut tracker = Tracker::default();
        for file in ["live5", "now5", "check5"] {
            let f = v.decode_image(&root.join(format!("shots/diag-1145/{file}.png")))?;
            let mut obs = observe(&v, &f, tracker.last)?;
            assert_eq!(obs.marker, Some((141, 71)), "{file}");
            assert_eq!(obs.player, Some((821, 851)), "{file}");
            let raw = obs.player;
            tracker.update(&v, &f, &mut obs)?;
            assert_eq!(tracker.map.read(&v, &f, None, (141, 71), &obs, raw),
                pin_track::Read::Direct((821, 851)), "{file}");
        }
        Ok(())
    }

    #[test]
    fn bottom_name_just_above_chat_is_still_trackable() -> Result<()> {
        let mut v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        v.prepare_half_ui();
        let f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920*1080*3] };
        for (p, valid) in [
            ((952,853),true), ((827,854),true), ((827,862),false),
            ((827,679),false), ((1470,854),false),
        ] {
            let mut obs = Observation {
                player: Some(p), marker: Some((143,72)), mobs: vec![], cleared: false,
            };
            Tracker::default().update(&v,&f,&mut obs)?;
            assert_eq!(obs.player, valid.then_some(p));
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_short_solo_name_under_map_and_effects() -> Result<()> {
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        for (i, ids) in [(3, [67578, 123583, 192122]), (4, [60783, 71344, 219985])] {
            let read = |name: &str| -> Result<Frame> {
                let mut f = v.decode_image(Path::new(&format!("shots/route-pass2-1798580318154/mumu{i}/{name}.png")))?;
                f.bgr = crate::viewport::expand(&v, &f.bgr, 3);
                (f.width, f.height) = crate::viewport::FULL;
                Ok(f)
            };
            let plate = name_reference(&read("start")?).with_context(|| format!("no reference {i}"))?;
            for id in ids {
                let f = read(&format!("sample-{id}"))?;
                let pin = map_pin(&v, &f).context("pin")?;
                let p = locate_name(&v, &f, &plate, pin).context("missing name")?;
                assert!((740..=808).contains(&p.1));
            }
        }
        for i in [1, 2] {
            let file = format!("shots/route-pass2-1798580318154/mumu{i}/start.png");
            let mut f = v.decode_image(Path::new(&file))?;
            f.bgr = crate::viewport::expand(&v, &f.bgr, 3);
            (f.width, f.height) = crate::viewport::FULL;
            assert!(name_reference(&f).is_none(), "wide name {i}");
        }
        Ok(())
    }

    #[test]
    fn map_buttons_are_not_player_labels() {
        assert!(in_hud((1629, 390)));
        assert!(in_hud((1540, 402)));
        assert!(!in_hud((1488, 390)));
        assert!(!in_hud((1629, 480)));
    }

    #[test]
    fn upper_step_on_floor_two_is_not_a_new_floor_or_a_fall() {
        let mut climb = recovery::Recovery::default();
        for p in [(132, 42), (92, 36), (73, 20), (73, 20), (109, 34), (109, 34)] {
            assert_eq!(floor_band(p.1), 1);
            climb.observe(p);
            assert!(!climb.active());
        }
        assert_eq!(floor_band(5), 2);
        let mut jump = JumpCheck { pending: Some(((73, 20), true)), ..Default::default() };
        for _ in 0..4 {
            jump.check(Some((70, 1)));
        }
        assert!(jump.pending.is_none());
        assert_eq!(jump.failures, 0);
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_buttons_never_seed_or_reacquire_the_tracker() -> Result<()> {
        use crate::viewport;
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        for (index, ids) in [
            (1, &[100993, 106173, 107973, 109773, 111497][..]),
            (2, &[92310, 97553, 99277, 100997, 103306, 103817, 104406][..]),
        ] {
            let mut t = Tracker::default();
            for id in ids {
                let file = format!("shots/route-pass-1798579674535/mumu{index}/sample-{id}.png");
                let mut f = v.decode_image(Path::new(&file))?;
                f.bgr = viewport::expand(&v, &f.bgr, 3);
                (f.width, f.height) = viewport::FULL;
                let mut obs = observe(&v, &f, t.last)?;
                assert!(!obs.player.is_some_and(in_hud), "{file} {:?}", obs.player);
                t.update(&v, &f, &mut obs)?;
                assert!(!obs.player.is_some_and(in_hud), "{file} {:?}", obs.player);
                assert!(!t.pending.is_some_and(in_hud));
            }
            assert!(t.last.is_some() || t.plate.is_none());
        }
        Ok(())
    }

    #[test]
    fn opposite_flash_during_combat_does_not_force_an_empty_round_trip() {
        for (pin, band) in [((252, 35), 1), ((215, -78), 4)] {
            let mut r = Survey::default();
            r.seen[band] = [true, false];
            let player = (1177, 492);
            let far = (343, 569);
            let near = (1056, 518);
            assert_eq!(combat::reachable(&mut r, pin, player, &[near, far]), [near]);
            assert_eq!(r.seen[band], [true, false]);
            let mut w = ClearWindow::default();
            for _ in 1..CLEAR_FRAMES {
                assert!(!r.clear_view(&mut w, pin, player, &[]));
            }
            // A sighting just before the jump pauses it without erasing memory.
            assert!(!r.clear_view(&mut w, pin, player, &[far]));
            assert!(r.clear_view(&mut w, pin, player, &[]));
            assert_eq!(r.next_step(pin, player, &[]), Route::Jump(true));
        }
    }

    #[test]
    fn repeated_opposite_target_reopens_each_split_in_both_directions() {
        for (y, band) in [(42, 1), (-77, 4)] {
            for (x, dx) in [(144, 510), (210, -510)] {
                let mut r = Survey::default();
                r.seen[band] = [true; 2];
                r.cleared[band] = true;
                let mut w = ClearWindow::default();
                let p = (x, y);
                let player = (960, 510);
                for i in 1..=CLEAR_FRAMES {
                    let target = (960 + dx + i as i32, 542);
                    assert!(combat::reachable(&mut r, p, player, &[target]).is_empty());
                    assert_eq!(r.clear_view(&mut w, p, player, &[target]), i == CLEAR_FRAMES);
                    assert_eq!(r.cleared[band], i < REOPEN_FRAMES);
                }
                assert_eq!(r.next_step(p, player, &[]), Route::Jump(false));
                assert_eq!(r.cross_to, Some(1 - side(x)));
            }
        }
    }

    fn crossing_right() -> Survey {
        let mut r = Survey::default();
        r.seen[0] = [true; 2];
        r.cleared[0] = true;
        r.seen[1] = [true, false];
        r.cross_to = Some(1);
        r
    }

    #[test]
    fn short_check_is_only_for_a_confirmed_bottom_transfer() {
        let mut r = crossing_right();
        let mut w = ClearWindow::default();
        let p = (221, 69);
        let a = (1152, 768);
        for i in 1..=CROSSING_FRAMES {
            assert!(!r.clear_view(&mut w, p, a, &[]));
            assert_eq!(r.transfer_ready(p, &w, false), i == CROSSING_FRAMES);
        }
        assert!(!r.transfer_ready(p, &w, true));
        for other in [(98, 71), (144, 42), (150, -46), (150, -110)] {
            assert!(!r.transfer_ready(other, &w, false));
        }
        r.return_from = Some(1);
        assert!(!r.transfer_ready(p, &w, false));
        r.return_from = None;
        r.cross_to = None;
        assert!(!r.transfer_ready(p, &w, false));
        r.cross_to = Some(1);
        r.seen[1] = [false; 2];
        assert!(!r.transfer_ready(p, &w, false));
        r.seen[1] = [true, false];
        assert!(!r.clear_view(&mut w, (230, 70), a, &[]));
        assert!(!r.transfer_ready((230, 70), &w, false));
        assert_eq!(combat::reachable(&mut r, p, a, &[(1160, 796)]), [(1160, 796)]);
        assert!(!r.bottom_transfer(p));
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_bottom_transfer_still_checks_player_monsters_and_landing() -> Result<()> {
        use crate::viewport;
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        for (index, ids) in [(2, [105336, 107133, 108932]), (4, [64378, 66177, 67972])] {
            let mut t = Tracker::default();
            let mut w = ClearWindow::default();
            let mut r = crossing_right();
            for (i, id) in ids.into_iter().enumerate() {
                let file = format!("shots/route-combat-1798578824854/mumu{index}/sample-{id}.png");
                let mut f = v.decode_image(Path::new(&file))?;
                f.bgr = viewport::expand(&v, &f.bgr, 3);
                (f.width, f.height) = viewport::FULL;
                let mut obs = observe(&v, &f, t.last)?;
                t.update(&v, &f, &mut obs)?;
                let p = obs.marker.context("missing map pin")?;
                let a = obs.player.context("missing player")?;
                assert_eq!(t.finish_check(&f, Some(&v), p, a, &obs.mobs), finisher::Decision::None);
                assert!(combat::reachable(&mut r, p, a, &obs.mobs).is_empty());
                assert!(!r.clear_view(&mut w, p, a, &obs.mobs));
                assert_eq!(r.transfer_ready(p, &w, false), i >= 1, "{file}");
                if i >= 1 {
                    assert_eq!(r.next_step(p, a, &obs.mobs), Route::Jump(true));
                    assert_eq!(landing::inspect(&f, p, true, true), landing::Landing::Supported);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn empty_summit_restarts_the_whole_sweep_at_floor_one() {
        let mut r = Survey { cleared: [true; 6], seen: [[true; 2]; 6], ..Survey::default() };
        let player = (800, 570);
        assert_eq!(r.next_step((140, -111), player, &[]), Route::Jump(false));
        for pin in [(140, -77), (140, -47), (140, -12), (140, 42)] {
            r.landed(pin);
            assert!(r.search_lower);
            assert_eq!(r.next_step(pin, player, &[]), Route::Jump(false));
            assert_eq!(r.cross_to, None);
            assert!(!r.cleared[floor_band(pin.1)]);
        }
        r.landed((145, 70));
        assert!(!r.search_lower);
        assert_eq!(r.seen, [[false; 2]; 6]);
        assert_eq!(r.cleared, [false; 6]);
        assert_eq!(r.next_step((145, 70), player, &[]), Route::Walk(98.));
        assert_eq!(r.next_step((98, 70), player, &[]), Route::Walk(253.));
        assert_eq!(r.next_step((253, 70), player, &[]), Route::Jump(true));
        r.landed((212, 42));
        assert_eq!(r.next_step((212, 42), player, &[]), Route::Jump(false));
        assert_eq!(r.cross_to, Some(0));
    }

    #[test]
    fn upper_timer_restarts_after_combat_and_preserves_descent_on_retry() {
        let t = Instant::now();
        let mut r = Survey::default();
        let p = (159, -74);
        assert!(!r.upper_timeout(p, true, t));
        assert!(!r.upper_timeout(p, true, t + UPPER_WAIT - Duration::from_millis(1)));
        assert!(!r.upper_timeout(p, false, t + UPPER_WAIT));
        assert!(!r.upper_timeout(p, true, t + UPPER_WAIT * 2));
        assert!(!r.upper_timeout((145, -47), true, t + UPPER_WAIT * 3));
        assert!(!r.upper_timeout(p, true, t + UPPER_WAIT * 4));
        assert!(r.upper_timeout((162, -110), true, t + UPPER_WAIT * 5));
        r.missed_jump();
        assert_eq!(r.next_step(p, (889, 685), &[]), Route::Jump(false));
        for pin in [(145, 70), (145, 70), (145, 42), (145, 71), (146, 71), (145, 72)] {
            assert!(!r.bottom_recovered(pin));
        }
        assert!(r.bottom_recovered((145, 70)));
        assert!(!r.search_lower);
    }

    #[test]
    fn narrow_split_pin_requires_a_unique_intact_pair_of_columns() {
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        let add = |f: &mut Frame, x| {
            paint(f, (239, 256, x, x + 2), [17, 215, 236]);
            paint(f, (247, 256, x - 1, x), [17, 215, 236]);
            paint(f, (248, 250, x - 2, x - 1), [17, 215, 236]);
            paint(f, (245, 247, x + 1, x + 2), [93, 195, 236]);
        };
        add(&mut f, 1715);
        assert_eq!(split_stem(&f), Some((159, 59)));
        assert_eq!(locked_stem(&f, (159, -74), false), None);
        let mut broken = f.clone();
        paint(&mut broken, (246, 247, 1715, 1717), [0; 3]);
        assert_eq!(split_stem(&broken), None);
        paint(&mut broken, (235, 260, 1700, 1730), [17, 215, 236]);
        assert_eq!(split_stem(&broken), None);
        add(&mut f, 1762);
        assert_eq!(split_stem(&f), None);
    }

    #[test]
    #[ignore = "local screen 1 captures from the split platform"]
    fn replay_inner_split_pin_and_descent() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        for id in ["gold_chain_error_1", "gold_look_1", "index1"] {
            let f = v.decode_image(&root.join(format!("shots/{id}.png")))?;
            let pin = (159, -74);
            assert_eq!(yellow_stem(&f, true, true), None);
            assert_eq!(map_pin(&v, &f), Some(pin));
            assert_eq!(landing::inspect(&f, pin, false, true), landing::Landing::Supported);
            let mut obscured = f.clone();
            paint(&mut obscured, (285, 350, 1625, 1840), [0; 3]);
            assert_eq!(map_pin(&v, &obscured), None);
            let mut r = Survey::default();
            let t = Instant::now();
            assert!(!r.upper_timeout(pin, true, t));
            assert!(r.upper_timeout(pin, true, t + UPPER_WAIT));
            assert_eq!(r.next_step(pin, (889, 685), &[]), Route::Jump(false));
            let (pad, _) = JumpCheck::default().launch_plan(pin, false);
            assert!(pad < 159.);
        }
        Ok(())
    }


    #[test]
    fn summit_rescan_preserves_launch_until_the_jump_is_confirmed() {
        let mut r = Survey { cleared: [true; 6], seen: [[true; 2]; 6], ..Survey::default() };
        for _ in 0..3 {
            assert_eq!(r.next_step((140, -111), (800, 570), &[]), Route::Jump(false));
        }
        r.landed((140, -77));
        assert_eq!(r.seen[4], [false, false]);
        assert!(!r.cleared[4]);
    }

    #[test]
    fn memory_survives_a_return_but_reopens_on_new_enemies() {
        let mut r = Survey::default();
        let player = (960, 510);
        assert_eq!(r.next_step((98, -8), player, &[]), Route::Walk(253.));
        assert_eq!(r.next_step((251, -6), player, &[]), Route::Jump(true));
        assert!(r.cleared[2]);
        r.landed((144, -47));
        r.landed((144, -9));
        assert_eq!(r.next_step((144, -9), player, &[]), Route::Jump(true));
        r.enemy((144, -9), 380);
        assert!(!r.cleared[2]);
        assert_eq!(r.next_step((144, -9), player, &[]), Route::Walk(253.));
    }

    #[test]
    fn recheck_only_cancels_after_a_matching_hit_and_four_local_clear_frames() {
        for (pin, player, low, attack_pin, actor, mob) in [
            ((249,-7), (1130,517), (903,723), (212,-13), (840,471), (929,628)),
            ((237,-7), (1040,521), (952,717), (233,-8), (1010,520), (943,643)),
        ] {
            let mut r = Survey::default();
            r.cleared[1] = true;
            r.seen[1] = [true; 2];
            let mut w = ClearWindow::default();
            for _ in 0..CLEAR_FRAMES {
                r.clear_view(&mut w, pin, player, &[low]);
            }
            assert_eq!(r.return_from, Some(2));
            assert_eq!(combat::reachable(&mut r, attack_pin, actor, &[mob]), [mob]);
            r.recheck.as_mut().unwrap().direct_attack(attack_pin, actor, mob);
            let mut w = ClearWindow::default();
            for _ in 0..CLEAR_FRAMES {
                r.clear_view(&mut w, (140,-5), (1060,510), &[]);
            }
            assert_eq!(r.return_from, Some(2), "other end cannot disprove a target");
            let here = (250,-6);
            for i in 1..=CLEAR_FRAMES {
                r.clear_view(&mut w, here, (1143,524), &[]);
                assert_eq!(r.cleared[1], i == CLEAR_FRAMES);
            }
            assert_eq!(r.seen[1], [true; 2]);
            assert_eq!(r.return_from, None);
            assert_eq!(r.next_step(here, (1143,524), &[]), Route::Walk(98.));
            assert_eq!(r.next_step((98,-5), (820,510), &[]), Route::Jump(true));
        }
    }

    #[test]
    fn center_stair_flyer_is_checked_again_before_reopening_floor_two() {
        // MuMu 4 at 86.293 s, 87.854 s and after the hit at x=169.
        let mut survey = Survey::default();
        survey.cleared[1] = true;
        survey.seen[1] = [true; 2];
        let mut w = ClearWindow::default();
        for _ in 0..CLEAR_FRAMES {
            survey.clear_view(&mut w, (175, -14), (1111, 471), &[(672, 711)]);
        }
        assert_eq!(survey.return_from, Some(2));
        let r = survey.recheck.as_mut().expect("raised stair");
        r.direct_attack((215, -12), (1236, 482), (495, 653));
        assert!(r.engaged);
        let mut w = ClearWindow::default();
        for _ in 0..CLEAR_FRAMES {
            survey.clear_view(&mut w, (169, -13), (798, 471), &[(855, 226)]);
        }
        assert_eq!(survey.return_from, None);
        assert!(survey.cleared[1]);
        assert!(LowerRecheck::candidate((175, 1), (1111, 471), (672, 711)).is_none());
        assert!(LowerRecheck::candidate((175, -14), (1111, 471), (672, 748)).is_none());
    }

    #[test]
    fn unrelated_late_or_persistent_lower_targets_keep_the_return() {
        for case in ["other", "expired", "persistent", "uncleared", "deep", "hud"] {
            let mut r = Survey::default();
            if case != "uncleared" {
                r.cleared[1] = true;
                r.seen[1] = [true; 2];
            }
            let p = (237, -7);
            let a = (1040, 521);
            let low = match case { "deep" => (952, 798), "hud" => (1400, 717), _ => (952, 717) };
            let mut w = ClearWindow::default();
            for _ in 0..CLEAR_FRAMES {
                r.clear_view(&mut w, p, a, &[low]);
            }
            if let Some(r) = &mut r.recheck {
                if case == "expired" { r.seen -= Duration::from_secs(3); }
                r.direct_attack(p, a, (if case == "other" { 1250 } else { low.0 }, 588));
            }
            let mut w = ClearWindow::default();
            if case == "persistent" {
                for _ in 0..2 { r.clear_view(&mut w, p, a, &[low]); }
            }
            let player = if case == "hud" { (1150, 521) } else { a };
            for _ in 0..CLEAR_FRAMES {
                r.clear_view(&mut w, p, player, &[]);
            }
            assert_eq!(r.return_from, Some(2), "{case}");
            assert!(!r.cleared[1]);
        }
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_flying_mobs_on_floor_three_match_following_attacks() -> Result<()> {
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        // The saved images are sparse. Use measured attack positions from
        // route.log and exercise the consecutive-frame counter separately.
        for (t, attack_pin, actor, mob) in [
            (96232, (212,-13), (840,471), (929,628)),
            (151502, (233,-8), (1010,520), (943,643)),
        ] {
            let path = format!("shots/route-pass42-1798582880121/mumu1/sample-{t}.png");
            let mut f = v.decode_image(Path::new(&path))?;
            f.bgr = crate::viewport::expand(&v, &f.bgr, 3);
            (f.width, f.height) = crate::viewport::FULL;
            let obs = observe(&v, &f, None)?;
            let pin = obs.marker.context("pin")?;
            let player = obs.player.context("player")?;
            let mut w = ClearWindow::default();
            w.observe(pin, player, &obs.mobs);
            let (x,y) = w.lower_target.context("lower target")?;
            let mut r = LowerRecheck::candidate(pin, player, (x, y)).context("flyer")?;
            r.direct_attack(attack_pin, actor, mob);
            assert!(r.visible_again((250,-6), (1143,524)), "sample {t}");
        }
        let path = "shots/route-pass43-1798583615757/mumu4/sample-87324.png";
        let mut f = v.decode_image(Path::new(path))?;
        f.bgr = crate::viewport::expand(&v, &f.bgr, 3);
        (f.width, f.height) = crate::viewport::FULL;
        let obs = observe(&v, &f, None)?;
        let mut r = LowerRecheck::candidate((175,-14), (1111,471), (672,711)).context("stair")?;
        let pin = obs.marker.context("stair pin")?;
        let actor = obs.player.context("stair player")?;
        for mob in combat::reachable(&mut Survey::default(), pin, actor, &obs.mobs) {
            r.direct_attack(pin, actor, mob);
        }
        assert!(r.engaged);
        Ok(())
    }

    #[test]
    fn cleared_lower_ledge_needs_a_consistent_target_to_reopen() {
        let mut r = Survey::default();
        r.cleared[1] = true;
        r.seen[1] = [true; 2];
        let mut window = ClearWindow::default();
        let p = (210, -13);
        for mobs in [&[(750, 756)][..], &[(752, 757)], &[], &[]] {
            r.clear_view(&mut window, p, (850, 510), mobs);
        }
        assert_eq!(r.return_from, None);
        for x in [450, 1150, 470, 1000] {
            r.clear_view(&mut window, p, (850, 510), &[(x, 756)]);
        }
        assert_eq!(r.return_from, None);
        for x in [1004, 1005, 1008] {
            r.clear_view(&mut window, p, (850, 510), &[(x, 756)]);
        }
        assert_eq!(r.return_from, Some(2));
        assert!(!r.cleared[1]);
    }

    #[test]
    fn continuation_never_clears_a_side_or_crosses_a_floor_boundary() {
        let mut r = Survey::default();
        let window = ClearWindow { frames: 1, ..Default::default() };
        for (pin, expected) in [
            ((215, 71), Some(253.)), ((175, 71), None), ((185, 40), None), ((249, 70), None)
        ] {
            r.pending_walk = Some(((175, 71),253.));
            assert_eq!(r.continuation(pin, &window), expected);
            assert_eq!(r.continuation(pin, &window), None);
            assert_eq!(r.seen[0], [false; 2]);
        }
        r.pending_walk = Some(((175, 71),253.));
        assert_eq!(r.continuation((215,70), &ClearWindow { below: 1, ..window }), None);
    }
    #[test]
    fn survey_heads_to_the_enemy_only_after_both_ends_are_clear() {
        let mut r = Survey::default();
        let player = (919, 677);
        let mobs = [(1471, 248), (674, 401)];
        assert_eq!(r.next_step((175, -46), player, &mobs), Route::Walk(RIGHT));
        assert_eq!(r.cross_to, None);
        assert_eq!(r.next_step((208, -46), player, &mobs), Route::Walk(LEFT));
        assert_eq!(r.next_step((146, -47), player, &mobs), Route::Jump(true));
        assert_eq!(r.cross_to, Some(0));
        r.landed((132, -76));
        assert_eq!(r.cross_to, None);
        assert_eq!(r.next_step((132, -76), player, &[]), Route::Jump(false));
        r.landed((142, -47));
        assert_eq!(r.next_step((142, -47), player, &mobs), Route::Walk(RIGHT));
        assert_eq!(r.next_step((208, -47), player, &mobs), Route::Jump(true));
        r.landed((210, -76));
        assert_eq!(r.next_step((210, -76), player, &[]), Route::Jump(true));
    }

    #[test]
    fn wide_name_with_effect_needs_a_title_and_no_enemy_bar() {
        let mut frame = Frame { width: 1920, height: 1080, bgr: vec![0; 1920*1080*3] };
        let mut mask = vec![0; 1920*1080];
        for y in 460..474 {
            mask[y*1920+1106..y*1920+1196].fill(255);
            mask[y*1920+1200..y*1920+1250].fill(255);
        }
        assert_eq!(titled_name(&frame, &mask, &[]), None);
        for y in 435..448 {
            for x in 1074..1228 {
                if x % 12 < 9 {
                    let i = (y*1920+x)*3;
                    frame.bgr[i..i+3].copy_from_slice(&[44,108,72]);
                }
            }
        }
        assert_eq!(titled_name(&frame, &mask, &[]), Some((1150,474)));
        assert_eq!(titled_name(&frame, &mask, &[(1100,452)]), None);
        for y in 478..484 {
            for x in 1090..1210 {
                frame.bgr[(y*1920+x)*3+2] = 240;
            }
        }
        assert_eq!(titled_name(&frame, &mask, &[]), None);
    }

    #[test]
    fn untitled_name_ignores_mob_labels_and_uses_the_upper_of_two_lines() {
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        let mut mask = vec![0; 1920 * 1080];
        for bottom in [686, 716] {
            for y in bottom-12..bottom {
                for x in 1176..1248 {
                    if x % 6 < 4 {
                        let i = y * 1920 + x;
                        mask[i] = 255;
                        f.bgr[3*i..3*i+3].fill(220);
                    }
                }
            }
            let (x, y) = plain_name(&f, &mask, &[]).expect("single name or aligned guild");
            assert!((x - 1212).abs() < 12 && y == 686, "{x},{y}");
            assert!(plain_name(&f, &mask, &[(1162, 664), (1162, 694)]).is_none());
        }
    }

    #[test]
    fn short_health_and_lava_are_separate() {
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        let rect = |f: &mut Frame, x: usize, y: usize, w: usize, h: usize, bgr: [u8; 3]| {
            for row in y..y+h {
                let i = (row * 1920 + x) * 3;
                for p in f.bgr[i..i+w*3].chunks_exact_mut(3) {
                    p.copy_from_slice(&bgr);
                }
            }
        };
        for left in [360, 720, 1070, 1240] {
            for dx in (6..98).step_by(8) {
                rect(&mut f, left+dx, 470, 4, 13, [220;3]);
            }
        }
        rect(&mut f, 360, 491, 5, 3, [20, 16, 230]);
        rect(&mut f, 720, 491, 80, 16, [0, 0, 240]);
        rect(&mut f, 1070, 491, 62, 5, [25, 16, 254]);
        rect(&mut f, 1070, 496, 64, 13, [22, 42, 170]);
        rect(&mut f, 1240, 491, 85, 5, [22, 42, 170]);
        let enemies = small_enemies(&f);
        assert_eq!(enemies.len(), 2, "{enemies:?}");
        assert!(enemies.contains(&(415, 487)));
        assert!(enemies.contains(&(1125, 487)));

        // MuMu 540p: the last three pixels under a player name must
        // survive both bar detection and the guild-tag filter.
        rect(&mut f, 360, 491, 5, 3, [0; 3]);
        rect(&mut f, 360, 491, 3, 5, [16, 6, 205]);
        let mut obs = Observation {
            player: Some((428, 454)),
            mobs: small_enemies(&f),
            marker: Some((258, 0)),
            cleared: false,
        };
        remove_guild_tag(&f, &mut obs);
        assert!(obs.mobs.contains(&(415, 487)), "{:?}", obs.mobs);
        rect(&mut f, 360, 491, 3, 5, [0; 3]);
        remove_guild_tag(&f, &mut obs);
        assert!(!obs.mobs.contains(&(415, 487)));
    }

    #[test]
    fn hp_fill_is_independent_of_the_white_numerals() -> Result<()> {
        let mut v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        v.prepare_half_ui();
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920*1080*3] };
        for y in 20..37 {
            for x in 80..183 {
                let i = (y*1920+x)*3;
                let p = if (23..34).contains(&y) && x >= 134 { [235;3] } else { [4,5,247] };
                f.bgr[i..i+3].copy_from_slice(&p);
            }
        }
        assert_eq!(hp_ratio(&v, &f), 0.5);
        f.bgr.fill(0);
        assert_eq!(hp_ratio(&v, &f), 0.0);
        Ok(())
    }

    #[test]
    fn narrow_summit_requires_one_long_unbroken_core() {
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0;1920*1080*3] };
        let paint = |f: &mut Frame, x: usize| {
            for dy in 0..15 {
                let cols = match dy { 0..=5 => 2..3, 6 => 2..4, _ => 1..4 };
                for dx in cols {
                    let off = ((204+dy)*1920+x+dx)*3;
                    f.bgr[off..off+3].copy_from_slice(&[20,215,236]);
                }
            }
        };
        paint(&mut f,1716);
        assert_eq!(thin_top_stem(&f),Some((162,22)));
        assert_eq!(locked_stem(&f,(162,-76),true),None);
        // Reproduce the four dim pixels in the middle of the summit pin.
        for y in 206..=209 {
            let off = (y * 1920 + 1718) * 3;
            f.bgr[off..off+3].copy_from_slice(&[22, 190, 204]);
        }
        assert_eq!(thin_top_stem(&f), Some((162, 22)));
        let i = (207*1920+1718)*3;
        f.bgr[i..i+3].fill(0);
        assert_eq!(thin_top_stem(&f),None);
        paint(&mut f,1716);
        paint(&mut f,1766);
        assert_eq!(thin_top_stem(&f),None);
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_summit_marker_near_notch() -> Result<()> {
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        let mut count = 0;
        for entry in std::fs::read_dir("shots/route-pass4-1798582052006/mumu1")? {
            let path = entry?.path();
            let Some(id) = path.file_stem().and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("sample-")).and_then(|s| s.parse::<u32>().ok()) else {continue};
            if !(214828..=232378).contains(&id) {continue;}
            let mut f = v.decode_image(&path)?;
            f.bgr = crate::viewport::expand(&v,&f.bgr,3);
            (f.width,f.height) = crate::viewport::FULL;
            assert_eq!(yellow_stem(&f,true,true),None);
            let pin = map_pin(&v,&f).with_context(||format!("missing pin {id}"))?;
            assert_eq!(pin,(162,-111));
            assert!(footing::top_span(&f,pin,true).is_some());
            count+=1;
        }
        assert_eq!(count,31);
        Ok(())
    }

    #[test]
    fn split_ledge_pin_survives_the_ledge_tint() {
        // Both 960x540 captures lost the same stem after landing. The floor
        // shows through its middle, leaving 35 yellow pixels per 5x11 window.
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        let rows = [
            "...SS", "..SSS", "..SSS", "..SSS", "..SSS", "..tSt", "..ttt",
            "..tt.", "..ttt", ".SSSt", "ttSSS", "..SSS", "..SSS", "..SSS",
            "..SSS", "..SSS", "..SSS", "..SSS", "..t..",
        ];
        for (dy, row) in rows.iter().enumerate() {
            for (dx, c) in row.bytes().enumerate() {
                let i = ((236 + dy) * 1920 + 1698 + dx) * 3;
                let color = match c {
                    b'S' => [20, 215, 236],
                    b't' => [93, 195, 236],
                    _ => continue,
                };
                f.bgr[i..i + 3].copy_from_slice(&color);
            }
        }
        assert_eq!(yellow_stem(&f, true, false), None);
        assert_eq!(yellow_stem(&f, false, true), None);
        assert_eq!(yellow_stem(&f, true, true), Some((144, 57)));

        // Without a solid core, a continuous band of scenery is insufficient.
        let mut faint = f.clone();
        for p in faint.bgr.chunks_exact_mut(3) {
            if p[2] != 0 {
                p[0] = 93;
            }
        }
        assert_eq!(yellow_stem(&faint, true, true), None);
        // A break through the stem must not authorize movement either.
        f.bgr[(245 * 1920 + 1698) * 3..(245 * 1920 + 1703) * 3].fill(0);
        assert_eq!(yellow_stem(&f, true, true), None);
    }

    #[test]
    fn compact_map_plus_over_a_ledge_is_specific_to_half_ui() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        // Only the normalized toggle area is stored, without the rest of the screen.
        let toggle = v.decode_image(&root.join("tests/fixtures/gold_map_plus_540.png"))?;
        let (top, bottom, left, right) = MAP_TOGGLE;
        assert_eq!((toggle.width as i32, toggle.height as i32), (right - left, bottom - top));
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        let place = |frame: &mut Frame, offset: i32| {
            for (row, data) in toggle.bgr.chunks_exact(toggle.width as usize * 3).enumerate() {
                let start = ((top as usize + row) * 1920 + (left + offset) as usize) * 3;
                frame.bgr[start..start + data.len()].copy_from_slice(data);
            }
        };
        place(&mut f, 0);
        assert_eq!(map_plus(&v, &f), None);
        v.prepare_half_ui();
        assert_eq!(map_plus(&v, &f), Some((1572, 140)));
        assert!(!expanded(&v, &f));
        for (y1, y2) in [(131, 136), (144, 149)] {
            let mut obscured = f.clone();
            paint(&mut obscured, (y1, y2, 1568, 1576), [40; 3]);
            assert_eq!(map_plus(&v, &obscured), None);
        }
        place(&mut f, 6);
        assert_eq!(map_plus(&v, &f), None);
        Ok(())
    }

    #[test]
    fn small_dungeon_tracks_the_plate_and_narrow_pin() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let read = |kind: &str| -> Result<Frame> {
            let native = v.decode_image(&root.join(format!("tests/fixtures/gold_{kind}_540.png")))?;
            assert_eq!((native.width, native.height), crate::viewport::HALF);
            Ok(Frame {
                width: 1920,
                height: 1080,
                bgr: crate::viewport::expand(&v, &native.bgr, 3),
            })
        };
        for (kind, band, x, y) in [("bottom", 0, 167, 782), ("ledge", 3, 111, 580)] {
            let f = read(kind)?;
            assert!(on_gold_map(&v, &f) && expanded(&v, &f), "{kind}");
            assert_eq!(map_plus(&v, &f), None, "already expanded: {kind}");
            let obs = observe(&v, &f, None)?;
            let pin = obs.marker.context("no minimap pin")?;
            assert!((pin.0 - x).abs() <= 3, "{kind}: {pin:?}");
            assert_eq!(floor_band(pin.1), band);
            let (px, py) = obs.player.context("missing player")?;
            assert!((px - 770).abs() < 8 && (py - y).abs() < 8, "{kind}");
            // Both masked fixtures contain part of a skill sprite, not
            // a complete monster nameplate with a horizontal health bar.
            assert!(obs.mobs.is_empty(), "{kind}: {:?}", obs.mobs);
            assert_eq!(original::detect(&v, &f, None)?.player, obs.player);
            if kind == "ledge" {
                // The thin pin is valid on a half-size image only.
                let mut no_pin = f.clone();
                for row in 244..278 {
                    no_pin.bgr[(row * 1920 + 1654)*3..(row * 1920 + 1679)*3].fill(0);
                }
                assert!(map_pin(&v, &no_pin).is_none());
                // Recreate the dim phase of the animation: 3 columns wide,
                // with one antialiased corner below the yellow threshold.
                for row in 260..271 {
                    for col in 1666..1669 {
                        let i = (row * 1920 + col) * 3;
                        if (row, col) != (260, 1666) {
                            no_pin.bgr[i..i + 3].copy_from_slice(&[20, 215, 236]);
                        }
                    }
                }
                assert_eq!(yellow_stem(&no_pin, true, false), None);
                assert!(yellow_stem(&no_pin, true, true)
                    .is_some_and(|p| (p.0 - pin.0).abs() <= 2));
            }
        }
        let mut spawn = read("spawn")?;
        assert!(on_gold_map(&v, &spawn));
        assert_eq!(map_plus(&v, &spawn), Some((1572, 140)));
        assert!(hp_ratio(&v, &spawn) > 0.55);
        assert!(!v.contains(&spawn, "gold/inside_exit", (0, 82, 1660, 1785), 0.90));
        assert!(gold_field(&v, &spawn));
        for y in 630..733 {
            spawn.bgr[(y * 1920 + 1600)*3..(y * 1920 + 1700)*3].fill(0);
        }
        assert!(gold_field(&v, &spawn), "the disabled AUTO icon is optional");
        for y in 947..1066 {
            spawn.bgr[(y * 1920 + 1780)*3..(y * 1920 + 1916)*3].fill(0);
        }
        assert!(!gold_field(&v, &spawn), "the title and HP alone cannot authorize input");
        let outside = read("city")?;
        assert!(!on_gold_map(&v, &outside));
        assert!(map_pin(&v, &outside).is_none());
        Ok(())
    }

    #[test]
    fn closing_matches_reference_at_edges_and_gaps() {
        let (w, h) = (97usize, 13usize);
        let mut mask = vec![0u8; w * h];
        for (i, p) in mask.iter_mut().enumerate() {
            if i % 53 == 0 || i % 79 == 0 {
                *p = 255;
            }
        }
        let mut reference = mask.clone();
        for dilate in [true, false] {
            let mut next = vec![0u8; w * h];
            for y in 0..h {
                for x in 0..w {
                    let mut val = if dilate { 0 } else { 255 };
                    for row in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                        for col in x.saturating_sub(12)..=(x + 12).min(w - 1) {
                            let p = reference[row * w + col];
                            val = if dilate { val | p } else { val & p };
                        }
                    }
                    next[y * w + x] = val;
                }
            }
            reference = next;
        }
        assert_eq!(join_text(&mask, w), reference);
    }

    #[test]
    fn level_markers_cross_search_boundaries() -> Result<()> {
        let v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        for key in ["gold/lv_native", "gold/lv_prefix"] {
            let t = v.get(key).unwrap();
            let mut f = Frame {
                width: 1920,
                height: 1080,
                bgr: vec![0; 1920 * 1080 * 3],
            };
            let points = [
                (560, 178),
                (1200, 179),
                (120, 308),
                (1600, 309),
                (1680, 618),
                (1100, 619),
                (1330, 1000),
            ];
            for (x, y) in points {
                for (dy, row) in t.bgr.chunks_exact(t.width as usize * 3).enumerate() {
                    let start = ((y + dy) * 1920 + x) * 3;
                    f.bgr[start..start + row.len()].copy_from_slice(row);
                }
            }
            let mut actual = level_hits(&v, &f, t, 0.98)
                .into_iter()
                .map(|(_, p)| p)
                .collect::<Vec<_>>();
            let mut expected = v
                .hits_with_mode(&f, t, WHOLE, 0.98, true)
                .into_iter()
                .map(|(_, p)| p)
                .collect::<Vec<_>>();
            actual.sort_unstable();
            expected.sort_unstable();
            assert_eq!(expected.len(), points.len());
            assert_eq!(actual, expected);
        }
        Ok(())
    }

    #[test]
    fn guild_tag_does_not_restart_an_empty_floor_survey() {
        let mut obs = Observation {
            player: Some((602, 837)),
            mobs: vec![(625, 865), (1341, 694), (675, 865)],
            marker: Some((104, 69)),
            cleared: false,
        };
        let mut frame = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        for y in 873..879 {
            for x in 565..589 {
                frame.bgr[(y * 1920 + x) * 3 + 2] = 250;
            }
        }
        remove_guild_tag(&frame, &mut obs);
        assert_eq!(obs.mobs, [(1341, 694), (675, 865)]);
        for y in 868..872 {
            for x in 565..589 {
                let i = (y*1920+x)*3;
                frame.bgr[i+2] = 250;
            }
        }
        obs.mobs.push((625, 865));
        remove_guild_tag(&frame, &mut obs);
        assert!(obs.mobs.contains(&(625, 865)));
    }

    #[test]
    fn require_a_new_clear_window_after_movement_or_below_sighting() {
        let mut clear = ClearWindow::default();
        let pin = (146, -47);
        let player = (900, 495);
        for _ in 1..CLEAR_FRAMES {
            assert!(!clear.observe(pin, player, &[]));
        }
        assert!(clear.observe(pin, player, &[]));
        assert!(!clear.observe(pin, player, &[(900, 702)]));
        assert!(clear.observe(pin, player, &[(903, 704)]));
        assert_eq!(clear.below, 2);
        assert!(!clear.observe((157, -47), player, &[]));
        assert_eq!(clear.frames, 1);
        assert_eq!(clear.below, 0);
        assert!(!clear.observe((157, -47), (900, 595), &[]));
        assert_eq!(clear.frames, 1);
        assert!(!clear.observe((157, -12), (900, 595), &[]));
        assert_eq!(clear.frames, 1);
    }

    #[test]
    fn sloped_platform_and_lower_floor_are_distinct() {
        let stairs = platform_range(Some((150, -10)));
        let bottom = platform_range(Some((175, 71)));
        assert!(stairs.contains(&(723 - 630)));
        assert!(stairs.contains(&(622 - 483)));
        assert!(stairs.contains(&(631 - 482)));
        assert!(bottom.contains(&(800 - 774)));
        assert!(!bottom.contains(&(560 - 774)));
        assert!(!stairs.contains(&(804 - 495)));
        let mut survey = Survey::default();
        let p = (930, 495);
        let mobs = [(830, 208), (970, 804)];
        let mut clear = ClearWindow::default();
        // Confirm a mob below, then lose sight of it while scanning the other end.
        assert!(!survey.clear_view(&mut clear, (98, -5), p, &mobs));
        assert_eq!(survey.return_from, None);
        assert!(!survey.clear_view(&mut clear, (98, -5), p, &mobs));
        assert_eq!(survey.return_from, Some(2));
        assert_eq!(survey.next_step((98, -5), p, &mobs), Route::Walk(253.));
        for _ in 0..CLEAR_FRAMES {
            survey.clear_view(&mut clear, (250, -5), p, &[(830, 208)]);
        }
        assert_eq!(survey.next_step((250, -5), p, &[(830, 208)]), Route::Jump(false));
        assert_eq!(survey.next_step((208, -9), p, &[]), Route::Jump(false));
        survey.landed((208, 43));
        assert_eq!(survey.return_from, None);
    }

    #[test]
    fn airborne_then_back_on_starting_floor() {
        let mut state = JumpCheck {
            pending: Some(((208, 43), true)),
            ..Default::default()
        };
        for y in [12, 11, 12, 43, 43, 43] {
            state.check(Some((208, y)));
            assert!(state.pending.is_some());
        }
        state.check(Some((208, 43)));
        assert_eq!(state.failures, 1);
        assert!(state.pending.is_none());
    }
    #[test]
    fn mob_across_middle_gap() {
        assert!(Survey::across((148, 42), 1118 - 769));
        assert!(Survey::across((208, 43), 760 - 1151));
        assert!(!Survey::across((148, 42), 622 - 769));
        assert!(!Survey::across((148, 72), 1118 - 769));
    }
    #[test]
    fn bottom_sweep_requires_both_ends_on_every_visit() {
        let mut r = Survey::default();
        assert_eq!(r.scan((145, 72)), Some(BOTTOM_SWEEP[0]));
        assert_eq!(r.scan((98, 71)), Some(BOTTOM_SWEEP[1]));
        assert_eq!(r.scan((208, 71)), Some(BOTTOM_SWEEP[1]));
        assert_eq!(r.scan((253, 69)), None);
        r.rescan((236, 69));
        assert_eq!(r.scan((236, 69)), Some(BOTTOM_SWEEP[1]));
        assert_eq!(r.scan((253, 69)), Some(BOTTOM_SWEEP[0]));
    }
    #[test]
    fn last_split_floor_keeps_both_routes_on_their_own_ledge() {
        for (x, lo, hi) in [(144, 130., 148.), (208, 205., 223.)] {
            for failures in 0..=3 {
                let jumps = JumpCheck { failures, ..Default::default() };
                for up in [true, false] {
                    let (target, margin) = jumps.launch_plan((x, -76), up);
                    assert!(target - margin >= lo && target + margin <= hi);
                    if failures == 0 {
                        assert_eq!(target, JUMP_POINTS[side(x)]);
                    }
                }
            }
        }
    }
    #[test]
    fn split_jump_retry_stays_on_the_reachable_ledge() {
        let mut jumps = JumpCheck::default();
        for misses in 0..3 {
            jumps.failures = misses;
            assert!((57.0..=75.0).contains(&jumps.upper_pad(134)));
            assert!((278.0..=296.0).contains(&jumps.upper_pad(215)));
            for x in [141, 211] {
                for (y, up) in [(71, true), (42, false), (-46, true)] {
                    let (target, _) = jumps.launch_plan((x, y), up);
                    assert_eq!(side(target as i32), side(x));
                }
            }
        }
        jumps.pending = Some(((66, 28), true));
        for y in [-1, 0, 0, 0] {
            jumps.check(Some((66, y)));
        }
        assert_eq!(jumps.failures, 0);
        assert!(jumps.pending.is_none());
    }
    #[test]
    fn empty_or_upper_only_view_never_skips_the_bottom_sweep() {
        let player = (960, 774);
        for mobs in [vec![], vec![(1295, 570), (221, 274)]] {
            let mut r = Survey::default();
            assert_eq!(r.next_step((175, 74), player, &mobs), Route::Walk(253.));
            assert_eq!(r.next_step((252, 74), player, &mobs), Route::Walk(98.));
            assert_eq!(r.next_step((135, 72), player, &mobs), Route::Walk(98.));
            assert_eq!(r.cross_to, None);
            assert_eq!(r.next_step((98, 72), player, &mobs), Route::Jump(true));
            r.enemy((130, 72), 425);
            assert_eq!(r.seen[0], [true, false]);
            assert_eq!(r.next_step((130, 72), player, &mobs), Route::Walk(253.));
        }
    }
    #[test]
    fn crossing_never_shortcuts_an_unchecked_bottom() {
        let mut r = Survey::default();
        let player = (750, 530);
        assert_eq!(r.next_step((134, 42), player, &[]), Route::Jump(false));
        r.landed((134, 72));
        assert_eq!(r.next_step((134, 72), player, &[]), Route::Walk(98.));
        assert_eq!(r.next_step((100, 72), player, &[]), Route::Walk(253.));
        assert_eq!(r.next_step((251, 72), player, &[]), Route::Jump(true));
        r.landed((221, 43));
        assert_eq!(r.next_step((221, 43), player, &[]), Route::Jump(true));
    }
    #[test]
    fn survey_split_ledge() {
        let mut r = Survey::default();
        assert_eq!(r.scan((208, 43)), Some(LEFT));
        r.cross_to = Some(0);
        assert_eq!(r.scan((208, 71)), Some(BOTTOM_SWEEP[1]));
        assert_eq!(r.scan((253, 71)), Some(BOTTOM_SWEEP[0]));
        assert_eq!(r.scan((98, 71)), None);
        assert_eq!(r.cross_to, Some(0));
        assert_eq!(r.scan((145, 71)), None);
        assert_eq!(r.scan((128, 71)), None);
        assert_eq!(r.cross_to, Some(0));
        r.landed((145, 42));
        assert_eq!(r.scan((145, 42)), None);
        assert_eq!(r.cross_to, None);
    }
    #[test]
    fn missing_marker_can_recover_without_a_pending_jump() {
        let mut jumps = JumpCheck {
            pending: Some(((146, 72), true)),
            ..Default::default()
        };
        for _ in 0..12 {
            jumps.check(None);
        }
        assert!(jumps.pending.is_none());
        assert_eq!(jumps.failures, 3);
    }
    #[test]
    fn verify_direction_and_reposition() {
        let mut state = JumpCheck {
            pending: Some(((140, 74), true)),
            last_target: 139.9,
            ..Default::default()
        };
        state.check(None);
        assert!(state.pending.is_some());
        for _ in 0..4 {
            state.check(Some((140, 73)));
        }
        assert_eq!(state.failures, 1);
        assert!((state.target(140.) - 140.).abs() > JUMP_TOLERANCE);
        state.pending = Some(((148, 74), true));
        for _ in 0..4 {
            state.check(Some((148, 90)));
        }
        assert_eq!(state.target(148.), 214.);
        state.pending = Some(((214, 74), true));
        for _ in 0..4 {
            state.check(Some((214, 43)));
        }
        assert_eq!(state.failures, 0);
        state.pending = Some(((214, 43), false));
        for _ in 0..4 {
            state.check(Some((214, 74)));
        }
        assert_eq!(state.failures, 0);
    }
}
