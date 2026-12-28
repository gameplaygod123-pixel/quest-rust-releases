use crate::{frame::Frame, game::*, vision::*};
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use std::time::{Duration, Instant};
const CHEST_TAB: Region = (70, 130, 1295, 1450);

fn chest_active(v: &Templates, f: &Frame) -> bool {
    v.find(f, "bag_junk/ui/chest_active", CHEST_TAB, 0.88, false)
        .is_some()
}

fn open_chests(s: &Screen, mut f: Frame) -> Result<Frame> {
    // The game restores the last category even after reopening the bag.
    for _ in 0..2 {
        if chest_active(s.v, &f) {
            return Ok(f);
        }
        let icon =
            s.v.find(&f, "bag_junk/ui/chest_inactive", CHEST_TAB, 0.88, false)
                .context("ขายขยะ -> ไม่พบแท็บรูปกล่อง")?;
        s.say("ขายขยะ -> กดแท็บรูปกล่อง");
        s.tap(icon)?;
        if s.poll(2.5, 0.15, |cur| chest_active(s.v, cur).then_some(()))?
            .is_some()
        {
            wait(0.35);
        }
        f = s.ensure_landscape()?;
        ensure!(expanded(s, &f), "ขายขยะ -> กระเป๋าปิดระหว่างเลือกแท็บ");
    }
    ensure!(chest_active(s.v, &f), "ขายขยะ -> ยืนยันแท็บรูปกล่องไม่ได้");
    Ok(f)
}
#[test]
fn reject_high_level_and_unlabeled_chests() -> Result<()> {
    let v = Templates::load(&std::env::current_dir()?.join("templates"))?;
    for key in ["lv10", "lv30", "lv50", "lv70"] {
        let digit = v.get(&format!("bag_junk/levels/{key}")).unwrap();
        let mut f = Frame {
            width: 100,
            height: 100,
            bgr: vec![0; 30000],
        };
        assert!(chest_level(&v, &f, (50, 50)).is_none());
        for (row, pixels) in digit.bgr.chunks_exact(digit.width as usize * 3).enumerate() {
            let offset = ((row + 7) * 100 + 25) * 3;
            f.bgr[offset..offset + pixels.len()].copy_from_slice(pixels);
        }
        assert_eq!(
            chest_level(&v, &f, (50, 50)),
            (key != "lv70").then_some(key)
        );
    }
    Ok(())
}
const MARKS: [&str; 3] = ["selected", "selected_crystal", "selected_sword"];

fn marked(v: &Templates, f: &Frame, (x, y): Point) -> bool {
    let cell = (y - 40, y + 41, x - 46, x + 47);
    MARKS.iter().any(|key| v.find(f, &format!("{UI}{key}"), cell, 0.83, false)
        .is_some_and(|(u, w)| (u - x).abs() < 12 && (w - y).abs() < 12))
}

