mod target;

use crate::{
    frame::Frame,
    game::{color_ratio, event_popup_close, red, wait, Screen, PACKAGE},
    vision::{crop, Point, Region, Templates},
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const LIVES: Region = (241, 279, 1182, 1213);

#[derive(Clone, Copy, Debug, serde::Serialize)]
struct Controls {
    center: Point,
    radius: i32,
    attacks: [Point; 2],
}

impl Controls {
    fn destination(self, direction: i32) -> Point {
        // The MuMu keymap radius can be only 46. The on-screen stick
        // travels ~105 px. Keep custom stick layouts within their own radius.
        let (x, y) = self.center;
        let travel = if (x - 192).abs() <= 35 && (y - 888).abs() <= 35 {
            self.radius.max(105)
        } else {
            self.radius
        };
        (x + direction * travel, y)
    }

    fn load() -> Result<Self> {
        let appdata =
            std::path::PathBuf::from(std::env::var_os("APPDATA").context("ไม่พบ APPDATA")?);
        let root = ["MuMuPlayerGlobal", "MuMuPlayer"]
            .iter()
            .map(|name| appdata.join("Netease").join(name).join("data/keymapConfig"))
            .find(|path| path.join(format!("{PACKAGE}.json")).is_file())
            .context("ไม่พบโปรไฟล์ Key Mapping ของเกมในเครื่องนี้")?;
        let index: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join(format!("{PACKAGE}.json")))
                .context("อ่านไฟล์รายการ Key Mapping ไม่ได้")?,
        )?;
        let current = index["Current"]
            .as_object()
            .context("ไม่พบ Key Mapping ปัจจุบัน")?;
        let config = current.values().next().context("ไม่พบ Key Mapping ปัจจุบัน")?;
        let path = config["path"].as_str().context("ไม่พบไฟล์ Key Mapping")?;
        // An exported profile can have an absolute path from a different PC.
        // Prefer the matching local file next to the profile index.
        let path = Path::new(path);
        let scheme_path = path
            .file_name()
            .map(|name| root.join(name))
            .filter(|candidate| candidate.is_file())
            .unwrap_or_else(|| path.to_path_buf());
        let scheme: serde_json::Value = serde_json::from_slice(
            &std::fs::read(scheme_path).context("อ่านไฟล์ Active Key Mapping ไม่ได้")?,
        )?;
        let mappings = scheme["keymaps"]
            .as_array()
            .context("ไม่พบ Key Mapping ใน MuMu")?;
        let point = |mapping: &serde_json::Value| -> Result<Point> {
            let position = &mapping["rel_work_position"];
            let x = position["rel_x"].as_f64().context("ไม่มีพิกัด X")?;
            let y = position["rel_y"].as_f64().context("ไม่มีพิกัด Y")?;
            ensure!(
                (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y),
                "พิกัด Key Mapping ผิดปกติ"
            );
            Ok(((x * 1920.0).round() as i32, (y * 1080.0).round() as i32))
        };
        let joystick = mappings
            .iter()
            .find(|m| {
                m["type"] == "Swipehold"
                    && m["top_key"]["text"] == "W"
                    && m["left_key"]["text"] == "A"
                    && m["bottom_key"]["text"] == "S"
                    && m["right_key"]["text"] == "D"
            })
            .context("Active Key Mapping ไม่มีจอย WASD")?;
        let attack = |key: &str| -> Result<Point> {
            let mapping = mappings
                .iter()
                .find(|m| m["type"] == "Click" && m["key"]["text"] == key)
                .with_context(|| format!("Active Key Mapping ไม่มีปุ่ม {key}"))?;
            point(mapping)
        };
        let center = point(joystick)?;
        let radius =
            (joystick["rel_radius"].as_f64().context("ไม่มีรัศมีจอย")? * 1920.0).round() as i32;
        ensure!(
            radius > 0
                && center.0 - radius >= 0
                && center.0 + radius < 1920
                && center.1 - radius >= 0
                && center.1 + radius < 1080,
            "รัศมีจอยผิดปกติ"
        );
        Ok(Self {
            center,
            radius,
            attacks: [attack("F")?, attack("G")?],
        })
    }

    fn from_native(v: &Templates, frame: &Frame) -> Option<Self> {
        if !crate::game::landscape(frame) {
            return None;
        }
        // These landmarks and offsets were measured at 1920×1080 from the
        // actual arena capture and the tested Native Touch WASD/F/G layout.
        // The joystick and jump arrow are independent of the skill artwork.
        let center = v.find(frame, "battle/joystick", (810, 970, 100, 285), 0.80, true)?;
        let jump = v.find(
            frame,
            "battle/jump_arrow",
            (830, 962, 1795, 1920),
            0.86,
            true,
        )?;
        if (center.0 - 193).abs() > 35
            || (center.1 - 889).abs() > 35
            || (jump.0 - 1854).abs() > 25
            || (jump.1 - 894).abs() > 25
        {
            return None;
        }
        Some(Self {
            center,
            radius: 46,
            attacks: [(jump.0 - 212, jump.1 - 100), (jump.0 - 109, jump.1 - 99)],
        })
    }
}

