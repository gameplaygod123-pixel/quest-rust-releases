//! The warehouse shares its keypad and confirmation labels with withdrawals.
use super::*;

fn menu_vault(v: &Templates, f: &Frame) -> Option<Point> {
    hit(v, f, "menu_vault", (800, 926, 1550, 1690)).filter(|_| menu_visible(v, f))
}

fn vault_heading(v: &Templates, f: &Frame) -> Option<Point> {
    if let Some(p) = hit(v, f, "vault_header", (0, 115, 20, 260)) {
        return Some(p);
    }
    // MuMu's controller can cover the house at the left, leaving the Thai title intact.
    // Only accept the word in its fixed position. Each caller still checks its own controls.
    let header = v.get("gold_chain/vault_header")?;
    if header.width <= 96 {
        return None;
    }
    let title = crop(header, (0, header.height as i32, 96, header.width as i32));
    let (score, point) = v.best(f, &title, (8, 105, 120, 244), true)?;
    (score >= 0.96).then_some(point)
}

fn warehouse(v: &Templates, f: &Frame) -> Option<(Point, Point)> {
    vault_heading(v, f)?;
    // The purple button remains visible through the dimmed modal backdrop.
    if !pixels(f, (990, 998, 336, 370)).all(|p| p[0] > 125 && p[1] < 80 && p[2] > 125) {
        return None;
    }
    let open = hit(v, f, "vault_deposit", (970, 1079, 308, 448))?;
    let close = hit(v, f, "vault_close", (10, 110, 1790, 1910))?;
    Some((open, close))
}

// One vertical bit mask per column of the right-aligned amount. Only the
// two white input fields matter, since the live HUD can change independently.
type Amount = [u64; 370];

fn amount(f: &Frame, top: i32) -> Option<Amount> {
    let mut ink = [0u64; 370];
    for (i, p) in pixels(f, (top, top + 49, 465, 835)).enumerate() {
        if p[1] < 65 || p[0].abs_diff(p[2]) > 55 {
            return None;
        }
        if p[1] < 216 {
            ink[i % 370] |= 1 << (i / 370);
        }
    }
    let right = ink.iter().rposition(|&c| c != 0)? + 465;
    ((808..=825).contains(&right) && ink[0] == 0).then_some(ink)
}

fn same_amount(a: &Amount, b: &Amount) -> bool {
    // Compare overlap separately for each glyph (including separators), so
    // one incorrect digit cannot be hidden by a long matching prefix.
    let (mut common, mut total) = (0, 0);
    let mut digit = false;
    for (&x, &y) in a.iter().zip(b) {
        if x | y != 0 {
            common += (x & y).count_ones();
            total += (x | y).count_ones();
        } else if total > 0 {
            if common * 100 < total * 82 {
                return false;
            }
            digit |= total > 100;
            common = 0;
            total = 0;
        }
    }
    digit && total == 0
}

fn zero(v: &Templates, f: &Frame, amount: &Amount, top: i32) -> bool {
    amount[..325].iter().all(|&c| c == 0)
        && hit(v, f, "vault_zero", (top - 2, top + 50, 785, 831)).is_some()
}

#[derive(Debug, PartialEq)]
enum Key {
    Cancel(Point),
    Max(Point),
    Confirm(Point),
}

fn keypad(v: &Templates, f: &Frame) -> Option<Key> {
    vault_heading(v, f)?;
    hit(v, f, "vault_title", (258, 355, 655, 837))?; // ที่จะฝาก
    hit(v, f, "vault_available", (430, 513, 392, 606))?; // เงินที่ฝากได้

    // Wait for the transient power notification over the keypad to clear.
    if !pixels(f, (730, 748, 780, 840)).all(|p| p.iter().all(|&c| c > 235)) {
        return None;
    }
    let available = amount(f, 513)?;
    let entered = amount(f, 638)?;
    let empty = zero(v, f, &available, 513);
    if zero(v, f, &entered, 638) {
        if empty {
            return hit(v, f, "vault_cancel", (755, 831, 480, 665)).map(Key::Cancel);
        }
        if pixels(f, (724, 743, 1270, 1360)).all(|p| p[1] > 155 && p[0] < 130 && p[2] < 130) {
            return hit(v, f, "vault_max", (720, 835, 1240, 1395)).map(Key::Max);
        }
    } else if !empty
        && same_amount(&available, &entered)
        && pixels(f, (775, 808, 780, 820)).all(|p| p[0] < 65 && p[1] > 160 && p[2] > 210)
    {
        return hit(v, f, "vault_confirm", (755, 831, 821, 1001)).map(Key::Confirm);
    }
    None
}

fn receipt(v: &Templates, f: &Frame) -> Option<Point> {
    vault_heading(v, f)?;
    // The amount and the width of the receipt vary by character.
    let (left, y) = hit(v, f, "vault_success", (470, 565, 630, 960))?; // ฝาก
    let (right, y2) = hit(v, f, "vault_gold", (470, 565, 960, 1290))?; // ทอง
    if (y - y2).abs() > 4
        || right - left < 75
        || !pixels(f, (693, 729, 857, 884)).all(|p| p[0] > 205 && p[1] > 115 && p[2] < 55)
    {
        return None;
    }
    hit(v, f, "vault_ack", (669, 755, 880, 1040))
}