fn selection_matches(v: &Templates, f: &Frame, items: &[Hit]) -> bool {
    let mut marks: Vec<Point> = Vec::new();
    for key in MARKS {
        let Some(t) = v.get(&format!("{UI}{key}")) else {
            return false;
        };
        for (_, p) in v.hits(f, t, INVENTORY, 0.83) {
            if marks
                .iter()
                .all(|m| (m.0 - p.0).abs() > 30 || (m.1 - p.1).abs() > 30)
            {
                marks.push(p);
            }
        }
    }
    marks.len() == items.len()
        && items.iter().all(|h| {
            marks
                .iter()
                .any(|p| (p.0 - h.point.0).abs() < 12 && (p.1 - h.point.1).abs() < 12)
        })
}
const UI: &str = "bag_junk/ui/";
const ITEMS: &str = "bag_junk/items/";
const BAG: Region = (0, 100, 950, 1300);
const MODE: Region = (130, 230, 400, 700);
const CONFIRM: Region = (360, 500, 500, 900);
const RARE: Region = (250, 420, 500, 1400);
const INVENTORY: Region = (130, 925, 990, 1910);
const CLEAR: Point = (545, 875);
fn seen(s: &Screen, f: &Frame, n: &str, r: Region) -> bool {
    s.seen(f, &format!("{UI}{n}"), r, 0.88)
}
fn bag(s: &Screen, f: &Frame) -> bool {
    landscape(f) && seen(s, f, "bag_title", BAG)
}
fn mode(s: &Screen, f: &Frame) -> bool {
    // World announcements can cover the title while the sale panel is still open.
    seen(s, f, "sell_mode_title", MODE) || seen(s, f, "clear_items", (830, 915, 410, 660))
}
fn confirm(s: &Screen, f: &Frame) -> bool {
    seen(s, f, "confirm_title", CONFIRM)
}
fn rare(s: &Screen, f: &Frame) -> bool {
    seen(s, f, "rare_warning_title", RARE)
}
#[derive(Clone, Debug)]
pub struct Hit {
    pub name: String,
    pub point: Point,
    pub score: f32,
}
fn chest_level(v: &Templates, f: &Frame, (x, y): Point) -> Option<&'static str> {
    let area = (y - 49, y - 18, x - 31, x + 5);
    let mut levels = Vec::new();
    for key in ["lv10", "lv30", "lv50", "lv70"] {
        let t = v.get(&format!("bag_junk/levels/{key}"))?;
        let (score, _) = v.best(f, t, area, true)?;
        // Compare one score per level, even when several backgrounds match.
        let mut best = score;
        if key == "lv50" {
            for tint in ["green", "orange", "field"] {
                if let Some(label) = v.get(&format!("bag_junk/levels/lv50_{tint}")) {
                    if let Some((value, _)) = v.best(f, label, area, true) {
                        best = best.max(value);
                    }
                }
            }
        }
        levels.push((best, key));
    }
    levels.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (best, level) = levels[0];
    (level != "lv70" && best >= 0.87 && best - levels[1].0 > 0.025).then_some(level)
}

fn chest_icons<'a>(v: &'a Templates, family: &'a str) -> impl Iterator<Item = (Frame, f32)> + 'a {
    [
        "lv30_green", "lv30_gray", "lv10_orange", "lv30_orange",
        "lv50_orange", "lv50_gray", "lv50_green", "native",
    ].into_iter().filter_map(move |sample| {
        if sample == "native" {
            // Native samples exclude the level and stack count already.
            let t = v.get(&format!("bag_junk/native/{family}"))?;
            return Some((t.clone(), 0.92));
        }
        if matches!(sample, "lv50_green" | "lv50_gray") && v.get("bag_junk/levels/lv50_green").is_none() {
            return None;
        }
        let t = v.get(&format!("{ITEMS}{family}_{sample}"))?;
        Some((crop(t, (24, 65, 19, 77)), 0.74))
    })
}

pub fn hits(v: &Templates, f: &Frame) -> Vec<Hit> {
    if !landscape(f) {
        return vec![];
    }
    let mut selected: Vec<Hit> = vec![];
    for family in ["emblem", "crystal", "sword"] {
        for (icon, threshold) in chest_icons(v, family) {
            for (score, p) in v.hits(f, &icon, INVENTORY, threshold) {
                if selected
                    .iter()
                    .any(|h| (h.point.0 - p.0).abs() < 60 && (h.point.1 - p.1).abs() < 60)
                {
                    continue;
                }
                if let Some(level) = chest_level(v, f, p) {
                    selected.push(Hit {
                        name: format!("{family}_{level}"),
                        point: p,
                        score,
                    });
                }
            }
        }
    }
    selected.sort_by_key(|h| (h.point.1, h.point.0));
    selected
}
fn same_chest(v: &Templates, f: &Frame, hit: &Hit) -> bool {
    let Some((family, level)) = hit.name.rsplit_once('_') else { return false };
    let (x, y) = hit.point;
    if chest_level(v, f, hit.point) != Some(level) {
        return false;
    }
    chest_icons(v, family).any(|(icon, threshold)| {
        v.best(f, &icon, (y - 27, y + 28, x - 36, x + 37), false)
            .is_some_and(|(score, _)| score >= threshold)
    })
}

