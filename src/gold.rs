//! Gold Dungeon farming flow, adapted to the Quest Rust Native renderer.
mod combat;
mod confirm;
mod original;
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
const EMPTY_LIMIT: u32 = 40; // Legacy hunter only.
// The jump pads are too close together to see both ends of the bottom floor.
const BOTTOM_SWEEP: [f64; 2] = [98., 253.];
const JUMP_SETTLE: f64 = 1.2;

const HUD: &[Region] = &[
    (0, 200, 0, 560),
    (120, 640, 0, 75),
    (0, 95, 780, 1450),
    (0, 330, 1500, 1920),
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
fn expanded(v: &Templates, f: &Frame) -> bool {
    let white = |r| pixels(f, r).filter(|p| p.iter().all(|&c| c > 215)).count();
    if v.find(f, "gold/map_minus", MAP_TOGGLE, 0.90, true)
        .is_some()
        || (white((139, 143, 1558, 1587)) > 65 && white((129, 138, 1566, 1577)) < 18)
    {
        return true;
    }
    // Bright scenery behind the toggle can mask its outline mid-jump.
    // Require the lower part of the expanded map as independent evidence.
    if white((138, 144, 1558, 1587)) < 40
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
            if let Some(p) = s.v.find(frame, "gold/map_plus", MAP_TOGGLE, 0.90, true) {
                wait(0.2);
                let next = s.ensure_landscape()?;
                if !stopped(stop)
                    && !dungeon_cleared(&next)
                    && on_gold_map(s.v, &next)
                    && !expanded(s.v, &next)
                    && hp_ratio(s.v, &next) >= 0.025
                    && s.v
                        .find(&next, "gold/map_plus", MAP_TOGGLE, 0.90, true)
                        .is_some()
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
fn map_pin(v: &Templates, frame: &Frame) -> Option<Point> {
    let large = expanded(v, frame);
    let best = yellow_stem(frame, large, v.half_ui());
    if large {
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
            if count(y+1, x-36, x+36) < 30 { continue; }
            let cx = x as i32;
            let top = y as i32;
            let upper = dark_ratio(f, (top-3, top, cx-36, cx+36));
            if upper < 0.75 { continue; }
            let (mut h, mut dense, mut total, mut margins) = (0usize, 0, 0, 0);
            while h < 17 {
                let r = y+h;
                let n = count(r, x-36, x+36);
                if n < 15 { break; }
                dense += usize::from(n >= 32);
                total += n;
                margins += count(r, x-55, x-41) + count(r, x+41, x+55);
                h += 1;
            }
            if !(9..=16).contains(&h) || dense < 8 || total < h*35 || margins > h*6 {
                continue;
            }
            let cy = (y+h) as i32;
            let lower = dark_ratio(f, (cy, cy+4, cx-36, cx+36));
            if lower < 0.67 || in_hud((cx,cy))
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
    below: u32,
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
        let below = mobs.iter().any(|&(_, y)| (lower_edge+1..=400).contains(&(y - player.1)));
        self.below = if below { self.below + 1 } else { 0 };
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
            if (in_hud(point) && !above_skills)
                || (point.0 >= 1530 && (350..=438).contains(&point.1)) { continue; }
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

#[derive(Default)]
pub struct Tracker {
    plate: Option<Frame>,
    last: Option<Point>,
    marker: Option<Point>,
    misses: u8,
    pending: Option<Point>,
}

impl Tracker {
    fn update(&mut self, v: &Templates, frame: &Frame, obs: &mut Observation) -> Result<bool> {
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
                        && !in_hud(p)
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
                !in_hud((x, y)) && !obs.mobs.iter().chain(&backup.mobs)
                    .any(|&(mx, my)| (mx-x).abs() < 55 && (my-y).abs() < 28)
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
        22..=57 => 1,
        -28..=21 => 2,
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

#[derive(Default)]
struct Survey {
    seen: [[bool; 2]; 6],
    cross_to: Option<usize>,
    // A lower monster can scroll offscreen en route to the second end or pad.
    return_from: Option<usize>,
    previous: Option<Point>,
    stalled: u8,
}
#[derive(Debug, PartialEq)]
enum Route {
    Walk(f64),
    Jump(bool),
}
impl Survey {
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
    }
    fn clear_view(&mut self, window: &mut ClearWindow, pin: Point, player: Point, mobs: &[Point]) -> bool {
        let ready = window.observe(pin, player, mobs);
        let band = floor_band(pin.1);
        if band > 0 && window.below >= 2 {
            self.return_from = Some(band);
        }
        ready
    }
    fn next_step(&mut self, p: Point, player: Point, mobs: &[Point]) -> Route {
        let band = floor_band(p.1);
        // No upper target, empty frame or planned crossing may bypass a sweep.
        if let Some(target) = self.scan(p) {
            if matches!(band, 1 | 4) && side(p.0) != side(target as i32) {
                self.cross_to = Some(side(target as i32));
                return Route::Jump(false);
            }
            return Route::Walk(target);
        }
        if band == 5 || self.return_from == Some(band) {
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
        if self.return_from.is_some_and(|from| band < from) {
            self.return_from = None;
        }
        if matches!(band, 1 | 4) && self.cross_to == Some(side(pin.0)) {
            // Preserve the other ledge, which was checked before dropping.
            self.seen[band][side(pin.0)] = false;
            self.cross_to = None;
        } else if !matches!(band, 0 | 3) || self.cross_to.is_none() {
            self.rescan(pin);
        }
        self.previous = None;
        self.stalled = 0;
    }
    fn rescan(&mut self, pin: Point) {
        let band = floor_band(pin.1);
        if matches!(band, 1 | 4) {
            self.seen[band][side(pin.0)] = false;
        } else {
            self.seen[band] = [false; 2];
        }
        self.previous = None;
        self.stalled = 0;
    }
    fn walk(&mut self, s: &Screen, p: Point, target: f64) -> Result<()> {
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
            toward_jump(s, f64::from(p.0), point_for(1 - side(p.0)))?;
            wait(0.5);
            return Ok(());
        }
        self.previous = Some(p);
        toward_jump(s, p.0 as f64, target)?;
        wait(0.25);
        Ok(())
    }
}

#[derive(Default)]
struct JumpCheck {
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
    fn attempt(&mut self, s: &Screen, marker: Point, up: bool) -> Result<()> {
        let (target, margin) = self.launch_plan(marker, up);
        if !toward_jump_with_margin(s, marker.0 as f64, target, margin)? {
            self.launch_pin = None;
            // Recheck enemies after moving, before committing to the jump.
            wait(0.3);
            return Ok(());
        }
        if self.launch_pin.is_some_and(|(p, dir)| {
            dir == up && floor_band(p.1) == floor_band(marker.1)
                && (p.0 - marker.0).abs() <= 4 && (p.1 - marker.1).abs() <= 3
        }) {
            self.launch_pin = None;
            self.last_target = target;
            self.pending = Some((marker, up));
            jump(s, up)?;
        } else {
            self.launch_pin = Some((marker, up));
            wait(0.2);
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
        return Ok(serde_json::json!({"lowest":lowest_open(v,frame)}));
    }
    let mut obs = observe(v, frame, tracker.last)?;
    let raw = obs.player;
    if on_gold_map(v, frame) {
        tracker.update(v, frame, &mut obs)?;
    } else {
        *tracker = Tracker::default();
    }

    Ok(
        serde_json::json!({"expanded":expanded(v,frame),"plus":v.find(frame,"gold/map_plus",MAP_TOGGLE,0.90,true),"mobs": obs.mobs, "player": obs.player, "pin":obs.marker,"raw":raw,"map_x": obs.marker.map(|p|p.0), "cleared": obs.cleared,
            "on_gold_map": on_gold_map(v, frame), "gold_hud": gold_field(v, frame), "hp_ratio": hp_ratio(v, frame)}),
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
        if requested {
            wait(0.3);
            frame = s.ensure_landscape()?;
            continue;
        }
        if directory(s.v, &frame) {
            if !picked {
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
    } else if s.rejoin_if_needed(&initial, stop_file)? && stopped(stop_file) {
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
    }
    let deadline = Instant::now() + Duration::from_secs_f64(minutes * 60.0);
    let mut skill = 0;
    let mut clear = ClearWindow::default();
    let mut lock = combat::PinGuard::default();
    let mut fight = combat::Fight::default();
    let mut tracker = Tracker::default();
    let mut survey = Survey::default();
    let mut returning = route_test;
    let mut unread = 0;
    let mut jumps = JumpCheck::default();
    let mut lost = 0;
    let mut missing_frames = 0;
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
        if !in_dungeon && s.rejoin_if_needed(&frame, stop_file)? {
            if stopped(stop_file) {
                return Ok(0);
            }
            if !enter_gold(s, s.ensure_landscape()?, stop_file, false)? {
                return Ok(0);
            }
            recovery = MapRecovery::default();
            hunter = original_mode.then(original::Hunter::default);
            tracker = Tracker::default();
            missing_frames = 0;
            survey = Survey::default();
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
        if tracker.update(s.v, &frame, &mut obs)? {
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
                    jumps.attempt(s, pin, false)?;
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
            if jumps.pending.is_none() {
                tracker = Tracker::default();
                if let Some(pin) = obs.marker.filter(|_| jumps.failures == 0) {
                    survey.landed(pin);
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
                    survey = Survey { return_from: survey.return_from, ..Survey::default() };
                    wait(0.5);
                    continue;
                };
                survey = Survey { return_from: survey.return_from, ..Survey::default() };
                jumps = JumpCheck::default();
                s.say(format!("ดันทอง -> โดดพลาด 3 ครั้ง เดินตรวจมอนใหม่ทั้งสองฝั่งจาก {pin:?}"));
            }
            wait(0.2);
            continue;
        }
        let pin = match lock.read(&obs, s.v, &frame) {
            combat::Location::Locked(pin) => pin,
            unavailable => {
                clear = ClearWindow::default();
                fight = combat::Fight::default();
                jumps.launch_pin = None;
                if lock.timed_out() {
                    save_look(root, s, frame, &obs)?;
                    bail!("ดันทอง -> อ่านหมุดไม่ได้ 20 วินาที หยุดฟาร์มและบันทึกภาพแล้ว");
                }
                if let combat::Location::Nudge(dx) = unavailable {
                    s.say(format!("ดันทอง -> หมุดไม่ชัด มอนอยู่อีกฝั่ง ขยับบนแท่นเดิม {dx:+} แล้วอ่านใหม่"));
                    combat::walk_delta(s, dx)?;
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
        // Missing observations must never be interpreted as a cleared floor.
        let Some((mx, my)) = obs.player else {
            missing_frames = (missing_frames + 1).min(30);
            clear = ClearWindow::default();
            fight = combat::Fight::default();
            jumps.launch_pin = None;
            if missing_frames == 30 {
                // The map is still usable even if an effect obscures the name.
                // Walk only to the nearest known launch point on this ledge;
                // rescan after moving rather than jumping on a guessed position.
                if let Some((x, _)) = obs.marker.filter(|_| expanded(s.v, &frame)) {
                    let target = nearest_jump(f64::from(x));
                    if (f64::from(x) - target).abs() > JUMP_TOLERANCE {
                        toward_jump(s, f64::from(x), target)?;
                        tracker = Tracker::default();
                        missing_frames = 0;
                        wait(0.35);
                        continue;
                    }
                }
                if last_status.elapsed() >= Duration::from_secs(10) {
                    s.say("ดันทอง -> รอป้ายตัวละคร สแกนซ้ำ");
                    last_status = Instant::now();
                }
                wait(0.5);
                continue;
            }
            if missing_frames == 3 {
                s.say("ดันทอง -> พักจอยและค้นหาตัวละครใหม่");
                save_look(root, s, frame, &obs)?;
            }
            wait(0.22);
            continue;
        };
        missing_frames = 0;
        let same = combat::reachable(&mut survey, pin, (mx, my), &obs.mobs);
        let message = if let Some(mob) = same.iter().copied().min_by_key(|&(x, _)| (x - mx).abs()) {
            clear = ClearWindow::default();
            jumps.launch_pin = None;
            jumps.failures = 0;
            survey.previous = None;
            survey.stalled = 0;
            let dx = mob.0 - mx;
            let action = fight.plan(pin, dx, combat::fill(&frame, mob));
            let label = match action {
                combat::Strike::Reposition(step) => {
                    s.say(format!("ดันทอง -> ขยับหามุมตีใหม่ {step:+} หมุด {pin:?} มอน {mob:?}"));
                    combat::walk_delta(s, step)?;
                    tracker = Tracker::default();
                    wait(0.3);
                    continue;
                }
                combat::Strike::Approach(target) => {
                    toward_jump(s, f64::from(pin.0), target)?;
                    "เดินเข้าจุดและตี"
                }
                combat::Strike::Face(step) => {
                    combat::walk_delta(s, step)?;
                    if step > 0 { "หันขวาตี" } else { "หันซ้ายตี" }
                }
                combat::Strike::Attack => "ยืนตี",
            };
            if stopped(stop_file) {return Ok(0);}
            attack(s, &mut skill)?;
            format!("{label} หมุด {pin:?} ระยะ {dx:+} | มอนชั้นนี้ {} ตัว",same.len())
        } else {
            fight = combat::Fight::default();
            if !survey.clear_view(&mut clear, pin, (mx, my), &obs.mobs) {
                jumps.launch_pin = None;
                wait(0.20);
                format!("ตรวจมอนชั้นเดิม {}/{CLEAR_FRAMES} หมุด {pin:?}", clear.frames)
            } else {
                let band = floor_band(pin.1);
                match survey.next_step(pin, (mx, my), &obs.mobs) {
                    Route::Walk(target) => {
                        clear = ClearWindow::default();
                        jumps.launch_pin = None;
                        survey.walk(s, pin, target)?;
                        format!("เดินตรวจมอน ไปที่ X={target} ตรวจซ้ายขวา {:?}", survey.seen[band])
                    }
                    Route::Jump(up) => {
                        if route_test && band == 2 && up {
                            s.say("จบทดสอบ -> ตรวจครบทั้งสองฝั่งก่อนชั้นบนสุดแล้ว");
                            return Ok(1);
                        }
                        jumps.attempt(s, pin, up)?;
                        // A walk to the launch point invalidates the previous viewpoint.
                        if jumps.launch_pin.is_none() {
                            clear = ClearWindow::default();
                        }
                        if jumps.pending.is_some() {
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