#[derive(Default)]
struct Patrol {
    direction: i32,
    remaining: u8,
    step: u32,
    next_jump: u32,
}

impl Patrol {
    // Each pulse releases both contacts and checks a fresh screenshot.
    // A sighting can turn us immediately, but cannot pin us against a wall.
    fn advance(&mut self, target: Option<i32>) -> (i32, bool) {
        let mut jump = false;
        if self.direction == 0 {
            self.direction = target.unwrap_or_else(|| if fastrand::bool() { 1 } else { -1 });
            self.remaining = fastrand::u8(3..=6);
            self.next_jump = self.step + fastrand::u32(3..=6);
        } else if self.remaining == 0 || target.is_some_and(|d| d != self.direction) {
            self.direction = -self.direction;
            self.remaining = fastrand::u8(3..=6);
        }
        if self.step >= self.next_jump && target.is_none() {
            jump = true;
            self.next_jump = self.step + fastrand::u32(6..=10);
        }
        self.remaining -= 1;
        self.step += 1;
        (self.direction, jump)
    }
}

fn basic_attack(v: &Templates, f: &Frame) -> Option<Point> {
    v.find(f, "battle/attack", (955, 1055, 1695, 1797), 0.84, true)
}

fn hop(v: &Templates, f: &Frame) -> Option<Point> {
    v.find(f, "gold/field_jump", (947, 1066, 1780, 1916), 0.90, true)
}

fn has_hp(v: &Templates, f: &Frame) -> bool {
    color_ratio(v, f, (20, 37, 80, 300), |p| red(p, 130, 130)) >= 0.035
}

// Empty skill slots are a white plus over a translucent background.
// Only use the extra slots on the verified default layout with filled artwork.
fn equipped(v: &Templates, f: &Frame, (x, y): Point) -> bool {
    let icon = (y - 35, y + 35, x - 35, x + 35);
    let colored = color_ratio(v, f, icon, |p| p[1] >= 98 && p[2] >= 120);
    if colored < 0.28 {
        return false;
    }
    let white = |p: &[u8]| p[1] < 50 && p[2] > 180;
    color_ratio(v, f, (y - 5, y + 5, x - 23, x + 23), white) < 0.80
        || color_ratio(v, f, (y - 23, y + 23, x - 5, x + 5), white) < 0.80
}

fn attacks(v: &Templates, f: &Frame, c: Controls, step: u32, jump: bool) -> Vec<Point> {
    let mut taps = Vec::with_capacity(3);
    if let Some(p) = jump.then(|| hop(v, f)).flatten() {
        taps.push(p);
    }
    let [first, second] = c.attacks;
    let basic = basic_attack(v, f);
    let default_layout = (first.0 - 1642).abs() < 25
        && (first.1 - 794).abs() < 25
        && (second.0 - 1745).abs() < 25
        && (second.1 - 795).abs() < 25;
    let extra = match step % 6 {
        1 => Some((1531, 793)),
        4 => Some((1640, 895)),
        _ => None,
    };
    if let Some(p) = extra.filter(|&p| default_layout && basic.is_some() && equipped(v, f, p)) {
        taps.push(p);
    }
    // Alternate the lead skill so the second one is not always lost to cast lock.
    taps.push(if step % 2 == 0 { first } else { second });
    if taps.len() < 2 {
        taps.push(basic.filter(|_| step % 3 == 0).unwrap_or(if step % 2 == 0 {
            second
        } else {
            first
        }));
    }
    taps
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Detect,
    Menu,
    Arena,
    BattleMode,
    Queue,
    Loading,
    Countdown,
    LocateControls,
    Fighting,
    Respawn,
    Transition,
    Result,
    Return,
}

