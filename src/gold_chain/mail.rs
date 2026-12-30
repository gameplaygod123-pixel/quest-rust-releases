//! Claim only private mail. Each tap collects at most 20 messages.
use super::*;

const MAX_BATCHES: usize = 20;
const HEADER: Region = (92, 175, 775, 1060);
const BUTTON: Region = (878, 985, 1260, 1516);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    SelectPrivate(Point),
    Claim(Point),
    Close(Point),
}

fn view(v: &Templates, f: &Frame) -> Option<View> {
    hit(v, f, "mail_header", HEADER)?;
    let close = hit(v, f, "mail_close", (90, 182, 1426, 1526))?;
    let private = hit(v, f, "mail_private", (175, 241, 1154, 1315))?;
    // The two tabs share the same list and button. Require exactly one
    // bright red underline. A dimmed dialog behind a reward is not actionable.
    let red = |r| {
        pixels(f, r)
            .filter(|c| c[2] >= 190 && c[2].saturating_sub(c[0].max(c[1])) >= 80)
            .count()
    };
    match (
        red((238, 253, 470, 890)) > 800,
        red((238, 253, 1010, 1430)) > 800,
    ) {
        (true, false) => return Some(View::SelectPrivate(private)),
        (false, true) => {}
        _ => return None,
    }

    // Normalized text matching alone can mistake the grey button for orange.
    let margin = (912, 954, 1297, 1314);
    if hit(v, f, "mail_empty", (620, 706, 835, 1080)).is_some() {
        // The previous tab's empty list may linger while private mail loads.
        if red((192, 234, 1390, 1498)) > 250 {
            return None;
        }
        hit(v, f, "mail_disabled", BUTTON)?;
        let grey = pixels(f, margin)
            .filter(|c| c.iter().all(|v| (95..=165).contains(v)) && c[2].abs_diff(c[0]) < 15)
            .count();
        return (grey > 550).then_some(View::Close(close));
    }
    let claim = hit(v, f, "mail_claim", BUTTON)?;
    let orange = pixels(f, margin)
        .filter(|c| c[2] > 195 && c[1] > 110 && c[0] < 70)
        .count();
    (orange > 550).then_some(View::Claim(claim))
}

fn reward(v: &Templates, f: &Frame) -> Option<Point> {
    // Multiple rows of items can push the title up and the prompt down.
    hit(v, f, "mail_header", HEADER)?;
    hit(v, f, "mail_reward", (170, 470, 790, 1130))?;
    v.find(
        f,
        "gold_chain/mail_continue",
        (615, 935, 735, 1185),
        0.84,
        true,
    )
}

pub(super) fn collect(flow: &Flow<'_, '_>) -> Result<()> {
    let icon = flow.until(
        12,
        "ปุ่มจดหมายในสนาม",
        |v, f| {
            mail_icon(v, f).filter(|_| {
                flow.s.in_field(f)
                    && menu_button(v, f).is_some()
                    && hit(v, f, "mail_header", HEADER).is_none()
            })
        },
    )?;
    flow.tap("เปิดจดหมาย", icon)?;
    let mut state = flow.until(12, "หน้าจดหมาย", view)?;
    let private =
        |v: &Templates, f: &Frame| view(v, f).filter(|s| !matches!(s, View::SelectPrivate(_)));
    if let View::SelectPrivate(p) = state {
        flow.tap("เลือกจดหมายส่วนตัว", p)?;
        state = flow.until(12, "รายการจดหมายส่วนตัว", private)?;
    }
    for batch in 0..=MAX_BATCHES {
        match state {
            View::Close(p) => {
                flow.tap("ไม่มีจดหมายส่วนตัวค้างอยู่ ปิดจดหมาย", p)?;
                return flow.field();
            }
            View::Claim(p) if batch < MAX_BATCHES => {
                flow.tap("รับรางวัลทั้งหมดจากจดหมายส่วนตัว", p)?;
                let next = flow.until(15, "ยืนยันว่าได้รับรางวัลจดหมาย", reward)?;
                flow.tap("ปิดหน้ารางวัลจดหมาย", next)?;
                state = flow.until(12, "ตรวจจดหมายส่วนตัวที่เหลือ", private)?;
            }
            _ => break,
        }
    }
    bail!("ดันทองต่อเนื่อง -> รับจดหมายแล้ว {MAX_BATCHES} ชุด ยังไม่ยืนยันว่ารับครบ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_requires_private_underline_and_orange_button() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        };
        let put = |f: &mut Frame, name: &str, x: usize, y: usize| {
            let t = v.get(&format!("gold_chain/mail_{name}")).unwrap();
            for (dy, row) in t.bgr.chunks_exact(t.width as usize * 3).enumerate() {
                let i = ((y + dy) * 1920 + x) * 3;
                f.bgr[i..i + row.len()].copy_from_slice(row);
            }
        };
        let line = |f: &mut Frame, x: usize, red: u8| {
            for y in 244..248 {
                for col in x..x + 420 {
                    f.bgr[(y * 1920 + col) * 3 + 2] = red;
                }
            }
        };
        put(&mut f, "header", 800, 108);
        put(&mut f, "private", 1178, 188);
        put(&mut f, "close", 1440, 100);
        put(&mut f, "claim", 1280, 896);
        assert_eq!(view(&v, &f), None);
        line(&mut f, 470, 230);
        assert!(matches!(view(&v, &f), Some(View::SelectPrivate(_))));
        line(&mut f, 1010, 230);
        assert_eq!(view(&v, &f), None);
        line(&mut f, 470, 0);
        assert!(matches!(view(&v, &f), Some(View::Claim(_))));
        put(&mut f, "disabled", 1280, 896);
        assert_eq!(view(&v, &f), None);
        put(&mut f, "empty", 856, 636);
        assert!(matches!(view(&v, &f), Some(View::Close(_))));
        for c in &mut f.bgr {
            *c /= 2;
        }
        assert_eq!(view(&v, &f), None);
        put(&mut f, "reward", 821, 310);
        assert_eq!(reward(&v, &f), None);
        put(&mut f, "continue", 762, 710);
        assert!(reward(&v, &f).is_some());
        Ok(())
    }

    #[test]
    #[ignore = "local screen 10 captures"]
    fn replay_private_mail() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let read = |name: &str| read_png(&root.join(format!("shots/gold-chain-10/{name}.png")));
        for name in ["09-field", "14-closed"] {
            let f = read(name)?;
            assert!(mail_icon(&v, &f).is_some(), "{name}");
            assert_eq!(view(&v, &f), None);
        }
        assert!(matches!(
            view(&v, &read("10-mail")?),
            Some(View::SelectPrivate(_))
        ));
        assert!(matches!(
            view(&v, &read("11-private")?),
            Some(View::Claim(_))
        ));
        let received = read("12-claim")?;
        assert_eq!(view(&v, &received), None);
        assert!(reward(&v, &received).is_some());
        let empty = read("13-empty")?;
        assert!(matches!(view(&v, &empty), Some(View::Close(_))));
        assert_eq!(reward(&v, &empty), None);
        Ok(())
    }
}
