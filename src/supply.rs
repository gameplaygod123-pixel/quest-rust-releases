//! Read stock on the field and refill the two equipped gold-only consumables.
use crate::{frame::Frame, game::*, vision::*};
use anyhow::{bail, ensure, Context, Result};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod native;
mod dungeon;
pub(crate) use dungeon::before_dungeon;

const LIMIT: u32 = 200;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Hp,
    Mp,
}
const ITEMS: [Item; 2] = [Item::Hp, Item::Mp];
impl Item {
    fn name(self) -> &'static str {
        match self {
            Self::Hp => "HP",
            Self::Mp => "MP",
        }
    }
    fn key(self, part: &str) -> String {
        format!("supply/{}_{}", self.name().to_ascii_lowercase(), part)
    }
    fn amount(self) -> u32 {
        match self {
            Self::Hp => 1_000,
            Self::Mp => 10_000,
        }
    }
    fn icon(self, v: &Templates, f: &Frame) -> bool {
        let (icon, region) = match self {
            Self::Hp => ("supply/hp", (1008, 1061, 610, 674)),
            Self::Mp => ("supply/mp", (999, 1057, 701, 761)),
        };
        landscape(f)
            && (v.contains(f, icon, region, 0.70)
                || v.contains(f, &self.key("field"), region, 0.91)
                || (v.half_ui() && self == Item::Mp && mp_bottle(v, f, region)))
    }
    fn panel(self, v: &Templates, f: &Frame) -> bool {
        v.find(f, &self.key("title"), (64, 228, 601, 1026), 0.965, false)
            .is_some()
            && v.find(f, &self.key("effect"), (273, 356, 613, 937), 0.965, false)
                .is_some()
            && calc_button(v, f).is_some()
    }
    fn valid_quote(self, v: &Templates, f: &Frame) -> bool {
        self.valid_quote_amount(v, f, self.amount())
    }
    // Only these item/quantity pairs can reach the keypad. The last
    // prefix is checked both on the pad and on the closed purchase panel.
    fn input_plan(self, amount: u32) -> Option<(&'static str, &'static [u32])> {
        match (self, amount) {
            (Self::Hp, 100) => Some(("gold_chain/hp_count", &[1, 10, 100])),
            (Self::Mp, 500) => Some(("gold_chain/mp_count", &[5, 50, 500])),
            (Self::Hp, 1_000) => Some(("supply/hp_count", &[1, 10, 100, 1_000])),
            (Self::Mp, 10_000) => Some(("supply/mp_count", &[1, 10, 100, 1_000, 10_000])),
            _ => None,
        }
    }
    // Discounts change the total. Validate the item and exact quantity independently of price.
    fn valid_quote_amount(self, v: &Templates, f: &Frame, amount: u32) -> bool {
        let Some((count, _)) = self.input_plan(amount) else {
            return false;
        };
        quantity_clear(f)
            && self.panel(v, f)
            && v.find(f, count, (684, 758, 869, 1077), 0.988, false)
                .is_some()
            && entered(v, f) == Some(amount)
            && v.find(f, "supply/purchase", (891, 994, 975, 1301), 0.97, false)
                .is_some()
            && v.find(f, "supply/cancel", (894, 995, 617, 947), 0.95, false)
                .is_some()
            && !keypad(v, f)
    }
}

fn mp_bottle(v: &Templates, f: &Frame, region: Region) -> bool {
    const KEYS: [&str; 3] = ["supply/mp_bottle", "supply/mp_shaded", "supply/mp_dark"];
    if KEYS.iter().any(|key| v.contains(f, key, region, 0.94)) {
        return true;
    }
    // The cooldown multiplies all three colour channels by nearly the
    // same factor. Compare their ratios on the bottle, excluding scenery.
    let normalize = |mut patch: Frame| {
        for pixel in patch.bgr.chunks_exact_mut(3) {
            let scale = 1 + u16::from(pixel[0].max(pixel[1]).max(pixel[2]));
            for channel in pixel {
                *channel = (255 * u16::from(*channel) / scale) as u8;
            }
        }
        patch
    };
    let bottle = normalize(crop(f, (1009, 1047, 708, 746)));
    KEYS.iter().filter_map(|key| v.get(key)).any(|reference| {
        let reference = normalize(crop(reference, (0, 38, 0, 38)));
        v.best(&bottle, &reference, WHOLE, false).is_some_and(|(q, _)| q >= 0.93)
    })
}

// Read the labels from the untouched renderer frame. Only template matching
// uses the expanded copy. The icon, digits and AUTO state belong to one capture.
fn expanded(v: &Templates, raw: &Frame) -> Option<Frame> {
    ((raw.width, raw.height) == crate::viewport::HALF).then(|| Frame {
        width: 1920,
        height: 1080,
        bgr: crate::viewport::expand(v, &raw.bgr, 3),
    })
}

struct Sample {
    raw: Frame,
    numbers: [Option<u32>; 2],
    counts: [Option<u32>; 2],
    auto_on: bool,
}

fn stock(v: &Templates, hud: &Frame, raw: &Frame) -> ([Option<u32>; 2], [Option<u32>; 2]) {
    let numbers = ITEMS.map(|item| native::read(raw, item));
    let counts = std::array::from_fn(|i| numbers[i].filter(|_| ITEMS[i].icon(v, hud)));
    (numbers, counts)
}

impl Sample {
    fn read(v: &Templates, raw: Frame) -> Self {
        let large = expanded(v, &raw);
        let hud = large.as_ref().unwrap_or(&raw);
        let (numbers, counts) = stock(v, hud, &raw);
        let auto_on = matches!(farm_auto(v, hud), Some(AutoState::On(_)));
        Self { raw, numbers, counts, auto_on }
    }

    fn capture(s: &Screen) -> Result<Self> {
        let raw = s.device.capture_native()?;
        let size = if s.v.half_ui() { crate::viewport::HALF } else { crate::viewport::FULL };
        ensure!((raw.width, raw.height) == size, "ขนาดจอเปลี่ยน งดเติมยา");
        Ok(Self::read(s.v, raw))
    }

    // Only retry the initial stock check. Purchase confirmation still
    // requires three consecutive clear frames, with no skipped samples.
    fn retry_unreadable(&mut self, s: &Screen, stop: Option<&Path>, index: usize) -> Result<u8> {
        let mut retries = 0;
        while self.auto_on && self.counts[index].is_none() && retries < 4 {
            wait(0.32);
            if stopped(stop) {
                break;
            }
            *self = Self::capture(s)?;
            retries += 1;
        }
        Ok(retries)
    }
}

// Diagnostics perform no taps, even when all three samples are below LIMIT.
pub fn read_only(s: &Screen) -> Result<u64> {
    for i in 0..3 {
        if i > 0 {
            wait(0.55);
        }
        let frame = Sample::capture(s)?;
        let [hp, mp] = [0, 1].map(|index| match (frame.counts[index], frame.numbers[index]) {
            (Some(n), _) => n.to_string(),
            (None, Some(n)) => format!("ช่องแสดง {n} แต่ยืนยันชนิดยาไม่ได้ งดซื้อ"),
            (None, None) => "ไม่ชัด".to_owned(),
        });
        s.say(format!("ตรวจยาอย่างเดียว รอบ {} HP={hp} MP={mp}", i+1));
    }
    Ok(3)
}