fn cancel(s: &Screen, mut f: Frame) -> Result<Frame> {
    if rare(s, &f) && ancient(s.v, &f) {
        s.tap((787, 712))?;
        wait(0.35);
        f = s.shot()?
    }
    if confirm(s, &f) {
        s.tap((585, 618))?;
        wait(0.35);
        f = s.shot()?
    }
    Ok(f)
}
fn close(s: &Screen) -> Result<()> {
    let f = cancel(s, s.shot()?)?;
    if mode(s, &f)
        || s.poll(1.2, 0.1, |cur| mode(s, cur).then_some(()))?
            .is_some()
    {
        s.tap((940, 177))?
    }
    Ok(())
}
fn ready(s: &Screen, f: &Frame) -> bool {
    landscape(f) && mode(s, f) && chest_active(s.v, f) && !rare(s, f) && !confirm(s, f)
}

fn ancient(v: &Templates, f: &Frame) -> bool {
    // The generic title is shared by unrelated prompts. At half size also
    // check the button layout against the actual MuMu dialog before tapping.
    if !landscape(f) || !v.contains(f, "bag_junk/ui/rare_warning_title", RARE, 0.88) {
        return false;
    }
    if v.get("bag_junk/ui/ancient_yes").is_some()
        && (!v.contains(f, "bag_junk/ui/ancient_yes", (655, 772, 983, 1290), 0.94)
            || !v.contains(f, "bag_junk/ui/ancient_no", (655, 772, 630, 934), 0.94))
    {
        return false;
    }
    ["rare_warning_body", "rare_warning_body_alt"].iter().any(|key| {
        v.find(f, &format!("{UI}{key}"), (440, 610, 658, 1265), 0.95, false).is_some()
    })
}

