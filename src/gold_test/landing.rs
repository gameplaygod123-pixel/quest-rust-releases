//! Visible destination in the expanded minimap. The pin's logical y has
//! already been corrected for camera movement, so recover the screen y
//! from its yellow stem in this very frame.
use super::{floor_band, Frame, Point, MAP_EXPANDED};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Landing {
    Supported,
    Gap,
    Unknown,
}

// Distance in expanded-map pixels from the stem center to the destination
// rim. The outer stairs and the short upper ledges have different rises.
// These offsets only position the search, never establish support.
fn offset(band: usize, up: bool) -> Option<i32> {
    match (band, up) {
        (0, true) | (1, true) | (4, true) => Some(-23),
        (2, true) => Some(-31),
        (3, true) => Some(-40),
        (1, false) | (3, false) | (5, false) => Some(40),
        (2, false) | (4, false) => Some(60),
        _ => None,
    }
}

fn rgb(f: &Frame, x: i32, y: i32) -> (i16, i16, i16) {
    let i = ((y * 1920 + x) * 3) as usize;
    (f.bgr[i + 2] as i16, f.bgr[i + 1] as i16, f.bgr[i] as i16)
}

fn rim(f: &Frame, x: i32, y: i32) -> bool {
    let (r, g, b) = rgb(f, x, y);
    r >= 137 && g >= 128 && r - b >= 39 && g - b >= 42 && (r - g).abs() <= 52
}

fn supported(f: &Frame, x: i32, y: i32) -> bool {
    // Require a contiguous patch on both sides of the projected center.
    // The narrowest ledges on half-resolution captures are only 3 px thick.
    (y - 8..=y + 8).any(|row| {
        let column = |dx| {
            let a = x + dx;
            // A sloped join on the bottom launch route spans six
            // normalized rows over the sampled twelve-pixel width.
            (-3..=3).any(|d| {
                let top = row + d;
                if !rim(f, a, top) || !rim(f, a, top + 1) || rim(f, a, top - 2) {
                    return false;
                }
                (2..=7)
                    .filter(|i| {
                        let (r, g, b) = rgb(f, a, top + i);
                        r >= 128 && g >= 52 && r - b >= 56 && g - b >= 25
                    })
                    .count()
                    >= 3
            })
        };
        column(0)
            && (1..=3).filter(|i| column(-2 * i)).count() >= 2
            && (1..=3).filter(|i| column(2 * i)).count() >= 2
    })
}

fn destination(f: &Frame, x: i32, y: i32) -> Landing {
    let (top, bottom, left, right) = MAP_EXPANDED;
    if x < left + 10 || x >= right - 10 || y < top + 13 || y >= bottom - 18 {
        return Landing::Unknown;
    }
    if supported(f, x, y) {
        return Landing::Supported;
    }
    // A missing template, skill flash, occlusion or clipped map is not
    // evidence of a hole. Require a clear opening *between* visible rims.
    let open = (x - 6..=x + 6).all(|a| {
        (y - 9..=y + 10).all(|b| {
            let (r, g, blue) = rgb(f, a, b);
            r < 100 && g < 82 && blue < 82 && r + g + blue < 185
        })
    });
    let side = |dir| {
        (14..=48).step_by(4).any(|d| {
            let a = x + dir * d;
            a >= left + 10 && a < right - 10 && supported(f, a, y)
        })
    };
    if open && side(-1) && side(1) {
        Landing::Gap
    } else {
        Landing::Unknown
    }
}

pub(super) fn inspect(frame: &Frame, pin: Point, up: bool, half_ui: bool) -> Landing {
    if (frame.width, frame.height) != (1920, 1080)
        || frame.bgr.len() != 1920 * 1080 * 3
        || !(0..350).contains(&pin.0)
        || !(-112..=85).contains(&pin.1)
    {
        return Landing::Unknown;
    }
    let Some(delta) = offset(floor_band(pin.1), up) else {
        return Landing::Unknown;
    };
    let Some((x, stem)) = super::locked_stem(frame, pin, half_ui) else {
        return Landing::Unknown;
    };
    if x.abs_diff(pin.0) > 2 {
        return Landing::Unknown;
    }
    // Inverse of find_stem's expanded UI normalization.
    destination(
        frame,
        MAP_EXPANDED.2 + x,
        MAP_EXPANDED.0 + 3 + 60 + stem + delta,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::yellow_stem;

    fn block(f: &mut Frame, xs: std::ops::Range<i32>, y: i32, h: i32, color: [u8; 3]) {
        for x in xs {
            for row in y..y + h {
                let i = ((row * 1920 + x) * 3) as usize;
                f.bgr[i..i + 3].copy_from_slice(&color);
            }
        }
    }

    #[test]
    fn gap_requires_two_visible_rims_and_an_open_center() {
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        };
        let x = 1696;
        let probe = |f: &Frame| inspect(f, (140, 70), true, true);
        assert_eq!(probe(&f), Landing::Unknown);
        block(&mut f, x - 2..x + 3, 258, 11, [30, 235, 245]);
        assert_eq!(probe(&f), Landing::Unknown);
        let shelf = |f: &mut Frame, xs: std::ops::Range<i32>| {
            block(f, xs.clone(), 240, 4, [95, 207, 210]);
            block(f, xs, 244, 6, [28, 120, 198]);
        };
        shelf(&mut f, x - 45..x - 10);
        assert_eq!(probe(&f), Landing::Unknown);
        shelf(&mut f, x + 10..x + 45);
        assert_eq!(probe(&f), Landing::Gap);
        block(&mut f, x - 10..x + 10, 231, 20, [170, 170, 170]);
        assert_eq!(probe(&f), Landing::Unknown);
        shelf(&mut f, x - 10..x + 10);
        assert_eq!(probe(&f), Landing::Supported);
        assert_eq!(inspect(&f, (145, 70), true, true), Landing::Unknown);
        assert_eq!(inspect(&f, (140, 70), false, true), Landing::Unknown);
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_jump_targets() {
        use crate::{viewport, vision::Templates};
        use std::path::Path;
        let dir = Path::new("GoldAI/runs/ground-1798576256760-mumu1");
        let v = Templates::load_backend(Path::new(".")).unwrap();
        for (id, y, up) in [
            (43656, 70, true),
            (76656, 70, true),
            (155827, 27, true),
            (175610, -9, true),
            (195399, -46, true),
            (205301, -76, false),
            (227339, -76, true),
        ] {
            let mut f = v
                .decode_image(&dir.join(format!("sample-{id}.png")))
                .unwrap();
            assert_eq!((f.width, f.height), viewport::HALF);
            f.bgr = viewport::expand(&v, &f.bgr, 3);
            (f.width, f.height) = viewport::FULL;
            let (x, stem) = yellow_stem(&f, true, true).unwrap();
            let landing = inspect(&f, (x, y), up, true);
            eprintln!("landing {id} pin=({x},{y}) stem={stem} {landing:?}");
            assert_eq!(landing, Landing::Supported, "capture {id}");
        }
    }
}
