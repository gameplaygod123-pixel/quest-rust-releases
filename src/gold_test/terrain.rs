//! Pixel evidence for the lava platforms, in normalized screen coordinates.
//! A rim is a candidate support surface, never proof of an engine hitbox.
use super::{in_hud, Frame, Point};

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, serde::Serialize)]
pub(super) struct Ground {
    pub foot: Option<Point>,
    // Absolute x of the last supported sample before a visible drop.
    pub left: Option<i32>,
    pub right: Option<i32>,
    // Supported travel from the actor, stopping even at unknown obstructions.
    pub clear_left: i32,
    pub clear_right: i32,
}

fn valid(f: &Frame) -> bool {
    (f.width, f.height) == (1920, 1080) && f.bgr.len() == 1920 * 1080 * 3
}

fn masked(x: i32, y: i32) -> bool {
    in_hud((x, y)) || (x >= 1536 && (330..=428).contains(&y)) || (x <= 320 && y >= 770)
}

fn rgb(f: &Frame, x: i32, y: i32) -> (i16, i16, i16) {
    let i = ((y * 1920 + x) * 3) as usize;
    (f.bgr[i + 2] as i16, f.bgr[i + 1] as i16, f.bgr[i] as i16)
}

fn rim((r, g, b): (i16, i16, i16)) -> bool {
    r >= 164 && g >= 171 && b >= 37 && r - b >= 39 && g - b >= 53 && (r - g).abs() <= 65
}

fn lava((r, g, b): (i16, i16, i16)) -> bool {
    r >= 137 && g >= 42 && r - b >= 67 && g - b >= 27
}

// Search the closest height band only. A much lower floor visible through
// an opening must never extend the current platform across that opening.
pub(super) fn surface_at(f: &Frame, x: i32, expected_foot_y: i32) -> Option<i32> {
    if !valid(f) || !(5..1915).contains(&x) || !(60..995).contains(&expected_foot_y) {
        return None;
    }
    let mut best = None;
    let mut score = i32::MIN;
    for y in (expected_foot_y - 36..=expected_foot_y + 36).step_by(2) {
        if !rim(rgb(f, x, y)) || rim(rgb(f, x, y - 2)) || masked(x, y) || masked(x, y + 36) {
            continue;
        }
        // Bright cap over an orange body. Verify at several offsets to
        // reject narrow streaks of light, skill flashes and damage digits.
        let mut light = 0;
        let mut body = 0;
        let mut red = 0;
        let mut above = 0;
        for i in [x - 4, x, x + 4] {
            for d in [0, 2, 4, 6, 8] {
                light += i32::from(rim(rgb(f, i, y + d)));
                above += i32::from(lava(rgb(f, i, y - 6 - d)));
            }
            for d in (8..=36).step_by(4) {
                let pixel @ (r, g, b) = rgb(f, i, y + d);
                body += i32::from(lava(pixel));
                red += i32::from(r >= 65 && r - g >= 46 && r - b >= 54);
            }
        }
        // At the tapered ends of the highest shelf the yellow cap sits
        // directly over deep red rock. Require a clean transition there.
        let tapered = above <= 2 && light >= 7 && body >= 3 && red >= 14;
        if tapered || (light >= 5 && body >= 9 && above <= 12) {
            let strength = light * 2 + body - above * 2 - (expected_foot_y - y).abs() / 2;
            if strength > score {
                best = Some(y);
                score = strength;
            }
        }
    }
    best
}

fn open_column(f: &Frame, x: i32, y: i32) -> bool {
    (0..=36)
        .step_by(3)
        .filter(|d| {
            let (r, g, b) = rgb(f, x, y + d);
            r < 154 && g < 110 && b < 115 && r + g + b < 300
        })
        .count()
        >= 10
}

fn flank(f: &Frame, x: i32, y: i32, dir: i32) -> Option<Point> {
    let mut previous = None;
    let mut empty = 0;
    for d in (0..=124).step_by(4) {
        let px = x + dir * d;
        if !(5..1915).contains(&px) || masked(px, y) || masked(px, y + 36) {
            return None;
        }
        if let Some(py) = surface_at(f, px, y).filter(|py| py.abs_diff(y) <= 24) {
            if let Some((lx, ly)) = previous {
                if px.abs_diff(lx) <= 12 && py.abs_diff(ly) <= 10 {
                    return previous;
                }
            }
            previous = Some((px, py));
            empty = 0;
        } else if open_column(f, px, y) {
            empty += 1;
            // The font leaves short dark runs in a nameplate.
            if empty >= 6 {
                return None;
            }
        } else {
            empty = 0;
        }
    }
    None
}