// An Ancient prompt can arrive after the click animation. Never send
// another slot tap until the target's check mark is visible.
fn select(s: &Screen, items: &[Hit], stop: Option<&Path>) -> Result<bool> {
    for (i, hit) in items.iter().enumerate() {
        if stopped(stop) { return Ok(false); }
        let target = s.poll(1.85, 0.14, |f| {
            if stopped(stop) || rare(s, f) || confirm(s, f) {
                return Some(false);
            }
            (ready(s, f) && !marked(s.v, f, hit.point) && same_chest(s.v, f, hit)).then_some(true)
        })?;
        if target != Some(true) || stopped(stop) {
            s.say(format!("ขายขยะ -> ช่อง {}/{} {:?} เปลี่ยนก่อนเลือก ตรวจภาพใหม่", i+1, items.len(), hit.point));
            return Ok(false);
        }
        s.tap(hit.point)?;
        let mut prompt_taps = 0;
        let mut prompt_since = None;
        let mut last_prompt_tap = None;
        let mut stable_mark = None;
        let start = Instant::now();
        loop {
            if stopped(stop) { return Ok(false); }
            let f = s.shot()?;
            if confirm(s, &f) {
                return Ok(false);
            }
            if rare(s, &f) {
                stable_mark = None;
                // Other prompts have the same generic message title.
                if ancient(s.v, &f) {
                    let stable = prompt_since.get_or_insert_with(Instant::now).elapsed();
                    if prompt_taps < 2 && stable >= Duration::from_millis(230)
                        && last_prompt_tap.is_none_or(|t: Instant| t.elapsed() > Duration::from_secs(1))
                    {
                        if stopped(stop) { return Ok(false); }
                        s.hold((1133, 712), 0.09)?;
                        prompt_taps += 1;
                        last_prompt_tap = Some(Instant::now());
                        wait(0.22);
                    }
                } else {
                    prompt_since = None;
                }
            } else if (prompt_taps > 0 || start.elapsed() >= Duration::from_millis(530))
                && ready(s, &f) && marked(s.v, &f, hit.point) {
                if stable_mark.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(105) {
                    break;
                }
            } else {
                stable_mark = None;
            }
            if start.elapsed() >= Duration::from_secs(4) {
                s.say(format!("ขายขยะ -> ช่อง {}/{} {:?} ยังไม่เห็นเครื่องหมายเลือก (กดเตือน Ancient {prompt_taps} ครั้ง)", i+1, items.len(), hit.point));
                return Ok(false);
            }
            wait(0.1);
        }
    }
    Ok(s.poll(2.5, 0.12, |f| {
        (stopped(stop) || (ready(s, f) && selection_matches(s.v, f, items))).then_some(())
    })?.is_some() && !stopped(stop))
}
fn changed(a: &Frame, b: &Frame, (x, y): Point) -> bool {
    let region = (y - 38, y + 38, x - 38, x + 38);
    let a = crop(a, region);
    let b = crop(b, region);
    a.bgr.len() == b.bgr.len()
        && !a.bgr.is_empty()
        && a.bgr
            .iter()
            .zip(b.bgr)
            .map(|(a, b)| a.abs_diff(b) as u64)
            .sum::<u64>() as f64
            / a.bgr.len() as f64
            >= 15.
}
const TOGGLE: Region = (0, 80, 1750, 1840);
fn compact(v: &Templates, f: &Frame) -> Option<Point> {
    if !landscape(f)
        || v.find(f, "reader/compact", (0, 80, 1370, 1630), 0.90, true)
            .is_none()
    {
        return None;
    }
    v.find(f, "reader/expand", TOGGLE, 0.90, true)
}
fn expanded(s: &Screen, f: &Frame) -> bool {
    bag(s, f) && s.v.find(f, "reader/collapse", TOGGLE, 0.90, true).is_some()
}
fn prepare(s: &Screen) -> Result<Frame> {
    let mut f = s.ensure_landscape()?;
    if !expanded(s, &f) && compact(s.v, &f).is_none() {
        if let Some(recovered) = s.poll(1.6, 0.15, |frame| {
            (expanded(s, frame) || compact(s.v, frame).is_some()).then(|| frame.clone())
        })? {
            f = recovered;
        }
    }
    if !expanded(s, &f) && compact(s.v, &f).is_none() {
        ensure!(!bag(s, &f), "ขายขยะ -> ยืนยันขนาดกระเป๋าไม่ได้");
        let icon =
            s.v.find(&f, "reader/inventory", (0, 85, 1650, 1770), 0.91, true)
                .context("ขายขยะ -> ไม่พบปุ่มกระเป๋า")?;
        ensure!(
            s.in_field(&f)
                || s.v
                    .find(&f, "reader/panel", (115, 244, 1430, 1570), 0.90, true)
                    .is_some(),
            "ขายขยะ -> ไม่พบสนามหรือเมนูเกม"
        );
        s.say("ขายขยะ -> เปิดกระเป๋า");
        s.tap(icon)?;
        f = s
            .poll(5., 0.2, |next| {
                (expanded(s, next) || compact(s.v, next).is_some()).then(|| next.clone())
            })?
            .context("ขายขยะ -> ยังไม่พบหน้ากระเป๋าหลังแตะ")?;
    }
    if !expanded(s, &f) {
        let button = compact(s.v, &f).context("ขายขยะ -> ไม่พบปุ่มขยาย")?;
        s.say("ขายขยะ -> ขยายกระเป๋า");
        s.tap(button)?;
        f = s
            .poll(4., 0.2, |next| expanded(s, next).then(|| next.clone()))?
            .context("ขายขยะ -> ยืนยันกระเป๋าแบบขยายไม่ได้")?;
    }
    wait(0.35);
    f = s.ensure_landscape()?;
    ensure!(expanded(s, &f), "ขายขยะ -> กระเป๋ายังไม่พร้อม");
    f = open_chests(s, f)?;
    s.say("ขายขยะ -> หน้าหีบพร้อมแล้ว");
    Ok(f)
}
pub fn preview(s: &Screen) -> Result<u64> {
    let f = prepare(s)?;
    let n = hits(s.v, &f).len() as u64;
    s.say(format!("ขายขยะ -> พบ {n} ช่อง (ตรวจภาพเท่านั้น)"));
    Ok(n)
}
fn sale_ready(s: &Screen) -> Result<Frame> {
    s.poll(3.0, 0.15, |cur| {
        (mode(s, cur)
            && chest_active(s.v, cur)
            && !rare(s, cur)
            && !confirm(s, cur)
            && selection_matches(s.v, cur, &[]))
        .then(|| cur.clone())
    })?
    .context("ขายขยะ -> หน้าขายยังไม่พร้อมหรือมีรายการค้าง")
}

