//! The RGS email form is a separate Android activity, not a generic game dialog.
use super::{landscape, stopped, wait, Frame, LoginStage, Point, Screen, Templates};
use crate::accounts::{self, Account};
use crate::mumu::login_focus::{Field, Guard};
use anyhow::{ensure, Context, Result};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const EMAIL: Point = (772, 357);
const PASSWORD: Point = (772, 483);
const LOGIN: Point = (960, 681);

// Restrict matching to the calibrated control. Normalized correlation alone
// would also accept a page dimmed by a modal, so check its brightness too.
fn control(v: &Templates, f: &Frame, name: &str, x: i32, y: i32) -> bool {
    let Some(t) = v.get(name) else { return false };
    let (w, h) = (t.width as i32, t.height as i32);
    let Some((cx, cy)) = v.find(f, name, (y - 8, y + h + 8, x - 8, x + w + 8), 0.89, false) else {
        return false;
    };
    let (left, top) = (cx - w / 2, cy - h / 2);
    let mut delta = 0u32;
    let mut count = 0;
    for row in (0..h).step_by(3) {
        for col in (0..w).step_by(3) {
            let i = ((top + row) * f.width as i32 + left + col) as usize * 3;
            let j = (row * w + col) as usize * 3;
            for ch in 0..3 {
                delta += u32::from(f.bgr[i + ch].abs_diff(t.bgr[j + ch]));
                count += 1;
            }
        }
    }
    delta < count * 15
}

pub(super) fn detect(v: &Templates, f: &Frame) -> Option<(LoginStage, Option<Point>)> {
    if !landscape(f) {
        return None;
    }
    // Cheap colour gates keep the checks off the hot path on field frames.
    let green = |x: usize, y: usize| {
        let i = (1920 * y + x) * 3;
        f.bgr[i + 1] > 110 && f.bgr[i + 1].saturating_sub(f.bgr[i + 2]) > 60
    };
    if green(714, 533)
        && control(v, f, "launch/account_provider", 678, 523)
        && control(v, f, "launch/account_method", 795, 164)
    {
        return Some((LoginStage::AccountMethod, Some((975, 561))));
    }
    if green(1010, 483)
        && control(v, f, "launch/account_id_option", 1109, 476)
        && control(v, f, "launch/account_rgs", 824, 219)
    {
        return Some((LoginStage::RgsChoice, Some((1240, 498))));
    }
    if green(720, 681)
        && control(v, f, "launch/account_submit", 897, 654)
        && control(v, f, "launch/account_active", 1134, 207)
        && control(v, f, "launch/account_rgs", 394, 206)
    {
        return Some((LoginStage::RgsForm, Some(LOGIN)));
    }
    None
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Form {
    Empty,
    EmailOnly,
    Filled,
}

fn form(v: &Templates, f: &Frame) -> Option<Form> {
    if detect(v, f)?.0 != LoginStage::RgsForm || !control(v, f, "launch/account_hidden", 1461, 456)
    {
        return None;
    }
    let email = control(v, f, "launch/account_email", 457, 332);
    let password = control(v, f, "launch/account_pass", 457, 457);
    // A missing placeholder doesn't imply text. Look for the bright strokes of
    // the typed address and the dots inside the masked field (skip the caret).
    let ink = |y: usize| {
        (y - 17..=y + 17)
            .map(|row| {
                let start = (row * 1920 + 470) * 3;
                f.bgr[start..start + 978 * 3]
                    .chunks_exact(3)
                    .filter(|p| p[0] > 135 && p[1] > 135 && p[2] > 135)
                    .count()
            })
            .sum::<usize>()
    };
    match (email, password) {
        (true, true) => Some(Form::Empty),
        (false, true) if ink(357) > 95 => Some(Form::EmailOnly),
        (false, false) if ink(357) > 95 && ink(483) > 65 => Some(Form::Filled),
        _ => None,
    }
}

fn authorize(
    s: &Screen,
    stop: Option<&Path>,
    guard: &Guard,
    field: Field,
    before: Form,
    after: Form,
    value: &str,
) -> Result<()> {
    ensure!(
        !stopped(stop) && form(s.v, &s.shot()?) == Some(before),
        "ฟอร์ม RGS ID เปลี่ยนไป"
    );
    s.tap(match field {
        Field::Email => EMAIL,
        Field::Password => PASSWORD,
    })?;
    wait(0.35);
    ensure!(
        form(s.v, &s.shot()?) == Some(before) && guard.matches(field, 0)? && !stopped(stop),
        "ยืนยันช่องกรอก RGS ID ไม่ได้ งดกรอกข้อมูล"
    );
    s.device.input_text(value)?;
    let end = Instant::now() + Duration::from_secs(4);
    while !stopped(stop) && Instant::now() < end {
        wait(0.25);
        if form(s.v, &s.shot()?) == Some(after)
            && guard.matches(field, value.encode_utf16().count())?
        {
            return Ok(());
        }
    }
    anyhow::bail!("ยืนยันการกรอกข้อมูลไม่ได้ โปรดตรวจฟอร์ม RGS ID")
}

fn fill(s: &Screen, stop: Option<&Path>, account: &Account, guard: &Guard) -> Result<()> {
    authorize(
        s,
        stop,
        guard,
        Field::Email,
        Form::Empty,
        Form::EmailOnly,
        &account.id,
    )?;
    authorize(
        s,
        stop,
        guard,
        Field::Password,
        Form::EmailOnly,
        Form::Filled,
        &account.password,
    )
}

// Mark account failures separately so the general 15s reconnect loop cannot
// start over with the same credentials after a validation or focus failure.
#[derive(Debug)]
pub(super) struct NeedsAttention;
impl std::fmt::Display for NeedsAttention {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("รีจอย -> กรุณาตรวจการล็อกอินจอนี้")
    }
}