// Never resume the trace beyond a missing strip of terrain, even if another
// ledge at the same height can be seen beyond it. A run of open columns
// confirms a drop. An obstruction only shortens the measured clear distance.
fn trace(f: &Frame, origin: Point, start: Option<Point>, dir: i32) -> (Option<i32>, i32) {
    let Some((mut last, mut y)) = start else {
        return (None, 0);
    };
    let mut empty = 0;
    let mut x = last;
    loop {
        x += 4 * dir;
        if !(5..1915).contains(&x) || !(60..995).contains(&y) || masked(x, y) || masked(x, y + 36) {
            break;
        }
        let distance = x.abs_diff(last);
        if let Some(py) = surface_at(f, x, y) {
            // The highest ledge arches downward across its outer third.
            // Allow a gradual change, but never a step onto another floor.
            let grade_limit = (24 + x.abs_diff(origin.0) / 3).min(72);
            if distance > 24
                || empty > 0
                || py.abs_diff(y) > 16
                || py.abs_diff(origin.1) > grade_limit
            {
                break;
            }
            last = x;
            y = py;
            empty = 0;
            continue;
        }
        if open_column(f, x, y) {
            empty += 1;
            if empty >= 10 {
                return (Some(last), (last - origin.0).abs());
            }
        } else {
            // Small flecks of the cap may be missing in a textured ledge.
            // A solid overlay is not evidence for joining its two sides.
            if distance > 32 || empty > 0 || !(0..=36).step_by(4).any(|d| lava(rgb(f, x, y + d))) {
                break;
            }
        }
    }
    (None, (last - origin.0).abs())
}

