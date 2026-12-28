use crate::{frame::Frame, gold, junk, vision::*};
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::path::Path;

// Pixel coordinates in the Native frame only. Never dispatch a touch from a scan.
pub fn scan(v: &Templates, f: &Frame, dir: &Path) -> Result<Value> {
    ensure!(
        (f.width, f.height) == (1920, 1080),
        "ต้องใช้ภาพ 1920×1080 หรือ 960×540"
    );
    std::fs::create_dir_all(dir)?;
    let find = |name: &str, r| v.find(f, &format!("reader/{name}"), r, 0.90, true);
    let mut buttons = serde_json::Map::new();
    let mut add = |name: &str, region: Region| {
        if let Some(p) = find(name, region) {
            buttons.insert(name.into(), json!(p));
        }
    };
    let mut slots = Vec::new();
    let mut scene = Value::Null;
    let mut screen = "unknown";
    let header = (0, 80, 970, 1440);
    let toggle = (0, 80, 1750, 1840);
    if let Some((x, _)) = find("bag", header).or_else(|| find("compact", (0, 80, 1370, 1630))) {
        add("close", (0, 80, 1830, 1920));
        let cols = if find("collapse", toggle).is_some() && (1075..=1100).contains(&x) {
            add("collapse", toggle);
            7
        } else if find("expand", toggle).is_some() && (1465..=1490).contains(&x) {
            add("expand", toggle);
            4
        } else {
            0
        };
        if cols > 0 {
            screen = "bag";
            let hits = junk::hits(v, f);
            for row in 0..6 {
                for col in 0..cols {
                    let cx = 1840 - (cols - 1 - col) * 130;
                    let cy = 195 + row * 129;
                    let id = row * cols + col + 1;
                    let file = format!("slot_{id:02}.png");
                    crop(f, (cy - 59, cy + 59, cx - 59, cx + 59)).save_png(&dir.join(&file))?;
                    let matched = hits
                        .iter()
                        .find(|h| (h.point.0 - cx).abs() < 55 && (h.point.1 - cy).abs() < 55);
                    slots.push(json!({"visible_slot":id,"center":[cx,cy],"image":file,
                        "template":matched.map(|h|&h.name),"score":matched.map(|h|h.score)}));
                }
            }
        }
    } else if find("panel", (115, 244, 1430, 1570)).is_some() {
        screen = "menu";
        for key in [
            "world",
            "dungeon",
            "daily",
            "arena",
            "store",
            "exit",
            "inventory",
        ] {
            add(key, (0, 940, 1430, 1920));
        }
    } else if find("menu", (0, 85, 1820, 1920)).is_some()
        && find("inventory", (0, 85, 1650, 1770)).is_some()
    {
        screen = "field";
        for key in ["inventory", "menu", "map", "attack", "jump", "auto"] {
            add(key, (0, 1080, 1470, 1920));
        }
        let obs = gold::inspect(v, f, &mut gold::Tracker::default())?;
        scene = json!({"monster_hp_bars_px":monster_bars(v,f),"level_label_candidates_px":obs["mobs"],"minimap_pin_relative_px":obs["pin"],"world_coordinates":null});
    }
    let result = json!({"source":"MuMu Native Capture","screen":screen,"buttons_px":buttons,"scene":scene,"visible_slots":slots});
    std::fs::write(dir.join("state.json"), serde_json::to_vec_pretty(&result)?)?;
    Ok(result)
}

// Field labels can be above the dungeon detector’s HUD cutoff.
// Keep only long red strips with a visible level prefix immediately above.
fn monster_bars(v: &Templates, f: &Frame) -> Vec<Point> {
    let mut bars: Vec<Point> = vec![];
    for y in 46..1020 {
        let mut start = 0;
        for x in 0..1920 {
            let i = ((y * 1920 + x) * 3) as usize;
            let p = &f.bgr[i..i + 3];
            if p[2] >= 225 && p[1] < 40 && p[0] < 85 {
                continue;
            }
            if x - start >= 85
                && x - start <= 360
                && !bars
                    .iter()
                    .any(|&(u, w)| (w - y).abs() < 9 && (u - (start + x) / 2).abs() < 12)
            {
                let label = (y - 45, y, start - 10, x + 15);
                if ["gold/lv_native", "gold/lv_prefix"]
                    .iter()
                    .any(|key| v.find(f, key, label, 0.78, true).is_some())
                {
                    bars.push(((start + x) / 2, y));
                }
            }
            start = x + 1;
        }
    }
    bars
}