fn calc_button(v: &Templates, f: &Frame) -> Option<Point> {
    let r = (769, 896, 1164, 1310);
    v.find(f, "supply/key_start", r, 0.94, false)
        .or_else(|| v.find(f, "supply/key", r, 0.94, false))
}
fn keypad(v: &Templates, f: &Frame) -> bool {
    v.find(f, "supply/pad", (332, 1007, 1360, 1866), 0.96, false)
        .is_some()
}
pub fn inspect(v: &Templates, raw: &Frame) -> serde_json::Value {
    let large = expanded(v, raw);
    let f = large.as_ref().unwrap_or(raw);
    let ([hp_num, mp_num], [hp, mp]) = stock(v, f, raw);
    serde_json::json!({
        "quantity_clear": quantity_clear(f), "entered": entered(v, f),
        "hp_num": hp_num, "hp_icon": v.score(f,"supply/hp",(1008,1061,610,674)),
        "mp_num": mp_num, "mp_icon": v.score(f,"supply/mp",(999,1057,701,761)),
        "hp": hp, "mp": mp,
        "hp_panel": Item::Hp.panel(v,f), "mp_panel": Item::Mp.panel(v,f),
        "empty": v.score(f,"supply/empty",(683,760,867,1054)),
        "hp_quote": Item::Hp.valid_quote(v,f), "mp_quote": Item::Mp.valid_quote(v,f),
        "dungeon_hp_ready": Item::Hp.valid_quote_amount(v, f, dungeon::batch(Item::Hp)),
        "dungeon_mp_ready": Item::Mp.valid_quote_amount(v, f, dungeon::batch(Item::Mp)),
        "pad": keypad(v,f)
    })
}
fn check(stop: Option<&Path>) -> Result<()> {
    ensure!(!stopped(stop), "หยุดเติมยาแล้ว");
    Ok(())
}
fn see(s: &Screen, stop: Option<&Path>, pred: impl Fn(&Frame) -> bool) -> Result<Frame> {
    let f = s
        .poll(4.0, 0.22, |f| (stopped(stop) || pred(f)).then(|| f.clone()))?
        .context("เติมยา -> ไม่พบหน้าที่คาดไว้ หยุดก่อนกด")?;
    check(stop)?;
    Ok(f)
}
fn touch(s: &Screen, p: Point, stop: Option<&Path>) -> Result<()> {
    check(stop)?;
    s.tap(p)?;
    wait(0.28);
    Ok(())
}
fn shop(v: &Templates, f: &Frame) -> bool {
    // MuMu's floating controller can cover the basket beside the title.
    ["supply/header", "supply/header_text"].iter().any(|key|
        v.contains(f, key, (0, 114, 0, 460), 0.95))
        && v.find(f, "supply/close", (0, 118, 1777, 1916), 0.95, false)
            .is_some()
}
// Match the entire centered string (including the blank margins).
// A dropped zero must never advance us to the next digit.
fn entered(v: &Templates, f: &Frame) -> Option<u32> {
    if !landscape(f) {
        return None;
    }
    let mut matches = [1, 10, 100, 1_000, 10_000, 5, 50, 500].into_iter().filter(|n| {
        v.find(
            f,
            &format!("supply/input_{n}"),
            (690, 748, 880, 1040),
            0.985,
            false,
        )
        .is_some_and(|(x, _)| x.abs_diff(960) <= 4)
    });
    let value = matches.next()?;
    matches.next().is_none().then_some(value)
}
// A combat-power toast crosses the quantity box. Its dark strip may
// leave the digit shape readable, so also check the two blank margins.
fn quantity_clear(f: &Frame) -> bool {
    if !landscape(f) {
        return false;
    }
    [(699, 740, 879, 897), (699, 740, 1023, 1041)]
        .into_iter()
        .all(|r| pixels(f, r).filter(|p| p.iter().all(|&c| c >= 190)).count() >= 41 * 18 * 9 / 10)
}

fn digit_ready(v: &Templates, f: &Frame, item: Item, expected: u32) -> bool {
    if !quantity_clear(f) || !keypad(v, f) || !item.panel(v, f) {
        return false;
    }
    if expected == 0 {
        v.find(f, "supply/empty", (683, 760, 867, 1054), 0.97, false)
            .is_some()
    } else {
        entered(v, f) == Some(expected)
    }
}

// Read-only while waiting. A late animation or a dropped frame never
// causes another tap of a digit or the purchase button.
fn wait_amount(
    s: &Screen,
    stop: Option<&Path>,
    item: Item,
    expected: u32,
    final_panel: bool,
) -> Result<Frame> {
    let mut logged = false;
    let mut first = None;
    let result = s.poll(8.0, 0.18, |f| {
        if stopped(stop) {
            return Some(f.clone());
        }
        let matches = if final_panel {
            item.valid_quote_amount(s.v, f, expected)
        } else {
            digit_ready(s.v, f, item, expected)
        };
        if !matches {
            first = None;
            if !logged && !quantity_clear(f) {
                s.say(format!(
                    "เติมยา -> ช่องจำนวน {} ถูกบัง รอภาพชัด ไม่กดซ้ำ (รอ {expected})",
                    item.name()
                ));
                logged = true;
            }
            return None;
        }
        // The keypad is visible before MuMu accepts the first digit.
        // Require a stable empty pad before entering the first digit.
        if (expected == 0 || final_panel)
            && first.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(480)
        {
            return None;
        }
        Some(f.clone())
    })?;
    check(stop)?;
    result.with_context(|| format!("เติมยา -> ยังยืนยัน {} {expected} ชิ้นไม่ได้ใน 8 วินาที", item.name()))
}

fn input_amount(
    s: &Screen,
    stop: Option<&Path>,
    item: Item,
    calc: Point,
    amount: u32,
) -> Result<Frame> {
    let (_, prefixes) = item.input_plan(amount).context("จำนวนยาไม่ตรงกับชนิดยา")?;
    // Advance only after the exact previous prefix has appeared.
    wait_amount(s, stop, item, 0, false)?;
    for &prefix in prefixes {
        let digit = match prefix % 10 {
            1 => (1445, 420),
            5 => (1610, 582),
            0 => (1610, 910),
            _ => bail!("ไม่รองรับจำนวนยานี้"),
        };
        touch(s, digit, stop)?;
        wait_amount(s, stop, item, prefix, false)?;
    }
    touch(s, calc, stop)?;
    wait_amount(s, stop, item, amount, true)
}

pub fn potion_dialog(v: &Templates, f: &Frame) -> bool {
    landscape(f)
        && ITEMS.iter().any(|i| i.panel(v, f))
        && (keypad(v, f)
            || v.find(f, "supply/cancel", (894, 995, 617, 947), 0.95, false)
                .is_some())
}

