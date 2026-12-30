//! Once per character, before the first dungeon. Login can leave AUTO off.
use super::*;
use std::{fs, io::Write};

const HP: u32 = 100;
const MP: u32 = 500;

fn batch(item: Item) -> u32 {
    match item {
        Item::Hp => HP,
        Item::Mp => MP,
    }
}

fn needed(item: Item, count: u32) -> Option<u32> {
    let amount = batch(item);
    (count < amount).then_some(amount)
}

// Three consecutive captures of both equipped bottles. HOT TIME can obscure
// a leading digit on login. Never accept a missing read as zero or combine
// samples across an overlay. Allow ordinary consumption by field AUTO.
fn stable(frames: [[Option<u32>; 2]; 3]) -> Option<[u32; 2]> {
    let mut counts = [0; 2];
    for (i, item) in ITEMS.into_iter().enumerate() {
        let [Some(a), Some(b), Some(c)] = frames.map(|f| f[i]) else {
            return None;
        };
        if a < b || b < c || a - c > 3 || (a < batch(item)) != (c < batch(item)) {
            return None;
        }
        counts[i] = c;
    }
    Some(counts)
}

fn read_field(s: &Screen, stop: Option<&Path>, seconds: u64) -> Result<[u32; 2]> {
    let start = Instant::now();
    let mut frames = [[None; 2]; 3];
    while start.elapsed() < Duration::from_secs(seconds) {
        check(stop)?;
        let raw = s.device.capture_native()?;
        let size = if s.v.half_ui() {
            crate::viewport::HALF
        } else {
            crate::viewport::FULL
        };
        ensure!((raw.width, raw.height) == size, "ขนาดจอเปลี่ยน งดเติมยา");
        let large = expanded(s.v, &raw);
        let hud = large.as_ref().unwrap_or(&raw);
        frames.rotate_left(1);
        frames[2] = if s.in_field(hud)
            && !crate::gold_test::inside_dungeon(s.v, hud)
            && !potion_dialog(s.v, hud)
            && !shop(s.v, hud)
            && s.seen(hud, "supply/menu", (0, 84, 1824, 1918), 0.90)
        {
            stock(s.v, hud, &raw).1
        } else {
            [None; 2]
        };
        if let Some(counts) = stable(frames) {
            return Ok(counts);
        }
        wait(0.38);
    }
    bail!("อ่าน HP/MP ก่อนเข้าดันไม่ชัดต่อเนื่อง 3 ภาพ งดซื้อและหยุดก่อนเข้าดัน")
}

fn increased(item: Item, before: u32, after: u32) -> bool {
    let qty = batch(item);
    before < qty && (before + qty - 4..=before + qty).contains(&after)
}

