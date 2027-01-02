//! Run one free sweep, one Pass 4.3.3 entry, private mail and a deposit per character.
use crate::{frame::Frame, game::*, vision::*};
use anyhow::{bail, ensure, Context, Result};
use std::{
    path::Path,
    time::{Duration, Instant},
};

mod fire;
mod mail;
mod roster;
mod vault;

// Only dashboard workers emit machine-readable progress alongside the Thai log.
pub(super) const PROGRESS_ENV: &str = "QUEST_RUST_GOLD_CHAIN_PROGRESS";
pub(super) const PROGRESS_PREFIX: &str = "@quest-rust/gold-chain/completed=";
pub(super) const AT_ROSTER: &str = "@quest-rust/gold-chain/at-roster";
pub(super) const RESUMING: &str = "@quest-rust/gold-chain/resuming";

// This worker deposits the entire balance. Never ignore a request for a
// preview, or infer a device from the set of running emulators.
pub(super) fn check_args(args: &[String]) -> Result<()> {
    let valid = match args {
        [id, rest @ ..]
            if id
                .strip_prefix("index:")
                .is_some_and(|n| n.parse::<u32>().is_ok()) =>
        {
            let rest = match rest {
                [flag, tail @ ..] if flag == "--resume-next" => tail,
                _ => rest,
            };
            rest.is_empty()
                || matches!(rest,[flag,path] if flag=="--stop-file" && !path.is_empty() && !path.starts_with('-'))
        }
        _ => false,
    };
    ensure!(
        valid,
        "ดันทองต่อเนื่องต้องระบุจอ เช่น gold-chain index:10 [--resume-next] [--stop-file path]"
    );
    Ok(())
}

