//! Native MuMu 12 renderer and manager interfaces.
pub(crate) mod login_focus;
use crate::{frame::Frame, viewport, vision::Templates};
use anyhow::{anyhow, bail, ensure, Context, Result};
use libloading::os::windows::Library;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::Duration,
};
use wait_timeout::ChildExt;
use winreg::{
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
    RegKey,
};

const SDK_PATHS: &[&str] = &[
    r"nx_main\sdk\external_renderer_ipc.dll",
    r"nx_device\12.0\shell\sdk\external_renderer_ipc.dll",
    r"shell\sdk\external_renderer_ipc.dll",
];
const MANAGER_PATHS: &[&str] = &[
    r"nx_main\MuMuManager.exe",
    r"shell\MuMuManager.exe",
    "MuMuManager.exe",
];
const ROOT_HINTS: &[&str] = &[
    r"C:\Program Files\Netease\MuMu",
    r"C:\Program Files\Netease\MuMuPlayer-12.0",
    r"C:\Program Files\Netease\MuMuPlayerGlobal-12.0",
    r"C:\Program Files\Netease\MuMu Player 12",
    r"D:\MuMuPlayerGlobal-12.0",
    r"D:\MuMuPlayer-12.0",
];
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[link(name = "kernel32")]
extern "system" {
    fn GetLogicalDrives() -> u32;
    fn ExpandEnvironmentStringsW(src: *const u16, dest: *mut u16, size: u32) -> u32;
}

fn expand_env(text: &str) -> String {
    let text_wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let needed = unsafe { ExpandEnvironmentStringsW(text_wide.as_ptr(), std::ptr::null_mut(), 0) };
    if needed == 0 {
        return text.to_owned();
    }
    let mut buf = vec![0u16; needed as usize];
    if unsafe { ExpandEnvironmentStringsW(text_wide.as_ptr(), buf.as_mut_ptr(), needed) } == 0 {
        return text.to_owned();
    }
    String::from_utf16_lossy(&buf[..buf.len().saturating_sub(1)])
}

fn existing(root: &Path, locations: &[&str]) -> Option<PathBuf> {
    locations.iter().map(|p| root.join(p)).find(|p| p.is_file())
}

fn path_from_registry_value(raw: String) -> PathBuf {
    let expanded = expand_env(raw.trim());
    let mut text = expanded.trim();
    if let Some(rest) = text.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            text = &rest[..end];
        }
    } else if let Some((path, suffix)) = text.rsplit_once(',') {
        if suffix == "0" || suffix == "1" {
            text = path;
        }
    }
    let candidate = PathBuf::from(text.trim_matches('"'));
    if candidate
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        candidate.parent().unwrap_or(&candidate).to_owned()
    } else {
        candidate
    }
}

fn registry_roots() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for (hive, key) in [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ] {
        let Ok(parent) = RegKey::predef(hive).open_subkey(key) else {
            continue;
        };
        for name in parent.enum_keys().flatten() {
            let Ok(entry) = parent.open_subkey(name) else {
                continue;
            };
            let display: String = entry.get_value("DisplayName").unwrap_or_default();
            if !display.to_lowercase().contains("mumu") {
                continue;
            }
            for field in ["InstallLocation", "InstallPath", "DisplayIcon"] {
                if let Ok(value) = entry.get_value::<String, _>(field) {
                    if !value.trim().is_empty() {
                        found.push(path_from_registry_value(value));
                    }
                }
            }
        }
    }
    found
}

