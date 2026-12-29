//! Optional facing hint for a confirmed, active brawl. The red bars in
//! this arena also belong to stationary objects. Fighters have no names.
use crate::frame::Frame;

const W: usize = 1920;
const H: usize = 1080;

fn rgb(f: &Frame, x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * W + x) * 3;
    (f.bgr[i + 2], f.bgr[i + 1], f.bgr[i])
}

fn hud(x: usize, y: usize) -> bool {
    (x < 340 && y > 690)
        || ((760..1160).contains(&x) && y > 945)
        || ((1485..=1800).contains(&x) && y > 740)
}

fn aura(f: &Frame, x: usize, top: usize, bottom: usize) -> usize {
    let mut green = 0;
    for y in (top..bottom).step_by(2) {
        for i in (x.saturating_sub(64)..(x + 64).min(W)).step_by(2) {
            let (r, g, b) = rgb(f, i, y);
            if g >= 104 && g.saturating_sub(r) >= 46 && g.saturating_sub(b) >= 42 && !hud(i, y) {
                green += 1;
            }
        }
    }
    green
}

// This equipment leaves a short gold streak at the local fighter's feet.
// It may be obscured by a skill or absent on another class. Do not infer
// ownership from the green effect alone, which other players can share.
fn local_feet(f: &Frame) -> Option<(usize, usize)> {
    let gold = |x, y| {
        let (r, g, b) = rgb(f, x, y);
        r >= 188 && g >= 174 && b < 82 && g - b >= 120 && r.abs_diff(g) <= 28
    };
    let mut found: Option<(usize, usize)> = None;
    for y in 270..H - 50 {
        let mut left = 0;
        for x in 0..W {
            if gold(x, y) {
                continue;
            }
            let width = x - left;
            left = x + 1;
            if !(3..=32).contains(&width) {
                continue;
            }
            let cx = x - width.div_ceil(2);
            if hud(cx, y) || gold(cx, y - 1) || !gold(cx, y + 1) || gold(cx, y + 6) {
                continue;
            }
            let (r, g, _) = rgb(f, cx, y + 1);
            if r <= 208 || r.saturating_sub(g) < 2 || aura(f, cx, y - 155, y - 4) < 180 {
                continue;
            }
            if found.is_some_and(|(a, b)| a.abs_diff(cx) > 24 || b.abs_diff(y) > 6) {
                return None;
            }
            found = Some((cx, y));
        }
    }
    found
}

// Stone and metal platforms have a bright, low-saturation lip. Two pillars
// can share exactly the same height with an impassable gap between them.
fn connected(f: &Frame, a: usize, b: usize, y: usize) -> bool {
    let (mut supported, mut missing) = (0, 0);
    for x in (a.min(b) + 32..a.max(b) - 32).step_by(8) {
        if hud(x, y) {
            continue;
        }
        if (y - 2..=y + 10).any(|j| {
            let (r, g, b) = rgb(f, x, j);
            let low = r.min(g).min(b);
            low >= 70 && r.max(g).max(b) - low <= 72
        }) {
            supported += 1;
            missing = 0;
        } else {
            missing += 1;
            if missing >= 8 {
                return false;
            }
        }
    }
    supported >= 5
}

/// Return a horizontal sign only when visible, reachable rivals agree.
/// Call after checking the match HUD, lives and timer.
pub(super) fn direction(f: &Frame) -> Option<i32> {
    if f.width != W as u32 || f.height != H as u32 || f.bgr.len() != W * H * 3 {
        return None;
    }
    let (local, feet) = local_feet(f)?;
    // Search only the head-height band. Accumulate a sliding 32x24 skin
    // mask, then check the torso and aura at the densest point per face.
    let face = |x, y| {
        let (r, g, b) = rgb(f, x, y);
        r >= 216
            && g >= 165
            && (126..=202).contains(&b)
            && (17..=74).contains(&r.saturating_sub(g))
            && (20..=65).contains(&g.saturating_sub(b))
    };
    let mut peaks: Vec<(usize, usize, usize)> = Vec::new();
    let mut columns = [0u8; W];
    let top = feet - 88 - 36;
    for row in top..top + 72 {
        let mut count = 0usize;
        for x in 0..W {
            columns[x] += u8::from(face(x, row));
            if row >= top + 24 {
                columns[x] -= u8::from(face(x, row - 24));
            }
            count += usize::from(columns[x]);
            if x >= 32 {
                count -= usize::from(columns[x - 32]);
            }
            if count < 240 || x < 32 || row < top + 23 {
                continue;
            }
            let (cx, cy) = (x - 16, row - 12);
            if cx.abs_diff(local) < 80 || hud(cx, cy) {
                continue;
            }
            if let Some(p) = peaks
                .iter_mut()
                .find(|p| p.0.abs_diff(cx) < 40 && p.1.abs_diff(cy) < 48)
            {
                if count > p.2 {
                    *p = (cx, cy, count);
                }
            } else {
                peaks.push((cx, cy, count));
            }
        }
    }
    let mut hint = None;
    for (x, y, _) in peaks {
        if aura(f, x, y - 54, y + 74) < 285 {
            continue;
        }
        let mut dark = 0;
        for j in (y + 20..=y + 74).step_by(2) {
            for i in (x.saturating_sub(19)..(x + 20).min(W)).step_by(2) {
                let (r, g, b) = rgb(f, i, j);
                dark += usize::from(!hud(i, j) && r.max(g).max(b) < 108);
            }
        }
        if !(45..=300).contains(&dark) || !connected(f, local, x, feet) {
            continue;
        }
        let sign = if x < local { -1 } else { 1 };
        if hint.is_some_and(|other| other != sign) {
            return None;
        }
        hint = Some(sign);
    }
    hint
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint(f: &mut Frame, x: usize, y: usize, w: usize, h: usize, bgr: [u8; 3]) {
        for row in y..y + h {
            for col in x..x + w {
                let i = (row * W + col) * 3;
                f.bgr[i..i + 3].copy_from_slice(&bgr);
            }
        }
    }

    fn fighter(f: &mut Frame, x: usize) {
        paint(f, x - 55, 474, 110, 120, [25, 155, 35]);
        paint(f, x - 15, 502, 30, 22, [155, 192, 240]);
        paint(f, x - 10, 536, 20, 36, [45; 3]);
    }

    #[test]
    fn requires_unique_direction_and_continuous_floor() {
        let mut f = Frame {
            width: W as u32,
            height: H as u32,
            bgr: vec![0; W * H * 3],
        };
        fighter(&mut f, 900);
        fighter(&mut f, 1200);
        paint(&mut f, 550, 604, 720, 4, [120; 3]);
        assert_eq!(direction(&f), None);
        paint(&mut f, 920, 600, 7, 2, [40, 202, 218]);
        assert_eq!(direction(&f), Some(1));
        fighter(&mut f, 600);
        assert_eq!(direction(&f), None);
        paint(&mut f, 1010, 604, 96, 4, [0; 3]);
        assert_eq!(direction(&f), Some(-1));
        paint(&mut f, 740, 604, 96, 4, [0; 3]);
        assert_eq!(direction(&f), None);
    }
}