fn find(v: &Templates, f: &Frame, name: &str, region: Region, threshold: f32) -> Option<Point> {
    v.find(f, &format!("battle/{name}"), region, threshold, true)
}

fn field(v: &Templates, f: &Frame) -> bool {
    find(v, f, "lives_label", (175, 240, 1080, 1310), 0.88).is_some()
        && (find(v, f, "time", (85, 140, 815, 980), 0.80).is_some()
            || find(v, f, "score_label", (175, 240, 845, 1075), 0.88).is_some())
}

fn combat_hud(v: &Templates, f: &Frame, live: Option<u8>) -> bool {
    // READY can last more than eleven seconds. The cards already exist,
    // but they show dashes and the skill panel is still hidden.
    live.is_some_and(|n| n > 0)
        && (basic_attack(v, f).is_some()
            || hop(v, f).is_some()
            || find(v, f, "time", (85, 140, 815, 980), 0.80).is_some())
}

fn life(v: &Templates, f: &Frame) -> Option<u8> {
    let mut scores = (0..=3)
        .filter_map(|n| {
            let t = v.get(&format!("battle/life_{n}"))?;
            let (score, _) = v.best(f, t, LIVES, true)?;
            Some((score, n))
        })
        .collect::<Vec<_>>();
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));
    let &(score, number) = scores.first()?;
    (score >= 0.90 && scores.get(1).is_none_or(|other| score - other.0 >= 0.07)).then_some(number)
}

fn result(v: &Templates, f: &Frame) -> bool {
    find(v, f, "result_title", (300, 400, 405, 900), 0.90).is_some()
        || find(v, f, "lose", (220, 365, 1420, 1740), 0.88).is_some()
        || find(v, f, "win", (220, 365, 1420, 1740), 0.88).is_some()
}

fn confirmation(v: &Templates, f: &Frame) -> Option<Point> {
    let area = (720, 840, 1400, 1730);
    // The colored result panel can appear later than the ranking table.
    // Do not tap an isolated button, or tap before the panel is visible.
    find(v, f, "result_title", (300, 400, 405, 900), 0.90)?;
    if let Some(p) = v.find(f, "battle/result_confirm", area, 0.90, false) {
        return Some(p);
    }
    find(v, f, "win", (220, 365, 1420, 1740), 0.90)?;
    v.find(f, "battle/result_confirm_win", area, 0.94, false)
}

fn closed_message(v: &Templates, f: &Frame) -> bool {
    find(v, f, "closed_message", (460, 560, 700, 1220), 0.90).is_some()
}

fn queue(v: &Templates, f: &Frame, mode_title: bool) -> bool {
    find(v, f, "matching", (630, 700, 920, 1100), 0.88).is_some()
        || (mode_title && find(v, f, "cancel_queue", (990, 1080, 1640, 1910), 0.90).is_some())
}

fn home(v: &Templates, f: &Frame) -> bool {
    find(v, f, "menu", (0, 90, 1830, 1915), 0.90).is_some()
        && v.find(f, "launch/ingame_menu", (0, 120, 1700, 1920), 0.87, true)
            .is_some()
}

fn timer_zero(v: &Templates, f: &Frame) -> bool {
    // Real 540p glyphs differ from 1080p glyphs reduced by the renderer.
    // Compare all four digits against the same reference, never the full
    // label (which accepts 00:50) or a mixture of the two sets.
    let matches = |key: &str, threshold: f32| {
        v.get(key).is_some_and(|template| {
            [(4, 18), (20, 36), (44, 59), (59, 77)]
                .iter()
                .all(|&(x1, x2)| {
                    let digit = crop(template, (0, 29, x1, x2));
                    v.best(f, &digit, (98, 127, 987 + x1, 987 + x2), true)
                        .is_some_and(|(score, _)| score >= threshold)
                })
        })
    };
    (v.half_ui() && matches("battle/time_zero_native", 0.98)) || matches("battle/time_zero", 0.95)
}