fn back_to_field(s: &Screen, stop: Option<&Path>) -> Result<()> {
    let mut f = s.ensure_landscape()?;
    for _ in 0..5 {
        check(stop)?;
        if potion_dialog(s.v, &f) {
            if keypad(s.v, &f) {
                touch(s, calc_button(s.v, &f).context("ไม่พบเครื่องคิดเลข")?, stop)?;
                f = see(s, stop, |next| {
                    !keypad(s.v, next) && potion_dialog(s.v, next)
                })?;
            } else {
                touch(
                    s,
                    s.find(&f, "supply/cancel", (894, 995, 617, 947), 0.95)
                        .context("ไม่พบยกเลิก")?,
                    stop,
                )?;
                f = see(s, stop, |next| shop(s.v, next) && !potion_dialog(s.v, next))?;
            }
        } else if shop(s.v, &f) {
            leave(s, stop)?;
            return Ok(());
        } else if farm_auto(s.v, &f).is_some() {
            return Ok(());
        } else {
            f = see(s, stop, |next| {
                potion_dialog(s.v, next) || shop(s.v, next) || farm_auto(s.v, next).is_some()
            })?;
        }
    }
    bail!("ยังไม่พบสนามหลังปิดร้าน")
}

fn selected_tab(v: &Templates, f: &Frame, item: Item) -> bool {
    if v.contains(f, &item.key("tab"), (120, 217, 258, 692), 0.93) {
        return true;
    }
    // Announcements can obscure both labels. The selected tab still has a
    // red underline, while the same strip under the other tab stays white.
    let (active, inactive) = match item {
        Item::Hp => (360, 585),
        Item::Mp => (585, 360),
    };
    let strip = |cx| pixels(f, (216, 219, cx - 90, cx + 90));
    let required = 3 * 180 * 95 / 100;
    strip(active)
        .filter(|p| p[2] >= 205 && p[1].abs_diff(p[0]) <= 15 && p[0].max(p[1]) <= 125)
        .count() >= required
        && strip(inactive).filter(|p| p.iter().all(|&c| c >= 230)).count() >= required
}

fn list(s: &Screen, stop: Option<&Path>, item: Item) -> Result<Frame> {
    list_amount(s, stop, item, item.amount())
}

fn general_shop_button(v: &Templates, f: &Frame) -> Option<Point> {
    let area = crate::exchange::GENERAL_SHOP;
    v.find(f, "supply/shop", area, 0.92, false).or_else(|| {
        // The 960x540 shop label is translucent. Only ignore the scenery's
        // tint when the open menu's close icon independently matches.
        if !v.half_ui() || !v.contains(f, "supply/menu_open", (0, 84, 1824, 1918), 0.95) {
            return None;
        }
        v.find(f, "supply/shop", area, 0.93, true).or_else(|| {
            // A translucent shop label can blend into the city. Confirm the
            // opposite end of the open menu before using its fixed position.
            if (f.width, f.height) != (1920, 1080) {
                return None;
            }
            v.find(f, "gold_chain/menu_exit", (980, 1080, 1810, 1920), 0.90, true)
                .map(|_| (1502, 428))
        })
    })
}

fn list_amount(s: &Screen, stop: Option<&Path>, item: Item, amount: u32) -> Result<Frame> {
    let (count, prefixes) = item.input_plan(amount).context("จำนวนยาไม่ตรงกับชนิดยา")?;
    s.v.require(&[count])?;
    for prefix in prefixes {
        s.v.require(&[&format!("supply/input_{prefix}")])?;
    }
    // The field AUTO may appear before the menu finishes fading in.
    let start = see(s, stop, |f| {
        landscape(f)
            && (s.in_field(f) || farm_auto(s.v, f).is_some()
                || s.seen(f, "supply/menu_open", (0, 84, 1824, 1918), 0.92))
            && (general_shop_button(s.v, f).is_some()
                || s.seen(f, "supply/menu", (0, 84, 1824, 1918), 0.92))
    })
    .context("ยังไม่เห็นเมนูสนาม")?;
    if general_shop_button(s.v, &start).is_none() {
        let menu = s
            .find(&start, "supply/menu", (0, 84, 1824, 1918), 0.92)
            .context("ไม่พบเมนูสามขีด")?;
        touch(s, menu, stop)?;
    }
    let f = see(s, stop, |f| general_shop_button(s.v, f).is_some())
        .context("เติมยา -> ไม่พบปุ่มร้านค้าทั่วไปหลังเปิดเมนูสามขีด")?;
    let button = general_shop_button(s.v, &f).context("ไม่พบปุ่มร้านค้าทั่วไป")?;
    touch(s, button, stop)?;
    see(s, stop, |f| shop(s.v, f)).context("ตรวจหน้าร้านค้าทั่วไปไม่ผ่าน")?;
    let tab = match item {
        Item::Hp => (360, 170),
        Item::Mp => (585, 170),
    };
    touch(s, tab, stop)?;
    let r = match item {
        Item::Hp => (893, 1075, 234, 752),
        Item::Mp => (385, 566, 234, 752),
    };
    let key = item.key("item");
    let f = see(s, stop, |f| {
        shop(s.v, f) && selected_tab(s.v, f, item) && s.seen(f, &key, r, 0.96)
    })?;
    let p = s.find(&f, &key, r, 0.96).context("ไม่พบสินค้า")?;
    touch(s, (p.0 + 120, p.1 + 35), stop)?;
    let f = see(s, stop, |f| item.panel(s.v, f)).context("ตรวจชื่อและคุณสมบัติยาไม่ผ่าน")?;
    let calc = calc_button(s.v, &f).context("ไม่พบเครื่องคิดเลข")?;
    touch(s, calc, stop)?;
    let f = input_amount(s, stop, item, calc, amount)?;
    s.say(format!(
        "เติมยา -> ตรวจ {} {} ชิ้น ตรงกัน 2 ภาพ",
        item.name(),
        amount
    ));
    Ok(f)
}

fn leave(s: &Screen, stop: Option<&Path>) -> Result<Frame> {
    let f = see(s, stop, |f| shop(s.v, f))?;
    touch(
        s,
        s.find(&f, "supply/close", (0, 118, 1777, 1916), 0.95)
            .context("ไม่พบปิดร้าน")?,
        stop,
    )?;
    // AUTO may be obscured or manually disabled during a preview.
    see(s, stop, |f| {
        !shop(s.v, f) && !potion_dialog(s.v, f)
            && (farm_auto(s.v, f).is_some()
                || (s.in_field(f) && s.seen(f, "supply/menu", (0, 84, 1824, 1918), 0.92)))
    })
}

pub fn preview(s: &Screen, stop: Option<&Path>) -> Result<u64> {
    if potion_dialog(s.v, &s.ensure_landscape()?) {
        back_to_field(s, stop)?;
    }
    for item in ITEMS {
        let f = match list(s, stop, item) {
            Ok(f) => f,
            Err(e) => {
                if !stopped(stop) {
                    let _ = back_to_field(s, stop);
                }
                return Err(e);
            }
        };
        touch(
            s,
            s.find(&f, "supply/cancel", (894, 995, 617, 947), 0.95)
                .context("ไม่พบยกเลิก")?,
            stop,
        )?;
        leave(s, stop)?;
        wait(0.4);
    }
    Ok(2)
}

