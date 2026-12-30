//! The free sweep and the 50-gem repeat occupy the same button.
use super::*;

pub(super) fn directory(v: &Templates, f: &Frame) -> bool {
    v.find(f, "gold/dungeon_header", (0, 115, 90, 355), 0.91, true)
        .is_some()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Switch(Point),
    Free(Point),
    Paid,
    Reward(Point),
}

fn view(v: &Templates, f: &Frame) -> Option<View> {
    if !directory(v, f) {
        return None;
    }
    let matches = |key, region, threshold| v.find(f, key, region, threshold, true);
    let fire = matches("gold_chain/fire_heading", (132, 232, 478, 853), 0.87).is_some();
    if fire && matches("gold_chain/fire_reward", (355, 464, 790, 1130), 0.88).is_some() {
        return matches("gold_chain/fire_continue", (619, 711, 735, 1185), 0.87).map(View::Reward);
    }
    // Normalized template matching can see through the reward overlay. Check
    // the actual white panel before switching tabs or returning to Pass 4.3.3.
    let white = pixels(f, (200, 230, 365, 403))
        .filter(|p| p.iter().all(|&c| c >= 241))
        .count();
    if white < 1_000 || matches("gold_chain/fire_loading", (545, 630, 818, 1100), 0.78).is_some() {
        return None;
    }
    if !fire {
        return matches("gold_chain/fire_tab", (245, 345, 0, 328), 0.90).map(View::Switch);
    }
    let button = (765, 883, 1480, 1880);
    if v.find(f, "gold_chain/fire_paid", button, 0.87, false)
        .is_some()
    {
        return Some(View::Paid);
    }
    // Require the centred text, a bright blue right margin and no red gem.
    // A disabled or differently priced button must never become a free tap.
    let p = matches("gold_chain/fire_free", (775, 875, 1530, 1835), 0.90)?;
    let red = pixels(f, button).any(|c| c[2] > 160 && c[2].saturating_sub(c[1]) > 60);
    let blue = pixels(f, (810, 840, 1760, 1800))
        .filter(|p| p[0] > 190 && p[1] > 145 && p[2] < 145)
        .count();
    (!red && blue >= 1_080).then_some(View::Free(p))
}

pub(super) fn sweep(s: &Screen, stop: Option<&Path>) -> Result<()> {
    let start = Instant::now();
    let mut previous = None;
    let mut switched = false;
    let mut swept = None;
    let mut dismissed = false;
    while start.elapsed() < Duration::from_secs(25) {
        if stopped(stop) {
            return Ok(());
        }
        let current = view(s.v, &s.ensure_landscape()?);
        if current.is_none() || current != previous {
            previous = current;
            wait(0.2);
            continue;
        }
        if stopped(stop) {
            return Ok(());
        }
        match current {
            Some(View::Switch(p)) if !switched && swept.is_none() && !dismissed => {
                s.say("ดันทองต่อเนื่อง -> เลือกดันเจี้ยนเปลวเพลิงอนันต์");
                s.tap(p)?;
                switched = true;
            }
            Some(View::Free(p)) if swept.is_none() && !dismissed => {
                s.say("ดันทองต่อเนื่อง -> กวาดล้างเปลวเพลิงฟรีหนึ่งครั้ง");
                s.tap(p)?;
                swept = Some(Instant::now());
            }
            Some(View::Reward(p)) if !dismissed => {
                s.say("ดันทองต่อเนื่อง -> ปิดหน้ารางวัลกวาดล้าง");
                s.tap(p)?;
                dismissed = true;
            }
            Some(View::Paid) => {
                // The paid button can appear just before the reward animation.
                if dismissed || swept.is_none_or(|t| t.elapsed() >= Duration::from_secs(3)) {
                    s.say("ดันทองต่อเนื่อง -> เหลือกวาดล้างใช้เพชร ข้ามไปดันทอง");
                    return Ok(());
                }
            }
            _ => {}
        }
        wait(0.2);
    }
    bail!("ดันทองต่อเนื่อง -> ยืนยันสถานะกวาดล้างเปลวเพลิงไม่ได้ หยุดโดยไม่กดซ้ำ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bright_free_button_can_authorize_a_sweep() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        };
        let put = |f: &mut Frame, key: &str, x: usize, y: usize| {
            let t = v.get(key).unwrap();
            for (dy, row) in t.bgr.chunks_exact(t.width as usize * 3).enumerate() {
                let i = ((dy + y) * 1920 + x) * 3;
                f.bgr[i..i + row.len()].copy_from_slice(row);
            }
        };
        put(&mut f, "gold/dungeon_header", 105, 10);
        put(&mut f, "gold_chain/fire_tab", 16, 273);
        for y in 200..230 {
            f.bgr[(y * 1920 + 365) * 3..(y * 1920 + 403) * 3].fill(254);
        }
        assert!(matches!(view(&v, &f), Some(View::Switch(_))));
        put(&mut f, "gold_chain/fire_heading", 511, 155);
        put(&mut f, "gold_chain/fire_free", 1552, 789);
        assert!(matches!(view(&v, &f), Some(View::Free(_))));
        let mut dim = f.clone();
        for c in &mut dim.bgr {
            *c /= 2;
        }
        assert_eq!(view(&v, &dim), None);
        put(&mut dim, "gold_chain/fire_reward", 822, 382);
        assert_eq!(view(&v, &dim), None);
        put(&mut dim, "gold_chain/fire_continue", 762, 642);
        assert!(matches!(view(&v, &dim), Some(View::Reward(_))));
        f.bgr[(812 * 1920 + 1694) * 3..][..3].copy_from_slice(&[15, 30, 220]);
        assert_eq!(view(&v, &f), None);
        put(&mut f, "gold_chain/fire_paid", 1650, 790);
        assert_eq!(view(&v, &f), Some(View::Paid));
        put(&mut f, "gold_chain/fire_loading", 845, 565);
        assert_eq!(view(&v, &f), None);
        Ok(())
    }

    #[test]
    #[ignore = "local screen 10 captures"]
    fn replay_fire_directory() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let read = |file: &str| -> Result<Option<View>> {
            let f = read_png(&root.join(format!("shots/gold-chain-10/{file}.png")))?;
            Ok(view(&v, &f))
        };
        assert!(matches!(read("02-directory")?, Some(View::Free(_))));
        assert_eq!(read("03-sweep")?, None);
        assert!(matches!(read("04-swept")?, Some(View::Reward(_))));
        assert_eq!(read("06-post-fire")?, Some(View::Paid));
        assert!(matches!(read("07-gold")?, Some(View::Switch(_))));
        Ok(())
    }
}