pub fn inspect(v: &Templates, f: &Frame) -> serde_json::Value {
    let mode = find(v, f, "title", (0, 118, 110, 550), 0.90).is_some();
    let in_field = field(v, f);
    let finished = result(v, f);
    let zero = timer_zero(v, f);
    let live = life(v, f);
    let hp = has_hp(v, f);
    let ready = in_field && !finished && !zero && hp && combat_hud(v, f, live);
    serde_json::json!({
        "menu": find(v, f, "menu", (0, 90, 1830, 1915), 0.90),
        "home": home(v, f),
        "arena_button": find(v, f, "arena_button", (570, 700, 1790, 1910), 0.82),
        "mode_title": mode,
        "start": v.find(f, "battle/start", (990, 1080, 1640, 1915), 0.92, false),
        "queue": queue(v, f, mode),
        "field": in_field,
        "life": live,
        "timer_zero": zero,
        "hp_visible": hp,
        "ready": ready,
        "target": ready.then(|| target::direction(f)).flatten(),
        "basic_attack": basic_attack(v, f),
        "hop": hop(v, f),
        "extra_slots": [equipped(v, f, (1531,793)), equipped(v, f, (1640,895))],
        "result": finished,
        "confirm": confirmation(v, f),
        "closed": closed_message(v, f),
        "native_controls": Controls::from_native(v, f),
    })
}

fn evidence(root: &Path, s: &Screen, f: &Frame, name: &str) -> Result<()> {
    let folder = root.join("shots").join("battle");
    std::fs::create_dir_all(&folder)?;
    f.save_png(&folder.join(format!("{}_{}.png", s.device.info.index, name)))
}

fn change(s: &Screen, state: &mut State, since: &mut Instant, next: State) {
    if *state != next {
        *state = next;
        *since = Instant::now();
        s.say(format!("สงคราม -> {next:?}"));
    }
}