fn purchase(
    root: &Path,
    s: &Screen,
    stop: Option<&Path>,
    index: usize,
    counts: [u32; 2],
) -> Result<[u32; 2]> {
    let item = ITEMS[index];
    let before = counts[index];
    // Keep the map farm's 1,000/10,000-bottle orders separate. An interrupted
    // dungeon purchase must not cause a retry or be mistaken for a farm order.
    let path = root.join("state").join(format!(
        "gold_chain_{}_{}.pending",
        s.device.info.index,
        item.name()
    ));
    if path.try_exists()? {
        let text = fs::read_to_string(&path)?;
        let old = text
            .trim()
            .parse::<u32>()
            .context("ตรวจรายการเติมยาดันทองค้างไม่ได้")?;
        ensure!(
            increased(item, old, before),
            "มีรายการซื้อ {} ค้างอยู่ งดซื้อซ้ำ ตรวจสอบ {}",
            item.name(),
            path.display()
        );
        fs::remove_file(&path)?;
        s.say(format!(
            "ดันทองต่อเนื่อง -> ยืนยันยอด {} หลังซื้อรอบก่อนแล้ว งดซื้อซ้ำ",
            item.name()
        ));
        return Ok(counts);
    }
    let Some(qty) = needed(item, before) else {
        return Ok(counts);
    };
    s.say(format!(
        "ดันทองต่อเนื่อง -> {} เหลือ {before} ต่ำกว่า {qty} ซื้อ {qty} ชิ้น",
        item.name()
    ));
    let panel = list_amount(s, stop, item, qty)?;
    ensure!(
        item.valid_quote_amount(s.v, &panel, qty),
        "ชนิดหรือยอดซื้อยาไม่ตรง"
    );
    let buy = s
        .find(&panel, "supply/purchase", (891, 994, 975, 1301), 0.97)
        .context("ไม่พบปุ่มซื้อยา")?;
    check(stop)?;
    fs::create_dir_all(root.join("state"))?;
    {
        let mut lock = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)?;
        writeln!(lock, "{before}")?;
        lock.sync_all()?;
    }
    if stopped(stop) {
        fs::remove_file(&path)?;
        bail!("หยุดก่อนกดซื้อยา");
    }
    s.tap(buy)?;
    wait(1.2);
    leave(s, stop)?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(12) {
        let after = read_field(s, stop, 12)?;
        if increased(item, before, after[index]) {
            fs::remove_file(&path)?;
            s.say(format!(
                "ดันทองต่อเนื่อง -> ยืนยัน {} เพิ่มจาก {before} เป็น {}",
                item.name(),
                after[index]
            ));
            return Ok(after);
        }
        wait(0.35);
    }
    bail!(
        "ยืนยันยอด {} หลังซื้อไม่ได้ งดกดซ้ำ ตรวจสอบ {}",
        item.name(),
        path.display()
    )
}

pub(crate) fn before_dungeon(root: &Path, s: &Screen, stop: Option<&Path>) -> Result<()> {
    s.say("ดันทองต่อเนื่อง -> ตรวจยา HP/MP ก่อนเปิดดันเจี้ยน");
    let mut counts = read_field(s, stop, 30)?;
    s.say(format!(
        "ดันทองต่อเนื่อง -> ก่อนเข้าดัน HP={} MP={}",
        counts[0], counts[1]
    ));
    for i in 0..ITEMS.len() {
        check(stop)?;
        counts = purchase(root, s, stop, i, counts)?;
    }
    s.say(format!(
        "ดันทองต่อเนื่อง -> ตรวจยาเสร็จ HP={} MP={}",
        counts[0], counts[1]
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_dungeon_batches_are_independent_of_farm() {
        let order = |hp, mp| {
            let counts = stable([[Some(hp), Some(mp)]; 3]).unwrap();
            [0, 1].map(|i| needed(ITEMS[i], counts[i]).unwrap_or(0))
        };
        assert_eq!(order(0, 0), [100, 500]);
        assert_eq!(order(99, 499), [100, 500]);
        assert_eq!(order(100, 500), [0, 0]);
        assert_eq!(order(85, 500), [100, 0]);
        assert_eq!(order(147, 490), [0, 500]);
        assert_eq!(order(147, 1627), [0, 0]);
        assert_eq!(ITEMS.map(Item::amount), [1000, 10000]);
        assert_eq!(LIMIT, 200);
    }
    #[test]
    fn reject_obscured_or_conflicting_stock_and_wrong_receipts() {
        let f = [Some(147), Some(1627)];
        for bad in [
            [None, Some(62)],
            [Some(147), Some(62)],
            [Some(47), Some(1627)],
        ] {
            assert_eq!(stable([f, bad, f]), None);
        }
        assert_eq!(
            stable([
                [Some(100), Some(500)],
                [Some(99), Some(499)],
                [Some(99), Some(499)]
            ]),
            None
        );
        assert!(increased(Item::Hp, 99, 199));
        assert!(increased(Item::Mp, 499, 999));
        assert!(!increased(Item::Hp, 99, 99));
        assert!(!increased(Item::Mp, 499, 599));
        assert!(!increased(Item::Hp, 99, 1099));
    }
}
