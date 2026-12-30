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
        "gold_chain/hp_quote",
        "gold_chain/mp_quote",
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
    hit(v, f, "mail_icon", area).or_else(|| hit(v, f, "mail_badge", area))
}

fn menu_visible(v: &Templates, f: &Frame) -> bool {
    hit(v, f, "menu_close", (0, 86, 1820, 1920)).is_some()
        && hit(v, f, "menu_exit", (980, 1080, 1810, 1920)).is_some()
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

    fn dungeon(&self, root: &Path) -> Result<()> {
        if crate::gold_test::inside_dungeon(self.s.v, &self.s.ensure_landscape()?) {
            self.until(
                5,
                "ยืนยันสนามดันทอง",
                |v, f| crate::gold_test::inside_dungeon(v, f).then_some(()),
            )?;
            self.s.say("ดันทองต่อเนื่อง -> อยู่ในดันทองแล้ว ทำรอบเดิมต่อ");
        } else {
            self.field()?;
            crate::supply::before_dungeon(root, self.s, self.stop)?;
            self.check()?;
            self.fire_sweep()?;
        }
        self.check()?;
        let cleared = crate::gold_test::run(
            root, self.s, false, 9.0, false, false, false, false, false, true, true, None,
            self.stop,
        )?;
        self.check()?;
        ensure!(cleared == 1, "ยังไม่ยืนยันว่าพิชิตดันทองสำเร็จ");
        self.field()
    }
}

pub fn run(root: &Path, s: &Screen, stop: Option<&Path>, resume_next: bool) -> Result<u64> {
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
        }
        loop {
            flow.check()?;
            s.say(format!("ดันทองต่อเนื่อง -> เริ่มตัวละครลำดับที่ {}", completed + 1));
            flow.dungeon(root)?;
            mail::collect(&flow)?;
            vault::deposit(&flow)?;
            completed += 1;
            if report_progress {
                println!("{PROGRESS_PREFIX}{completed}");
            }
            s.say(format!(
                "ดันทองต่อเนื่อง -> รับรางวัลและฝากเงินครบ {completed} ตัวละคร"
            ));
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
