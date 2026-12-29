//! Read the three equipped skill slots on the current normalized game frame.
//! The circular shade starts just left of twelve o'clock, even for short
//! cooldowns with no countdown text. The top-left M badge is farther left.
use super::{Frame, Point, SKILLS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(super) enum State {
    Ready,
    Shaded,
    Empty,
    Unknown,
}

fn classify(f: &Frame, (cx, cy): Point) -> State {
    let mut light = 0;
    let mut color = 0;
    let (mut white, mut gold) = (0, 0);
    let (mut horizontal, mut vertical, mut corners) = (0, 0, 0);
    // Sampling at two-pixel intervals avoids double-counting upscaled pixels.
    for y in -16i32..16 {
        for x in -16i32..16 {
            let i = ((cy + 2 * y) * f.width as i32 + cx + 2 * x) as usize * 3;
            let (b, g, r) = (f.bgr[i], f.bgr[i + 1], f.bgr[i + 2]);
            let high = r.max(g).max(b);
            let low = r.min(g).min(b);
            if y <= -8 && (-3..=-2).contains(&x) {
                light += i32::from(high);
            }
            if high >= 155 && high - low >= 45 {
                color += 1;
            }
            white += usize::from(low >= 155);
            gold += usize::from(r > 170 && g > 100 && r.saturating_sub(b) > 65);
            if x.abs() <= 7 && y.abs() <= 7 && low >= 160 && high - low <= 55 {
                horizontal += i32::from(y.abs() <= 1);
                vertical += i32::from(x.abs() <= 1);
                corners += i32::from(x.abs() >= 4 && y.abs() >= 4);
            }
        }
    }
    // Rule out empty slots and missing artwork first. A white burst is
    // distinct from a white plus because it also fills the four corners.
    if horizontal >= 40 && vertical >= 40 && corners <= 6 {
        State::Empty
    } else if color < 12 {
        State::Unknown
    } else if light < 18 * 120 {
        State::Shaded
    } else if color >= 240 || (white >= 420 && gold >= 85) {
        // The white tiger variant has very little saturated artwork.
        // Require its warm detail as well as the pale face.
        State::Ready
    } else {
        State::Unknown
    }
}

pub(super) fn read(frame: &Frame) -> [State; 3] {
    if (frame.width, frame.height) != (1920, 1080) || frame.bgr.len() != 1920 * 1080 * 3 {
        return [State::Unknown; 3];
    }
    SKILLS.map(|point| classify(frame, point))
}

pub(super) fn choose(next: usize, slots: [State; 3]) -> Option<usize> {
    (0..3)
        .map(|offset| (next + offset) % 3)
        .find(|&i| slots[i] == State::Ready)
}

#[cfg(test)]
mod tests {
    use super::State::*;
    use super::*;

    #[test]
    fn rotation_only_uses_visible_ready_skills() {
        assert_eq!(choose(0, [Shaded, Ready, Ready]), Some(1));
        assert_eq!(choose(1, [Ready, Unknown, Empty]), Some(0));
        assert_eq!(choose(2, [Ready, Ready, Ready]), Some(2));
        assert_eq!(choose(0, [Shaded, Empty, Unknown]), None);
        assert_eq!(choose(0, [Shaded; 3]), None);
    }

    #[test]
    fn white_variant_needs_its_warm_detail_and_bright_rim() {
        let mut f = Frame {
            width: 80,
            height: 80,
            bgr: vec![210; 80 * 80 * 3],
        };
        assert_ne!(classify(&f, (40, 40)), Ready);
        for y in 48..60 {
            for x in 10..70 {
                let index = (y * 80 + x) * 3;
                f.bgr[index..index + 3].copy_from_slice(&[45, 156, 212]);
            }
        }
        assert_eq!(classify(&f, (40, 40)), Ready);
        for y in 8..26 {
            f.bgr[(y * 80 + 34) * 3..(y * 80 + 38) * 3].fill(65);
        }
        assert_eq!(classify(&f, (40, 40)), Shaded);
    }

    #[test]
    fn radial_shade_without_digits_and_plus_on_color() {
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        };
        assert_eq!(read(&f), [Unknown; 3]);
        for (k, (cx, cy)) in SKILLS.into_iter().enumerate() {
            for y in -16i32..16 {
                for x in -16i32..16 {
                    let color = if k == 0 && x.abs().min(y.abs()) <= 2 {
                        [255; 3]
                    } else if k == 1 && x < 0 && y < 0 {
                        [24, 54, 93]
                    } else {
                        [30, 135, 252]
                    };
                    let i = ((cy + 2 * y) * 1920 + cx + 2 * x) as usize * 3;
                    f.bgr[i..i + 3].copy_from_slice(&color);
                }
            }
        }
        assert_eq!(read(&f), [Empty, Shaded, Ready]);
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_cooldowns_and_alternate_artwork() -> anyhow::Result<()> {
        use crate::{viewport, vision::Templates};
        use std::path::Path;
        let v = Templates::load_backend(Path::new("."))?;
        for (run, id, expected) in [
            (1798578437236_i64, 10944, [true, true, true]),
            (1798578437236, 23360, [false, false, false]),
            (1798578055925, 24145, [false, false, false]),
            (1798578437236, 41991, [false, true, true]),
            (1798578437236, 151369, [false, true, true]),
        ] {
            let name = format!("shots/route-finisher-{run}-mumu1/sample-{id}.png");
            let f = v.decode_image(Path::new(&name))?;
            let f = Frame {
                width: 1920,
                height: 1080,
                bgr: viewport::expand(&v, &f.bgr, 3),
            };
            let slots = read(&f);
            assert_eq!(slots.map(|s| s == Ready), expected, "{name} {slots:?}");
        }
        Ok(())
    }
}