pub fn find_install_root() -> Result<PathBuf> {
    if let Some(root) = std::env::var_os("MUMU_ROOT").filter(|v| !v.is_empty()) {
        let root = PathBuf::from(root);
        ensure!(
            existing(&root, SDK_PATHS).is_some(),
            "MuMu IPC DLL missing in {}",
            root.display()
        );
        return Ok(root);
    }

    let mut candidates = Vec::new();
    let mut unique = HashSet::new();
    let mut add = |candidate: &Path| {
        if existing(candidate, SDK_PATHS).is_some() {
            let normalized = fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_owned());
            if unique.insert(normalized) {
                candidates.push(candidate.to_owned());
            }
        }
    };

    for candidate in ROOT_HINTS.iter().map(PathBuf::from).chain(registry_roots()) {
        add(&candidate);
        if let Some(parent) = candidate.parent() {
            add(parent);
        }
    }
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let drive = PathBuf::from(format!("{}:\\", (b'A' + i as u8) as char));
        for parent in [
            drive.clone(),
            drive.join(r"Program Files\Netease"),
            drive.join(r"Program Files (x86)\Netease"),
        ] {
            if let Ok(entries) = fs::read_dir(parent) {
                for entry in entries.flatten() {
                    if entry
                        .file_name()
                        .to_string_lossy()
                        .to_lowercase()
                        .contains("mumu")
                    {
                        add(&entry.path());
                    }
                }
            }
        }
    }
    let Some(first) = candidates.first().cloned() else {
        bail!("MuMu IPC DLL not found (set MUMU_ROOT to the installation directory)");
    };
    let mut best = first;
    let mut best_count = 0;
    for root in candidates {
        let count = list_instances(&root, true)
            .map(|items| items.len())
            .unwrap_or(0);
        if count > best_count {
            best_count = count;
            best = root;
        }
    }
    Ok(best)
}

fn manager_json(root: &Path, args: &[&str], timeout: Duration) -> Result<Value> {
    let manager = existing(root, MANAGER_PATHS).context("MuMuManager.exe not found")?;
    let mut child = Command::new(manager)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("unable to start MuMuManager")?;
    let stdout = child
        .stdout
        .take()
        .context("unable to read manager stdout")?;
    let reader = thread::spawn(move || {
        let mut data = Vec::new();
        let mut stdout = stdout;
        stdout.read_to_end(&mut data).map(|_| data)
    });
    let status = match child.wait_timeout(timeout)? {
        Some(status) => status,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            bail!("MuMuManager timed out");
        }
    };
    let bytes = reader
        .join()
        .map_err(|_| anyhow!("MuMuManager reader failed"))??;
    ensure!(status.success(), "MuMuManager exited with {status}");
    Ok(serde_json::from_slice(&bytes).context("invalid MuMuManager JSON")?)
}

