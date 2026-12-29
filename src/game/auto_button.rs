//! AUTO is translucent. The letters and radius stay fixed, but the green
//! crescent rotates and the scene can show through the middle of the disk.
use super::{event_popup_close, landscape, AutoState};
use crate::{
    frame::Frame,
    vision::{crop, Point, Region, Templates},
};

pub const AUTO_REGION: Region = (640, 745, 1590, 1725);
const CENTER: Point = (1658, 688);
const LOCAL: Point = (CENTER.0 - AUTO_REGION.2, CENTER.1 - AUTO_REGION.0);

#[derive(Default, Debug, serde::Serialize)]
pub(crate) struct Evidence {
    label: f32,
    white: u16,
    core: u16,
    bright: u16,
    grey: u16,
    rim: [u8; 2],
    inner_edges: u8,
}

impl Evidence {
    fn visible(&self) -> bool {
        self.grey < 300 && self.label >= 0.65 && self.white >= 50
    }

    pub(crate) fn state(&self) -> Option<AutoState> {
        if !self.visible() {
            return None;
        }
        let [upper, lower] = self.rim;
        // The opaque green ink is present even when the rotating gap moves
        // across a spoke. The thinner rim must also be visible on both sides.
        let rim = upper.min(lower) >= 3 && upper + lower >= 13;
        // Green scenery can merge with the outside edge. In that case
        // require a distinct inside edge and more of the rotating ink.
        let green_scene = self.core >= 85 && self.inner_edges >= 14;
        if (40..=410).contains(&self.core) && (rim || green_scene) {
            return Some(AutoState::On(CENTER));
        }
        // A missed green edge is not proof of OFF. A tappable idle disk
        // darkens the scene, including green foliage, beneath the letters.
        if self.label >= 0.76 && self.core == 0 && self.bright <= 12 && upper + lower <= 4 {
            return Some(AutoState::Off(CENTER));
        }
        None
    }
}

fn evidence(v: &Templates, button: &Frame) -> Evidence {
    let (top, bottom, left, right) = AUTO_REGION;
    if (button.width, button.height) != ((right - left) as u32, (bottom - top) as u32) {
        return Evidence::default();
    }
    let (cx, cy) = LOCAL;
    // Normalized correlation over the opaque lettering only. Searching
    // a few pixels covers both native font baselines without chasing scenery.
    let mut e = Evidence::default();
    for name in [
        "launch/farm_field_label",
        "launch/farm_dark_label",
        "launch/farm_sky_label",
        "launch/farm_label",
    ] {
        if let Some(t) = v.get(name) {
            let (w, h) = (t.width as i32, t.height as i32);
            let (left, top) = (cx - w / 2 - 2, cy - h / 2 - 2);
            if let Some((score, _)) =
                v.best(button, t, (top, top + h + 4, left, left + w + 4), true)
            {
                e.label = e.label.max(score);
            }
        }
    }
    let pixel = |dx: i32, dy: i32| {
        let i = ((cy + dy) as usize * button.width as usize + (cx + dx) as usize) * 3;
        let p = &button.bgr[i..i + 3];
        (p[2], p[1], p[0])
    };
    // Correlation alone survives the tint of a full-screen reward or
    // disconnect overlay. An accessible label still has bright white strokes.
    for dy in -7..=7 {
        for dx in -25..=25 {
            let (r, g, b) = pixel(dx, dy);
            let lo = r.min(g).min(b);
            e.white += u16::from(lo >= 140 && r.max(g).max(b) - lo <= 55);
        }
    }
    // Ignore the text band. Sample the inner ink separately from the rim.
    // The disabled control is a flat neutral RGB 135, whereas the idle disk
    // can be light grey over sky, but still transmits the background.
    for dy in -22i32..=22 {
        if dy.abs() < 11 {
            continue;
        }
        for dx in -22i32..=22 {
            if dx * dx + dy * dy > 22 * 22 {
                continue;
            }
            let (r, g, b) = pixel(dx, dy);
            e.grey += u16::from([r, g, b].iter().all(|c| c.abs_diff(135) <= 6));
            e.bright += u16::from(g >= 145 && g.saturating_sub(r.max(b)) >= 38);
            e.core += u16::from(
                (165..=217).contains(&g)
                    && g.saturating_sub(r.max(b)) >= 80
                    && r.abs_diff(b) <= 20
                    && (65..=115).contains(&r),
            );
        }
    }
    // Compare green excess at the expected radius with its local shadow.
    // Uniform green behind an idle button gives no paired radial edges.
    let excess = |x, y| {
        let (r, g, b) = pixel(x, y);
        g.saturating_sub(r.max(b))
    };
    for dx in -18i32..=18 {
        let radius = ((25 * 25 - dx * dx) as f32).sqrt().round() as i32;
        for (side, sign) in [-1, 1].into_iter().enumerate() {
            let edge = |offset| excess(dx, 1 + sign * (radius + offset));
            let peak = (-2..=2).map(edge).max().unwrap();
            let inside = (-6..=-2).map(edge).min().unwrap();
            let outside = (3..=7).map(edge).min().unwrap();
            e.inner_edges += u8::from(peak >= 38 && peak.saturating_sub(inside) >= 22);
            if peak >= 38 && peak.saturating_sub(inside.max(outside)) >= 22 {
                e.rim[side] += 1;
            }
        }
    }
    e
}

