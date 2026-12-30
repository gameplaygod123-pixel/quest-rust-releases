use super::*;

fn exit_prompt(v: &Templates, f: &Frame) -> Option<Point> {
    hit(v, f, "return_title", (280, 390, 825, 1090))?;
    hit(v, f, "return_question", (460, 590, 735, 1185))?;
    v.find(
        f,
        "gold_chain/return_accept",
        (641, 790, 965, 1310),
        0.92,
        false,
    )
}

pub(super) fn play(v: &Templates, f: &Frame) -> Option<Point> {
    v.find(
        f,
        "gold_chain/roster_play",
        (952, 1080, 1390, 1920),
        0.84,
        true,
    )
    .filter(|_| {
        v.find(f, "gold_chain/roster_title", (0, 127, 108, 510), 0.71, true)
            .is_some()
            || v.find(
                f,
                "launch/charsel_start",
                (875, 1080, 1390, 1920),
                0.86,
                true,
            )
            .is_some()
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    // Centre of the name, well away from the delete/restore controls.
    name: Point,
    selected: bool,
}

impl Row {
    fn label(self, f: &Frame) -> Frame {
        let (x, y) = self.name;
        crop(f, (y - 17, y + 17, x - 110, x + 110))
    }

    // The row expands to the left when selected. Match the name without
    // the level (it can change after the dungeon) or animated background.
    fn matches(self, v: &Templates, f: &Frame, label: &Frame) -> bool {
        let (x, y) = self.name;
        let Some((score, (cx, cy))) = v.best(f, label, (y - 24, y + 24, x - 118, x + 118), true)
        else {
            return false;
        };
        // Similar names can score highly even with a different final digit.
        // Check for strokes that became background after aligning the labels.
        let white = |p: &[u8]| p[0].min(p[1]).min(p[2]);
        score >= 0.80
            && pixels(f, (cy - 17, cy + 17, cx - 110, cx + 110))
                .zip(label.bgr.chunks_exact(3))
                .filter(|(a, b)| {
                    let (a, b) = (white(a), white(b));
                    a.max(b) > 210 && a.min(b) < 130
                })
                .take(12)
                .count()
                < 12
    }
}

#[derive(Debug, PartialEq)]
struct Page {
    rows: Vec<Row>,
    end: bool,
}

impl Page {
    fn next(&self, v: &Templates, f: &Frame, visited: &[Frame]) -> Option<Row> {
        let from = self
            .rows
            .iter()
            .position(|r| r.selected)
            .map_or(0, |i| i + 1);
        self.rows[from..]
            .iter()
            .copied()
            .find(|row| !row.selected && !visited.iter().any(|old| row.matches(v, f, old)))
    }
}

fn page(v: &Templates, f: &Frame) -> Option<Page> {
    play(v, f)?;
    let end = hit(v, f, "slot_add", (144, 775, 1500, 1770)).is_some();
    let mut rows = Vec::new();
    // Each playable row has a blue bin AND a gold Lv. prefix. A pending
    // deletion has a red restore icon instead. Neither icon is ever tapped.
    // When the game centres the last selected character between rows it
    // renders the small icon on a fractional pixel boundary.
    let strip = (144, 771, 1856, 1920);
    let mut live = v.all_best(f, "gold_chain/slot_live", strip, 0.86, 45);
    for p in v.all_best(f, "gold_chain/slot_live_scroll", strip, 0.86, 45) {
        if live.iter().all(|q| (q.1 - p.1).abs() > 45) {
            live.push(p);
        }
    }
    live.sort_by_key(|p| p.1);
    for (_, bottom) in live {
        if hit(v, f, "slot_restore", (bottom - 34, bottom + 34, 1856, 1920)).is_some() {
            continue;
        }
        for (selected, x, delta) in [(true, 1367, 93), (false, 1442, 63)] {
            let y = bottom - delta;
            if y < 155 {
                continue;
            }
            let Some((_, level)) = v.find(
                f,
                "gold_chain/slot_level",
                (y - 24, y + 24, x - 30, x + 30),
                0.77,
                true,
            ) else {
                continue;
            };
            let name = (x + 94, level + 47);
            let ink = pixels(f, (name.1 - 15, name.1 + 15, name.0 - 110, name.0 + 110))
                .filter(|p| p.iter().all(|&c| c > 170))
                .count();
            if ink >= 45 {
                rows.push(Row { name, selected });
            }
            break;
        }
    }
    if rows.iter().filter(|r| r.selected).count() > 1 || (rows.is_empty() && !end) {
        return None;
    }
    Some(Page { rows, end })
}

#[derive(Default)]
pub(super) struct Roster {
    visited: Vec<Frame>,
    expected: Option<Frame>,
}

fn scroll_down(flow: &Flow<'_, '_>) -> Result<()> {
    flow.check()?;
    flow.s.swipe((1530, 660), (1530, 372), 0.52)?;
    wait(1.05);
    Ok(())
}

impl Roster {
    pub(super) fn advance(&mut self, flow: &Flow<'_, '_>) -> Result<bool> {
        flow.menu()?;
        let back = flow.until(
            10,
            "ปุ่มกลับหน้าเลือกตัวละคร",
            |v, f| hit(v, f, "menu_exit", (980, 1080, 1810, 1920)).filter(|_| menu_visible(v, f)),
        )?;
        flow.tap("กลับหน้าเลือกตัวละคร", back)?;
        let accept = flow.until(10, "คำถามออกเกม", exit_prompt)?;
        flow.tap("ยืนยันกลับหน้าเลือกตัวละคร", accept)?;
        self.enter_next(flow)
    }

    pub(super) fn enter_next(&mut self, flow: &Flow<'_, '_>) -> Result<bool> {
        flow.until(60, "หน้าเลือกตัวละคร", play)?;
        wait(0.65);
        let v = flow.s.v;
        let mut seen_current = false;
        let mut previous = None;
        for _ in 0..16 {
            let visible = flow.until(10, "รายชื่อตัวละคร", page)?;
            let f = flow.s.ensure_landscape()?;
            if page(v, &f).as_ref() != Some(&visible) {
                continue;
            }
            if let Some(current) = visible.rows.iter().find(|r| r.selected) {
                if !seen_current {
                    if let Some(label) = &self.expected {
                        ensure!(
                            current.matches(v, &f, label),
                            "ตัวละครที่เลือกเปลี่ยนไป หยุดเพื่อป้องกันการวนซ้ำ"
                        );
                    }
                    self.visited.push(current.label(&f));
                    seen_current = true;
                }
            }
            if seen_current {
                if let Some(row) = visible.next(v, &f, &self.visited) {
                    let label = row.label(&f);
                    flow.tap("เลือกตัวละครถัดไป", row.name)?;
                    let start = flow.until(
                        12,
                        "ยืนยันชื่อตัวละครใหม่",
                        |v, f| {
                            let selected = page(v, f)?.rows.into_iter().find(|r| r.selected)?;
                            selected.matches(v, f, &label).then(|| play(v, f)).flatten()
                        },
                    )?;
                    flow.tap("เริ่มเกมด้วยตัวละครถัดไป", start)?;
                    self.expected = Some(label);
                    flow.field()?;
                    return Ok(true);
                }
                if visible.end {
                    return Ok(false);
                }
                ensure!(
                    previous.as_ref() != Some(&visible),
                    "รายชื่อไม่เลื่อนและยังไม่พบจุดสิ้นสุด"
                );
            }
            previous = Some(visible);
            flow.s.say("ดันทองต่อเนื่อง -> เลื่อนดูรายชื่อถัดไป");
            scroll_down(flow)?;
        }
        bail!("ไม่พบตัวละครที่เล่นอยู่ในรายการ หยุดเพื่อป้องกันการเลือกผิด")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn third_slot_depends_on_its_current_state() -> Result<()> {
        let mut v = Templates::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("templates"))?;
        v.prepare_half_ui();
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        };
        let put = |f: &mut Frame, key: &str, x: usize, y: usize| {
            let t = v.get(&format!("gold_chain/{key}")).unwrap();
            for (dy, row) in t.bgr.chunks_exact(t.width as usize * 3).enumerate() {
                let i = ((dy + y - t.height as usize / 2) * 1920 + x - t.width as usize / 2) * 3;
                f.bgr[i..i + row.len()].copy_from_slice(row);
            }
        };
        put(&mut f, "roster_title", 300, 60);
        put(&mut f, "roster_play", 1650, 1020);
        for (x, level, bottom) in [
            (1442, 186, 249),
            (1367, 336, 429),
            (1442, 486, 549),
            (1442, 606, 669),
        ] {
            put(&mut f, "slot_level", x, level);
            put(&mut f, "slot_live", 1890, bottom);
            for y in level + 40..level + 54 {
                f.bgr[(1920 * y + x + 30) * 3..(1920 * y + x + 75) * 3].fill(244);
            }
        }
        let next_y = |f: &Frame| page(&v, f)?.next(&v, f, &[]).map(|r| r.name.1);
        assert_eq!(next_y(&f), Some(533));
        // Give the third row one extra stroke at the end of an otherwise
        // identical name. The already played second row must not hide it.
        let rows = page(&v, &f).unwrap();
        let active = rows.rows[1].label(&f);
        for y in 526..540 {
            f.bgr[(1920 * y + 1526) * 3..(1920 * y + 1530) * 3].fill(245);
        }
        assert_eq!(rows.next(&v, &f, &[active]), Some(rows.rows[2]));
        put(&mut f, "slot_restore", 1890, 549);
        assert_eq!(next_y(&f), Some(653));
        Ok(())
    }

    #[test]
    #[ignore = "local screen 10 captures"]
    fn replay_roster() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let read = |name: &str| read_png(&root.join(format!("shots/gold-chain-10/{name}.png")));
        assert!(exit_prompt(&v, &read("26-return")?).is_some());
        assert!(exit_prompt(&v, &read("22-confirmed")?).is_none());
        let mut normal = read("29-second")?;
        let next_y = |f: &Frame| page(&v, f)?.next(&v, f, &[]).map(|r| r.name.1);
        assert_eq!(next_y(&normal), Some(653));
        // Same roster layout on an account with no deletion pending.
        let stride = normal.width as usize * 3;
        normal
            .bgr
            .copy_within(578 * stride..698 * stride, 458 * stride);
        assert_eq!(next_y(&normal), Some(533));
        let before = read("29-second")?;
        let offset = read("57-fifth-timeout")?;
        let partial = page(&v, &offset).unwrap();
        assert!(!partial.end);
        assert_eq!(partial.rows.len(), 3);
        assert!(partial.rows[2].selected);
        assert_eq!(partial.next(&v, &offset, &[]), None);
        let fifth = partial.rows[2].label(&offset);
        let scrolled = read("32-fifth")?;
        let bottom = page(&v, &scrolled).unwrap();
        assert!(bottom.rows[1].matches(&v, &scrolled, &fifth));
        assert_eq!(bottom.next(&v, &scrolled, &[fifth]), Some(bottom.rows[2]));
        let fourth = page(&v, &before).unwrap().rows[2].label(&before);
        let after = read("50-fourth-roster")?;
        let lower = page(&v, &after).unwrap();
        assert!(lower.rows[0].matches(&v, &after, &fourth));
        assert_eq!(lower.next(&v, &after, &[fourth]), Some(lower.rows[1]));
        let mut previous: Option<(Frame, Page)> = None;
        for (file, count, active, end) in [
            ("28-roster", 3, Some(0), false),
            ("29-second", 3, Some(1), false),
            ("30-roster-lower", 3, None, true),
            ("31-fourth", 3, Some(0), true),
            ("32-fifth", 3, Some(1), true),
            ("33-sixth", 3, Some(2), true),
            ("34-top-last", 4, None, false),
            ("35-second", 3, Some(1), false),
        ] {
            let frame = read(file)?;
            let p = page(&v, &frame).with_context(|| format!("no page {file}"))?;
            println!("{file}: {p:?}");
            assert_eq!(p.end, end);
            assert_eq!(p.rows.len(), count);
            assert_eq!(p.rows.iter().position(|r| r.selected), active);
            if let (Some((before, prev)), Some(idx)) = (&previous, active) {
                assert!(
                    p.rows[idx].matches(&v, &frame, &prev.rows[idx].label(before)),
                    "{file}"
                );
            }
            previous = Some((frame, p));
        }
        Ok(())
    }
}