fn enabled(index: i32) -> Result<(Account, [u32; 2])> {
    let pair =
        accounts::load_versioned(index)?.context("ยังไม่ได้บันทึกอีเมล RGS ID และรหัสผ่านในแท็บ บัญชีเกม")?;
    ensure!(pair.0.enabled, "ปิดการล็อกอินอัตโนมัติไว้ในแท็บ บัญชีเกม");
    Ok(pair)
}

const RETRY: Duration = Duration::from_secs(180);

fn pause(stop: Option<&Path>, seconds: f64) {
    let end = Instant::now() + Duration::from_secs_f64(seconds);
    while !stopped(stop) && Instant::now() < end {
        std::thread::sleep(
            (end.saturating_duration_since(Instant::now())).min(Duration::from_millis(200)),
        );
    }
}

// Keep only a short-lived fingerprint of bright glyphs, not a copy of the
// address or of the form. The dim blinking caret and focus border are excluded.
fn filled_stamp(v: &Templates, f: &Frame) -> Option<u64> {
    use std::hash::{DefaultHasher, Hasher};
    if form(v, f) != Some(Form::Filled) {
        return None;
    }
    let mut hash = DefaultHasher::new();
    for y in [357usize, 483] {
        for row in y - 16..y + 16 {
            let start = (row * 1920 + 465) * 3;
            for px in f.bgr[start..start + 975 * 3].chunks_exact(3) {
                hash.write_u8(u8::from(px.iter().all(|c| *c > 172)));
            }
        }
    }
    Some(hash.finish())
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Resume,
    Wait,
    Retry,
    Stop,
}

fn next(elapsed: Duration, progressed: bool, same_form: bool, cancelled: bool) -> Next {
    if cancelled {
        Next::Stop
    } else if progressed {
        Next::Resume
    } else if elapsed < RETRY {
        Next::Wait
    } else if same_form {
        Next::Retry
    } else {
        Next::Stop
    }
}

