//! Fail closed unless MuMu's current editor and the foreground window agree.
//! Run the filters on Android so no editor contents are requested by the bot.
use super::{existing, Device, CREATE_NO_WINDOW};
use anyhow::{bail, ensure, Context, Result};
use std::{
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};
use wait_timeout::ChildExt;

// This entire command is one constant argument. No input, index or cursor value
// is interpolated into the device shell, and only the current IME block is used.
const METADATA: &str = r"dumpsys input_method | sed -n '/^  mCurrentTextBoxAttribute:/,/^  mCursorSelStart=/{s/^    inputType=\([^ ]*\) .*/type=\1/p;s/^    packageName=\([^ ]*\) .*/pkg=\1/p;s/.*mServedView=.* \.F...... .* app:id\/\(edt_[a-z_]*\)[ }].*/field=\1/p;s/.*mCursorSelStart=\([-0-9]*\) mCursorSelEnd=\([-0-9]*\) .*/at=\1,\2/p;}'; dumpsys window | grep 'mCurrentFocus='";
const FORM: &str = r"dumpsys activity top | grep -E 'app:id/(login_form|email_err|password_err|btn_login_email)[} ]'; dumpsys window | grep 'mCurrentFocus='";
const LOGIN: &str = " u0 com.rgsonline.ghostsoulm/vn.vision.sdk.ui.auth.activity.LoginActivity}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Email,
    Password,
}

pub struct Guard {
    adb: PathBuf,
    serial: String,
}

impl Guard {
    pub fn connect(root: &Path, device: &Device) -> Result<Self> {
        let adb = existing(root, &[r"nx_main\adb.exe", r"shell\adb.exe", "adb.exe"])
            .context("ไม่พบ adb.exe ของ MuMu")?;
        let port = device.info.adb_port;
        ensure!((1..=65535).contains(&port), "พอร์ต MuMu ไม่ถูกต้อง");
        let serial = format!("127.0.0.1:{port}");
        let result = run(&adb, &["connect", &serial])?;
        ensure!(
            result.trim() == format!("connected to {serial}")
                || result.trim() == format!("already connected to {serial}"),
            "เชื่อมต่อ MuMu เพื่อตรวจช่องล็อกอินไม่สำเร็จ"
        );
        Ok(Self { adb, serial })
    }

    pub fn matches(&self, field: Field, utf16_cursor: usize) -> Result<bool> {
        let output = run(&self.adb, &["-s", &self.serial, "shell", METADATA])?;
        Ok(verified(&output, field, utf16_cursor))
    }

    /// The keyboard can be dismissed by this point. Require a fresh view tree
    /// before every submission, including one after a delay.
    pub fn ready(&self) -> Result<bool> {
        let output = run(&self.adb, &["-s", &self.serial, "shell", FORM])?;
        Ok(form_ready(&output))
    }
}