/// Drive the observed menu/queue/arena states with Native capture and touch only.
pub fn run(root: &Path, s: &Screen, rounds: i32, stop_file: Option<&Path>) -> Result<u64> {
    s.v.require(&[
        "battle/menu",
        "battle/arena_button",
        "battle/mode",
        "battle/title",
        "battle/start",
        "battle/matching",
        "battle/lives_label",
        "battle/life_0",
        "battle/life_1",
        "battle/life_2",
        "battle/life_3",
        "battle/time",
        "battle/time_zero",
        "battle/result_title",
        "battle/lose",
        "battle/win",
        "battle/result_confirm_win",
        "battle/result_confirm",
        "battle/closed_message",
        "battle/closed_confirm",
        "battle/joystick",
        "battle/jump_arrow",
    ])?;
    let configured_controls = match Controls::load() {
        Ok(controls) => {
            s.say(format!(
                "สงคราม -> Native Touch จาก Key Mapping: จอย {:?} รัศมี {}, สกิล {:?}",
                controls.center, controls.radius, controls.attacks
            ));
            Some(controls)
        }
        Err(error) => {
            s.say(format!(
                "สงคราม -> {error:#}; จะตรวจตำแหน่งจอยและสกิลจากภาพ Native ในสนาม"
            ));
            None
        }
    };
    let mut controls = configured_controls;
    let mut state = State::Detect;
    let mut since = Instant::now();
    let mut last_action = Instant::now() - Duration::from_secs(10);
    let mut queued: Option<Instant> = None;
    let mut started: Option<Instant> = None;
    let mut field_since: Option<Instant> = None;
    let mut last_life: Option<u8> = None;
    let mut life_changes = 0;
    let mut respawn_until = Instant::now();
    let mut completed = 0;
    let mut captures_failed = 0;
    let mut last_evidence = Instant::now() - Duration::from_secs(20);
    let mut patrol = Patrol::default();
    let mut saw_result = false;
    let mut last_confirm: Option<Instant> = None;
    loop {
        if stop_file.is_some_and(Path::exists) {
            return Ok(completed);
        }
        let f = match s.shot() {
            Ok(f) if crate::game::landscape(&f) => {
                captures_failed = 0;
                f
            }
            Ok(_) => bail!("สงครามรองรับภาพ 1920×1080 หรือ 960×540"),
            Err(e) => {
                captures_failed += 1;
                if captures_failed >= 5 {
                    return Err(e);
                }
                s.say(format!("สงคราม -> จับภาพไม่ได้ ({e}) รอลองใหม่"));
                let _ = s.device.close();
                wait(0.7);
                continue;
            }
        };
        if s.rejoin_if_needed(&f, stop_file)? {
            if crate::game::stopped(stop_file) {
                return Ok(completed);
            }
            queued = None;
            started = None;
            field_since = None;
            last_life = None;
            life_changes = 0;
            saw_result = false;
            last_confirm = None;
            controls = configured_controls;
            respawn_until = Instant::now();
            state = State::Detect;
            since = Instant::now();
            s.say("สงคราม -> รีจอยแล้ว ตรวจสถานะสนามและทำงานต่อ");
            continue;
        }
        let now = Instant::now();
        let mode_title = find(s.v, &f, "title", (0, 118, 110, 550), 0.90).is_some();
        let home = home(s.v, &f);
        let queue = queue(s.v, &f, mode_title);
        let in_field = field(s.v, &f);

        if mode_title && closed_message(s.v, &f) {
            evidence(root, s, &f, "closed")?;
            let p =
                s.v.find(
                    &f,
                    "battle/closed_confirm",
                    (660, 760, 810, 1105),
                    0.90,
                    false,
                )
                .context("พบข้อความสงครามยังไม่เปิด แต่ไม่พบปุ่มยืนยัน")?;
            s.tap(p)?;
            ensure!(
                s.poll(2.0, 0.15, |f| (!closed_message(s.v, f)).then_some(()))?
                    .is_some(),
                "ข้อความสงครามยังไม่เปิดยังค้าง"
            );
            s.say("สงคราม -> โหมดการต่อสู้ตะลุมบอนยังไม่เปิด จบการทำงาน");
            return Ok(completed);
        }

        if result(s.v, &f) {
            if !saw_result {
                evidence(root, s, &f, "result")?;
                saw_result = true;
            }
            change(s, &mut state, &mut since, State::Result);
            if last_confirm.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
                if let Some(p) = confirmation(s.v, &f) {
                    if stop_file.is_some_and(Path::exists) {
                        return Ok(completed);
                    }
                    s.tap(p)?;
                    last_confirm = Some(Instant::now());
                    s.say(format!("สงคราม -> กดยืนยันผลที่ {p:?}"));
                    let _ = evidence(root, s, &f, "result_ready");
                }
            }
            if since.elapsed() > Duration::from_secs(45) {
                bail!("หน้าผลสงครามค้าง");
            }
            wait(0.25);
            continue;
        }
        if in_field {
            let first = field_since.is_none();
            let first_seen = *field_since.get_or_insert(now);
            queued = None;
            if first {
                evidence(root, s, &f, "field")?;
            }
            if timer_zero(s.v, &f) || saw_result {
                change(s, &mut state, &mut since, State::Result);
                if since.elapsed() > Duration::from_secs(45) {
                    bail!("เวลาสงครามหมด แต่ยังไม่พบผล");
                }
                wait(0.25);
                continue;
            }
            let live = life(s.v, &f);
            if let Some(number) = live {
                if last_life.is_some_and(|old| number < old) {
                    life_changes += 1;
                    if life_changes <= 8 {
                        evidence(root, s, &f, &format!("life_change_{life_changes}"))?;
                    }
                    respawn_until = now + Duration::from_secs(2);
                    s.say(format!("สงคราม -> เหลือ {number} ชีวิต"));
                }
                last_life = Some(number);
            }
            if last_life == Some(0) {
                change(s, &mut state, &mut since, State::Result);
                if since.elapsed() > Duration::from_secs(45) {
                    bail!("ชีวิตหมด แต่ยังไม่พบผลสงคราม");
                }
                wait(0.3);
                continue;
            }
            if !combat_hud(s.v, &f, live) {
                change(s, &mut state, &mut since, State::Countdown);
                if first_seen.elapsed() > Duration::from_secs(30)
                    && since.elapsed() > Duration::from_secs(20)
                {
                    evidence(root, s, &f, "unknown_hud")?;
                    bail!("ไม่พบชีวิตและปุ่มต่อสู้ในสนาม");
                }
                wait(0.20);
                continue;
            }
            if now < respawn_until || !has_hp(s.v, &f) {
                change(s, &mut state, &mut since, State::Respawn);
                if since.elapsed() > Duration::from_secs(20) {
                    bail!("รอเกิดใหม่เกินเวลา");
                }
                wait(0.3);
                continue;
            }
            let battle_start = *started.get_or_insert(now);
            if battle_start.elapsed() > Duration::from_secs(230) {
                bail!("หมดเวลาเฝ้าสนาม ยังไม่เห็นหน้าผล");
            }
            let active_controls = if let Some(controls) = controls {
                controls
            } else if let Some(found) = Controls::from_native(s.v, &f) {
                controls = Some(found);
                s.say(format!(
                    "สงคราม -> พบจอยและช่องสกิลจากภาพ Native: {:?}, {:?}",
                    found.center, found.attacks
                ));
                found
            } else {
                change(s, &mut state, &mut since, State::LocateControls);
                if since.elapsed() > Duration::from_secs(15) {
                    evidence(root, s, &f, "unknown_controls")?;
                    bail!("ไม่พบจอยและปุ่มกระโดดตามตำแหน่งสนามที่ตรวจสอบแล้ว");
                }
                wait(0.25);
                continue;
            };
            if state != State::Fighting {
                patrol = Patrol::default();
            }
            change(s, &mut state, &mut since, State::Fighting);
            let target = target::direction(&f);
            let (direction, jump) = patrol.advance(target);
            let taps = attacks(s.v, &f, active_controls, patrol.step, jump);
            if stop_file.is_some_and(Path::exists) {
                return Ok(completed);
            }
            s.device.move_and_attack(
                active_controls.center,
                active_controls.destination(direction),
                &taps,
                Duration::from_millis(fastrand::u64(320..=490)),
            )?;
            if last_evidence.elapsed() > Duration::from_secs(12) {
                evidence(root, s, &f, "fighting")?;
                let side = if direction < 0 {
                    "ซ้าย"
                } else {
                    "ขวา"
                };
                let action = if target == Some(direction) {
                    "เข้าหาคู่ต่อสู้"
                } else {
                    "เดิน"
                };
                s.say(format!(
                    "สงคราม -> {action}{side}พร้อมโจมตี {taps:?} (ชีวิต {live:?})"
                ));
                last_evidence = now;
            }
            continue;
        }
        let arena = s.seen(&f, "quest/arena_page_title", (0, 115, 70, 350), 0.88);
        if (mode_title || home || arena || queue) && (field_since.is_some() || saw_result) {
            completed += 1;
            s.say(format!("สงคราม -> จบรอบ {completed}"));
            if rounds > 0 && completed >= rounds as u64 {
                return Ok(completed);
            }
            started = None;
            field_since = None;
            queued = None;
            respawn_until = now;
            last_life = None;
            life_changes = 0;
            saw_result = false;
            last_confirm = None;
            controls = configured_controls;
            change(s, &mut state, &mut since, State::Return);
            // Re-read after the result transition. The green button can be
            // temporarily dim or the game may already be queuing again.
            last_action = now;
            last_evidence = now - Duration::from_secs(20);
            wait(0.3);
            continue;
        }
        if queue {
            let queue_start = *queued.get_or_insert(now);
            if state != State::Queue {
                evidence(root, s, &f, "queue")?;
            }
            change(s, &mut state, &mut since, State::Queue);
            if queue_start.elapsed() > Duration::from_secs(330) {
                bail!("รอจับคู่เกินเวลา");
            }
            wait(0.5);
            continue;
        }
        if field_since.is_some() || saw_result {
            // Never navigate an unknown overlay while an arena round may still be active.
            change(s, &mut state, &mut since, State::Transition);
            if since.elapsed() > Duration::from_secs(45) {
                evidence(root, s, &f, "unknown_result")?;
                bail!("ไม่รู้จักหน้าจอหลังสนาม");
            }
            if last_evidence.elapsed() > Duration::from_secs(2) {
                evidence(root, s, &f, "pending_result")?;
                last_evidence = now;
            }
            wait(0.25);
            continue;
        }
        if let Some(q) = queued {
            if q.elapsed() > Duration::from_secs(330) {
                bail!("หมดเวลารอจับคู่");
            }
            change(s, &mut state, &mut since, State::Loading);
            if mode_title
                && since.elapsed() > Duration::from_secs(8)
                && s.seen(&f, "battle/start", (990, 1080, 1640, 1915), 0.92)
            {
                bail!("การจับคู่สิ้นสุดโดยไม่เข้าสนาม");
            }
            if since.elapsed() > Duration::from_secs(40) {
                evidence(root, s, &f, "unknown_loading")?;
                bail!("รอเข้าสนามเกินเวลา");
            }
            wait(0.3);
            continue;
        }
        if last_action.elapsed() < Duration::from_millis(900) {
            wait(0.2);
            continue;
        }
        let action = if let Some(p) = event_popup_close(s.v, &f) {
            Some((p, false))
        } else if mode_title {
            change(s, &mut state, &mut since, State::BattleMode);
            find(s.v, &f, "start", (990, 1080, 1640, 1915), 0.92).map(|p| (p, true))
        } else if arena {
            change(s, &mut state, &mut since, State::Arena);
            find(s.v, &f, "mode", (840, 935, 1200, 1700), 0.90).map(|p| (p, false))
        } else if let Some(p) = find(s.v, &f, "arena_button", (570, 700, 1790, 1910), 0.82) {
            change(s, &mut state, &mut since, State::Menu);
            Some((p, false))
        } else {
            change(s, &mut state, &mut since, State::Detect);
            find(s.v, &f, "menu", (0, 90, 1830, 1915), 0.90).map(|p| (p, false))
        };
        if let Some((p, start)) = action {
            if since.elapsed() > Duration::from_secs(15) {
                evidence(root, s, &f, "stalled_navigation")?;
                bail!("เมนูสงครามไม่เปลี่ยน");
            }
            // The green start button must be present in color as well as shape.
            if start
                && (!s.seen(&f, "battle/start", (990, 1080, 1640, 1915), 0.92)
                    || color_ratio(s.v, &f, (1007, 1059, 1672, 1886), |p| {
                        (35..=90).contains(&p[0]) && p[1] >= 80 && p[2] >= 100
                    }) < 0.40)
            {
                if since.elapsed() < Duration::from_secs(6) {
                    wait(0.3);
                    continue;
                }
                s.say("สงคราม -> ปุ่มเริ่มจับคู่ไม่พร้อมใช้งาน (ตรวจรอบกิจกรรม)");
                return Ok(completed);
            }
            s.tap(p)?;
            last_action = Instant::now();
            if start {
                queued = Some(last_action);
                s.say("สงคราม -> เริ่มจับคู่");
            }
        } else if since.elapsed() > Duration::from_secs(15) {
            evidence(root, s, &f, "unknown_navigation")?;
            bail!("ไม่พบปุ่มหรือสถานะสงครามที่รู้จัก");
        }
        wait(0.25);
    }
}