// One transaction at a time per device. A pending file is created atomically
// before tapping. A restart must reconcile the order before any later retry.
pub struct Refill {
    next: Instant,
    recovering: bool,
    cooldown: [Option<Instant>; 2],
    reported: [bool; 2],
    blocked: [bool; 2],
    failed: [Option<Instant>; 2],
    last: [Option<u32>; 2],
}
impl Default for Refill {
    fn default() -> Self {
        Self {
            next: Instant::now(),
            recovering: false,
            cooldown: [None; 2],
            reported: [false; 2],
            blocked: [false; 2],
            failed: [None; 2],
            last: [None; 2],
        }
    }
}
fn low(samples: [Option<u32>; 3]) -> Option<u32> {
    let [Some(a), Some(b), Some(c)] = samples else {
        return None;
    };
    // AUTO uses potions between samples. Allow a small spend during the
    // burst, never a rise, a large jump or a reading at/above the limit.
    (a < LIMIT && a >= b && b >= c && a - c <= 4).then_some(c)
}
// A missed frame after a tap must not permanently disable stock checks.
// Only a verified increase may clear a pending transaction. Time or zero
// stock alone is never evidence of a successful purchase.
fn received(before: u32, quantity: u32, a: u32, b: u32) -> bool {
    let Some(expected) = before.checked_add(quantity) else { return false };
    a.abs_diff(expected) <= 40 && b.abs_diff(expected) <= 40 && a.abs_diff(b) <= 6
}

fn pending_before(text: &str, item: Item) -> Option<u32> {
    let mut fields = text.split_whitespace();
    if fields.next()? != item.name() { return None; }
    let before = fields.next()?.strip_prefix("before=")?.parse::<u32>().ok()?;
    let amount = fields.next()?.strip_prefix("quantity=")?.parse::<u32>().ok()?;
    (before < LIMIT && amount == item.amount() && fields.next().is_none()).then_some(before)
}

// The request file survives restarts. A retry is a second line in the
// same file so a crash cannot leave a gap between the two reservations.
const SETTLE: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Order {
    before: u32,
    retried: bool,
}

fn order(text: &str, item: Item) -> Option<Order> {
    let mut lines = text.lines();
    let first = pending_before(lines.next()?, item)?;
    let Some(retry) = lines.next() else {
        return Some(Order { before: first, retried: false });
    };
    let before = pending_before(retry.strip_prefix("retry ")?, item)?;
    lines.next().is_none().then_some(Order { before, retried: true })
}

fn may_retry(order: Order, age: Duration, stock: u32) -> bool {
    !order.retried && age >= SETTLE && stock < LIMIT
}

// A delayed check may happen well after combat consumed the first 40
// bottles. Only accept two consistent readings showing a substantial gain.
fn credited(before: u32, quantity: u32, a: u32, b: u32) -> bool {
    received(before, quantity, a, b)
        || (a.abs_diff(b) <= 6
            && [a, b].iter().all(|&n| {
                n >= before + quantity * 3 / 4 && n <= before + quantity + 40
            }))
}

fn reserve(path: &Path, item: Item, before: u32, old: Option<&str>) -> Result<()> {
    use std::io::{Read, Write};
    ensure!(before < LIMIT, "ยอดยาพอใช้");
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true);
    if old.is_none() {
        options.create_new(true);
    }
    let mut file = options.open(path)?;
    file.try_lock().context("รายการกำลังถูกตรวจสอบ")?;
    if let Some(text) = old {
        let prior = order(text, item).context("รายการเดิมไม่ตรงกับยา")?;
        let age = file.metadata()?.modified()?.elapsed()?;
        let mut current = String::new();
        file.read_to_string(&mut current)?;
        ensure!(may_retry(prior, age, before) && current == text,
            "รายการเปลี่ยนระหว่างตรวจร้าน");
        if !text.ends_with('\n') {
            writeln!(file)?;
        }
        write!(file, "retry ")?;
    }
    writeln!(file, "{} before={before} quantity={}", item.name(), item.amount())?;
    file.sync_all()?;
    Ok(())
}

fn pending(root: &Path, s: &Screen, item: Item) -> PathBuf {
    root.join("state").join(format!(
        "refill_{}_{}.pending",
        s.device.info.index,
        item.name()
    ))
}

fn save_issue(root: &Path, s: &Screen, item: Item, f: &Frame, stage: &str) {
    let dir = root.join("shots");
    let file = dir.join(format!(
        "supply_{}_{}_{}.png",
        s.device.info.index,
        item.name(),
        stage
    ));
    if std::fs::create_dir_all(&dir).is_ok() && f.save_png(&file).is_ok() {
        s.say(format!("เติมยา -> ภาพตรวจสอบ {}", file.display()));
    }
}
impl Refill {
    pub fn needs_full_frame(&self) -> bool {
        self.recovering || Instant::now() >= self.next
    }