pub(super) fn require_templates(v: &Templates) -> Result<()> {
    v.require(&[
        "battle/menu",
        "supply/hp",
        "supply/mp",
        "supply/menu",
        "supply/shop",
        "supply/header",
        "supply/close",
        "supply/hp_tab",
        "supply/mp_tab",
        "supply/hp_item",
        "supply/mp_item",
        "supply/hp_title",
        "supply/mp_title",
        "supply/hp_effect",
        "supply/mp_effect",
        "supply/hp_field",
        "supply/mp_field",
        "supply/input_1",
        "supply/input_10",
        "supply/input_100",
        "supply/input_5",
        "supply/input_50",
        "supply/input_500",
        "supply/empty",
        "supply/key_start",
        "supply/key",
        "supply/pad",
        "supply/cancel",
        "supply/purchase",
        "gold_chain/hp_count",
        "gold_chain/mp_count",
        // Check Pass 4.3.3 prerequisites before using a free sweep.
        "gold/map_name",
        "gold/map_one",
        "gold/map_two",
        "gold/floor_anchor",
        "gold/upper_ledge",
        "gold/map_plus",
        "gold/map_minus",
        "gold/menu_dungeon",
        "gold/dungeon_header",
        "gold/revival_tab",
        "gold/revival_heading",
        "gold/enter",
        "daily/exit",
        "gold/floor_lock",
        "gold/floor_free",
        "gold/floor_label",
        "gold/floor_border",
        "gold/confirm_gold",
        "gold/confirm_one",
        "gold/confirm_two",
        "gold/confirm_question",
        "gold/confirm_title",
        "gold/confirm_button",
        "gold/inside_exit",
        "gold/field_jump",
        "gold/lv_prefix",
        "gold/lv_native",
        "gold/quest_tracker_icon",
        "gold_chain/fire_continue",
        "gold_chain/fire_free",
        "gold_chain/fire_heading",
        "gold_chain/fire_loading",
        "gold_chain/fire_paid",
        "gold_chain/fire_reward",
        "gold_chain/fire_tab",
        "gold_chain/mail_badge",
        "gold_chain/mail_claim",
        "gold_chain/mail_close",
        "gold_chain/mail_continue",
        "gold_chain/mail_disabled",
        "gold_chain/mail_empty",
        "gold_chain/mail_header",
        "gold_chain/mail_icon",
        "gold_chain/mail_private",
        "gold_chain/mail_reward",
        "gold_chain/menu_close",
        "gold_chain/menu_exit",
        "gold_chain/menu_vault",
        "gold_chain/return_accept",
        "gold_chain/return_question",
        "gold_chain/return_title",
        "gold_chain/roster_play",
        "gold_chain/roster_title",
        "gold_chain/slot_add",
        "gold_chain/slot_level",
        "gold_chain/slot_live",
        "gold_chain/slot_live_scroll",
        "gold_chain/slot_restore",
        "gold_chain/vault_ack",
        "gold_chain/vault_available",
        "gold_chain/vault_cancel",
        "gold_chain/vault_close",
        "gold_chain/vault_confirm",
        "gold_chain/vault_deposit",
        "gold_chain/vault_gold",
        "gold_chain/vault_header",
        "gold_chain/vault_max",
        "gold_chain/vault_success",
        "gold_chain/vault_title",
        "gold_chain/vault_zero",
    ])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DungeonOutcome {
    Cleared,
    Exhausted,
}

struct Flow<'a, 'b> {
    s: &'a Screen<'b>,
    stop: Option<&'a Path>,
}

// Screen coordinates are the same 1920x1080 space used by the existing Pass.
fn hit(v: &Templates, f: &Frame, name: &str, r: Region) -> Option<Point> {
    v.find(f, &format!("gold_chain/{name}"), r, 0.90, true)
}

fn menu_button(v: &Templates, f: &Frame) -> Option<Point> {
    v.find(f, "battle/menu", (0, 90, 1830, 1920), 0.90, true)
}

fn mail_icon(v: &Templates, f: &Frame) -> Option<Point> {
    let area = (0, 85, 1500, 1620);
    hit(v, f, "mail_icon", area)
        .or_else(|| hit(v, f, "mail_badge", area))
        .or_else(|| {
            // Both icons share the white folds below the notification counter.
            // Strip the transparent margins and suppress coloured scenery.
            let mut folds = crop(v.get("gold_chain/mail_badge")?, (0, 23, 8, 46));
            let mut hud = crop(f, area);
            for image in [&mut folds, &mut hud] {
                for pixel in image.bgr.chunks_exact_mut(3) {
                    let white = pixel[0].min(pixel[1]).min(pixel[2]);
                    pixel.fill(white.saturating_sub(160).saturating_mul(3));
                }
            }
            let (score, (x, y)) = v.best(&hud, &folds, WHOLE, true)?;
            (score >= 0.90).then_some((area.2 + x, area.0 + y))
        })
}

fn menu_visible(v: &Templates, f: &Frame) -> bool {
    hit(v, f, "menu_close", (0, 86, 1820, 1920)).is_some()
        && hit(v, f, "menu_exit", (980, 1080, 1810, 1920)).is_some()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum StartPage {
    Roster,
    Menu(Point),
}

fn start_page(v: &Templates, f: &Frame) -> Option<StartPage> {
    if roster::play(v, f).is_some() {
        return Some(StartPage::Roster);
    }
    if menu_visible(v, f) && hit(v, f, "menu_vault", (800, 926, 1550, 1690)).is_some() {
        return hit(v, f, "menu_close", (0, 86, 1820, 1920)).map(StartPage::Menu);
    }
    None
}

impl Flow<'_, '_> {
    fn check(&self) -> Result<()> {
        ensure!(!stopped(self.stop), "หยุดดันทองต่อเนื่อง");
        Ok(())
    }

    // Consecutive matching frames keep transient dialogs and scene changes
    // from triggering a touch. Only observation is retried, never the action.
    fn until<T: PartialEq>(
        &self,
        seconds: u64,
        label: &str,
        read: impl Fn(&Templates, &Frame) -> Option<T>,
    ) -> Result<T> {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut previous = None;
        while Instant::now() < deadline {
            self.check()?;
            let frame = self.s.ensure_landscape()?;
            let now = read(self.s.v, &frame);
            if now.is_some() && now == previous {
                self.check()?;
                return now.context("ภาพไม่ชัด");
            }
            previous = now;
            wait(0.18);
        }
        bail!("ดันทองต่อเนื่อง -> รอ{label}เกิน {seconds} วินาที")
    }

    fn tap(&self, label: &str, p: Point) -> Result<()> {
        self.check()?;
        self.s.say(format!("ดันทองต่อเนื่อง -> {label}"));
        self.s.tap(p)?;
        wait(0.45);
        Ok(())
    }

    fn field(&self) -> Result<()> {
        self.until(50, "กลับสนาม", |v, f| {
            (self.s.in_field(f) && menu_button(v, f).is_some() && mail_icon(v, f).is_some())
                .then_some(())
        })
    }

    fn menu(&self) -> Result<()> {
        let open = self.until(12, "เมนูสามขีด", |v, f| {
            if menu_visible(v, f) {
                Some(None)
            } else {
                menu_button(v, f).filter(|_| self.s.in_field(f)).map(Some)
            }
        })?;
        if let Some(p) = open {
            self.tap("เปิดเมนูสามขีด", p)?;
        }
        self.until(8, "เมนูหลัก", |v, f| {
            menu_visible(v, f).then_some(())
        })
    }

    fn fire_sweep(&self) -> Result<()> {
        self.menu()?;
        let enter = self.until(8, "เมนูดันเจี้ยน", |v, f| {
            v.find(f, "gold/menu_dungeon", (345, 475, 1750, 1919), 0.89, true)
                .filter(|_| menu_visible(v, f))
        })?;
        self.tap("เปิดดันเจี้ยน", enter)?;
        self.until(12, "หน้าดันเจี้ยน", |v, f| {
            fire::directory(v, f).then_some(())
        })?;
        fire::sweep(self.s, self.stop)
    }

    fn dungeon(&self, root: &Path, report_start: bool) -> Result<DungeonOutcome> {
        let initial = self.s.ensure_landscape()?;
        if crate::gold_test::inside_dungeon(self.s.v, &initial) {
            self.until(
                5,
                "ยืนยันสนามดันทอง",
                |v, f| crate::gold_test::inside_dungeon(v, f).then_some(()),
            )?;
            if report_start {
                println!("{RESUMING}");
            }
            self.s.say("ดันทองต่อเนื่อง -> อยู่ในดันทองแล้ว ทำรอบเดิมต่อ");
        } else {
            // Starting outside is a new run. Resuming a confirmed
            // dungeon must keep characters finished before the interruption.
            if report_start {
                println!("{PROGRESS_PREFIX}0");
            }
            if fire::directory(self.s.v, &initial) {
                self.until(5, "ยืนยันหน้าดันเจี้ยน", |v, f| {
                    fire::directory(v, f).then_some(())
                })?;
                self.s.say("ดันทองต่อเนื่อง -> อยู่หน้าดันเจี้ยนแล้ว ตรวจรอบดันทอง");
            } else {
                self.field()?;
                crate::supply::before_dungeon(root, self.s, self.stop)?;
                self.check()?;
                self.fire_sweep()?;
            }
        }
        self.check()?;
        let cleared = crate::gold_test::run(
            root, self.s, false, 9.0, false, false, false, false, false, true, true, None,
            self.stop,
        );
        self.check()?;
        match cleared {
            Err(err) if err.is::<crate::gold_test::NoGoldEntries>() => {
                let exit = self.until(5, "ยืนยันรอบดันทองหมด", crate::gold_test::gold_exhausted)?;
                self.tap("รอบดันทองหมดแล้ว ออกจากหน้าดันเจี้ยน", exit)?;
                Ok(DungeonOutcome::Exhausted)
            }
            result => {
                ensure!(result? == 1, "ยังไม่ยืนยันว่าพิชิตดันทองสำเร็จ");
                self.field()?;
                Ok(DungeonOutcome::Cleared)
            }
        }
    }
}

pub fn run(root: &Path, s: &Screen, stop: Option<&Path>, resume_next: bool) -> Result<u64> {
    let _guard = crate::farm::lock_device(root, s.device.info.index)?;
    require_templates(s.v)?;
    let flow = Flow { s, stop };
    let mut roster = roster::Roster::default();
    let report_progress = std::env::var_os(PROGRESS_ENV).is_some();
    let mut completed = 0;
    let result = (|| -> Result<()> {
        if resume_next {
            s.say("ดันทองต่อเนื่อง -> ทำต่อจากหน้าเลือกตัวละคร ข้ามตัวที่เลือกไว้");
            if !roster.enter_next(&flow)? {
                s.say("ดันทองต่อเนื่อง -> ไม่พบตัวละครถัดไป");
                return Ok(());
            }
        } else if let Some(page) = start_page(s.v, &s.ensure_landscape()?) {
            wait(0.25);
            flow.check()?;
            if start_page(s.v, &s.ensure_landscape()?) == Some(page) {
                match page {
                    StartPage::Roster => {
                        if report_progress {
                            println!("{AT_ROSTER}");
                        }
                        s.say("ดันทองต่อเนื่อง -> ข้ามจอที่อยู่หน้าเลือกตัวละคร เข้าเกมก่อนเริ่มรอบใหม่");
                        return Ok(());
                    }
                    StartPage::Menu(close) => flow.tap("ปิดเมนูที่ค้างก่อนตรวจยา", close)?,
                }
            }
        }
        let mut ordinal = 0;
        loop {
            flow.check()?;
            ordinal += 1;
            s.say(format!("ดันทองต่อเนื่อง -> เริ่มตัวละครลำดับที่ {ordinal}"));
            match flow.dungeon(root, report_progress && ordinal == 1)? {
                DungeonOutcome::Exhausted => {
                    s.say("ดันทองต่อเนื่อง -> ข้ามตัวที่หมดรอบ ไปตัวละครถัดไป");
                }
                DungeonOutcome::Cleared => {
                    mail::collect(&flow)?;
                    vault::deposit(&flow)?;
                    completed += 1;
                    if report_progress {
                        println!("{PROGRESS_PREFIX}{completed}");
                    }
                    s.say(format!(
                        "ดันทองต่อเนื่อง -> รับรางวัลและฝากเงินครบ {completed} ตัวละคร"
                    ));
                }
            }
            if !roster.advance(&flow)? {
                s.say("ดันทองต่อเนื่อง -> ถึงตัวสุดท้ายแล้ว หยุดที่หน้าเลือกตัวละคร");
                return Ok(());
            }
        }
    })();
    if stopped(stop) {
        s.say("ดันทองต่อเนื่อง -> หยุดตามคำสั่ง");
    } else if let Err(err) = result {
        let path = root
            .join("shots")
            .join(format!("gold_chain_error_{}.png", s.device.info.index));
        if let Ok(f) = s.ensure_landscape() {
            let _ = std::fs::create_dir_all(root.join("shots"));
            if f.save_png(&path).is_ok() {
                s.say(format!("ดันทองต่อเนื่อง -> ภาพก่อนหยุด {}", path.display()));
            }
        }
        return Err(err.context(format!("ดันทองต่อเนื่อง หยุดหลังทำครบ {completed} ตัวละคร")));
    }
    Ok(completed)
}

#[cfg(test)]
mod start_tests {
    use super::*;

    #[test]
    fn mail_folds_survive_changing_scenery_and_require_an_envelope() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        let mut f = Frame { width: 1920, height: 85, bgr: vec![0; 1920 * 85 * 3] };
        for half in [false, true] {
            if half {
                v.prepare_half_ui();
            }
            let badge = v.get("gold_chain/mail_badge").unwrap();
            let folds = crop(badge, (0, 23, 8, 46));
            for (x, bg) in [(1542, [220, 188, 30]), (1546, [62, 225, 198])] {
                for p in f.bgr.chunks_exact_mut(3) {
                    p.copy_from_slice(&bg);
                }
                assert_eq!(mail_icon(&v, &f), None);
                for (dy, row) in folds.bgr.chunks_exact(38 * 3).enumerate() {
                    let start = ((30 + dy) * 1920 + x) * 3;
                    f.bgr[start..start + row.len()].copy_from_slice(row);
                }
                assert_eq!(mail_icon(&v, &f), Some((x as i32 + 19, 41)));
                // A solid white panel in the same position has no envelope seam.
                for y in 30..53 {
                    f.bgr[(y * 1920 + x) * 3..(y * 1920 + x + 38) * 3].fill(255);
                }
                assert_eq!(mail_icon(&v, &f), None);
            }
        }
        Ok(())
    }

    #[test]
    fn one_farm_or_chain_worker_per_screen() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("quest-lock-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let first = crate::farm::lock_device(&dir, 5)?;
        assert!(crate::farm::lock_device(&dir, 5).is_err());
        drop(crate::farm::lock_device(&dir, 3)?);
        drop(first);
        drop(crate::farm::lock_device(&dir, 5)?);
        for index in [3, 5] {
            std::fs::remove_file(dir.join(format!("farm-{index}.lock")))?;
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    #[ignore = "local captures from paused and completed screens"]
    fn replay_chain_start_pages() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let read = |name: &str| v.decode_image(&root.join(format!("shots/diag-1145/{name}.png")));
        for name in ["error2", "live2", "error7", "live7", "live4", "live6"] {
            assert_eq!(start_page(&v, &read(name)?), Some(StartPage::Roster), "{name}");
        }
        for name in ["error3", "live3"] {
            assert!(matches!(start_page(&v, &read(name)?), Some(StartPage::Menu(_))));
        }
        for name in ["live5", "live8", "now1"] {
            assert_eq!(start_page(&v, &read(name)?), None, "{name}");
        }
        Ok(())
    }
}
