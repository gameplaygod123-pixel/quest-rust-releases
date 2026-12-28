//! All game logic uses one 1920x1080 coordinate space. Only the renderer
//! and the MuMu input boundary need to know the actual device resolution.
use crate::vision::{Point, Templates};
use anyhow::{ensure, Result};

pub const FULL: (u32, u32) = (1920, 1080);
pub const HALF: (u32, u32) = (960, 540);

pub fn expand(v: &Templates, pixels: &[u8], channels: i32) -> Vec<u8> {
    v.resize(
        pixels,
        HALF.0 as i32,
        HALF.1 as i32,
        channels,
        FULL.0 as i32,
        FULL.1 as i32,
        false,
    )
}

pub fn input(size: (u32, u32), (x, y): Point) -> Result<Point> {
    ensure!(
        size == FULL || size == HALF,
        "รองรับ MuMu 1920×1080 หรือ 960×540 เท่านั้น (พบ {}×{})",
        size.0,
        size.1
    );
    ensure!(
        (0..1920).contains(&x) && (0..1080).contains(&y),
        "พิกัดนอกจอ ({x}, {y})"
    );
    Ok(if size == HALF { (x / 2, y / 2) } else { (x, y) })
}

// Leave the native full-size fast path borrowed. Half-size devices use the
// same normalized buffer for both full frames and subregion readers.
pub fn with_pixels<T>(
    v: &Templates,
    w: u32,
    h: u32,
    raw: &[u8],
    read: impl FnOnce(u32, u32, &[u8]) -> Result<T>,
) -> Result<T> {
    if (w, h) != HALF {
        return read(w, h, raw);
    }
    ensure!(
        raw.len() == (w * h * 4) as usize,
        "invalid 960x540 RGBA buffer"
    );
    let (width, height) = FULL;
    let large = expand(v, raw, 4);
    read(width, height, &large)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Frame;
    use std::path::Path;

    #[test]
    fn reduced_ui_controls() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let v = Templates::load(&root.join("templates"))?;
        let mut half = Templates::load(&root.join("templates"))?;
        half.prepare_half_ui();
        for file in [
            "rejoin_character_0",
            "rejoin_after_confirm_0",
            "rejoin_popup_0",
            "rejoin_wait_0",
            "zone_list_0",
            "zone_hud_2",
            "zone_connection_0",
            "supply_0_HP_stock",
            "supply_0_MP_stock",
            "daily_review_0",
            "daily_review_0_1",
            "daily_review_0_2",
            "battle_combo_0",
            "battle/live-win-tested-0",
        ] {
            let path = root.join(format!("shots/{file}.png"));
            if !path.exists() {
                continue;
            }
            let original = v.decode_image(&path)?;
            if (original.width, original.height) != FULL {
                continue;
            }
            let reduced = v.resize(&original.bgr, 1920, 1080, 3, 960, 540, true);
            let full = Frame {
                width: 1920,
                height: 1080,
                bgr: v.resize(&reduced, 960, 540, 3, 1920, 1080, false),
            };
            assert_eq!(
                crate::game::login_stage(&v, &original),
                crate::game::login_stage(&half, &full),
                "{file}"
            );
            assert_eq!(
                crate::game::loading_screen(&v, &original),
                crate::game::loading_screen(&half, &full),
                "{file}"
            );
            if file.starts_with("daily") {
                let a = crate::daily::inspect(&v, &original);
                let b = crate::daily::inspect(&half, &full);
                assert_eq!(a["page"], b["page"], "{file}");
                let selections = |data: &serde_json::Value| {
                    data["badges"].as_array().unwrap().iter().map(|badge| badge[1].as_bool()).collect::<Vec<_>>()
                };
                assert_eq!(selections(&a), selections(&b), "{file}");
                assert_eq!(a["sweet"], b["sweet"], "{file}");
            }
            if file.starts_with("battle") {
                let a = crate::battle::inspect(&v, &original);
                let b = crate::battle::inspect(&half, &full);
                assert_eq!(a["timer_zero"], b["timer_zero"], "{file}");
                assert_eq!(a["field"], b["field"], "{file}");
            }
            if file.starts_with("supply") {
                let a = crate::supply::inspect(&v, &original);
                let b = crate::supply::inspect(&half, &full);
                if a["mp_num"].is_number() {
                    assert_eq!(a["mp_num"], b["mp_num"]);
                }
                assert_eq!(b["mp_num"], if file.contains("_HP_") { 6213 } else { 6258 });
                assert_eq!(b["mp"], b["mp_num"], "{file}");
                assert!(b["hp_num"].is_number() || b["mp_num"].is_number());
            }
            if file == "zone_hud_2" {
                let a = crate::gold::inspect(&v, &original, &mut Default::default())?;
                let b = crate::gold::inspect(&half, &full, &mut Default::default())?;
                assert_eq!(a["gold_hud"], b["gold_hud"]);
            }
            if file.starts_with("zone") {
                assert!(v.contains(&full, "launch/ingame_menu", (0, 120, 1700, 1920), 0.88));
            }
        }
        Ok(())
    }

    #[test]
    fn renderer_keeps_native_pixels_and_matches_partial_reads() -> Result<()> {
        let v = Templates::load_backend(Path::new(env!("CARGO_MANIFEST_DIR")))?;
        let mut raw = vec![0; 960 * 540 * 4];
        for (i, pixel) in raw.chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(&[(i % 251) as u8, (i / 960) as u8, 66, 255]);
        }
        with_pixels(&v, HALF.0, HALF.1, &raw, |w, h, pixels| {
            assert_eq!((w, h), FULL);
            let f = Frame::from_renderer(w, h, pixels)?;
            let r = (1054, 1069, 215, 261);
            let region = Frame::renderer_region(w, h, pixels, r)?;
            assert_eq!(region.bgr, crate::vision::crop(&f, r).bgr);
            assert_eq!(&f.bgr[..3], &[66, 539u16 as u8, ((539 * 960) % 251) as u8]);
            with_pixels(&v, w, h, pixels, |_, _, original| {
                assert_eq!(original.as_ptr(), pixels.as_ptr());
                Ok(())
            })
        })?;
        assert!(with_pixels(&v, 960, 540, &raw[..42], |_, _, _| Ok(())).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "requires MuMu with the game in the field; read-only"]
    fn live_hud() -> Result<()> {
        let rt = crate::mumu::Runtime::discover()?;
        let (devices, _) = rt.open_all(None)?;
        let v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        ensure!(!devices.is_empty(), "no devices");
        for d in devices {
            let size = d.connect()?;
            let mut reader = crate::auto_ram::Reader::start(
                Path::new(env!("CARGO_MANIFEST_DIR")),
                d.info.index,
            )?;
            let mut result = None;
            for _ in 0..3 {
                result = reader.read(None)?;
                if result.is_some() {
                    break;
                }
            }
            println!("RAM AUTO = {result:?}");
            ensure!(result.is_some(), "unknown AUTO state");
            let f = d.capture(&v)?;
            assert_eq!((f.width, f.height), FULL);
            let zone = crate::zone::hud_zone(&crate::vision::crop(&f, crate::zone::HUD));
            let menu = v
                .score(&f, "launch/ingame_menu", (0, 120, 1700, 1920))
                .unwrap_or_default();
            let marker = v
                .score(&f, "launch/ingame_autoicon", (630, 730, 1420, 1540))
                .unwrap_or_default();
            println!(
                "{} {size:?}: menu={menu:.3} marker={marker:.3} zone={zone:?}",
                d.info.index
            );
            assert!(
                menu >= 0.88 && (marker >= 0.85 || zone.is_some()),
                "missing field marker"
            );
        }
        Ok(())
    }

    fn live_flow(test: fn(&crate::game::Screen) -> Result<()>) -> Result<()> {
        let runtime = crate::mumu::Runtime::discover()?;
        let (devices, _) = runtime.open_matching(None, Some("0"))?;
        let device = devices.iter().find(|d| d.info.index == 0).ok_or_else(|| anyhow::anyhow!("no device 0"))?;
        let mut v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        if device.connect()? == HALF {
            v.prepare_half_ui();
        }
        test(&crate::game::Screen { device, runtime: &runtime, v: &v })
    }

    #[test]
    #[ignore = "opens and closes the zone list on device 0"]
    fn live_flow_zone() -> Result<()> {
        live_flow(crate::zone::live_preview)
    }

    #[test]
    #[ignore = "opens and closes exchange without submitting on device 0"]
    fn live_flow_exchange() -> Result<()> {
        live_flow(crate::exchange::live_preview)
    }
    #[test]
    #[ignore = "opens the quest log and arena lobby on device 0"]
    fn live_flow_menus() -> Result<()> {
        live_flow(|s| {
            let locate = |key, region, score, gray| {
                s.poll(4., 0.16, |f| s.v.find(f, key, region, score, gray))?
                    .ok_or_else(|| anyhow::anyhow!("missing {key}"))
            };
            let exit = || locate("quest/page_exit_door", (0, 120, 1780, 1920), 0.85, false);
            s.tap(locate("template_1", (0, 90, 1650, 1920), 0.90, false)?)?;
            locate("quest/qmenu_title", (0, 110, 100, 340), 0.85, false)?;
            s.tap(exit()?)?;
            crate::game::wait(0.8);
            s.tap(locate("battle/menu", (0, 90, 1830, 1915), 0.90, true)?)?;
            s.tap(locate("battle/arena_button", (570, 700, 1790, 1910), 0.82, true)?)?;
            locate("quest/arena_page_title", (0, 115, 70, 350), 0.88, false)?;
            s.tap(locate("battle/mode", (840, 935, 1200, 1700), 0.90, true)?)?;
            locate("battle/title", (0, 118, 110, 550), 0.90, true)?;
            let button = locate("battle/start", (990, 1080, 1640, 1915), 0.92, true)?;
            println!("battle start visible at {button:?}");
            s.tap(exit()?)?;
            crate::game::wait(0.8);
            locate("template_1", (0, 90, 1650, 1920), 0.90, false)?;
            Ok(())
        })
    }

    #[test]
    fn farm_field_controls() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let read = |key: &str| -> Result<Frame> {
            let raw = v.decode_image(&root.join(format!("tests/fixtures/farm_{key}_540.png")))?;
            assert_eq!((raw.width, raw.height), HALF);
            Ok(Frame {
                width: FULL.0,
                height: FULL.1,
                bgr: expand(&v, &raw.bgr, 3),
            })
        };
        use crate::game::{farm_auto, AutoState};
        for key in ["off", "dark"] {
            let state = farm_auto(&v, &read(key)?);
            assert!(matches!(state, Some(AutoState::Off((1657..=1660, 687..=691)))), "{key}: {state:?}");
        }
        assert!(matches!(farm_auto(&v, &read("on")?), Some(AutoState::On(_))));
        let menu = read("menu")?;
        let info = crate::exchange::inspect(&v, &menu);
        assert!(matches!(info["icon"][1].as_i64(), Some(475..=540)), "{info}");
        assert!(farm_auto(&v, &menu).is_none());
        Ok(())
    }

    #[test]
    fn native_chest_levels_and_quest_controls() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let read = |key: &str| -> Result<Frame> {
            let raw = v.decode_image(&root.join(format!("tests/fixtures/{key}_540.png")))?;
            assert_eq!((raw.width, raw.height), HALF);
            Ok(Frame {
                width: FULL.0,
                height: FULL.1,
                bgr: expand(&v, &raw.bgr, 3),
            })
        };
        let items = crate::junk::hits(&v, &read("junk")?);
        assert_eq!(items.len(), 14);
        assert!(items.iter().all(|hit| hit.name.ends_with("_lv50")));
        // The protected Lv.70 chest is between two groups of Lv.50 chests.
        assert!(items.iter().all(|hit| {
            (hit.point.0 - 1445).abs() > 60 || (hit.point.1 - 449).abs() > 60
        }));
        let info = crate::quest::inspect(&v, &read("quest_move")?);
        assert!(info["auto"].is_array() && info["instant"].is_array());
        assert!(info["warp_confirm"].is_null());
        Ok(())
    }

    #[test]
    fn maps_controls_per_device() -> Result<()> {
        for (point, half) in [
            ((0, 0), (0, 0)),
            ((1658, 689), (829, 344)),
            ((1871, 37), (935, 18)),
            ((1919, 1079), (959, 539)),
            ((960, 540), (480, 270)),
        ] {
            assert_eq!(input(FULL, point)?, point);
            assert_eq!(input(HALF, point)?, half);
        }
        assert!(input((540, 960), (10, 10)).is_err());
        assert!(input((1280, 720), (10, 10)).is_err());
        assert!(input(HALF, (-1, 0)).is_err());
        assert!(input(HALF, (1920, 1080)).is_err());
        Ok(())
    }
}
