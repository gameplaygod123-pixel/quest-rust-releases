//! Verify the floor number beside the Gold Dungeon name in the entry dialog.
use crate::{frame::Frame, vision::Templates};

pub(super) fn matches(v: &Templates, frame: &Frame, floor: usize) -> bool {
    let Some((x, y)) = v.find(
        frame,
        "gold/confirm_gold",
        (457, 534, 798, 1100),
        0.92,
        true,
    ) else {
        return false;
    };
    // The digit sits about 110 px to the right of the heading's centre.
    // Keep the question on the next line out of the search.
    let area = (y - 23, y + 25, x + 90, x + 130);
    let (Some(one), Some(two)) = (v.get("gold/confirm_one"), v.get("gold/confirm_two")) else {
        return false;
    };
    let [Some((first, _)), Some((mut second, _))] =
        [one, two].map(|digit| v.best(frame, digit, area, true))
    else {
        return false;
    };
    // There is a captured 540p reference for 1 only. Simulate the renderer
    // sampling the 1080p reference for 2 at half size and expanding it again.
    if v.half_ui() && two.width >= 2 && two.height >= 2 {
        let (w, h) = (two.width as i32, two.height as i32);
        let small = v.resize(&two.bgr, w, h, 3, w / 2, h / 2, true);
        let smooth = Frame {
            width: two.width,
            height: two.height,
            bgr: v.resize(&small, w / 2, h / 2, 3, w, h, false),
        };
        if let Some((score, _)) = v.best(frame, &smooth, area, true) {
            second = second.max(score);
        }
    }
    let (expected, other) = match floor {
        1 => (first, second),
        2 => (second, first),
        _ => return false,
    };
    expected >= 0.92 && expected - other >= 0.10
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn paste(frame: &mut Frame, patch: &Frame, x: usize, y: usize) {
        for (dy, row) in patch.bgr.chunks_exact(patch.width as usize * 3).enumerate() {
            let start = ((y + dy) * frame.width as usize + x) * 3;
            frame.bgr[start..start + row.len()].copy_from_slice(row);
        }
    }

    #[test]
    fn validate_only_the_digit_beside_the_heading() -> anyhow::Result<()> {
        let mut v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        for half in [false, true] {
            if half {
                v.prepare_half_ui();
            }
            let mut frame = Frame {
                width: 1920,
                height: 1080,
                bgr: vec![236; 1920 * 1080 * 3],
            };
            let one = v.get("gold/confirm_one").unwrap();
            let two = v.get("gold/confirm_two").unwrap();
            paste(&mut frame, one, 1032, 477);
            assert!(!matches(&v, &frame, 1), "missing heading");
            paste(&mut frame, v.get("gold/confirm_gold").unwrap(), 853, 473);
            assert!(matches(&v, &frame, 1));
            assert!(!matches(&v, &frame, 2));
            assert!(!matches(&v, &frame, 3));
            for y in 466..531 {
                frame.bgr[(y * 1920 + 1030) * 3..(y * 1920 + 1080) * 3].fill(236);
            }
            assert!(!matches(&v, &frame, 1));
            assert!(!matches(&v, &frame, 2));
            paste(&mut frame, two, 1034, 477);
            assert!(matches(&v, &frame, 2));
            assert!(!matches(&v, &frame, 1));
        }
        Ok(())
    }

    #[test]
    fn half_size_two_survives_resampling_without_relaxing_threshold() -> anyhow::Result<()> {
        let mut v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        v.prepare_half_ui();
        let mut frame = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![236; 1920 * 1080 * 3],
        };
        paste(&mut frame, v.get("gold/confirm_gold").unwrap(), 853, 473);
        let two = v.get("gold/confirm_two").unwrap();
        // A slightly narrower glyph on an odd x coordinate gives different
        // subpixel coverage from the isolated template.
        let glyph = Frame {
            width: 25,
            height: 33,
            bgr: v.resize(
                &two.bgr,
                two.width as i32,
                two.height as i32,
                3,
                25,
                33,
                true,
            ),
        };
        paste(&mut frame, &glyph, 1033, 478);
        let strip = crate::vision::crop(&frame, (472, 520, 1026, 1066));
        let small = v.resize(&strip.bgr, 40, 48, 3, 20, 24, true);
        let expanded = Frame {
            bgr: v.resize(&small, 20, 24, 3, 40, 48, false),
            ..strip
        };
        paste(&mut frame, &expanded, 1026, 472);
        assert!(v
            .find(
                &frame,
                "gold/confirm_two",
                (466, 531, 1018, 1080),
                0.92,
                true
            )
            .is_none());
        assert!(matches(&v, &frame, 2));
        assert!(!matches(&v, &frame, 1));
        Ok(())
    }
}