pub(super) fn handle(
    s: &Screen,
    stop: Option<&Path>,
    stage: LoginStage,
    point: Point,
) -> Result<()> {
    let index = s.device.info.index;
    let (account, version) = enabled(index)?;
    // Re-inspect a fresh frame before any tap, even when the first match was
    // the provider screen (which also has Google, Facebook and Guest buttons).
    pause(stop, 0.3);
    if stopped(stop) {
        return Ok(());
    }
    let frame = s.shot()?;
    if detect(s.v, &frame) != Some((stage, Some(point))) {
        return Ok(());
    }
    if stage != LoginStage::RgsForm {
        s.say(match stage {
            LoginStage::AccountMethod => "รีจอย -> เลือก Login",
            LoginStage::RgsChoice => "รีจอย -> เลือก Log in with RGS ID",
            _ => anyhow::bail!("ไม่ใช่หน้าบัญชีเกม"),
        });
        if !stopped(stop) {
            s.tap(point)?;
            pause(stop, 1.5);
        }
        return Ok(());
    }

    ensure!(
        form(s.v, &frame) == Some(Form::Empty),
        "ฟอร์มไม่ว่างหรือรหัสผ่านไม่ถูกซ่อน งดพิมพ์ทับ"
    );
    let guard = Guard::connect(&s.runtime.root, s.device)?;
    s.say("รีจอย -> ตรวจช่องอีเมลและรหัสผ่าน RGS ID");
    fill(s, stop, &account, &guard)?;
    drop(account);
    // Do not press while Android might still display the last typed character.
    pause(stop, 1.6);
    if stopped(stop) {
        return Ok(());
    }
    let stamp = filled_stamp(s.v, &s.shot()?).context("ข้อมูลในฟอร์ม RGS ID ไม่ครบ")?;
    let mut attempt = 0;
    while !stopped(stop) {
        ensure!(enabled(index)?.1 == version, "บัญชีจอนี้เปลี่ยนระหว่างรอ");
        ensure!(guard.ready()?, "หน้า RGS ID ไม่พร้อมหรือแจ้งข้อผิดพลาด งดกดซ้ำ");
        ensure!(
            filled_stamp(s.v, &s.shot()?) == Some(stamp),
            "ข้อมูลในช่องเปลี่ยนไป งดกด Log in"
        );
        if stopped(stop) {
            break;
        }
        s.tap(LOGIN)?;
        let submitted = Instant::now();
        attempt += 1;
        s.say(format!("รีจอย -> กด Log in ครั้งที่ {attempt} ตรวจผลเข้าเกม"));
        let mut reported = false;
        loop {
            pause(stop, if reported { 1.0 } else { 0.5 });
            if stopped(stop) {
                return Ok(());
            }
            let frame = s.shot()?;
            let stage = super::login_stage(s.v, &frame).map(|x| x.0);
            let progressed = match stage {
                Some(LoginStage::RgsForm) => false,
                Some(LoginStage::AccountMethod | LoginStage::RgsChoice) => {
                    anyhow::bail!("เกมย้อนกลับไปเลือกบัญชี กรุณาตรวจจอ")
                }
                Some(_) => true,
                None => {
                    super::loading_screen(s.v, &frame)
                        || s.in_field(&frame)
                        || super::event_popup_close(s.v, &frame).is_some()
                }
            };
            let elapsed = submitted.elapsed();
            let same =
                stage == Some(LoginStage::RgsForm) && filled_stamp(s.v, &frame) == Some(stamp);
            match next(elapsed, progressed, same, stopped(stop)) {
                Next::Resume => return Ok(()),
                Next::Retry => break,
                Next::Stop if stopped(stop) => return Ok(()),
                Next::Stop => anyhow::bail!("ไม่พบฟอร์มเดิม อาจต้องยืนยันตัวตนเพิ่ม"),
                Next::Wait => {}
            }
            if elapsed >= Duration::from_secs(6) && !reported && same {
                s.say("รีจอย -> ยังอยู่ที่ฟอร์มเดิม รอครบ 3 นาทีจากครั้งล่าสุดก่อนกด Log in อีกครั้ง โดยไม่กรอกซ้ำ");
                reported = true;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_keep_three_minute_spacing_until_the_game_advances() {
        let mut taps = vec![0];
        for sec in 1..=615 {
            let since = Duration::from_secs(sec - *taps.last().unwrap());
            // Transient notice, unchanged form, and finally a successful login.
            match next(since, sec == 615, since.as_secs() >= 5, false) {
                Next::Retry => taps.push(sec),
                Next::Resume => {
                    assert_eq!(sec, 615);
                    break;
                }
                Next::Wait => {}
                Next::Stop => panic!("unexpected stop"),
            }
        }
        assert_eq!(taps, [0, 180, 360, 540]);
        assert_eq!(next(RETRY, false, false, false), Next::Stop);
        assert_eq!(next(RETRY, false, true, true), Next::Stop);
        assert_eq!(next(RETRY, true, true, false), Next::Resume);
        assert_eq!(next(Duration::ZERO, true, false, false), Next::Resume);
        assert_eq!(
            next(Duration::from_millis(179999), false, true, false),
            Next::Wait
        );
    }

    fn put(f: &mut Frame, t: &Frame, x: usize, y: usize) {
        for (row, data) in t.bgr.chunks_exact(3 * t.width as usize).enumerate() {
            let offset = ((row + y) * 1920 + x) * 3;
            f.bgr[offset..offset + data.len()].copy_from_slice(data);
        }
    }

    #[test]
    fn requires_correct_provider_tab_hidden_password_and_unchanged_fields() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        };
        let tpl = |key: &str| v.get(&format!("launch/account_{key}")).unwrap();
        put(&mut f, tpl("provider"), 678, 523);
        assert!(detect(&v, &f).is_none());
        put(&mut f, tpl("method"), 795, 164);
        assert_eq!(
            detect(&v, &f),
            Some((LoginStage::AccountMethod, Some((975, 561))))
        );
        f.bgr.fill(0);
        f.bgr[(483 * 1920 + 1010) * 3 + 1] = 255;
        put(&mut f, tpl("rgs"), 824, 219);
        assert!(detect(&v, &f).is_none());
        put(&mut f, tpl("id_option"), 1109, 476);
        assert_eq!(
            detect(&v, &f),
            Some((LoginStage::RgsChoice, Some((1240, 498))))
        );
        f.bgr.fill(0);
        f.bgr[(681 * 1920 + 720) * 3 + 1] = 150;
        put(&mut f, tpl("submit"), 897, 654);
        put(&mut f, tpl("rgs"), 394, 206);
        assert!(detect(&v, &f).is_none());
        put(&mut f, tpl("active"), 1134, 207);
        assert_eq!(detect(&v, &f), Some((LoginStage::RgsForm, Some(LOGIN))));
        put(&mut f, tpl("email"), 457, 332);
        put(&mut f, tpl("pass"), 457, 457);
        assert_eq!(form(&v, &f), None);
        put(&mut f, tpl("hidden"), 1461, 456);
        assert_eq!(form(&v, &f), Some(Form::Empty));
        let strokes = Frame {
            width: 195,
            height: 45,
            bgr: vec![246; 195 * 45 * 3],
        };
        put(&mut f, &strokes, 460, 332);
        assert_eq!(form(&v, &f), Some(Form::EmailOnly));
        put(&mut f, &strokes, 460, 457);
        let original = filled_stamp(&v, &f).unwrap();
        f.bgr[(480 * 1920 + 660) * 3..(480 * 1920 + 661) * 3].fill(123);
        assert_eq!(filled_stamp(&v, &f), Some(original));
        f.bgr[(357 * 1920 + 492) * 3..(357 * 1920 + 493) * 3].fill(0);
        assert_ne!(filled_stamp(&v, &f), Some(original));
        f.bgr.iter_mut().for_each(|b| *b /= 2);
        assert!(detect(&v, &f).is_none());
        Ok(())
    }

    #[test]
    fn game_hud_cannot_trigger_account_input() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut v = Templates::load(&root.join("templates"))?;
        v.prepare_half_ui();
        for name in [
            "farm_on",
            "farm_off",
            "gold_bottom",
            "gold_city",
            "quest_move",
        ] {
            let file = root.join(format!("tests/fixtures/{name}_540.png"));
            let raw = v.decode_image(&file)?;
            let f = Frame {
                width: 1920,
                height: 1080,
                bgr: crate::viewport::expand(&v, &raw.bgr, 3),
            };
            assert!(detect(&v, &f).is_none(), "{name}");
        }
        Ok(())
    }
}