fn login_window(line: &str) -> bool {
    line.strip_prefix("mCurrentFocus=Window{")
        .and_then(|s| s.strip_suffix(LOGIN))
        .is_some_and(|id| (1..=8).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn form_ready(output: &str) -> bool {
    let mut lines = output.lines().map(str::trim);
    let mut seen = [false; 4];
    for _ in 0..4 {
        let Some(line) = lines.next() else {
            return false;
        };
        let Some((view, tail)) = line.split_once(" app:id/") else {
            return false;
        };
        let Some((name, _)) = tail.split_once(['}', ' ']) else {
            return false;
        };
        let mut tokens = view.split_ascii_whitespace();
        let Some((class, _)) = tokens.next().and_then(|s| s.split_once('{')) else {
            return false;
        };
        // View.toString() flags: visibility at 0, enabled at 2, clickable at 6.
        let flags = tokens.next().unwrap_or_default().as_bytes();
        if flags.len() != 9 || !flags.is_ascii() {
            return false;
        }
        let hidden = matches!(flags[0], b'G' | b'I');
        let index = match (class, name) {
            ("android.widget.LinearLayout", "login_form") if flags[0] == b'V' => 0,
            ("android.widget.TextView", "email_err") if hidden => 1,
            ("android.widget.TextView", "password_err") if hidden => 2,
            ("vn.vision.sdk.ui.widget.CustomGreenButton", "btn_login_email")
                if flags[0] == b'V' && flags[2] == b'E' && flags[6] == b'C' =>
            {
                3
            }
            _ => return false,
        };
        if seen[index] {
            return false;
        }
        seen[index] = true;
    }
    lines.next().is_some_and(login_window) && lines.next().is_none()
}

fn verified(output: &str, field: Field, cursor: usize) -> bool {
    let (kind, view) = match field {
        Field::Email => ("type=0x21", "field=edt_email"),
        Field::Password => ("type=0x81", "field=edt_password"),
    };
    let mut lines = output.lines().map(str::trim);
    lines.next() == Some(kind)
        && lines.next() == Some("pkg=com.rgsonline.ghostsoulm")
        && lines.next() == Some(view)
        && lines.next() == Some(format!("at={cursor},{cursor}").as_str())
        && lines.next().is_some_and(login_window)
        && lines.next().is_none()
}

fn run(adb: &Path, args: &[&str]) -> Result<String> {
    const LIMIT: usize = 2048;
    let mut child = Command::new(adb)
        .args(args)
        .env_remove("ADB_SERVER_SOCKET")
        .env_remove("ANDROID_ADB_SERVER_ADDRESS")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .context("เปิด ADB ของ MuMu ไม่สำเร็จ")?;
    let pipe = child.stdout.take().context("ไม่มีผลตรวจจาก ADB")?;
    // Bound both the process and the pipe read, including the case where
    // a newly started ADB server inherits a handle to the pipe.
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut output = String::new();
        let result = pipe.take((LIMIT + 1) as u64).read_to_string(&mut output);
        let _ = send.send(result.map(|_| output));
    });
    match child.wait_timeout(Duration::from_secs(4)) {
        Ok(Some(status)) => ensure!(status.success(), "ตรวจช่องล็อกอินไม่สำเร็จ"),
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            bail!("หมดเวลารอตรวจช่องล็อกอิน");
        }
    }
    let output = receive
        .recv_timeout(Duration::from_millis(500))
        .context("ไม่ได้รับผลตรวจช่องล็อกอิน")??;
    ensure!(output.len() <= LIMIT, "ผลตรวจช่องล็อกอินยาวผิดปกติ");
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORM_OK: &str = "  android.widget.LinearLayout{1f7b4d0 V.E...... ......I. 0,0-566,302 #7f0901a3 app:id/login_form}
      android.widget.TextView{84308b5 G.ED..... ......I. 0,0-0,0 #7f090133 app:id/email_err}
      android.widget.TextView{2300b4a G.ED..... ......I. 0,0-0,0 #7f090212 app:id/password_err}
      vn.vision.sdk.ui.widget.CustomGreenButton{75b2c85 VFED..C.. ........ 0,162-566,207 #7f09008d app:id/btn_login_email}
  mCurrentFocus=Window{9f376e7 u0 com.rgsonline.ghostsoulm/vn.vision.sdk.ui.auth.activity.LoginActivity}
";

    #[test]
    fn submission_requires_live_form_and_no_inline_errors() {
        assert!(form_ready(FORM_OK));
        assert!(form_ready(
            &FORM_OK.replace("G.ED", "I.ED").replace('\n', "\r\n")
        ));
        for (from, to) in [
            ("V.E......", "G.E......"),
            ("84308b5 G", "84308b5 V"),
            ("2300b4a G", "2300b4a V"),
            ("VFED..C..", "VF.D..C.."),
            ("VFED..C..", "IFED..C.."),
            ("VFED..C..", "VFED....."),
            ("email_err", "password_err"),
            ("btn_login_email", "btn_register_email"),
            ("LoginActivity", "RegisterActivity"),
        ] {
            assert!(!form_ready(&FORM_OK.replace(from, to)), "{from} -> {to}");
        }
        assert!(!form_ready(&FORM_OK.repeat(2)));
        assert!(!form_ready(
            &FORM_OK.lines().skip(1).collect::<Vec<_>>().join("\n")
        ));
    }

    const PASSWORD: &str = "type=0x81\npkg=com.rgsonline.ghostsoulm\nfield=edt_password\nat=0,0\n  mCurrentFocus=Window{9f376e7 u0 com.rgsonline.ghostsoulm/vn.vision.sdk.ui.auth.activity.LoginActivity}\n";

    #[test]
    fn requires_current_editor_and_collapsed_utf16_cursor() {
        assert!(verified(PASSWORD, Field::Password, 0));
        let email = PASSWORD
            .replace("0x81", "0x21")
            .replace("edt_password", "edt_email")
            .replace("at=0,0", "at=3,3")
            .replace('\n', "\r\n");
        assert!(verified(&email, Field::Email, 3));
        assert!(!verified(&email, Field::Email, 0));
        assert!(!verified(&email, Field::Password, 3));
    }

    #[test]
    fn rejects_ambiguous_or_stale_metadata() {
        for (from, to) in [
            ("0x81", "0x91"),
            ("edt_password", "edt_email"),
            ("edt_password", "edt_password_confirm"),
            ("pkg=com.", "pkg=other."),
            ("at=0,0", "at=0,1"),
            ("at=0,0", "at=-1,-1"),
            ("LoginActivity", "RegisterActivity"),
            ("LoginActivity", "LoginActivityExtra"),
            ("u0 com.", "u0 other."),
            ("9f376e7", ""),
            ("field=", "field=edt_password\nfield="),
        ] {
            assert!(!verified(&PASSWORD.replace(from, to), Field::Password, 0));
        }
        assert!(!verified(&PASSWORD.repeat(2), Field::Password, 0));
        assert!(!verified("", Field::Password, 0));
    }
}