fn integer(value: &Value) -> Option<i32> {
    if let Some(n) = value.as_i64() {
        i32::try_from(n).ok()
    } else {
        value.as_str()?.parse().ok()
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().is_some_and(|v| v != 0),
        Value::String(s) => matches!(
            s.trim().to_lowercase().as_str(),
            "1" | "true" | "yes" | "running" | "started"
        ),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        _ => false,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstanceInfo {
    pub index: i32,
    pub name: String,
    pub adb_port: i32,
    pub serial: String,
    pub running: bool,
    pub pid: Option<i32>,
}

impl InstanceInfo {
    pub fn token(&self) -> String {
        format!("index:{}", self.index)
    }
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim();
        if let Some((prefix, index)) = query.split_once(':') {
            if prefix.eq_ignore_ascii_case("index") {
                return index.trim() == self.index.to_string();
            }
        }
        self.serial == query
            || self.serial.ends_with(&format!(":{query}"))
            || query == self.index.to_string()
    }
}

pub fn parse_instances(data: Value, running_only: bool) -> Vec<InstanceInfo> {
    let entries = match data {
        Value::Object(ref object) if object.contains_key("index") => vec![("0".to_owned(), data)],
        Value::Object(object) => object.into_iter().collect(),
        Value::Array(array) => array
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => return Vec::new(),
    };
    let mut output = Vec::new();
    for (key, info) in entries {
        if !info.is_object() {
            continue;
        }
        let Some(index) = integer(&info["index"]).or_else(|| key.parse().ok()) else {
            continue;
        };
        let Some(default_port) = index.checked_mul(32).and_then(|n| n.checked_add(16384)) else {
            continue;
        };
        let port = integer(&info["adb_port"])
            .filter(|&v| v > 0)
            .unwrap_or(default_port);
        let running = truthy(&info["is_process_started"])
            && (truthy(&info["is_android_started"])
                || info["player_state"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("start_finished")));
        if running_only && !running {
            continue;
        }
        let host = info["adb_host_ip"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("127.0.0.1");
        let name = info["name"]
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("box-{index}"));
        output.push(InstanceInfo {
            index,
            name,
            adb_port: port,
            serial: format!("{host}:{port}"),
            running,
            pid: integer(&info["pid"]),
        });
    }
    output.sort_by_key(|item| item.index);
    output
}

pub fn list_instances(root: &Path, running_only: bool) -> Result<Vec<InstanceInfo>> {
    Ok(parse_instances(
        manager_json(root, &["info", "-v", "all"], Duration::from_secs(30))?,
        running_only,
    ))
}

pub fn app_state(root: &Path, index: i32, package: &str) -> Result<String> {
    let data = manager_json(
        root,
        &[
            "control",
            "-v",
            &index.to_string(),
            "app",
            "info",
            "-pkg",
            package,
        ],
        Duration::from_secs(15),
    )?;
    Ok(data["state"].as_str().unwrap_or("").trim().to_lowercase())
}

pub fn control_app(root: &Path, index: i32, action: &str, package: &str) -> Result<()> {
    ensure!(
        matches!(action, "launch" | "close"),
        "unsupported app action"
    );
    // Manager can return an empty body for successful actions.
    let manager = existing(root, MANAGER_PATHS).context("MuMuManager.exe not found")?;
    let mut child = Command::new(manager)
        .args([
            "control",
            "-v",
            &index.to_string(),
            "app",
            action,
            "-pkg",
            package,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let status = match child.wait_timeout(Duration::from_secs(30))? {
        Some(status) => status,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            bail!("MuMuManager action timed out");
        }
    };
    ensure!(status.success(), "MuMuManager action failed with {status}");
    Ok(())
}

type Connect = unsafe extern "C" fn(*const u16, i32) -> i32;
type Disconnect = unsafe extern "C" fn(i32) -> i32;
type Capture = unsafe extern "C" fn(i32, u32, i32, *mut i32, *mut i32, *mut u8) -> i32;
type Text = unsafe extern "C" fn(i32, i32, *const std::ffi::c_char) -> i32;
type TouchDown = unsafe extern "C" fn(i32, i32, i32, i32) -> i32;
type TouchUp = unsafe extern "C" fn(i32, i32) -> i32;
// MuMu's finger API has a display index and a separate contact index.
type FingerDown = unsafe extern "C" fn(i32, i32, i32, i32, i32) -> i32;
type FingerUp = unsafe extern "C" fn(i32, i32, i32) -> i32;
type Key = unsafe extern "C" fn(i32, i32, i32) -> i32;

struct Sdk {
    _library: Library,
    connect: Connect,
    disconnect: Disconnect,
    capture: Capture,
    input_text: Text,
    touch_down: TouchDown,
    touch_up: TouchUp,
    finger_down: Option<FingerDown>,
    finger_up: Option<FingerUp>,
    key_down: Key,
    key_up: Key,
    connection_lock: Mutex<()>,
}

impl Sdk {
    fn load(root: &Path) -> Result<Self> {
        let path = existing(root, SDK_PATHS).context("external_renderer_ipc.dll not found")?;
        // Search the requested DLL's directory and Windows default library directories.
        let library = unsafe { Library::load_with_flags(&path, 0x0000_0100 | 0x0000_1000) }
            .with_context(|| format!("cannot load {}", path.display()))?;
        unsafe {
            Ok(Self {
                connect: *library.get(b"nemu_connect\0")?,
                disconnect: *library.get(b"nemu_disconnect\0")?,
                capture: *library.get(b"nemu_capture_display\0")?,
                input_text: *library.get(b"nemu_input_text\0")?,
                touch_down: *library.get(b"nemu_input_event_touch_down\0")?,
                touch_up: *library.get(b"nemu_input_event_touch_up\0")?,
                finger_down: library
                    .get::<FingerDown>(b"nemu_input_event_finger_touch_down\0")
                    .ok()
                    .map(|f| *f),
                finger_up: library
                    .get::<FingerUp>(b"nemu_input_event_finger_touch_up\0")
                    .ok()
                    .map(|f| *f),
                key_down: *library.get(b"nemu_input_event_key_down\0")?,
                key_up: *library.get(b"nemu_input_event_key_up\0")?,
                _library: library,
                connection_lock: Mutex::new(()),
            })
        }
    }
}

struct Session {
    handle: i32,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Session {
    fn new() -> Self {
        Self {
            handle: 0,
            width: 0,
            height: 0,
            rgba: Vec::new(),
        }
    }
}

#[derive(Clone)]
pub struct Runtime {
    pub root: PathBuf,
    sdk: Arc<Sdk>,
}

impl Runtime {
    pub fn discover() -> Result<Self> {
        Self::new(find_install_root()?)
    }

    pub fn new(root: PathBuf) -> Result<Self> {
        let sdk = Arc::new(Sdk::load(&root)?);
        Ok(Self { root, sdk })
    }

    pub fn open_all(&self, expected: Option<(u32, u32)>) -> Result<(Vec<Device>, Vec<String>)> {
        self.open_matching(expected, None)
    }

    pub fn open_matching(
        &self,
        expected: Option<(u32, u32)>,
        query: Option<&str>,
    ) -> Result<(Vec<Device>, Vec<String>)> {
        let mut devices = BTreeMap::new();
        let mut skipped = Vec::new();
        for info in list_instances(&self.root, true)? {
            if query.is_some_and(|query| !info.matches(query)) {
                continue;
            }
            let device = self.device(info.clone());
            let mut result = device.connect();
            for _ in 0..2 {
                if result.is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(500));
                result = device.connect();
            }
            match result {
                Ok(size) if expected.is_none() || expected == Some(size) => {
                    devices.insert((info.adb_port, info.serial.clone()), device);
                }
                Ok(size) => skipped.push(format!(
                    "{}: size {}x{} does not match {:?}",
                    info.serial, size.0, size.1, expected
                )),
                Err(error) => skipped.push(format!("{}: {error}", info.serial)),
            }
        }
        Ok((devices.into_values().collect(), skipped))
    }

    pub fn device(&self, info: InstanceInfo) -> Device {
        Device {
            runtime: self.clone(),
            info,
            session: Mutex::new(Session::new()),
        }
    }
}

pub struct Device {
    runtime: Runtime,
    pub info: InstanceInfo,
    session: Mutex<Session>,
}

impl Device {
    fn locked(&self) -> Result<MutexGuard<'_, Session>> {
        self.session
            .lock()
            .map_err(|_| anyhow!("MuMu session lock failed"))
    }

    fn query_size(&self, session: &mut Session) -> Result<(u32, u32)> {
        let (mut width, mut height) = (0, 0);
        let rc = unsafe {
            (self.runtime.sdk.capture)(
                session.handle,
                0,
                0,
                &mut width,
                &mut height,
                std::ptr::null_mut(),
            )
        };
        ensure!(
            rc == 0 && width > 0 && height > 0,
            "invalid MuMu frame query (status {rc})"
        );
        session.width = width as u32;
        session.height = height as u32;
        Ok((session.width, session.height))
    }

    fn close_locked(&self, session: &mut Session) {
        if session.handle != 0 {
            let _guard = self
                .runtime
                .sdk
                .connection_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            unsafe { (self.runtime.sdk.disconnect)(session.handle) };
            session.handle = 0;
        }
        session.rgba.clear();
    }

    fn connect_locked(&self, session: &mut Session) -> Result<(u32, u32)> {
        if session.handle != 0 {
            return Ok((session.width, session.height));
        }
        let root: Vec<u16> = self
            .runtime
            .root
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        let handle = {
            let _guard = self
                .runtime
                .sdk
                .connection_lock
                .lock()
                .map_err(|_| anyhow!("connection lock failed"))?;
            unsafe { (self.runtime.sdk.connect)(root.as_ptr(), self.info.index) }
        };
        ensure!(handle != 0, "cannot connect to {}", self.info.serial);
        session.handle = handle;
        match self.query_size(session) {
            Ok(size) => Ok(size),
            Err(error) => {
                self.close_locked(session);
                Err(error)
            }
        }
    }

    pub fn connect(&self) -> Result<(u32, u32)> {
        let mut session = self.locked()?;
        self.connect_locked(&mut session)
    }

    pub fn close(&self) -> Result<()> {
        let mut session = self.locked()?;
        self.close_locked(&mut session);
        Ok(())
    }

    pub fn capture(&self, v: &Templates) -> Result<Frame> {
        self.capture_with(v, Frame::from_renderer)
    }

    // Consume one renderer buffer while the session lock keeps the frame stable.
    pub fn capture_with<T>(&self, v: &Templates, read: impl FnOnce(u32, u32, &[u8]) -> Result<T>) -> Result<T> {
        self.with_native_pixels(|w, h, pixels| viewport::with_pixels(v, w, h, pixels, read))
    }

    // Supply labels are only ten pixels tall on a 540p device. Preserve them
    // before resampling the HUD for the standard 1080p template coordinates.
    pub fn capture_native(&self) -> Result<Frame> {
        self.with_native_pixels(Frame::from_renderer)
    }

    fn with_native_pixels<T>(&self, read: impl FnOnce(u32, u32, &[u8]) -> Result<T>) -> Result<T> {
        let mut session = self.locked()?;
        for retry in 0..2 {
            self.connect_locked(&mut session)?;
            let result = self.capture_locked(&mut session);
            match result {
                Ok((w, h)) => {
                    let bytes = w as usize * h as usize * 4;
                    return read(w, h, &session.rgba[..bytes]);
                }
                Err(_) if retry == 0 => {
                    self.close_locked(&mut session);
                }
                Err(error) => return Err(error),
            }
        }
        unreachable!()
    }

    fn capture_locked(&self, session: &mut Session) -> Result<(u32, u32)> {
        let (width, height) = self.query_size(session)?;
        let bytes = usize::try_from(u64::from(width) * u64::from(height) * 4)?;
        let len = i32::try_from(bytes).context("MuMu frame too large")?;
        if session.rgba.len() < bytes {
            session.rgba.resize(bytes, 0);
        }
        let (mut actual_w, mut actual_h) = (width as i32, height as i32);
        let rc = unsafe {
            (self.runtime.sdk.capture)(
                session.handle,
                0,
                len,
                &mut actual_w,
                &mut actual_h,
                session.rgba.as_mut_ptr(),
            )
        };
        ensure!(
            rc == 0 && actual_w == width as i32 && actual_h == height as i32,
            "MuMu capture failed or dimensions changed ({rc})"
        );
        Ok((width, height))
    }

    fn input_size(&self, session: &mut Session) -> Result<(u32, u32)> {
        let previous = self.connect_locked(session)?;
        let current = self.query_size(session)?;
        ensure!(previous == current, "ขนาดจอเปลี่ยน กรุณาตรวจจออีกครั้ง");
        Ok(current)
    }

    pub fn tap(&self, x: i32, y: i32, hold: Duration) -> Result<()> {
        let mut s = self.locked()?;
        let (x, y) = viewport::input(self.input_size(&mut s)?, (x, y))?;
        ensure!(
            unsafe { (self.runtime.sdk.touch_down)(s.handle, 0, x, y) } == 0,
            "touch down failed"
        );
        if !hold.is_zero() {
            thread::sleep(hold);
        }
        ensure!(
            unsafe { (self.runtime.sdk.touch_up)(s.handle, 0) } == 0,
            "touch up failed"
        );
        Ok(())
    }

    pub fn swipe(
        &self,
        from: (i32, i32),
        to: (i32, i32),
        duration: Duration,
        steps: u32,
    ) -> Result<()> {
        let mut s = self.locked()?;
        let size = self.input_size(&mut s)?;
        let from = viewport::input(size, from)?;
        let to = viewport::input(size, to)?;
        let sdk = &self.runtime.sdk;
        ensure!(steps > 0, "swipe requires at least one step");
        ensure!(
            unsafe { (sdk.touch_down)(s.handle, 0, from.0, from.1) } == 0,
            "initial swipe failed"
        );
        let mut moved = true;
        for i in 1..=steps {
            let t = f64::from(i) / f64::from(steps);
            let x = (f64::from(from.0) + f64::from(to.0 - from.0) * t) as i32;
            let y = (f64::from(from.1) + f64::from(to.1 - from.1) * t) as i32;
            if unsafe { (sdk.touch_down)(s.handle, 0, x, y) } != 0 {
                moved = false;
                break;
            }
            thread::sleep(duration / steps);
        }
        let released = unsafe { (sdk.touch_up)(s.handle, 0) } == 0;
        ensure!(moved && released, "swipe failed");
        Ok(())
    }

    /// Hold the virtual joystick with contact 1 while contact 2 taps attack buttons.
    /// The contacts are always released before this short action returns.
    pub fn move_and_attack(
        &self,
        from: (i32, i32),
        to: (i32, i32),
        attacks: &[(i32, i32)],
        hold: Duration,
    ) -> Result<()> {
        self.joystick_taps(from, to, Duration::from_millis(40), attacks, hold)
    }

    /// Move a virtual joystick and optionally tap a second contact while it is held.
    pub fn joystick_taps(
        &self,
        from: (i32, i32),
        to: (i32, i32),
        before_taps: Duration,
        attacks: &[(i32, i32)],
        hold: Duration,
    ) -> Result<()> {
        let mut session = self.locked()?;
        let size = self.input_size(&mut session)?;
        let from = viewport::input(size, from)?;
        let to = viewport::input(size, to)?;
        let attacks = attacks.iter().map(|&p| viewport::input(size, p)).collect::<Result<Vec<_>>>()?;
        let sdk = &self.runtime.sdk;
        let down = sdk
            .finger_down
            .context("MuMu finger touch API unavailable")?;
        let up = sdk.finger_up.context("MuMu finger touch API unavailable")?;
        let handle = session.handle;
        let mut attack_pressed = false;
        let result = (|| -> Result<()> {
            ensure!(
                unsafe { down(handle, 0, 1, from.0, from.1) } == 0,
                "joystick finger down failed"
            );
            thread::sleep(Duration::from_millis(30));
            ensure!(
                unsafe { down(handle, 0, 1, to.0, to.1) } == 0,
                "joystick finger move failed"
            );
            thread::sleep(before_taps);
            for (x, y) in attacks {
                attack_pressed = true;
                ensure!(
                    unsafe { down(handle, 0, 2, x, y) } == 0,
                    "attack finger down failed"
                );
                thread::sleep(Duration::from_millis(45));
                ensure!(unsafe { up(handle, 0, 2) } == 0, "attack finger up failed");
                attack_pressed = false;
                thread::sleep(Duration::from_millis(45));
            }
            thread::sleep(hold);
            Ok(())
        })();
        // Release both contacts even when an input failed or partially completed.
        let attack_released = !attack_pressed || unsafe { up(handle, 0, 2) } == 0;
        let joystick_released = unsafe { up(handle, 0, 1) } == 0;
        if !attack_released || !joystick_released {
            self.close_locked(&mut session);
            bail!("MuMu finger release failed; session closed");
        }
        result?;
        Ok(())
    }

    pub fn key_down(&self, key: i32) -> Result<()> {
        let mut s = self.locked()?;
        self.connect_locked(&mut s)?;
        ensure!(
            unsafe { (self.runtime.sdk.key_down)(s.handle, 0, key) } == 0,
            "key down failed"
        );
        Ok(())
    }

    pub fn key_up(&self, key: i32) -> Result<()> {
        let s = self.locked()?;
        ensure!(
            s.handle != 0 && unsafe { (self.runtime.sdk.key_up)(s.handle, 0, key) } == 0,
            "key release failed"
        );
        Ok(())
    }

    pub fn key(&self, key: i32, hold: Duration) -> Result<()> {
        self.key_down(key)?;
        thread::sleep(hold);
        self.key_up(key)
    }

    pub fn input_text(&self, text: &str) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        ensure!(!text.contains('\0'), "invalid input");
        let len = i32::try_from(text.len())?;
        let mut s = self.locked()?;
        // Don't reopen a session after the caller has verified input focus.
        ensure!(s.handle != 0, "MuMu session closed");
        let mut buffer = String::with_capacity(text.len() + 1);
        buffer.push_str(text);
        buffer.push('\0');
        let rc = unsafe { (self.runtime.sdk.input_text)(s.handle, len, buffer.as_ptr().cast()) };
        crate::accounts::wipe(&mut buffer);
        ensure!(rc == 0, "native input text failed");
        Ok(())
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if let Ok(mut s) = self.session.lock() {
            self.close_locked(&mut s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn recognizes_custom_ports_and_renderer_ready_fallback() {
        let rows = parse_instances(
            json!({
                "2": {"index":2,"name":"BOT-2","adb_port":25000,"is_process_started":true,"is_android_started":false,"player_state":"start_finished"},
                "1": {"index":"1","name":"BOT-1","is_process_started":"1","is_android_started":"yes"},
                "3": {"index":3,"is_process_started":false,"is_android_started":true}
            }),
            true,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].serial, "127.0.0.1:16416");
        assert_eq!(rows[1].serial, "127.0.0.1:25000");
        assert!(rows[1].matches("index:2"));
        assert!(rows[1].matches("25000"));
    }
}