fn scroll_bag(s: &Screen, f: &Frame, down: bool) -> Result<Option<Frame>> {
    ensure!(
        mode(s, f) && !rare(s, f) && !confirm(s, f),
        "ขายขยะ -> ไม่อยู่หน้าขาย"
    );
    let (start, end) = if down { (815, 350) } else { (330, 850) };
    s.swipe((1600, start), (1600, end), 0.58)?;
    wait(0.85);
    let next = sale_ready(s)?;
    let moved =
        (0..7).any(|col| (0..6).any(|row| changed(f, &next, (1059 + col * 130, 195 + row * 130))));
    Ok(moved.then_some(next))
}
fn clear_selection(s: &Screen) -> Result<Frame> {
    for _ in 0..3 {
        let f = cancel(s, s.shot()?)?;
        if ready(s, &f) {
            if selection_matches(s.v, &f, &[]) {
                return Ok(f);
            }
            s.tap(CLEAR)?;
            if let Some(clean) = s.poll(1.6, 0.16, |cur| {
                (ready(s, cur) && selection_matches(s.v, cur, &[])).then(|| cur.clone())
            })? {
                return Ok(clean);
            }
        }
        wait(0.3);
    }
    anyhow::bail!("ขายขยะ -> ล้างรายการไม่สำเร็จ หยุดเพื่อป้องกันการขายผิด")
}

fn start_sale(s: &Screen, mut f: Frame) -> Result<Frame> {
    f = cancel(s, f)?;
    if !mode(s, &f) {
        ensure!(expanded(s, &f) && chest_active(s.v, &f), "ขายขยะ -> ยังไม่พบแท็บหีบ");
        s.tap((1080, 960))?;
        f = s.poll(4.0, 0.15, |f| mode(s, f).then(|| f.clone()))?
            .context("ขายขยะ -> เปิดโหมดขายไม่ได้")?;
    }
    clear_selection(s)
}