pub(super) fn auto_hud(v: &Templates, f: &Frame) -> bool {
    landscape(f)
        && v.find(f, "launch/ingame_menu", (0, 120, 1700, 1920), 0.88, false)
            .is_some()
        && !crate::zone::overlay(v, f)
        && v.find(
            f,
            "launch/disconnect_confirm",
            (650, 785, 795, 1125),
            0.91,
            false,
        )
        .is_none()
        && event_popup_close(v, f).is_none()
        && !crate::supply::potion_dialog(v, f)
}

pub(crate) fn visible_auto(v: &Templates, f: &Frame) -> Option<Evidence> {
    if !landscape(f) {
        return None;
    }
    let e = evidence(v, &crop(f, AUTO_REGION));
    (e.visible() && auto_hud(v, f)).then_some(e)
}

pub fn farm_auto(v: &Templates, f: &Frame) -> Option<AutoState> {
    visible_auto(v, f)?.state()
}

// A partial frame can only postpone a full check. It can never request a tap.
pub fn field_auto_on(v: &Templates, button: &Frame) -> bool {
    matches!(evidence(v, button).state(), Some(AutoState::On(_)))
}

pub(crate) fn inspect_auto(v: &Templates, f: &Frame) -> serde_json::Value {
    let e = evidence(v, &crop(f, AUTO_REGION));
    let field = e.visible() && auto_hud(v, f);
    let mut info = serde_json::to_value(&e).unwrap();
    info["field"] = field.into();
    info["auto"] = serde_json::json!(if field { e.state() } else { None });
    info["ring_on"] = matches!(e.state(), Some(AutoState::On(_))).into();
    info
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::path::Path;

    fn sample(v: &Templates, name: &str) -> Result<Frame> {
        v.decode_image(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/auto/{name}.png")),
        )
    }

    fn stamp(f: &mut Frame, patch: &Frame, x: usize, y: usize) {
        for (row, src) in patch.bgr.chunks_exact(patch.width as usize * 3).enumerate() {
            let start = ((y + row) * f.width as usize + x) * 3;
            f.bgr[start..start + src.len()].copy_from_slice(src);
        }
    }

    #[test]
    fn reads_native_green_scenery_and_bright_sky() -> Result<()> {
        let mut v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        v.prepare_half_ui();
        for (name, expected) in [
            ("sky_off", AutoState::Off(CENTER)),
            ("green_off", AutoState::Off(CENTER)),
            ("green_on", AutoState::On(CENTER)),
        ] {
            // Native crops include a border so interpolation matches the live render.
            let raw = sample(&v, name)?;
            let expanded = Frame {
                width: 160,
                height: 128,
                bgr: v.resize(&raw.bgr, 80, 64, 3, 160, 128, false),
            };
            let button = crop(&expanded, (10, 115, 10, 145));
            let e = evidence(&v, &button);
            assert_eq!(e.state(), Some(expected), "{name} {e:?}");
            assert_eq!(
                field_auto_on(&v, &button),
                matches!(expected, AutoState::On(_))
            );
        }
        Ok(())
    }

    #[test]
    fn rejects_disabled_tinted_and_incomplete_buttons() -> Result<()> {
        let v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        for name in ["disabled", "overlay"] {
            let e = evidence(&v, &sample(&v, name)?);
            assert!(e.state().is_none(), "{name} {e:?}");
        }
        let mut e = Evidence {
            label: 0.95,
            white: 400,
            ..Evidence::default()
        };
        e.rim = [34, 0];
        assert!(e.state().is_none());
        e.rim = [0, 0];
        e.core = 130;
        assert!(e.state().is_none());
        e.core = 0;
        e.bright = 250;
        assert!(e.state().is_none());
        Ok(())
    }

    #[test]
    fn navigation_overlays_veto_even_a_visible_button() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        let panels = [("connection", 600, 40), ("zone", 760, 120)];
        for (name, x, y) in panels {
            let mut f = Frame {
                width: 1920,
                height: 1080,
                bgr: vec![0; 1920 * 1080 * 3],
            };
            stamp(&mut f, &sample(&v, name)?, x, y);
            assert!(crate::zone::overlay(&v, &f), "{name} 1080p");
        }
        v.prepare_half_ui();
        for mode in ["on", "off"] {
            let raw = v.decode_image(&root.join(format!("tests/fixtures/farm_{mode}_540.png")))?;
            let clean = Frame {
                width: 1920,
                height: 1080,
                bgr: crate::viewport::expand(&v, &raw.bgr, 3),
            };
            assert!(farm_auto(&v, &clean).is_some());
            for (name, x, y) in panels {
                let mut f = clean.clone();
                stamp(&mut f, &sample(&v, &format!("{name}_540"))?, x, y);
                assert_eq!(farm_auto(&v, &f), None, "{name} {mode}");
                let mut bottom_up = Vec::with_capacity(1920 * 1080 * 4);
                for row in f.bgr.chunks_exact(1920 * 3).rev() {
                    for p in row.chunks_exact(3) {
                        bottom_up.extend_from_slice(&[p[2], p[1], p[0], 255]);
                    }
                }
                assert!(crate::zone::overlay_raw(&v, &bottom_up));
            }
        }
        Ok(())
    }
}
