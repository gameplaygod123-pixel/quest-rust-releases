//! Portable Windows updates from the project's public GitHub releases.
use anyhow::{bail, ensure, Context, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::windows::process::CommandExt,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const REPO: &str = "gameplaygod123-pixel/quest-rust-releases";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const HIDDEN: u32 = 0x08000000;
const MAX_ARCHIVE: u64 = 500 * 1024 * 1024;
const MAX_EXTRACTED: u64 = 1500 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub url: String,
    pub size: u64,
    pub digest: String,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

fn curl() -> Command {
    let mut command = Command::new("curl.exe");
    command.creation_flags(HIDDEN).args([
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "15",
        "--user-agent",
        "Quest-Rust-Updater",
    ]);
    command
}

pub fn check() -> Result<Option<Release>> {
    check_for(VERSION)
}

fn check_for(current: &str) -> Result<Option<Release>> {
    let output = curl()
        .args([
            "--max-time",
            "30",
            "--header",
            "Accept: application/vnd.github+json",
        ])
        .arg(format!(
            "https://api.github.com/repos/{REPO}/releases/latest"
        ))
        .output()
        .context("เรียก curl.exe สำหรับ GitHub ไม่สำเร็จ")?;
    ensure!(
        output.status.success(),
        "GitHub: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let latest: GithubRelease = serde_json::from_slice(&output.stdout)?;
    let version = Version::parse(latest.tag_name.trim_start_matches('v'))?;
    if version <= Version::parse(current)? {
        return Ok(None);
    }
    let asset_name = format!("Quest-Rust-v{version}.zip");
    let asset = latest
        .assets
        .into_iter()
        .find(|asset| asset.name == asset_name)
        .context("Release ยังไม่มีไฟล์ Quest-Rust ZIP สำหรับ Windows")?;
    ensure!(
        asset.browser_download_url
            == format!(
                "https://github.com/{REPO}/releases/download/{}/{}",
                latest.tag_name, asset.name
            ),
        "ลิงก์ไฟล์อัปเดตไม่ตรงกับ repository"
    );
    ensure!(
        (1..=MAX_ARCHIVE).contains(&asset.size),
        "ขนาดไฟล์อัปเดตไม่ถูกต้อง"
    );
    let digest = asset.digest.context("GitHub ไม่ได้ระบุ SHA-256 ของไฟล์")?;
    ensure!(
        digest.starts_with("sha256:") && digest.len() == 71,
        "รูปแบบ SHA-256 ไม่ถูกต้อง"
    );
    Ok(Some(Release {
        version: version.to_string(),
        notes: latest.body.unwrap_or_default(),
        url: asset.browser_download_url,
        size: asset.size,
        digest,
    }))
}

fn allowed(path: &Path) -> bool {
    let mut components = path.components();
    let Some(Component::Normal(first)) = components.next() else {
        return false;
    };
    let Some(first) = first.to_str() else {
        return false;
    };
    let remaining: Vec<_> = components.collect();
    if remaining.is_empty() {
        return matches!(
            first,
            "QuestRust.exe"
                | "Read-QuestAuto.ps1"
                | "concrt140.dll"
                | "msvcp140.dll"
                | "vcruntime140.dll"
                | "vcruntime140_1.dll"
                | "Cargo.toml"
                | "Cargo.lock"
                | "README.md"
                | "README-PORTABLE.txt"
                | "START.vbs"
                | "BUILD.bat"
                | "BUILD_VISION.bat"
                | "CROP.bat"
                | "CROP.vbs"
                | "crop.tcl"
                | "crop_icon.ico"
                | "gui.tcl"
                | "SETUP.bat"
                | "RUN.bat"
                | "SELL.bat"
                | "SHOT.bat"
                | "RELEASE.ps1"
        );
    }
    matches!(first, "src" | "native" | "templates" | "runtime")
        && remaining.iter().all(|part| match part {
            Component::Normal(name) => name.to_str().is_some_and(|name| {
                !name.contains([':', '\\', '/']) && !name.ends_with(['.', ' '])
            }),
            _ => false,
        })
}

fn file_hash(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(format!("sha256:{:x}", hash.finalize()))
}

fn extract(archive: &Path, destination: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
    let mut seen = std::collections::HashSet::new();
    let mut size = 0u64;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let path = entry.enclosed_name().context("พบพาธ ZIP ที่ไม่ปลอดภัย")?;
        if entry.is_dir() || !allowed(&path) {
            continue;
        }
        ensure!(!entry.is_symlink(), "พบ symbolic link ใน ZIP");
        ensure!(
            seen.insert(path.to_string_lossy().to_lowercase()),
            "ชื่อไฟล์ ZIP ซ้ำ"
        );
        size = size.checked_add(entry.size()).context("ขนาด ZIP ไม่ถูกต้อง")?;
        ensure!(size <= MAX_EXTRACTED, "ไฟล์หลังแตก ZIP ใหญ่เกินกำหนด");
        let target = destination.join(path);
        fs::create_dir_all(target.parent().context("พาธไฟล์ไม่ถูกต้อง")?)?;
        io::copy(&mut entry, &mut File::create(target)?)?;
    }
    for required in [
        "QuestRust.exe",
        "runtime/quest_opencv.dll",
        "templates/gold/lv_native.png",
    ] {
        ensure!(
            destination.join(required).is_file(),
            "ไฟล์อัปเดตขาด {required}"
        );
    }
    Ok(())
}

pub fn prepare(root: &Path, release: &Release) -> Result<PathBuf> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let stage = root.join(format!(".quest-update-{stamp}-{}", std::process::id()));
    fs::create_dir(&stage)?;
    let result = (|| {
        let archive = stage.join("release.zip");
        let status = curl()
            .args(["--max-time", "300", "--output"])
            .arg(&archive)
            .arg(&release.url)
            .status()?;
        ensure!(status.success(), "ดาวน์โหลดไฟล์อัปเดตล้มเหลว");
        ensure!(
            fs::metadata(&archive)?.len() == release.size,
            "ขนาดไฟล์ดาวน์โหลดไม่ตรง"
        );
        ensure!(
            file_hash(&archive)? == release.digest,
            "SHA-256 ไม่ตรงกับ GitHub"
        );
        let files = stage.join("files");
        fs::create_dir(&files)?;
        extract(&archive, &files)?;
        let result = Command::new(files.join("QuestRust.exe"))
            .creation_flags(HIDDEN)
            .arg("--version")
            .output()?;
        ensure!(
            result.status.success()
                && String::from_utf8_lossy(&result.stdout).trim() == release.version,
            "เวอร์ชัน EXE ไม่ตรงกับ release"
        );
        fs::remove_file(archive)?;
        Ok(stage.clone())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

pub fn start_install(root: &Path, stage: &Path) -> Result<()> {
    let helper = stage.join("updater.exe");
    fs::copy(std::env::current_exe()?, &helper)?;
    Command::new(helper)
        .creation_flags(HIDDEN)
        .arg("--apply-update")
        .arg(root)
        .arg(stage)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

fn collect_files(base: &Path, directory: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            collect_files(base, &entry.path(), files)?;
        } else if entry.file_type()?.is_file() {
            let path = entry.path();
            let relative = path.strip_prefix(base)?.to_owned();
            ensure!(allowed(&relative), "ไฟล์ใน staging ไม่ถูกต้อง");
            files.push(relative);
        } else {
            bail!("ชนิดไฟล์ใน staging ไม่ถูกต้อง");
        }
    }
    Ok(())
}

fn move_exe_when_closed(from: &Path, to: &Path) -> Result<()> {
    for _ in 0..120 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if from.exists() && !to.exists() => {
                let _ = error;
                thread::sleep(Duration::from_millis(250));
            }
            Err(error) => return Err(error.into()),
        }
    }
    bail!("โปรแกรมเดิมยังเปิดอยู่ กรุณาปิดก่อนอัปเดต")
}