fn sell_batches(s: &Screen, dry: bool, stop: Option<&Path>) -> Result<u64> {
    let mut f = start_sale(s, prepare(s)?)?;
    for _ in 0..8 {
        if stopped(stop) { return Ok(0); }
        let Some(prev) = scroll_bag(s, &f, false)? else { break };
        f = prev;
    }
    let (mut total, mut batches) = (0u64, 0u32);
    let mut failures = 0u32;
    let mut scrolls = 0;
    loop {
        if stopped(stop) { return Ok(total); }
        let mut items = hits(s.v, &f);
        if items.is_empty() {
            // Do not scroll past items during a transient inventory refresh.
            wait(0.35);
            f = sale_ready(s)?;
            items = hits(s.v, &f);
        }
        if items.is_empty() {
            if let Some(next) = scroll_bag(s, &f, true)? {
                scrolls += 1;
                ensure!(scrolls <= 24, "ขายขยะ -> เลื่อนแล้วไม่พบจุดสิ้นสุด ขายแล้ว {total} ช่อง");
                f = next;
                continue;
            }
            ensure!(failures == 0, "ขายขยะ -> หีบหายไประหว่างตรวจซ้ำ ขายแล้ว {total} ช่อง");
            s.say(format!("ขายขยะ -> ตรวจถึงท้ายกระเป๋าแล้ว {total} ช่อง / {batches} batch"));
            return Ok(total);
        }
        // Retry only before the sale, from an empty selection and a new scan.
        // Under load a smaller batch spends less time exposed to reshuffles.
        let size = items.len().div_ceil(1 << failures.saturating_sub(1));
        s.say(format!("พบหีบ Lv.10–50 {} ช่อง รอบนี้เลือก {size} ช่อง", items.len()));
        items.truncate(size);
        if !select(s, &items, stop)? {
            if stopped(stop) { return Ok(total); }
            failures += 1;
            ensure!(failures <= 3, "ขายขยะ -> เลือกไม่ได้หลังลองใหม่ 3 ครั้ง ขายแล้ว {total} ช่อง");
            s.say(format!("ขายขยะ -> รายการยังไม่ตรง ล้างแล้วสแกนใหม่ ({failures}/3)"));
            f = clear_selection(s)?;
            continue;
        }
        if dry {
            clear_selection(s)?;
            s.say(format!("DRY-RUN เลือกและล้างครบ {} ช่อง ไม่กดขาย", items.len()));
            return Ok(items.len() as u64);
        }
        if stopped(stop) { return Ok(total); }
        s.tap((813, 875))?;
        let dialog = s.poll(4.0, 0.12, |f| {
            (stopped(stop) || (confirm(s, f) && !rare(s, f))).then_some(())
        })?;
        if stopped(stop) { return Ok(total); }
        ensure!(dialog.is_some(), "ขายขยะ -> ไม่พบหน้ายืนยัน งดกดซ้ำ ขายแล้ว {total} ช่อง");
        s.tap((803, 618))?;
        // Never replay a confirmation. Wait for the cleared cart or the
        // expanded bag, then get a new frame since the slots may have moved.
        let next = s.poll(7.0, 0.18, |f| {
            (stopped(stop) || (!confirm(s, f) && !rare(s, f) && chest_active(s.v, f)
                && ((mode(s, f) && selection_matches(s.v, f, &[])) || (!mode(s, f) && expanded(s, f)))))
                .then(|| f.clone())
        })?;
        if stopped(stop) { return Ok(total); }
        let next = next.context("ขายขยะ -> ส่งยืนยันแล้วแต่ยังตรวจผลไม่ได้ งดกดยืนยันซ้ำ")?;
        total += items.len() as u64;
        batches += 1;
        s.say(format!("ขายขยะ -> จบชุด {batches} รวม {total} ช่อง ตรวจหน้าถัดไป"));
        failures = 0;
        scrolls = 0;
        ensure!(batches < 64, "ขายขยะ -> ถึงขีดจำกัด 64 ชุด ตรวจรายการที่เหลือ");
        wait(0.45);
        f = if mode(s, &next) { sale_ready(s)? } else { start_sale(s, s.shot()?)? };
    }
}
pub fn run(s: &Screen, dry: bool, stop: Option<&Path>) -> Result<u64> {
    ensure!(!s.v.names(ITEMS).is_empty(), "ไม่พบภาพขยะ");
    s.v.require(&[
        "reader/inventory",
        "reader/compact",
        "reader/expand",
        "reader/collapse",
        "bag_junk/ui/bag_title",
        "bag_junk/ui/chest_active",
        "bag_junk/ui/chest_inactive",
        "bag_junk/ui/sell_mode_title",
        "bag_junk/ui/clear_items",
        "bag_junk/ui/confirm_title",
        "bag_junk/ui/rare_warning_title",
        "bag_junk/ui/rare_warning_body",
        "bag_junk/ui/rare_warning_body_alt",
        "bag_junk/ui/selected",
        "bag_junk/ui/selected_crystal",
        "bag_junk/ui/selected_sword",
        "bag_junk/levels/lv70",
    ])?;
    let result = sell_batches(s, dry, stop);
    let closed = close(s);
    let count = result?;
    closed?;
    Ok(count)
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn native_ancient_requires_the_message_and_buttons() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let raw = v.decode_image(&root.join("tests/fixtures/ancient_540.png"))?;
        let mut frame = Frame {
            width: 1920,
            height: 1080,
            bgr: crate::viewport::expand(&v, &raw.bgr, 3),
        };
        assert!(ancient(&v, &frame));
        let original = frame.clone();
        for (top, bottom) in [(440, 610), (655, 772), (250, 420)] {
            frame.bgr.copy_from_slice(&original.bgr);
            frame.bgr[top * 1920 * 3..bottom * 1920 * 3].fill(0);
            assert!(!ancient(&v, &frame));
        }
        Ok(())
    }

    #[test]
    fn native_batch_rechecks_every_slot() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let raw = v.decode_image(&root.join("tests/fixtures/junk_540.png"))?;
        let f = Frame {
            width: 1920,
            height: 1080,
            bgr: crate::viewport::expand(&v, &raw.bgr, 3),
        };
        let selected = hits(&v, &f);
        assert_eq!(selected.len(), 14);
        for hit in &selected {
            assert!(same_chest(&v, &f, hit), "{hit:?}");
            let mut protected = hit.clone();
            protected.point = (1445, 449);
            assert!(!same_chest(&v, &f, &protected));
        }
        Ok(())
    }

    #[test]
    fn expected_marks_must_be_exact() -> Result<()> {
        let v = Templates::load(&std::env::current_dir()?.join("templates"))?;
        let mut f = Frame { width: 1920, height: 1080, bgr: vec![0; 1920 * 1080 * 3] };
        let targets = [
            Hit { name: "emblem_lv10".to_string(), point: (1055, 449), score: 1.0 },
            Hit { name: "sword_lv50".to_string(), point: (1185, 449), score: 1.0 },
        ];
        assert!(!selection_matches(&v, &f, &targets));
        for (i, item) in targets.iter().enumerate() {
            let icon = v.get(&format!("{UI}{}", MARKS[i * 2])).unwrap();
            let left = item.point.0 as usize - icon.width as usize / 2;
            let top = item.point.1 as usize - icon.height as usize / 2;
            for (row, data) in icon.bgr.chunks_exact(icon.width as usize * 3).enumerate() {
                let start = ((top + row) * 1920 + left) * 3;
                f.bgr[start..start+data.len()].copy_from_slice(data);
            }
            assert!(marked(&v, &f, item.point));
            assert!(selection_matches(&v, &f, &targets[..=i]));
        }
        assert!(!selection_matches(&v, &f, &targets[..1]));
        assert!(!selection_matches(&v, &f, &[]));
        Ok(())
    }

    #[test]
    #[ignore = "requires local sale frames, never packaged"]
    fn replay_chest_screens() -> Result<()> {
        let root = std::path::PathBuf::from(std::env::var_os("QUEST_CHEST_REPLAY").context("missing images")?);
        let v = Templates::load(&std::env::current_dir()?.join("templates"))?;
        let before = read_png(&root.join("before.png"))?;
        let after = read_png(&root.join("after.png"))?;
        let expected = hits(&v, &before);
        assert_eq!(expected.len(), 29);
        assert!(expected.iter().all(|h| same_chest(&v, &before, h)));
        assert!(expected.iter().all(|h| marked(&v, &after, h.point)));
        assert!(selection_matches(&v, &after, &expected));
        assert!(!selection_matches(&v, &after, &expected[1..]));
        assert!(!ancient(&v, &before));
        for file in ["prompt2.png", "prompt6.png"] {
            let frame = read_png(&root.join(file))?;
            assert!(ancient(&v, &frame));
            assert!(!selection_matches(&v, &frame, &expected));
        }
        Ok(())
    }
}