fn parse_point(value: &str) -> Result<Point> {
    let (x, y) = value.split_once(',').context("ระบุพิกัด X,Y")?;
    Ok((x.parse()?, y.parse()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(f: &mut Frame, patch: &Frame, x: usize, y: usize) {
        let stride = f.width as usize * 3;
        for (dy, row) in patch.bgr.chunks_exact(patch.width as usize * 3).enumerate() {
            let start = (y + dy) * stride + x * 3;
            f.bgr[start..start + row.len()].copy_from_slice(row);
        }
    }

    #[test]
    fn recognizes_reduced_hud_and_result_controls() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        // These are cropped from normalized frames captured on a 960x540 device.
        let sample = |name: &str| {
            v.decode_image(&root.join(format!("tests/fixtures/battle_540/{name}.png")))
        };
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        };
        assert!(!field(&v, &f));
        stamp(&mut f, &sample("ready")?, 815, 85);
        assert!(field(&v, &f));
        assert!(!combat_hud(&v, &f, life(&v, &f)));
        stamp(&mut f, &sample("active")?, 815, 85);
        assert!(field(&v, &f));
        assert_eq!(life(&v, &f), Some(3));
        assert!(combat_hud(&v, &f, life(&v, &f)));
        assert!(!timer_zero(&v, &f));
        stamp(&mut f, &sample("one_second")?, 987, 98);
        assert!(!timer_zero(&v, &f));
        stamp(&mut f, v.get("battle/time_zero_native").unwrap(), 987, 98);
        assert!(timer_zero(&v, &f));
        assert!(confirmation(&v, &f).is_none());
        stamp(&mut f, &sample("confirm")?, 1400, 720);
        assert!(confirmation(&v, &f).is_none());
        stamp(&mut f, &sample("ranking")?, 405, 300);
        assert!(result(&v, &f));
        assert_eq!(confirmation(&v, &f), Some((1570, 779)));
        stamp(&mut f, &sample("blue_button")?, 1400, 720);
        assert!(confirmation(&v, &f).is_none());
        stamp(&mut f, &sample("win_banner")?, 1420, 220);
        assert_eq!(confirmation(&v, &f), Some((1568, 779)));
        Ok(())
    }

    #[test]
    fn bounded_patrol_and_joystick() {
        let controls = Controls {
            center: (193, 889),
            radius: 46,
            attacks: [(1642, 794), (1745, 795)],
        };
        assert_eq!(controls.destination(-1), (88, 889));
        assert_eq!(controls.destination(1), (298, 889));
        let custom = Controls {
            center: (52, 812),
            ..controls
        };
        assert_eq!(custom.destination(-1), (6, 812));
        let mut patrol = Patrol::default();
        assert_eq!(patrol.advance(Some(-1)), (-1, false));
        assert_eq!(patrol.advance(Some(1)), (1, false));
        assert!((0..6).any(|_| patrol.advance(Some(1)).0 == -1));
        assert!((0..10).any(|_| patrol.advance(None).1));
    }
}