fn install(root: &Path, stage: &Path) -> Result<()> {
    let files = stage.join("files");
    let backup = stage.join("backup");
    fs::create_dir(&backup)?;
    let mut paths = Vec::new();
    collect_files(&files, &files, &mut paths)?;
    let exe = PathBuf::from("QuestRust.exe");
    ensure!(paths.contains(&exe), "ไม่พบ QuestRust.exe ใน staging");
    move_exe_when_closed(&root.join(&exe), &backup.join(&exe))?;
    let mut changed = vec![(exe.clone(), true)];
    let result = (|| {
        paths.retain(|path| *path != exe);
        paths.push(exe.clone());
        for relative in paths {
            let target = root.join(&relative);
            let saved = backup.join(&relative);
            let existed = relative == exe || target.exists();
            if relative != exe {
                if existed {
                    fs::create_dir_all(saved.parent().unwrap())?;
                    fs::rename(&target, &saved)?;
                }
                changed.push((relative.clone(), existed));
            }
            fs::create_dir_all(target.parent().unwrap())?;
            fs::rename(files.join(relative), target)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        // Restore every replaced file, including the executable, before relaunch.
        for (relative, existed) in changed.into_iter().rev() {
            let target = root.join(&relative);
            if target.exists() {
                fs::remove_file(&target)
                    .with_context(|| format!("rollback: {}", target.display()))?;
            }
            if existed {
                fs::rename(backup.join(relative), &target)?;
            }
        }
        return Err(error);
    }
    Ok(())
}

pub fn apply_from_args(args: &[String]) -> Result<()> {
    ensure!(args.len() == 2, "missing update paths");
    let root = Path::new(&args[0]).canonicalize()?;
    let stage = Path::new(&args[1]).canonicalize()?;
    ensure!(
        stage.parent() == Some(root.as_path())
            && stage
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(".quest-update-")),
        "invalid update staging"
    );
    let result = install(&root, &stage);
    let status = match &result {
        Ok(()) => "อัปเดตสำเร็จ".to_owned(),
        Err(error) => format!("อัปเดตไม่สำเร็จ: {error:#}"),
    };
    fs::write(root.join(".update-status.txt"), status)?;
    let exe = root.join("QuestRust.exe");
    if exe.is_file() {
        Command::new(exe)
            .creation_flags(HIDDEN)
            .current_dir(&root)
            .spawn()?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    // Run with QUEST_PACKAGE_TEST_ARCHIVE for a local release ZIP, or without it
    // after publishing to exercise the real GitHub download and SHA-256 check.
    #[test]
    #[ignore = "explicit portable package integration test"]
    fn verify_release_install() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "QuestRust-update-test-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis()
        ));
        fs::create_dir(&root)?;
        fs::write(root.join("QuestRust.exe"), b"old executable")?;
        fs::write(root.join("config.json"), b"test user config")?;
        fs::create_dir(root.join("templates"))?;
        let custom = include_bytes!("../templates/gold/lv_native.png");
        fs::write(root.join("templates/custom.png"), custom)?;
        let result = (|| {
            let stage = if let Some(archive) = std::env::var_os("QUEST_PACKAGE_TEST_ARCHIVE") {
                let stage = root.join(".quest-update-local");
                fs::create_dir_all(stage.join("files"))?;
                extract(Path::new(&archive), &stage.join("files"))?;
                stage
            } else {
                let release = check_for("0.1.0")?.context("published release missing")?;
                prepare(&root, &release)?
            };
            install(&root, &stage)?;
            ensure!(
                fs::read(root.join("config.json"))? == b"test user config",
                "config overwritten"
            );
            ensure!(
                fs::read(root.join("templates/custom.png"))? == custom,
                "user template overwritten"
            );
            ensure!(
                fs::read(stage.join("backup/QuestRust.exe"))? == b"old executable",
                "old exe backup missing"
            );
            let output = Command::new(root.join("QuestRust.exe"))
                .creation_flags(HIDDEN)
                .arg("--version")
                .output()?;
            ensure!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).trim() == VERSION,
                "installed version mismatch"
            );
            let output = Command::new(root.join("QuestRust.exe"))
                .creation_flags(HIDDEN)
                .arg("self-test")
                .output()?;
            ensure!(
                output.status.success(),
                "installed self-test failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            Ok(())
        })();
        fs::remove_dir_all(&root)?;
        result
    }
}