pub(super) fn assess(f: &Frame, (x, name): Point) -> Ground {
    if !valid(f) || !(5..1915).contains(&x) || !(120..1040).contains(&name) || masked(x, name) {
        return Ground::default();
    }
    // The nameplate is below the avatar. It frequently covers the rim, so
    // use two neighboring runs for an occluded center. A single run must
    // be close enough to reach the boots. A dark opening defeats either.
    let y = name - 60;
    let left = flank(f, x, y, -1);
    let right = flank(f, x, y, 1);
    let foot_y = match (left, right) {
        (Some((_, a)), Some((_, b))) if a.abs_diff(b) <= 28 => (a + b) / 2,
        (Some((lx, a)), None) if lx.abs_diff(x) <= 16 => a,
        (None, Some((rx, b))) if rx.abs_diff(x) <= 16 => b,
        _ => return Ground::default(),
    };
    if [-4, 0, 4]
        .into_iter()
        .all(|d| open_column(f, x + d, foot_y))
    {
        return Ground::default();
    }
    let foot = (x, foot_y);
    // Standing on the final sample leaves no room for a pair of rim
    // samples on the outward side. Trace from the confirmed center then.
    let center = surface_at(f, x, foot_y)
        .filter(|h| h.abs_diff(foot_y) <= 10)
        .map(|h| (x, h));
    if center.is_none()
        && [-4, 0, 4].into_iter().all(|d| {
            [-6, 0, 6, 12]
                .into_iter()
                .all(|dy| rgb(f, x + d, foot_y + dy) == rgb(f, x, foot_y))
        })
    {
        return Ground::default();
    }
    let (left, clear_left) = trace(f, foot, center.or(left), -1);
    let (right, clear_right) = trace(f, foot, center.or(right), 1);
    Ground {
        foot: Some(foot),
        left,
        right,
        clear_left,
        clear_right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{viewport, vision::Templates};
    use std::path::Path;

    fn blank() -> Frame {
        Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        }
    }

    fn paint(f: &mut Frame, x: i32, y: i32, px: [u8; 3]) {
        let i = ((y * 1920 + x) * 3) as usize;
        f.bgr[i..i + 3].copy_from_slice(&px);
    }

    fn shelf(f: &mut Frame, xs: std::ops::Range<i32>, height: impl Fn(i32) -> i32) {
        for x in xs {
            for d in 0..48 {
                paint(
                    f,
                    x,
                    height(x) + d,
                    if d < 12 {
                        [118, 237, 216]
                    } else {
                        [24, 113, 210]
                    },
                );
            }
        }
    }

    #[test]
    fn slope_ends_at_gap_even_with_lower_floor_and_another_platform() {
        let mut f = blank();
        shelf(&mut f, 500..988, |x| 500 + (x - 800) / 12);
        shelf(&mut f, 980..1400, |_| 620);
        shelf(&mut f, 1090..1400, |_| 516);
        let g = assess(&f, (800, 560));
        assert_eq!(g.foot, Some((800, 500)));
        assert_eq!((g.left, g.right), (Some(500), Some(984)));
        assert_eq!((g.clear_left, g.clear_right), (300, 184));
        assert_eq!(surface_at(&f, 1020, 516), None);
        assert_eq!(surface_at(&f, 1020, 620), Some(620));
        assert_eq!(assess(&f, (1020, 576)), Ground::default());
    }

    #[test]
    fn standing_on_final_pixels_still_sees_the_drop() {
        let mut f = blank();
        shelf(&mut f, 500..988, |_| 500);
        for x in 984..988 {
            let g = assess(&f, (x, 560));
            assert_eq!(g.right, Some(x));
            assert_eq!(g.clear_right, 0);
        }
        let g = assess(&f, (500, 560));
        assert_eq!(g.left, Some(500));
        assert_eq!(g.clear_left, 0);
    }

    #[test]
    fn stops_at_occlusions_without_inventing_a_cliff() {
        let mut f = blank();
        shelf(&mut f, 500..1400, |_| 500);
        for x in 900..984 {
            for y in 456..562 {
                paint(&mut f, x, y, [180, 180, 180]);
            }
        }
        let g = assess(&f, (800, 560));
        assert_eq!(g.right, None);
        assert_eq!(g.clear_right, 96);
        assert_eq!(g.left, Some(500));
        assert_eq!(assess(&f, (944, 560)), Ground::default());
    }

    #[test]
    fn short_gap_does_not_join_same_level_platforms() {
        let mut f = blank();
        shelf(&mut f, 500..900, |_| 500);
        shelf(&mut f, 916..1200, |_| 500);
        let g = assess(&f, (800, 560));
        assert_eq!(g.clear_right, 96);
        assert_eq!(g.right, None);
        assert_eq!(assess(&f, (908, 560)), Ground::default());
    }

    #[test]
    fn blank_hud_and_bad_inputs_are_unknown() {
        let mut f = blank();
        assert_eq!(assess(&f, (800, 560)), Ground::default());
        shelf(&mut f, 1500..1900, |_| 720);
        assert_eq!(surface_at(&f, 1600, 720), None);
        assert_eq!(assess(&f, (1600, 780)), Ground::default());
        assert_eq!(assess(&f, (i32::MIN, i32::MAX)), Ground::default());
        f.bgr.truncate(200);
        assert_eq!(assess(&f, (800, 560)), Ground::default());
    }

    fn load(v: &Templates, p: &Path) -> Frame {
        let mut f = v.decode_image(p).unwrap();
        if (f.width, f.height) == viewport::HALF {
            f.bgr = viewport::expand(v, &f.bgr, 3);
            (f.width, f.height) = viewport::FULL;
        }
        f
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn recorded_platforms() {
        let dir = Path::new("GoldAI/runs/normal-1798573441727-mumu1");
        let v = Templates::load_backend(Path::new(".")).unwrap();
        let f = load(&v, &dir.join("sample-77119.png"));
        let g = assess(&f, (768, 549));
        assert!(matches!(g.foot, Some((768, 472..=508))), "{g:?}");
        assert!(matches!(g.right, Some(1010..=1060)), "{g:?}");
        assert_eq!(g.clear_right, g.right.unwrap() - 768);
        assert!(surface_at(&f, 928, 489).is_some());
        assert_eq!(surface_at(&f, 1130, 489), None);
        assert!(surface_at(&f, 1280, 489).is_some());
        let f = load(&v, &dir.join("sample-257439.png"));
        let g = assess(&f, (756, 603));
        assert!(matches!(g.foot, Some((756, 532..=567))), "{g:?}");
        assert!(matches!(g.right, Some(1390..=1460)), "{g:?}");
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn highest_shelf_and_damage_text() {
        let v = Templates::load_backend(Path::new(".")).unwrap();
        let f = load(
            &v,
            Path::new("GoldAI/runs/1798570609671-mumu1/000022-look.png"),
        );
        assert_eq!(assess(&f, (1333, 515)), Ground::default());
        assert_eq!(surface_at(&f, 1660, 596), None);
        // Place virtual probes on the unobstructed rim, not the actual
        // player, who is obscured by damage effects and other sprites.
        for (x, name) in [
            (1350, 605),
            (1440, 630),
            (1490, 630),
            (1540, 630),
            (1570, 630),
        ] {
            let g = assess(&f, (x, name));
            eprintln!("top shelf {x} {g:?}");
            assert!(matches!(g.right, Some(1575..=1610)), "x={x} {g:?}");
            assert_eq!(g.clear_right, g.right.unwrap() - x);
        }
    }

    #[test]
    fn fixture_bottom_and_city() {
        let v = Templates::load_backend(Path::new(".")).unwrap();
        let dir = Path::new("tests/fixtures");
        let f = load(&v, &dir.join("gold_bottom_540.png"));
        let g = assess(&f, (768, 786));
        assert!(matches!(g.foot, Some((768, 706..=738))), "{g:?}");
        let f = load(&v, &dir.join("gold_city_540.png"));
        assert_eq!(assess(&f, (768, 584)), Ground::default());
        let f = load(&v, &dir.join("gold_ledge_540.png"));
        // The title and ghost sprites hide the upper rim here. The
        // exposed underside must not be accepted as the actor's feet.
        assert_eq!(assess(&f, (768, 584)), Ground::default());
    }
}