/// Explicit calibration command for Native touch. Coordinates must come from a live capture.
pub fn probe(root: &Path, s: &Screen, args: &[String]) -> Result<u64> {
    let frame = s.ensure_landscape()?;
    let valid =
        |(x, y): Point| x >= 0 && y >= 0 && x < frame.width as i32 && y < frame.height as i32;
    if let Some(value) = crate::value(args, "--tap") {
        let point = parse_point(value)?;
        ensure!(valid(point), "พิกัดอยู่นอกภาพ");
        s.tap(point)?;
    } else if let Some(value) = crate::value(args, "--combo") {
        let points = value
            .split(':')
            .map(parse_point)
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            points.len() >= 3 && points.iter().copied().all(valid),
            "ระบุจอยต้น:จอยปลาย:โจมตี[:โจมตี]"
        );
        let hold = crate::value(args, "--hold-ms")
            .map(str::parse::<u64>)
            .transpose()?
            .unwrap_or(250);
        ensure!(hold <= 2000, "เวลาแตะค้างสูงสุด 2000 ms");
        s.device.move_and_attack(
            points[0],
            points[1],
            &points[2..],
            Duration::from_millis(hold),
        )?;
        s.say("Native finger touch: เดินพร้อมโจมตีและปล่อยครบ");
    } else {
        anyhow::bail!("ระบุ --tap X,Y หรือ --combo X,Y:X,Y:X,Y");
    }
    wait(0.5);
    let path = root
        .join("shots")
        .join(format!("battle_probe_{}.png", s.device.info.index));
    std::fs::create_dir_all(path.parent().unwrap())?;
    s.shot()?.save_png(&path)?;
    s.say(format!("ภาพหลังทดสอบ Native -> {}", path.display()));
    Ok(1)
}