    pub fn recover(&mut self, s: &Screen, f: &Frame, stop: Option<&Path>) -> bool {
        if !self.recovering && !potion_dialog(s.v, f) {
            return false;
        }
        if farm_auto(s.v, f).is_some() && !potion_dialog(s.v, f) && !shop(s.v, f) {
            self.recovering = false;
            return false;
        }
        if !self.recovering {
            s.say("เติมยา -> พบหน้ากรอกยาค้าง ยกเลิกเพื่อกลับไปฟาร์ม");
        }
        self.recovering = true;
        match back_to_field(s, stop) {
            Ok(()) => {
                self.recovering = false;
                s.say("เติมยา -> กลับสนามแล้ว ตรวจ AUTO ต่อ");
            }
            Err(err) => {
                if !stopped(stop) {
                    s.say(format!("เติมยา -> {err:#} รอหน้าที่รู้จักเพื่อกลับสนาม"));
                    wait(1.0);
                }
            }
        }
        true
    }
    pub fn monitor(
        &mut self,
        root: &Path,
        s: &Screen,
        stop: Option<&Path>,
    ) -> Result<bool> {
        let now = Instant::now();
        if now < self.next || stopped(stop) {
            return Ok(false);
        }
        let mut sample = Sample::capture(s)?;
        if !sample.auto_on {
            self.next = now + Duration::from_secs(1);
            return Ok(false);
        }
        for (index, item) in ITEMS.into_iter().enumerate() {
            let lock = pending(root, s, item);
            if self.failed[index].is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
                continue;
            }
            sample.retry_unreadable(s, stop, index)?;
            if stopped(stop) {
                return Ok(false);
            }
            if !sample.auto_on {
                return Ok(true);
            }
            let Some(n) = sample.counts[index] else {
                if !self.reported[index] {
                    s.say(format!(
                        "เติมยา -> อ่านจำนวน {} หรือไอคอนไม่ชัด ข้ามการซื้อ",
                        item.name()
                    ));
                    save_issue(root, s, item, &sample.raw, "stock");
                    self.reported[index] = true;
                }
                continue;
            };
            let pending = match std::fs::read_to_string(&lock) {
                Ok(text) => Some(text),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    self.failed[index] = Some(Instant::now());
                    s.say(format!("เติมยา -> ตรวจรายการ {} ไม่ได้ {e} รอ 60 วินาที", item.name()));
                    continue;
                }
            };
            if let Some(text) = pending.as_deref() {
                let Some(prior) = order(text, item) else {
                    if !self.blocked[index] {
                        s.say(format!("เติมยา -> รายการ {} ไม่ตรงชนิดหรือจำนวน งดซื้อซ้ำ", item.name()));
                        self.blocked[index] = true;
                    }
                    continue;
                };
                if credited(prior.before, item.amount(), n, n) {
                    wait(0.45);
                    if stopped(stop) {
                        return Ok(false);
                    }
                    sample = Sample::capture(s)?;
                    if !sample.auto_on {
                        return Ok(true);
                    }
                    if sample.counts[index].is_some_and(|m| credited(prior.before, item.amount(), n, m))
                        && std::fs::read_to_string(&lock).ok() == pending
                    {
                        std::fs::remove_file(&lock)?;
                        self.blocked[index] = false;
                        self.cooldown[index] = Some(Instant::now());
                        s.say(format!("เติมยา -> ยืนยันยอด {} หลังซื้อได้แล้ว {n} ชิ้น", item.name()));
                        return Ok(true);
                    }
                }
                let age = std::fs::metadata(&lock).and_then(|m| m.modified()).ok()
                    .and_then(|t| t.elapsed().ok()).unwrap_or_default();
                if !may_retry(prior, age, n) {
                    if !self.blocked[index] || self.last[index].is_none_or(|last| (last < LIMIT) != (n < LIMIT)) {
                        let reason = if prior.retried {
                            "ลองเติมแล้ว รอยืนยันยอด งดซื้อซ้ำ"
                        } else if age < SETTLE {
                            "รอยอดร้านค้า ตรวจยอดต่อ งดกดซื้อซ้ำใน 10 นาที"
                        } else {
                            "ยอดยังพอใช้ ตรวจต่อเมื่อเหลือต่ำกว่า 200"
                        };
                        s.say(format!("เติมยา -> {} เหลือ {n} ชิ้น {reason}", item.name()));
                        self.blocked[index] = true;
                        self.last[index] = Some(n);
                    }
                    continue;
                }
            }
            self.blocked[index] = false;
            if self.last[index] != Some(n) || self.reported[index] {
                s.say(format!("ฟาร์มแมพ -> {} เหลือ {} ชิ้น", item.name(), n));
                self.last[index] = Some(n);
                self.reported[index] = false;
            }
            if n >= LIMIT
                || self.cooldown[index].is_some_and(|t| t.elapsed() < Duration::from_secs(600))
            {
                continue;
            }
            if pending.is_some() {
                s.say(format!("เติมยา -> รายการ {} เกิน 10 นาที ตรวจยอดต่ำซ้ำก่อนเติม", item.name()));
            }
            // Never bridge obscured frames. Require three consecutive reads
            // and abort the whole burst on any increase or large drop.
            let mut samples = [None, None, Some(n)];
            let mut last_read = n;
            for _ in 0..6 {
                wait(0.55);
                if stopped(stop) {
                    return Ok(false);
                }
                sample = Sample::capture(s)?;
                if !sample.auto_on {
                    return Ok(true);
                }
                samples.rotate_left(1);
                samples[2] = sample.counts[index];
                let Some(value) = samples[2] else { continue };
                if value > last_read || n.saturating_sub(value) > 4 {
                    samples = [None; 3];
                    break;
                }
                last_read = value;
                if low(samples).is_some() {
                    break;
                }
            }
            let Some(before) = low(samples) else {
                s.say(format!(
                    "เติมยา -> ยอด {} ยังไม่ชัดหรือเปลี่ยนผิดปกติ รอตรวจใหม่",
                    item.name()
                ));
                continue;
            };
            s.say(format!(
                "เติมยา -> ยืนยัน {} 3 ภาพ {} → {} → {before} ชิ้น กำลังไปร้านค้าทั่วไป",
                item.name(), samples[0].unwrap_or(before), samples[1].unwrap_or(before)
            ));
            let second = match list(s, stop, item) {
                Ok(frame) => frame,
                Err(e) => {
                    if stopped(stop) {
                        return Ok(false);
                    }
                    self.failed[index] = Some(Instant::now());
                    s.say(format!(
                        "เติมยา -> {} {e:#} ยังไม่ได้ซื้อ ตรวจยอดใหม่ใน 60 วินาที",
                        item.name()
                    ));
                    if let Ok(frame) = s.shot() {
                        save_issue(root, s, item, &frame, "shop");
                    }
                    if let Err(err) = back_to_field(s, stop) {
                        self.recovering = true;
                        s.say(format!("เติมยา -> {err:#} จะตรวจหน้าร้านใหม่โดยไม่ซื้อซ้ำ"));
                    }
                    return Ok(true);
                }
            };
            let buy = s
                .find(&second, "supply/purchase", (891, 994, 975, 1301), 0.97)
                .context("ปุ่มซื้อไม่ชัด")?;
            check(stop)?;
            std::fs::create_dir_all(lock.parent().context("ไม่พบโฟลเดอร์ล็อก")?)?;
            if let Err(err) = reserve(&lock, item, before, pending.as_deref()) {
                self.failed[index] = Some(Instant::now());
                self.recovering = true;
                s.say(format!("เติมยา -> {} {err:#} งดกดซื้อและกลับสนาม", item.name()));
                return Ok(true);
            }
            check(stop)?;
            if let Err(err) = s.tap(buy) {
                self.recovering = true;
                s.say(format!("เติมยา -> ส่งคำสั่ง {} ไม่ชัดเจน {err:#} กลับสนามเพื่อตรวจยอด", item.name()));
                return Ok(true);
            }
            s.say(format!(
                "เติมยา -> ส่งคำสั่งซื้อ {} {} ชิ้น 1 ครั้ง รอตรวจยอด",
                item.name(),
                item.amount()
            ));
            wait(1.2);
            match leave(s, stop) {
                Ok(_) => (),
                Err(err) => {
                    self.recovering = true;
                    self.blocked[index] = true;
                    s.say(format!(
                        "เติมยา -> {err:#} คงล็อก {} ไว้ รอกลับสนาม",
                        item.name()
                    ));
                    return Ok(true);
                }
            };
            let mut prev = None;
            for _ in 0..18 {
                wait(0.45);
                check(stop)?;
                let now = Sample::capture(s)?;
                let after = now.counts[index].filter(|_| now.auto_on);
                if let (Some(a), Some(b)) = (prev, after) {
                    if credited(before, item.amount(), a, b) {
                        std::fs::remove_file(&lock)?;
                        self.cooldown[index] = Some(Instant::now());
                        s.say(format!(
                            "เติมยา -> {} เพิ่มจาก {before} เป็น {b} ชิ้น กลับไปฟาร์ม",
                            item.name()
                        ));
                        self.next = Instant::now();
                        return Ok(true);
                    }
                }
                prev = after;
            }
            s.say(format!(
                "เติมยา -> ยังยืนยันยอด {} ไม่ได้ คงล็อกที่ {} และฟาร์มต่อ",
                item.name(),
                lock.display()
            ));
            self.blocked[index] = true;
            return Ok(true);
        }
        self.next = now + Duration::from_secs(8);
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(f: &mut Frame, t: &Frame, x: usize, y: usize) {
        for (dy, row) in t.bgr.chunks_exact(t.width as usize * 3).enumerate() {
            let i = ((y + dy) * f.width as usize + x) * 3;
            f.bgr[i..i + row.len()].copy_from_slice(row);
        }
    }

    #[test]
    #[ignore = "requires local screen 6 captures"]
    fn replay_screen_six_shop() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        for file in ["gold_chain_error_6.png", "index6.png"] {
            let mut f = read_png(&root.join(file))?;
            assert_eq!(general_shop_button(&v, &f), Some((1502, 428)), "{file}");
            let mut no_close = f.clone();
            no_close.bgr[..84 * 1920 * 3].fill(0);
            assert_eq!(general_shop_button(&v, &no_close), None);
            f.bgr[980 * 1920 * 3..].fill(0);
            assert_eq!(general_shop_button(&v, &f), None);
        }
        Ok(())
    }

    #[test]
    fn tinted_shop_label_requires_an_open_menu() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        };
        let mut label = v.get("supply/shop").context("missing shop label")?.clone();
        let close = v.get("supply/menu_open").context("missing menu close icon")?;
        stamp(&mut f, &label, 1462, 411);
        assert_eq!(general_shop_button(&v, &f), Some((1502, 428)));
        // Tint the backdrop while keeping the lettering intact.
        for pixel in label.bgr.chunks_exact_mut(3) {
            pixel.swap(1, 2);
        }
        stamp(&mut f, &label, 1462, 411);
        assert_eq!(general_shop_button(&v, &f), None);
        stamp(&mut f, close, 1845, 8);
        assert_eq!(general_shop_button(&v, &f), Some((1502, 428)));
        label.bgr.fill(0);
        stamp(&mut f, &label, 1462, 411);
        assert_eq!(general_shop_button(&v, &f), None);
        Ok(())
    }

    #[test]
    #[ignore = "local screen 3 menu captures"]
    fn replay_tinted_shop_menu() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        for name in ["error3", "live3"] {
            let mut f = read_png(&root.join(format!("shots/diag-1145/{name}.png")))?;
            assert!(!v.contains(&f, "supply/shop", crate::exchange::GENERAL_SHOP, 0.92));
            assert_eq!(general_shop_button(&v, &f), Some((1502, 428)), "{name}");
            f.bgr[..84 * 1920 * 3].fill(0);
            assert_eq!(general_shop_button(&v, &f), None, "{name}");
        }
        Ok(())
    }

    #[test]
    fn potion_input_plans_are_item_specific() {
        for item in ITEMS {
            for amount in [0, 1, 5, 10, 50, 100, 500, 501, 1_000, 5_000, 10_000] {
                let plan = item.input_plan(amount);
                let allowed = amount == item.amount()
                    || matches!((item, amount), (Item::Hp, 100) | (Item::Mp, 500));
                assert_eq!(plan.is_some(), allowed, "{item:?} {amount}");
                if let Some((_, prefixes)) = plan {
                    let mut entered = 0;
                    for &prefix in prefixes {
                        assert!(matches!(prefix % 10, 0 | 1 | 5));
                        entered = entered * 10 + prefix % 10;
                        assert_eq!(entered, prefix);
                    }
                    assert_eq!(entered, amount);
                }
            }
        }
    }

    #[test]
    fn potion_quantities_must_be_complete_and_centered() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![219; 1920 * 1080 * 3],
        };
        for n in [1, 10, 100, 1_000, 10_000, 5, 50, 500] {
            let t = v.get(&format!("supply/input_{n}")).context("missing input")?;
            for (y, row) in t.bgr.chunks_exact(140 * 3).enumerate() {
                let i = ((695 + y) * 1920 + 890) * 3;
                f.bgr[i..i + row.len()].copy_from_slice(row);
            }
            assert_eq!(entered(&v, &f), Some(n));
            if n == 100 || n == 500 {
                // Removing the last zero does not move the remaining digits
                // to the centre, so it must not authorize another key.
                for y in 695..744 {
                    f.bgr[(y * 1920 + 972) * 3..(y * 1920 + 1030) * 3].fill(219);
                }
                assert_eq!(entered(&v, &f), None);
            }
        }
        Ok(())
    }

    #[test]
    fn dungeon_potions_require_exact_quantity_without_price() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        crate::gold_chain::require_templates(&v)?;
        for (item, other) in [(Item::Hp, Item::Mp), (Item::Mp, Item::Hp)] {
            let qty = dungeon::batch(item);
            let mut f = Frame {
                width: 1920,
                height: 1080,
                bgr: vec![219; 1920 * 1080 * 3],
            };
            // Leave the entire price strip blank.
            stamp(&mut f, v.get(&item.key("title")).unwrap(), 620, 80);
            stamp(&mut f, v.get(&item.key("effect")).unwrap(), 629, 284);
            stamp(&mut f, v.get("supply/key").unwrap(), 1185, 783);
            stamp(&mut f, v.get("supply/purchase").unwrap(), 996, 913);
            stamp(&mut f, v.get("supply/cancel").unwrap(), 638, 914);
            let count = item.input_plan(qty).unwrap().0;
            stamp(&mut f, v.get(count).unwrap(), 880, 690);
            assert!(item.valid_quote_amount(&v, &f, qty), "{item:?}");
            assert!(!other.valid_quote_amount(&v, &f, dungeon::batch(other)));
            let wrong = format!("supply/input_{}", qty / 10);
            stamp(&mut f, v.get(&wrong).unwrap(), 890, 695);
            assert!(!item.valid_quote_amount(&v, &f, qty), "missing zero for {item:?}");
        }
        Ok(())
    }

    #[test]
    #[ignore = "local screen 9 potion captures"]
    fn replay_gold_chain_potion_quotes() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let read = |key: &str| read_png(&root.join(format!("shots/gold-chain-9/{key}.png")));
        for (item, amount, keys, quote) in [
            (Item::Hp, 100, ["08-hp-pad", "09-hp1", "10-hp10", "11-hp100"], "12-hp-count"),
            (Item::Mp, 500, ["16-mp-pad", "17-mp5", "18-mp50", "19-mp500"], "20-mp-count"),
        ] {
            let (_, prefixes) = item.input_plan(amount).unwrap();
            let other = if item == Item::Hp { Item::Mp } else { Item::Hp };
            let expected = std::iter::once(0).chain(prefixes.iter().copied());
            for (file, n) in keys.into_iter().zip(expected) {
                let f = read(file)?;
                assert!(digit_ready(&v, &f, item, n), "{file}");
                assert!(!digit_ready(&v, &f, other, n));
                assert!(!item.valid_quote_amount(&v, &f, amount));
            }
            let mut f = read(quote)?;
            assert!(item.valid_quote_amount(&v, &f, amount), "{quote}");
            assert!(!item.valid_quote(&v, &f));
            assert!(!other.valid_quote_amount(&v, &f, amount));
            for y in 790..879 {
                f.bgr[(y * 1920 + 850) * 3..(y * 1920 + 1063) * 3].fill(0);
            }
            assert!(item.valid_quote_amount(&v, &f, amount), "hidden price {quote}");
        }
        Ok(())
    }

    #[test]
    #[ignore = "read-only MuMu 0 HUD sample, no taps or purchases"]
    fn live_stock_device_zero() -> Result<()> {
        record_stock_device_zero(false)
    }

    #[test]
    #[ignore = "read-only MuMu 0 initial field checks with retries, no taps or purchases"]
    fn live_stock_retries_device_zero() -> Result<()> {
        record_stock_device_zero(true)
    }

    fn record_stock_device_zero(retry: bool) -> Result<()> {
        use std::io::Write;
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let runtime = crate::mumu::Runtime::discover()?;
        let (devices, _) = runtime.open_matching(None, Some("0"))?;
        let device = devices.iter().find(|d| d.info.index == 0).context("no MuMu 0")?;
        let mut v = Templates::load(&root.join("templates"))?;
        let size = device.connect()?;
        if size == crate::viewport::HALF {
            v.prepare_half_ui();
        }
        let s = Screen { device, runtime: &runtime, v: &v };
        let dir = root.join("target").join(format!("stock-live-0-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        println!("{size:?} {}", dir.display());
        let mut log = std::fs::File::create(dir.join("samples.csv"))?;
        writeln!(log, "frame,ms,auto,hp_num,mp_num,hp,mp,hp_low,mp_low,retries")?;
        let started = Instant::now();
        let mut burst = [[None; 3]; 2];
        let mut readable = [0; 2];
        let mut both = 0;
        for i in 0..100 {
            // Match the live pre-purchase confirmation interval.
            if i != 0 { wait(0.55); }
            let mut sample = Sample::capture(&s)?;
            let mut retries = 0;
            if retry {
                for index in 0..2 {
                    retries += sample.retry_unreadable(&s, None, index)?;
                }
                if retries > 0 {
                    burst = [[None; 3]; 2];
                }
            }
            let ms = started.elapsed().as_millis();
            for (index, n) in sample.counts.iter().enumerate() {
                readable[index] += usize::from(n.is_some());
                burst[index].rotate_left(1);
                burst[index][2] = n.filter(|_| sample.auto_on);
            }
            both += usize::from(sample.counts.iter().all(Option::is_some));
            let [hp_due,mp_due] = burst.map(|b| low(b).is_some());
            let value = |n: Option<u32>| n.map(|v| v.to_string()).unwrap_or_default();
            let [hp,mp] = sample.counts.map(value);
            let [a,b] = sample.numbers.map(value);
            writeln!(log, "{i},{ms},{},{a},{b},{hp},{mp},{hp_due},{mp_due},{retries}", sample.auto_on)?;
            // Save only the two potion slots, at device resolution.
            let region = if v.half_ui() { (482,539,294,386) } else { (964,1078,588,772) };
            crop(&sample.raw, region).save_png(&dir.join(format!("{i:03}.png")))?;
        }
        println!("100 samples, HP/MP readable {readable:?}, both {both}");
        Ok(())
    }

    #[test]
    fn field_potion_counts_540() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        for (key, hp, mp) in [
            ("hp_empty", 0, 1200), ("mp_empty", 7590, 0),
            ("thousands", 1200, 1200), ("paid", 1000, 1200),
            ("one", 101, 95), ("hundred", 104, 100), ("two", 104, 99),
            ("threshold", 199, 200), ("low", 199, 198), ("ninety", 199, 190),
            ("near_limit", 199, 202), ("shadow", 7495, 343), ("cooldown", 104, 103),
            ("pale", 962, 283), ("dim_nine", 962, 292), ("dim_eight", 962, 281),
            ("dim_stem", 956, 116),
            ("dim_thousands", 950, 9981), ("rim_seven", 950, 9971),
            ("dim_compact", 951, 10012),
        ] {
            let path = root.join(format!("tests/fixtures/stock_{key}_540.png"));
            let raw = v.decode_image(&path)?;
            assert_eq!((raw.width, raw.height), crate::viewport::HALF);
            let counts = Sample::read(&v, raw).counts;
            assert_eq!(counts, [Some(hp), Some(mp)], "{key}");
            if hp == 0 || mp == 0 {
                let due: Vec<_> = ITEMS.into_iter().zip(counts).filter_map(|(item, n)| {
                    low([n; 3]).map(|_| (item, item.amount()))
                }).collect();
                let empty = if hp == 0 { Item::Hp } else { Item::Mp };
                assert_eq!(due, vec![(empty, empty.amount())]);
            }
            for (item, count) in ITEMS.into_iter().zip(counts) {
                let before = low([count; 3]);
                assert_eq!(before.is_some(), count.is_some_and(|n| n < LIMIT));
                if count == Some(0) {
                    assert_eq!(before, Some(0));
                    assert!(credited(0, item.amount(), item.amount(), item.amount()));
                    assert!(!received(0, item.amount(), 0, 0));
                }
            }
        }
        let blank = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        assert_eq!(Sample::read(&v, blank).counts, [None, None]);
        let alt = v.decode_image(&root.join("tests/fixtures/stock_mp_empty_alt_540.png"))?;
        assert_eq!(Sample::read(&v, alt).counts, [None, Some(0)]);
        Ok(())
    }

    #[test]
    fn full_size_stock_and_wrong_item() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        let path = |key: &str| root.join(format!("tests/fixtures/stock_{key}_1080.png"));
        for (key, hp, mp) in [("small", 135, 961), ("compact", 2075, 29686), ("shaded", 5677, 6213)] {
            let sample = Sample::read(&v, v.decode_image(&path(key))?);
            assert_eq!(sample.counts, [Some(hp), Some(mp)], "{key}");
        }
        // These two HUD crops were saved after the old 2x expansion.
        v.prepare_half_ui();
        let large = Sample::read(&v, v.decode_image(&path("large"))?);
        assert_eq!(large.counts, [Some(21107), Some(21313)]);
        let other = Sample::read(&v, v.decode_image(&path("wrong_item"))?);
        assert_eq!(other.numbers, [Some(17314), Some(21473)]);
        assert_eq!(other.counts, [Some(17314), None]);
        Ok(())
    }

    #[test]
    fn missing_or_obscured_digits_are_not_zero_or_a_small_balance() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let load = |key: &str| v.decode_image(&root.join(format!("tests/fixtures/stock_{key}_540.png")));
        let mut missing = load("mp_empty")?;
        for y in 490..500 {
            missing.bgr[(y*960+341)*3..(y*960+385)*3].fill(0);
        }
        assert_eq!(Sample::read(&v, missing).counts[1], None);
        // Remove the comma and darken the thousands column. Do not read
        // the two remaining central digits in 1,200 as a standalone 20.
        let mut clipped = load("thousands")?;
        for y in 490..500 {
            clipped.bgr[(y*960+353)*3..(y*960+357)*3].fill(0);
            for p in &mut clipped.bgr[(y*960+341)*3..(y*960+353)*3] {
                *p /= 2;
            }
        }
        assert_eq!(Sample::read(&v, clipped).counts[1], None);
        // The middle digit of 200 is still a clear zero.
        let mut partial = load("threshold")?;
        for y in 490..500 {
            partial.bgr[(y*960+349)*3..(y*960+359)*3].fill(0);
        }
        assert_eq!(Sample::read(&v, partial).counts[1], None);
        Ok(())
    }

    #[test]
    fn recover_old_refills_independently() {
        for item in ITEMS {
            let record = format!("{} before=191 quantity={}", item.name(), item.amount());
            let first = order(&record, item).unwrap();
            assert!(!may_retry(first, SETTLE - Duration::from_secs(1), 0));
            assert!(!may_retry(first, SETTLE, LIMIT));
            for stock in [0, 1, 199] {
                assert!(may_retry(first, SETTLE, stock));
            }
            let retried = format!("{record}\nretry {} before=0 quantity={}\n", item.name(), item.amount());
            let latest = order(&retried, item).unwrap();
            assert_eq!(latest.before, 0);
            assert!(!may_retry(latest, SETTLE * 100, 0));
            assert!(credited(0, item.amount(), item.amount()-80, item.amount()-84));
            assert!(!credited(0, item.amount(), 0, 0));
            assert!(!credited(0, item.amount(), item.amount(), 0));
            assert!(order(&format!("{record}\nretry "), item).is_none());
            assert!(order(&format!("{retried}extra"), item).is_none());
        }
    }

    #[test]
    fn reservation_survives_restart_and_cannot_be_replayed() -> Result<()> {
        use std::fs::{read_to_string, FileTimes};
        let path = std::env::temp_dir().join(format!("quest-refill-{}-{}.pending",
            std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
        reserve(&path, Item::Mp, 190, None)?;
        let old = read_to_string(&path)?;
        assert!(reserve(&path, Item::Mp, 0, None).is_err());
        assert!(reserve(&path, Item::Mp, 0, Some(&old)).is_err());
        let backdate = || -> Result<()> {
            std::fs::OpenOptions::new().write(true).open(&path)?.set_times(
                FileTimes::new().set_modified(std::time::SystemTime::now() - SETTLE * 2))?;
            Ok(())
        };
        backdate()?;
        assert!(reserve(&path, Item::Hp, 0, Some(&old)).is_err());
        assert!(reserve(&path, Item::Mp, 0, Some(old.trim())).is_err());
        reserve(&path, Item::Mp, 0, Some(&old))?;
        let retried = read_to_string(&path)?;
        assert!(order(&retried, Item::Mp).unwrap().retried);
        backdate()?;
        assert!(reserve(&path, Item::Mp, 0, Some(&retried)).is_err());
        assert_eq!(read_to_string(&path)?, retried);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn pending_requires_matching_item_and_two_consistent_increases() {
        assert_eq!(pending_before("MP before=178 quantity=10000", Item::Mp), Some(178));
        for text in ["HP before=178 quantity=10000", "MP before=200 quantity=10000",
                     "MP before=12 quantity=1000", "MP before=8", ""] {
            assert_eq!(pending_before(text, Item::Mp), None);
        }
        assert!(received(178, 10000, 10178, 10175));
        assert!(!received(178, 10000, 0, 0));
        assert!(!received(178, 10000, 10178, 10165));
        assert!(!received(178, 10000, 178, 178));
    }

    #[test]
    fn require_three_consistent_low_readings() {
        for n in [0, 1, 99, 100, 199] {
            assert_eq!(low([Some(n); 3]), Some(n));
        }
        for n in [200, 201, 999, 1000, 10000, 19152] {
            assert_eq!(low([Some(n); 3]), None);
        }
        for (samples, expected) in [
            ([198, 197, 196], Some(196)),
            ([199, 199, 198], Some(198)),
            ([2, 1, 0], Some(0)),
            ([201, 199, 198], None),
            ([190, 180, 180], None),
            ([190, 0, 0], None),
            ([0, 0, 10000], None),
        ] {
            assert_eq!(low(samples.map(Some)), expected);
        }
        assert_eq!(low([Some(199), None, Some(199)]), None);
        assert_eq!(low([Some(199), Some(198), Some(199)]), None);
        assert_eq!(low([Some(199), Some(200), Some(199)]), None);
        assert_eq!(Item::Hp.amount(), 1000);
        assert_eq!(Item::Mp.amount(), 10000);
    }
    #[test]
    fn combat_toast_blocks_even_a_readable_count() {
        let mut frame = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![218; 1920 * 1080 * 3],
        };
        assert!(quantity_clear(&frame));
        for y in 697..755 {
            frame.bgr[(y * 1920 + 566) * 3..(y * 1920 + 1330) * 3].fill(112);
        }
        assert!(!quantity_clear(&frame));
        for y in 697..755 {
            frame.bgr[(y * 1920 + 566) * 3..(y * 1920 + 1330) * 3].fill(218);
        }
        assert!(quantity_clear(&frame));
    }

    #[test]
    fn announcement_over_shop_tabs_requires_one_selected_underline() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        let tabs = v.decode_image(&root.join("tests/fixtures/shop_mp_announcement.png"))?;
        assert_eq!((tabs.width, tabs.height), (434, 99));
        let mut frame = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        };
        for (y, row) in tabs.bgr.chunks_exact(434 * 3).enumerate() {
            let i = ((120 + y) * 1920 + 258) * 3;
            frame.bgr[i..i + row.len()].copy_from_slice(row);
        }
        for half in [false, true] {
            if half {
                v.prepare_half_ui();
            }
            assert!(!v.contains(&frame, "supply/mp_tab", (120, 217, 258, 692), 0.93));
            assert!(selected_tab(&v, &frame, Item::Mp));
            assert!(!selected_tab(&v, &frame, Item::Hp));
        }
        for (hp, mp, expected) in [
            (false, false, [false, false]),
            (true, true, [false, false]),
            (true, false, [true, false]),
        ] {
            for (cx, active) in [(360, hp), (585, mp)] {
                for y in 216..219 {
                    let start = (y * 1920 + cx - 90) * 3;
                    for p in frame.bgr[start..start + 180 * 3].chunks_exact_mut(3) {
                        p.copy_from_slice(if active { &[99, 99, 235] } else { &[254; 3] });
                    }
                }
            }
            assert_eq!(ITEMS.map(|item| selected_tab(&v, &frame, item)), expected);
        }
        Ok(())
    }
}