pub(super) fn deposit(flow: &Flow<'_, '_>) -> Result<()> {
    flow.menu()?;
    flow.tap("เปิดคลัง", flow.until(10, "เมนูคลัง", menu_vault)?)?;
    let (open, _) = flow.until(12, "หน้าคลัง", warehouse)?;
    flow.tap("เปิดหน้าฝากเงิน", open)?;
    match flow.until(10, "หน้าระบุจำนวนที่จะฝาก", keypad)?
    {
        Key::Cancel(p) => flow.tap("ไม่มียอดฝาก ปิดหน้าฝากเงิน", p)?,
        Key::Max(p) => {
            flow.tap("เลือกยอดฝาก MAX", p)?;
            let confirm = flow.until(
                12,
                "ยอดฝากตรงกับเงินที่ฝากได้",
                |v, f| match keypad(v, f)? {
                    Key::Confirm(p) => Some(p),
                    _ => None,
                },
            )?;
            flow.tap("ยืนยันฝากเงิน", confirm)?;
            let ack = flow.until(15, "ข้อความฝากทองสำเร็จ", receipt)?;
            flow.tap("รับทราบผลการฝาก", ack)?;
        }
        Key::Confirm(_) => bail!("พบยอดฝากเดิมก่อนกด MAX หยุดโดยไม่กดยืนยัน"),
    }
    let (_, close) = flow.until(12, "กลับหน้าคลัง", warehouse)?;
    flow.tap("ปิดคลัง", close)?;
    flow.field()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obscured_vault_icon_still_requires_the_title_and_controls() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        let paste = |frame: &mut Frame, key: &str, x: usize, y: usize| {
            let t = v.get(key).unwrap();
            for (i, row) in t.bgr.chunks_exact(t.width as usize * 3).enumerate() {
                let start = ((y + i) * 1920 + x) * 3;
                frame.bgr[start..start + row.len()].copy_from_slice(row);
            }
        };
        paste(&mut f, "gold_chain/vault_header", 35, 18);
        paste(&mut f, "gold_chain/vault_deposit", 325, 982);
        paste(&mut f, "gold_chain/vault_close", 1808, 23);
        let buttons = warehouse(&v, &f).context("unobstructed warehouse")?;
        for y in 0..110 {
            f.bgr[y * 1920 * 3..(y * 1920 + 120) * 3].fill(0);
        }
        assert!(hit(&v, &f, "vault_header", (0, 115, 20, 260)).is_none());
        assert_eq!(warehouse(&v, &f), Some(buttons));
        assert_eq!(keypad(&v, &f), None);
        assert_eq!(receipt(&v, &f), None);
        let mut modal = f.clone();
        modal.bgr[(990 * 1920 + 336) * 3..(998 * 1920 + 370) * 3].fill(0);
        assert!(warehouse(&v, &modal).is_none());
        f.bgr[..115 * 1920 * 3].fill(0);
        assert!(warehouse(&v, &f).is_none());
        Ok(())
    }

    #[test]
    #[ignore = "replay a locally recorded MuMu screen without sending input"]
    fn replay_vault_from_failure_capture() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let f = read_png(&root.join("shots/gold_chain_error_0.png"))?;
        let (deposit, close) = warehouse(&v, &f).context("warehouse not recognized")?;
        assert!(deposit.0 < 448 && close.0 > 1790);
        assert_eq!(keypad(&v, &f), None);
        assert_eq!(receipt(&v, &f), None);
        Ok(())
    }

    #[test]
    fn each_glyph_must_match() {
        let mut a = [0u64; 370];
        assert!(!same_amount(&a, &a));
        for x in (120..340).step_by(24) {
            a[x..x + 15].fill(0xffff);
        }
        let mut b = a;
        b[120] = 0xfffd;
        assert!(same_amount(&a, &b));
        b[120..135].fill(0x0fff);
        assert!(!same_amount(&a, &b));
        b[120..135].fill(0);
        assert!(!same_amount(&a, &b));
    }

    #[test]
    #[ignore = "local screen 10 captures"]
    fn replay_warehouse() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let read = |k: &str| read_png(&root.join(format!("shots/gold-chain-10/{k}.png")));
        assert!(menu_vault(&v, &read("15-vault-menu")?).is_some());
        assert!(warehouse(&v, &read("18-warehouse")?).is_some());
        let mut prompt = read("19-deposit")?;
        assert_eq!(warehouse(&v, &prompt), None);
        assert!(matches!(keypad(&v, &prompt), Some(Key::Max(_))));
        for y in 513..562 {
            let i = (y * 1920 + 465) * 3;
            let j = i + 125 * 1920 * 3;
            prompt.bgr.copy_within(j..j + 370 * 3, i);
        }
        assert!(matches!(keypad(&v, &prompt), Some(Key::Cancel(_))));
        assert_eq!(keypad(&v, &read("20-max")?), None);
        let mut max = read("21-max-stable")?;
        assert!(matches!(keypad(&v, &max), Some(Key::Confirm(_))));
        assert_eq!(receipt(&v, &max), None);
        for y in 638..687 {
            max.bgr[(y * 1920 + 630) * 3..(y * 1920 + 655) * 3].fill(254);
        }
        assert_eq!(keypad(&v, &max), None);
        let mut done = read("22-confirmed")?;
        assert_eq!(warehouse(&v, &done), None);
        assert!(receipt(&v, &done).is_some());
        for y in 497..536 {
            done.bgr[(y * 1920 + 817) * 3..(y * 1920 + 878) * 3].fill(254);
        }
        assert_eq!(receipt(&v, &done), None);
        assert!(warehouse(&v, &read("23-receipt")?).is_some());
        assert_eq!(warehouse(&v, &read("24-after-vault")?), None);
        Ok(())
    }
}
