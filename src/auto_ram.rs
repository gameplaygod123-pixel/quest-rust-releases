use crate::game::AutoState;
use anyhow::{bail, Context, Result};
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

pub const HUD_MAX_AGE: Duration = Duration::from_secs(2);

const PORTABLE_PWSH: &str = "runtime/pwsh-7.4.22/pwsh.exe";

// The updater preserves runtime/ but does not install a user's .tools/.
// Prefer the tested x64 LTS shipped with this version, even if PATH has
// a newer pwsh that exits before reading stdin on older Windows builds.
fn powershell(root: &Path) -> PathBuf {
    let packaged = root.join(PORTABLE_PWSH);
    if packaged.is_file() {
        return packaged;
    }
    let local = root.join(".tools/pwsh-7.4.22/pwsh.exe");
    if local.is_file() {
        return local;
    }
    [
        ("ProgramFiles", r"PowerShell\7\pwsh.exe"),
        ("USERPROFILE", r".cache\codex-runtimes\codex-primary-runtime\dependencies\native\powershell\pwsh.exe"),
    ]
    .into_iter()
    .filter_map(|(key, path)| std::env::var_os(key).map(|base| PathBuf::from(base).join(path)))
    .find(|path| path.is_file())
    .unwrap_or_else(|| PathBuf::from("pwsh.exe"))
}

// Keep the scan in one worker. Each request reads the current RAM values,
// so an old ON/OFF observation is never used to authorize a new tap.
pub struct Reader {
    child: Child,
    answers: Receiver<String>,
}

impl Reader {
    pub fn start(root: &Path, index: i32) -> Result<Self> {
        // Updaters through 0.2.42 skip new top-level scripts but install runtime files.
        let packaged = root.join("runtime/Read-QuestAuto.ps1");
        let script = if packaged.is_file() { packaged } else { root.join("Read-QuestAuto.ps1") };
        let mut child = Command::new(powershell(root))
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(script)
            .arg("-DeviceIndex")
            .arg(index.to_string())
            .arg("-Worker")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("เปิดตัวอ่าน RAM ไม่ได้ ต้องมี PowerShell 7 แบบ 64 บิต")?;
        let output = child.stdout.take().context("missing RAM reader output")?;
        let (tx, answers) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self { child, answers })
    }

    pub fn reset(&mut self) -> Result<()> {
        let input = self.child.stdin.as_mut().context("RAM reader stopped")?;
        input.write_all(b"RESET\r\n")?;
        input.flush()?;
        Ok(())
    }

    pub fn read(&mut self, stop_file: Option<&Path>) -> Result<Option<AutoState>> {
        let started = Instant::now();
        let input = self.child.stdin.as_mut().context("RAM reader stopped")?;
        input.write_all(b"READ\r\n")
            .context("ตัวอ่าน AUTO หยุดทำงาน ตรวจสอบว่า PowerShell 7 เปิดได้บน Windows เครื่องนี้")?;
        input.flush()?;
        // A full scan can queue behind other emulator processes. Consume the
        // reply before requesting another read, even if the HUD is now stale.
        let line = loop {
            if crate::game::stopped(stop_file) {
                return Ok(None);
            }
            match self.answers.recv_timeout(Duration::from_millis(250)) {
                Ok(line) => break line,
                Err(mpsc::RecvTimeoutError::Timeout) if started.elapsed() < Duration::from_secs(150) => continue,
                Err(mpsc::RecvTimeoutError::Timeout) => bail!("ตัวอ่าน AUTO ไม่ตอบกลับภายใน 150 วินาที"),
                Err(mpsc::RecvTimeoutError::Disconnected) => bail!("ตัวอ่าน AUTO ปิดตัวก่อนส่งผล ตรวจสอบ PowerShell และหมายเลขจอ MuMu"),
            }
        };
        match line.trim() {
            "ON" => Ok(Some(AutoState::On((1658, 689)))),
            "OFF" => Ok(Some(AutoState::Off((1658, 689)))),
            "UNKNOWN" => Ok(None),
            _ => bail!("คำตอบจากตัวอ่าน RAM ไม่ถูกต้อง"),
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_reader_works_without_system_powershell() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let exe = powershell(root);
        assert_eq!(exe, root.join(PORTABLE_PWSH));
        let mut child = Command::new(exe)
            .current_dir(root)
            .args(["-NoProfile", "-NonInteractive", "-Command",
                "$line = [Console]::ReadLine(); if ($line -ne 'READ') {exit 2}; [Console]::WriteLine($PSVersionTable.PSVersion.ToString()); if (![Environment]::Is64BitProcess) {exit 3}"])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().context("pipe")?.write_all(b"READ\r\n")?;
        let result = child.wait_with_output()?;
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), "7.4.22");
        Ok(())
    }
}
