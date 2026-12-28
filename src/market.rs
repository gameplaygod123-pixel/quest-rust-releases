use crate::{frame::Frame, game::*, vision::*};
use anyhow::{ensure, Result};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};
const SEALS: &str = "ผนึกวิณญาณเต็ม/";
#[derive(Deserialize)]
pub struct Item {
    pub template: String,
    pub name: String,
    #[serde(deserialize_with = "price_number")]
    pub price: u64,
    #[serde(default = "enabled")]
    pub enabled: bool,
}
fn enabled() -> bool {
    true
}
fn price_number<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<u64, D::Error> {
    let number = f64::deserialize(d)?;
    if !number.is_finite() || number < 0. || number >= u64::MAX as f64 {
        return Err(serde::de::Error::custom("price ต้องเป็นตัวเลข >= 0"));
    }
    Ok(number as u64)
}
#[derive(Deserialize)]
#[serde(default)]
pub struct Detect {
    pub match_threshold: f32,
    pub full_purple_ratio: f64,
    pub scale: f64,
}
impl Default for Detect {
    fn default() -> Self {
        Self {
            match_threshold: 0.78,
            full_purple_ratio: 0.12,
            scale: 1.0,
        }
    }
}
#[derive(Deserialize)]
#[serde(default)]
pub struct Sell {
    pub currency: String,
    pub min_price: u64,
    pub fee_percent: f64,
    pub confirm_sell: bool,
    pub delay_between_actions_sec: f64,
    pub max_per_run: u64,
}
impl Default for Sell {
    fn default() -> Self {
        Self {
            currency: "ทอง".into(),
            min_price: 1000,
            fee_percent: 5.,
            confirm_sell: true,
            delay_between_actions_sec: 0.8,
            max_per_run: 20,
        }
    }
}
#[derive(Deserialize)]
pub struct Config {
    pub items: Vec<Item>,
    #[serde(default)]
    pub detect: Detect,
    #[serde(default)]
    pub sell: Sell,
}
impl Config {
    pub fn load(root: &Path, v: &Templates) -> Result<Self> {
        let c: Self = serde_json::from_slice(&std::fs::read(root.join("config.json"))?)?;
        ensure!(!c.items.is_empty(), "config.json: ต้องมี items อย่างน้อย 1 ชิ้น");
        let mut seen = std::collections::HashSet::new();
        for item in &c.items {
            ensure!(
                seen.insert(item.template.as_str()),
                "template ซ้ำ {}",
                item.template
            );
            ensure!(
                v.get(&format!("{SEALS}{}", item.template)).is_some(),
                "ไม่พบภาพ template {}",
                item.template
            );
        }
        ensure!(
            c.detect.scale.is_finite() && (0.05..=5.).contains(&c.detect.scale),
            "scale ไม่ถูกต้อง"
        );
        ensure!(
            (0.0..=1.).contains(&c.detect.match_threshold)
                && (0.0..=1.).contains(&c.detect.full_purple_ratio),
            "threshold ไม่ถูกต้อง"
        );
        ensure!(
            c.sell.delay_between_actions_sec.is_finite() && c.sell.delay_between_actions_sec >= 0.,
            "delay ไม่ถูกต้อง"
        );
        Ok(c)
    }
    pub fn prices(&self, v: &Templates) -> BTreeMap<&str, u64> {
        self.items
            .iter()
            .filter(|i| {
                i.enabled
                    && i.price >= self.sell.min_price
                    && v.get(&format!("{SEALS}{}", i.template)).is_some()
            })
            .map(|i| (i.template.as_str(), i.price))
            .collect()
    }
    pub fn show(&self) {
        println!("====================================================");
        println!(" config บอทขายผนึกวิญญาณ — ตรวจแล้ว");
        println!(
            " ราคาต่ำสุด {} {} | ค่าธรรมเนียม {}% | กดยืนยันขายจริง: {}",
            self.sell.min_price, self.sell.currency, self.sell.fee_percent, self.sell.confirm_sell
        );
        println!("----------------------------------------------------");
        let mut ready = 0;
        for i in &self.items {
            let active = i.enabled && i.price >= self.sell.min_price;
            if active {
                ready += 1
            }
            println!(
                "  {} : {}  {} (สุทธิ {})",
                i.name,
                fmt(i.price),
                if active {
                    "✅ พร้อมขาย"
                } else {
                    "ปิด/ต่ำกว่าขั้นต่ำ"
                },
                fmt((i.price as f64 * (1. - self.sell.fee_percent / 100.)) as u64)
            )
        }
        println!(
            "----------------------------------------------------\n พร้อมขาย {ready}/{} แบบ",
            self.items.len()
        );
    }
}
#[derive(Debug, Clone)]
pub struct Hit {
    pub name: String,
    pub point: Point,
    pub w: i32,
    pub h: i32,
    pub score: f32,
    pub purple: f64,
    pub full: bool,
}
fn resize_frame(v: &Templates, f: &Frame, scale: f64) -> Frame {
    if scale == 1. {
        return f.clone();
    }
    let w = (f.width as f64 * scale).max(4.) as i32;
    let h = (f.height as f64 * scale).max(4.) as i32;
    Frame {
        width: w as u32,
        height: h as u32,
        bgr: v.resize(&f.bgr, f.width as i32, f.height as i32, 3, w, h, false),
    }
}
fn core(f: &Frame) -> Frame {
    let (w, h) = (f.width as i32, f.height as i32);
    let (cw, ch) = ((w as f64 * 0.55) as i32, (h as f64 * 0.55) as i32);
    let (x, y) = ((w - cw) / 2, (h - ch) / 2);
    crop(f, (y, y + ch, x, x + cw))
}
pub fn scale(v: &Templates, f: &Frame) -> f64 {
    (0..17)
        .map(|i| {
            let scale = (35 + i * 5) as f64 / 100.;
            let score: f32 = v
                .names(SEALS)
                .iter()
                .filter_map(|name| {
                    v.best(
                        f,
                        &resize_frame(v, &core(v.get(name)?), scale),
                        WHOLE,
                        false,
                    )
                    .map(|r| r.0)
                })
                .sum();
            (score, scale)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| x.1)
        .unwrap_or(1.)
}
pub fn detect(v: &Templates, f: &Frame, c: &Config, scale: f64, full_only: bool) -> Vec<Hit> {
    if !landscape(f) {
        return vec![];
    }
    let mut out = vec![];
    for name in v.names(SEALS) {
        let template = v.get(name).unwrap();
        let w = (template.width as f64 * scale) as i32;
        let h = (template.height as f64 * scale) as i32;
        let p = resize_frame(v, &core(template), scale);
        let mut taken: Vec<Point> = vec![];
        for (score, (x, y)) in v.hits(f, &p, WHOLE, c.detect.match_threshold) {
            if taken.iter().any(|(tx, ty)| {
                ((x - tx).abs() as f64) < w as f64 * 0.6 && ((y - ty).abs() as f64) < h as f64 * 0.6
            }) {
                continue;
            }
            taken.push((x, y));
            let (x0, y0) = ((x - w / 2).max(0), (y - h / 2).max(0));
            let purple = color_ratio(v, f, (y0, y0 + h, x0, x0 + w), |p| {
                in_range(p, [125, 60, 60], [168, 255, 255])
            });
            let full = purple >= c.detect.full_purple_ratio;
            if !full_only || full {
                out.push(Hit {
                    name: name.strip_prefix(SEALS).unwrap().to_string(),
                    point: (x, y),
                    w,
                    h,
                    score,
                    purple,
                    full,
                })
            }
        }
    }
    out.sort_by_key(|x| (x.point.1, x.point.0));
    out
}
fn corr(v: &Templates, source: &[u8], w: i32, h: i32, pattern: &Frame) -> f32 {
    let f = gray_frame(source.to_vec(), w, h);
    v.best(&f, pattern, WHOLE, true).map(|x| x.0).unwrap_or(-1.)
}
fn classify(v: &Templates, prefix: &str, source: &[u8], w: i32, h: i32) -> Option<char> {
    let mut seven = -1.0_f32;
    let (score, digit) = v.names(prefix)
        .into_iter()
        .filter_map(|name| {
            let digit = name.strip_prefix(prefix)?.chars().next()?;
            if !digit.is_ascii_digit() {
                return None;
            }
            let t = v.get(name)?;
            let score = corr(v, source, w, h, t);
            if digit == '7' {
                seven = seven.max(score);
            }
            Some((score, digit))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    if prefix == "money_digits/" {
        // Bright scenery in the balance region can form digit-sized blobs.
        if score < 0.50 {
            return None;
        }
        // A blurred 7 can match 1. Check the top bar and the lack of a wide base.
        if digit == '1' && score - seven < 0.05 && (w, h) == (24, 28) {
            let width = |row: &[u8]| row.iter().filter(|&&p| p >= 150).count();
            let top = source.chunks_exact(24).take(7).map(width).max()?;
            let base = source.chunks_exact(24).rev().take(6).map(width).max()?;
            if top >= 13 && base <= 9 {
                return Some('7');
            }
        }
    }
    Some(digit)
}
pub fn read_gold(v: &Templates, f: &Frame) -> Option<u64> {
    if !landscape(f) {
        return None;
    }
    let reg = crop(f, (38, 90, 1545, 1712));
    let w = reg.width as i32;
    let h = reg.height as i32;
    let gray = v.gray(&reg);
    let m = mask(&v.hsv(&reg), |p| p[1] <= 45 && p[2] >= 190);
    let mut raw = v.blobs(&m, w, h, 0, false);
    raw.retain(|b| b.h >= 15 && b.w >= 8);
    raw.sort_by_key(|b| b.x);
    let mut digits = String::new();
    for b in raw {
        let n = (b.w as f64 / 16.).round_ties_even().max(1.) as i32;
        let sw = b.w / n;
        for k in 0..n {
            let glyph = gray_crop(
                &gray,
                w,
                Blob {
                    x: b.x + k * sw,
                    w: sw,
                    ..b
                },
            );
            let nw = (sw as f64 * 28. / b.h as f64).round_ties_even().max(1.) as i32;
            let resized = v.resize(&glyph, sw, b.h, 1, nw, 28, false);
            let copy_w = nw.min(24);
            let mut canvas = vec![0; 28 * 24];
            let offset = (24 - copy_w) / 2;
            for y in 0..28 {
                let d = (y * 24 + offset) as usize;
                let a = (y * nw) as usize;
                canvas[d..d + copy_w as usize].copy_from_slice(&resized[a..a + copy_w as usize])
            }
            digits.push(classify(v, "money_digits/", &canvas, 24, 28)?);
        }
    }
    if digits.len() <= 12 {
        digits.parse().ok()
    } else {
        None
    }
}
pub fn money(s: &Screen, fast: bool) -> Result<u64> {
    let mut votes = HashMap::<u64, (usize, usize)>::new();
    for i in 0..if fast { 1 } else { 5 } {
        if let Ok(f) = s.shot() {
            if let Some(g) = read_gold(s.v, &f) {
                votes.entry(g).or_insert((0, i)).0 += 1;
            }
        }
    }
    if let Some((g, _)) = votes
        .into_iter()
        .max_by_key(|(_, (n, i))| (*n, std::cmp::Reverse(*i)))
    {
        s.say(format!("{} ทอง", fmt(g)));
        Ok(g)
    } else {
        anyhow::bail!("อ่านไม่ได้ (ไม่อยู่หน้าตลาด?)")
    }
}
pub fn read_price(v: &Templates, f: &Frame) -> Option<u64> {
    if !landscape(f) {
        return None;
    }
    let region = crop(f, (335, 400, 1330, 1720));
    let (w, h) = (region.width as i32, region.height as i32);
    let g = v.gray(&region);
    let native = v.get("price_digits/0").is_some();
    let threshold = if native { 181 } else { 170 };
    let m: Vec<u8> = g.iter().map(|&x| if x < threshold { 255 } else { 0 }).collect();
    let mut boxes = v.blobs(&m, w, h, 0, false);
    boxes.retain(|b| (15..=30).contains(&b.h) && (6..=20).contains(&b.w));
    boxes.sort_by_key(|b| b.x);
    if native {
        // The price is right-aligned and grouped by thousands. Reject missing digits.
        let mut right = 364;
        for (i, b) in boxes.iter().rev().enumerate() {
            let gap = right - b.x - b.w;
            if !(0..=6).contains(&gap) {
                return None;
            }
            right -= if i % 3 == 2 { 24 } else { 15 };
        }
    }
    let mut out = String::new();
    for b in boxes {
        let glyph = v.resize(&gray_crop(&g, w, b), b.w, b.h, 1, 20, 28, false);
        if native {
            let mut scores = Vec::new();
            for digit in 0..=9 {
                let t = v.get(&format!("price_digits/{digit}"))?;
                scores.push((corr(v, &glyph, 20, 28, t), digit));
            }
            scores.sort_by(|a, b| b.0.total_cmp(&a.0));
            if scores[0].0 < 0.70 || scores[0].0 - scores[1].0 < 0.07 {
                return None;
            }
            out.push(char::from_digit(scores[0].1, 10)?);
        } else {
            out.push(classify(v, "digits/", &glyph, 20, 28)?);
        }
    }
    out.parse().ok()
}
fn slots_full(v: &Templates, f: &Frame) -> bool {
    let region = crop(f, (995, 1055, 248, 490));
    let (w, h) = (region.width as i32, region.height as i32);
    let m: Vec<_> = v
        .gray(&region)
        .into_iter()
        .map(|p| if p > 150 { 255 } else { 0 })
        .collect();
    let mut b = v.blobs(&m, w, h, 0, false);
    b.sort_by_key(|x| x.x);
    let digs: Vec<_> = b
        .iter()
        .filter(|b| (20..=29).contains(&b.h))
        .copied()
        .collect();
    if digs.len() < 2 {
        return false;
    }
    let Some(sep) = b
        .iter()
        .find(|b| b.h >= 30 && b.x > digs[0].x && b.x < digs.last().unwrap().x)
    else {
        return false;
    };
    let left: Vec<_> = digs.iter().filter(|b| b.x < sep.x).collect();
    let right: Vec<_> = digs.iter().filter(|b| b.x > sep.x).collect();
    !left.is_empty()
        && left.len() == right.len()
        && left.iter().zip(right).all(|(l, r)| {
            let li = v.resize(&gray_crop(&m, w, **l), l.w, l.h, 1, 20, 28, false);
            let ri = gray_frame(
                v.resize(&gray_crop(&m, w, *r), r.w, r.h, 1, 20, 28, false),
                20,
                28,
            );
            corr(v, &li, 20, 28, &ri) >= 0.6
        })
}
#[derive(Debug)]
pub struct Pad {
    pub digits: [Point; 10],
    pub reset: Point,
    pub confirm: Point,
}
pub fn pad(v: &Templates, f: &Frame) -> Option<Pad> {
    if !landscape(f) {
        return None;
    }
    let hsv = v.hsv(f);
    let blobs = |m: Vec<u8>| v.blobs(&m, f.width as i32, f.height as i32, -5, false);
    let mut yell = blobs(mask(&hsv, |p| in_range(p, [18, 90, 150], [35, 255, 255])));
    yell.retain(|b| {
        (3000.0..=30000.0).contains(&b.area) && (0.6..2.2).contains(&(b.w as f64 / b.h as f64))
    });
    if yell.len() < 12 {
        return None;
    }
    yell.sort_by_key(|b| b.center().1);
    let mut row1 = yell[0..6].to_vec();
    let mut row2 = yell[6..12].to_vec();
    row1.sort_by_key(|b| b.x);
    row2.sort_by_key(|b| b.x);
    let mut digits = [(0, 0); 10];
    for i in 0..5 {
        digits[i + 1] = row1[i].center();
        digits[(i + 6) % 10] = row2[i].center()
    }
    let near = |bs: Vec<Blob>, r: Point| {
        bs.into_iter()
            .filter(|b| (4000.0..=60000.0).contains(&b.area) && b.center().0 > r.0 - 40)
            .min_by_key(|b| (b.center().1 - r.1).abs())
            .map(Blob::center)
    };
    let reset = near(blobs(mask(&hsv, |p| red(p, 120, 120))), row1[5].center())?;
    let confirm = near(
        blobs(mask(&hsv, |p| in_range(p, [40, 80, 120], [85, 255, 255]))),
        row2[5].center(),
    )?;
    Some(Pad {
        digits,
        reset,
        confirm,
    })
}
pub fn popup(v: &Templates, f: &Frame) -> Option<Point> {
    if !landscape(f) {
        return None;
    }
    color_blobs(v, f, WHOLE, -5, false, |p| {
        in_range(p, [40, 80, 120], [85, 255, 255])
    })
    .into_iter()
    .find(|b| b.area >= 8000. && b.w > b.h && (850..=1300).contains(&b.center().0))
    .map(Blob::center)
}
fn sell_screen(s: &Screen, f: &Frame) -> bool {
    landscape(f)
        && s.seen(f, "ui/ตลาดซื้อขาย", WHOLE, 0.90)
        && s.seen(f, "ui/แท็บขาย", WHOLE, 0.90)
        && color_ratio(s.v, f, (118, 180, 1250, 1345), |p| {
            in_range(p, [80, 80, 80], [105, 255, 255])
        }) >= 0.4
}
fn ensure_sell_screen(s: &Screen) -> Result<bool> {
    let mut f = s.ensure_landscape()?;
    if sell_screen(s, &f) {
        return Ok(true);
    }
    if popup(s.v, &f).is_some() {
        s.tap((821, 896))?;
        wait(0.7);
        f = s.shot()?
    }
    if pad(s.v, &f).is_some() {
        s.tap((1734, 84))?;
        wait(0.7);
        f = s.shot()?
    }
    if sell_screen(s, &f) {
        return Ok(true);
    }
    for _ in 0..3 {
        if !s.seen(&f, "ui/ตลาดซื้อขาย", WHOLE, 0.90) {
            return Ok(false);
        }
        s.tap((542, 151))?;
        wait(0.7);
        s.tap((1294, 149))?;
        wait(0.7);
        f = s.shot()?;
        if sell_screen(s, &f) {
            return Ok(true);
        }
    }
    Ok(false)
}
fn sell_one(s: &Screen, hit: &Hit, price: u64, c: &Config, dry: bool) -> Result<(bool, String)> {
    let delay = c.sell.delay_between_actions_sec;
    s.tap(hit.point)?;
    wait(delay * 0.5);
    let Some(p) = s.poll(delay * 3., delay * 0.5, |f| pad(s.v, f))? else {
        return Ok((false, "ไม่พบแป้นเลข".into()));
    };
    s.tap(p.reset)?;
    wait(delay);
    for d in price.to_string().bytes() {
        s.tap(p.digits[(d - b'0') as usize])?;
        wait(delay * 0.6)
    }
    wait(delay);
    let got = read_price(s.v, &s.shot()?);
    if got != Some(price) {
        s.tap(p.reset)?;
        wait(delay);
        return Ok((
            false,
            format!("ราคาไม่ตรง: ต้องการ {price} อ่านได้ {got:?} — รีเซ็ตแล้วข้าม"),
        ));
    }
    if dry || !c.sell.confirm_sell {
        s.tap(p.reset)?;
        wait(delay * 0.5);
        s.tap((1734, 84))?;
        wait(delay);
        return Ok((true, "dry".into()));
    }
    s.tap(p.confirm)?;
    wait(delay * 0.5);
    let Some(p) = s.poll(delay * 3., delay * 0.5, |f| popup(s.v, f))? else {
        return Ok((false, "ไม่พบป๊อปยืนยันชั้นสอง".into()));
    };
    s.tap(p)?;
    wait(delay + 0.6);
    let f = s.shot()?;
    if pad(s.v, &f).is_some() || popup(s.v, &f).is_some() {
        return Ok((false, "ขายอาจไม่สำเร็จ (ยังมีหน้าต่างค้าง)".into()));
    }
    Ok((true, "sold".into()))
}
pub fn sell(s: &Screen, c: &Config, once: bool, dry: bool) -> Result<u64> {
    let prices = c.prices(s.v);
    ensure!(!prices.is_empty(), "ยังไม่มีของที่ตั้งราคาพร้อมขาย");
    let max = if once { 1 } else { c.sell.max_per_run };
    let mut sold = 0;
    let mut fail = 0;
    let mut empty = 0;
    s.say(format!(
        "เริ่ม | ขายสูงสุด {max} ชิ้น | {}",
        if dry || !c.sell.confirm_sell {
            "ซ้อม"
        } else {
            "ขายจริง"
        }
    ));
    if !ensure_sell_screen(s)? {
        s.say("ข้าม: ไม่อยู่หน้า ตลาด → ขาย → หมวดผนึก");
        return Ok(0);
    }
    while sold < max {
        let mut f = s.ensure_landscape()?;
        if !sell_screen(s, &f) {
            if !ensure_sell_screen(s)? {
                break;
            }
            f = s.ensure_landscape()?;
            if !sell_screen(s, &f) {
                break;
            }
        }
        if slots_full(s.v, &f) {
            s.say("ช่องขายเต็มแล้ว [20/20] — หยุด");
            break;
        }
        let h = detect(s.v, &f, c, c.detect.scale, true)
            .into_iter()
            .find(|h| prices.contains_key(h.name.as_str()));
        let Some(h) = h else {
            empty += 1;
            if empty >= 3 {
                s.say("ไม่พบของเต็มที่ตั้งราคาไว้แล้ว — จบ");
                break;
            }
            wait(c.sell.delay_between_actions_sec);
            continue;
        };
        empty = 0;
        let price = prices[h.name.as_str()];
        let (ok, msg) = sell_one(s, &h, price, c, dry)?;
        s.say(format!(
            "[{}] {} @{:?} {} -> {}",
            sold + 1,
            h.name,
            h.point,
            fmt(price),
            msg
        ));
        if ok {
            sold += 1;
            fail = 0
        } else {
            fail += 1;
            if !ensure_sell_screen(s)? || fail >= 4 {
                s.say("ข้าม/ล้มติดกัน — หยุดเครื่องนี้");
                break;
            }
        }
        wait(c.sell.delay_between_actions_sec);
    }
    s.say(format!("เสร็จ: ดำเนินการ {sold} ชิ้น"));
    Ok(sold)
}
pub fn print_hits(hits: &[Hit]) {
    for hit in hits {
        println!(
            "{} @{:?} {}x{} score {:.3} | ม่วง {:.1}% {}",
            hit.name,
            hit.point,
            hit.w,
            hit.h,
            hit.score,
            hit.purple * 100.,
            if hit.full {
                "เต็ม"
            } else {
                "ไม่เต็ม"
            }
        )
    }
}
pub fn draw_hits(mut f: Frame, hits: &[Hit], path: &Path) -> Result<()> {
    for h in hits {
        let (x0, y0) = (h.point.0 - h.w / 2, h.point.1 - h.h / 2);
        let color = if h.full { [0, 220, 0] } else { [110, 110, 110] };
        for y in y0.max(0)..(y0 + h.h).min(f.height as i32) {
            for x in x0.max(0)..(x0 + h.w).min(f.width as i32) {
                if x - x0 < 3 || x0 + h.w - x <= 3 || y - y0 < 3 || y0 + h.h - y <= 3 {
                    let i = ((y as u32 * f.width + x as u32) * 3) as usize;
                    f.bgr[i..i + 3].copy_from_slice(&color)
                }
            }
        }
    }
    f.save_png(path)
}

#[test]
#[ignore = "local price reference frames"]
fn actual_price_samples() -> Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut v = Templates::load(&dir.join("templates"))?;
    v.prepare_half_ui();
    for value in [83000, 123456, 7890] {
        let f = v.decode_image(&dir.join(format!("target/live-pr{value}-052.png")))?;
        assert_eq!(read_price(&v, &f), Some(value));
    }
    Ok(())
}