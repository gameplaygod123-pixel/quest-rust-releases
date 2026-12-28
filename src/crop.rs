use crate::{frame::Frame, mumu::Runtime};
use anyhow::{ensure, Context, Result};
use libloading::os::windows::Library;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::c_void,
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};
use wait_timeout::ChildExt;

#[derive(Serialize, Deserialize)]
enum Source {
    MuMu(String),
    Ld {
        root: PathBuf,
        index: u32,
        pid: u32,
        w: u32,
        h: u32,
    },
    Adb {
        exe: PathBuf,
        serial: String,
    },
}
struct Entry {
    label: String,
    key: String,
    source: Source,
}
fn run(exe: &Path, args: &[&str], timeout: u64) -> Result<Vec<u8>> {
    let mut child = Command::new(exe)
        .args(args)
        .creation_flags(0x08000000)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut out = child.stdout.take().context("stdout unavailable")?;
    let reader = thread::spawn(move || {
        let mut data = vec![];
        out.read_to_end(&mut data).map(|_| data)
    });
    let status = child.wait_timeout(Duration::from_secs(timeout))?;
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
        anyhow::bail!("capture timeout")
    }
    ensure!(status.unwrap().success(), "command failed");
    Ok(reader
        .join()
        .map_err(|_| anyhow::anyhow!("read failed"))??)
}
fn roots() -> Vec<PathBuf> {
    let mut roots = vec![];
    for e in ["LDPLAYER_HOME", "LDPLAYER_ROOT", "LD_HOME", "MUMU_ROOT"] {
        if let Some(p) = std::env::var_os(e) {
            roots.push(p.into())
        }
    }
    for fixed in [
        r"C:\Program Files\ldplayer9box",
        r"C:\Program Files\LDPlayer",
        r"C:\Program Files (x86)\ldplayer9box",
        r"C:\Program Files (x86)\LDPlayer",
    ] {
        roots.push(fixed.into())
    }
    for drive in 'C'..='J' {
        for name in ["LDPlayer", "MuMuPlayerGlobal-12.0", "MuMuPlayer-12.0"] {
            roots.push(format!("{drive}:\\{name}").into())
        }
    }
    if let Ok(p) = crate::mumu::find_install_root() {
        roots.push(p)
    }
    roots.sort();
    roots.dedup();
    roots
}
fn discover() -> Vec<Entry> {
    let mut entries = vec![];
    let mut serials = HashSet::new();
    if let Ok(r) = Runtime::discover() {
        if let Ok((ds, _)) = r.open_all(None) {
            for d in ds {
                let serial = d.info.serial.clone();
                serials.insert(serial.clone());
                entries.push(Entry {
                    label: format!("MuMu Native | {serial}"),
                    key: format!("mumu:{serial}"),
                    source: Source::MuMu(serial),
                })
            }
        }
    }
    let roots = roots();
    let mut ld = BTreeMap::new();
    let mut consoles = vec![];
    for root in &roots {
        for f in [
            "LDPlayer14/ldconsole.exe",
            "LDPlayer9/ldconsole.exe",
            "ldconsole.exe",
            "dnconsole.exe",
        ] {
            let exe = root.join(f);
            if exe.is_file() {
                consoles.push(exe)
            }
        }
    }
    for name in ["ldconsole.exe", "dnconsole.exe"] {
        consoles.push(name.into())
    }
    for console in consoles {
        let Ok(raw) = run(&console, &["list2"], 8) else {
            continue;
        };
        for line in String::from_utf8_lossy(&raw).lines() {
            let f: Vec<_> = line.split(',').map(str::trim).collect();
            if f.len() < 9 || !["1", "running", "true"].contains(&f[4]) {
                continue;
            }
            let (Ok(index), Ok(pid), Ok(w), Ok(h)) = (
                f[0].parse::<u32>(),
                f[5].parse::<u32>(),
                f[7].parse::<u32>(),
                f[8].parse::<u32>(),
            ) else {
                continue;
            };
            if pid == 0 || w == 0 || h == 0 {
                continue;
            }
            let root = console.parent().unwrap_or(Path::new("")).to_path_buf();
            if !root.join("ldopengl64.dll").is_file() {
                continue;
            }
            ld.entry(index).or_insert(Entry {
                key: format!("ldplayer:{index}"),
                label: format!(
                    "{} Native [{index}] | {} | {w}x{h}",
                    root.file_name().unwrap_or_default().to_string_lossy(),
                    f[1]
                ),
                source: Source::Ld {
                    root,
                    index,
                    pid,
                    w,
                    h,
                },
            });
        }
    }
    let has_ld = !ld.is_empty();
    entries.extend(ld.into_values());
    let mut adbs = vec![];
    for var in ["CROPTEMPLATE_ADB", "LDPLAYER_ADB", "MUMU_ADB", "ADB"] {
        if let Some(p) = std::env::var_os(var) {
            adbs.push(PathBuf::from(p))
        }
    }
    if let Ok(root) = crate::root() {
        for file in ["adb.exe", "adb/adb.exe", "platform-tools/adb.exe"] {
            let p = root.join(file);
            if p.is_file() {
                adbs.push(p)
            }
        }
    }
    for root in roots {
        for file in [
            "adb.exe",
            "LDPlayer9/adb.exe",
            "LDPlayer14/adb.exe",
            "nx_main/adb.exe",
            "shell/adb.exe",
            "nx_device/12.0/shell/adb.exe",
            "nx_device/15.0/shell/adb.exe",
        ] {
            let p = root.join(file);
            if p.is_file() {
                adbs.push(p)
            }
        }
    }
    adbs.push("adb.exe".into());
    for exe in adbs {
        let Ok(raw) = run(&exe, &["devices"], 8) else {
            continue;
        };
        for l in String::from_utf8_lossy(&raw).lines() {
            let f: Vec<_> = l.split_whitespace().collect();
            if f.len() < 2
                || f[1] != "device"
                || !["emulator-", "127.0.0.1:", "localhost:"]
                    .iter()
                    .any(|prefix| f[0].starts_with(prefix))
                || (has_ld && f[0].starts_with("emulator-"))
                || !serials.insert(f[0].to_string())
            {
                continue;
            }
            let serial = f[0].to_string();
            entries.push(Entry {
                key: format!("adb:{serial}"),
                label: format!("ADB Emulator | {serial}"),
                source: Source::Adb {
                    exe: exe.clone(),
                    serial,
                },
            })
        }
    }
    entries
}
fn ld_capture(root: &Path, index: u32, pid: u32, w: u32, h: u32) -> Result<Frame> {
    ensure!(
        w <= 8192 && h <= 8192 && w > 0 && h > 0,
        "invalid LDPlayer dimensions"
    );
    unsafe {
        let lib =
            Library::load_with_flags(root.join("ldopengl64.dll").canonicalize()?, 0x100 | 0x1000)?;
        let create = lib
            .get::<unsafe extern "C" fn(u32, u32) -> *mut c_void>(b"CreateScreenShotInstance\0")?;
        let obj = create(index, pid);
        ensure!(!obj.is_null(), "CreateScreenShotInstance returned null");
        let table = *(obj as *const *const *const c_void);
        ensure!(!table.is_null(), "LDPlayer vtable empty");
        ensure!(
            !(*table.add(1)).is_null() && !(*table.add(2)).is_null(),
            "LDPlayer screenshot vtable incomplete"
        );
        let cap = std::mem::transmute::<
            *const c_void,
            unsafe extern "C" fn(*mut c_void) -> *const u8,
        >(*table.add(1));
        let release =
            std::mem::transmute::<*const c_void, unsafe extern "C" fn(*mut c_void)>(*table.add(2));
        let ptr = cap(obj);
        if ptr.is_null() {
            release(obj);
            anyhow::bail!("LDPlayer renderer คืนภาพว่าง")
        }
        let src = std::slice::from_raw_parts(ptr, (w * h * 3) as usize);
        let bgr = src
            .chunks_exact((w * 3) as usize)
            .rev()
            .flatten()
            .copied()
            .collect();
        release(obj);
        Ok(Frame {
            width: w,
            height: h,
            bgr,
        })
    }
}
pub fn list() -> Result<()> {
    let entries = discover();
    let file = crate::root()?.join("crop_devices.json");
    let map: BTreeMap<_, _> = entries.iter().map(|e| (&e.key, &e.source)).collect();
    std::fs::write(file, serde_json::to_vec(&map)?)?;
    for e in entries {
        println!("{}\t{}", e.key, e.label)
    }
    Ok(())
}
pub fn grab(args: &[String]) -> Result<()> {
    let key = args.first().context("ระบุเครื่อง")?;
    let out = Path::new(args.get(1).context("ระบุไฟล์ output")?);
    let map: BTreeMap<String, Source> =
        serde_json::from_slice(&std::fs::read(crate::root()?.join("crop_devices.json"))?)?;
    match map.get(key).context("ไม่พบเครื่อง")? {
        Source::MuMu(serial) => {
            let r = Runtime::discover()?;
            let (ds, _) = r.open_all(None)?;
            let d = ds
                .into_iter()
                .find(|d| d.info.serial == *serial)
                .context("ไม่พบ MuMu")?;
            let v = crate::vision::Templates::load_backend(&crate::root()?)?;
            d.capture(&v)?.save_png(out)?
        }
        Source::Ld {
            root,
            index,
            pid,
            w,
            h,
        } => ld_capture(root, *index, *pid, *w, *h)?.save_png(out)?,
        Source::Adb { exe, serial } => {
            let mut raw =
                run(exe, &["-s", serial, "exec-out", "screencap", "-p"], 20).unwrap_or_default();
            if !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
                raw = run(exe, &["-s", serial, "shell", "screencap", "-p"], 20)?;
                if !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
                    let mut normalized = Vec::with_capacity(raw.len());
                    let mut i = 0;
                    while i < raw.len() {
                        if raw[i..].starts_with(b"\r\r\n") {
                            normalized.push(b'\n');
                            i += 3
                        } else if raw[i..].starts_with(b"\r\n") {
                            normalized.push(b'\n');
                            i += 2
                        } else {
                            normalized.push(raw[i]);
                            i += 1
                        }
                    }
                    raw = normalized;
                }
            }
            ensure!(raw.starts_with(b"\x89PNG\r\n\x1a\n"), "ADB ไม่ได้ภาพ PNG");
            std::fs::write(out, raw)?;
        }
    }
    Ok(())
}
