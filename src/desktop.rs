//! Native egui dashboard. Each running emulator owns its own CLI worker.
mod accounts_ui;

use crate::{
    gold_chain,
    mumu::{self, InstanceInfo},
    update,
};
use anyhow::{anyhow, Result};
use eframe::egui::{self, Color32, FontId, RichText, Vec2};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::{BufRead, BufReader},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

const HIDDEN: u32 = 0x08000000;
const GREEN: Color32 = Color32::from_rgb(86, 207, 164);
const MUTED: Color32 = Color32::from_rgb(153, 169, 188);
const RED: Color32 = Color32::from_rgb(244, 111, 116);
const PANEL: Color32 = Color32::from_rgb(26, 35, 49);
const MAX_LOG: usize = 5000;
const MAX_LOG_BYTES: usize = 1_000_000;
const LOCAL: i32 = -1;
const ACCOUNTS_TAB: usize = 3;

struct Action {
    name: &'static str,
    detail: &'static str,
    args: &'static [&'static str],
}

// A single-line row keeps all seven farm commands accessible in narrow windows.
fn action_grid(
    ui: &mut egui::Ui,
    actions: &'static [Action],
    enabled: bool,
) -> Option<&'static Action> {
    let columns = match ui.available_width() {
        w if w >= 1080.0 => 3,
        w if w >= 680.0 => 2,
        _ => 1,
    };
    ui.spacing_mut().item_spacing.y = if columns == 1 { 4.0 } else { 6.0 };
    let mut clicked = None;
    for row in actions.chunks(columns) {
        ui.columns(columns, |cells| {
            for (cell, action) in cells.iter_mut().zip(row) {
                if action_row(cell, action, enabled, columns == 1) {
                    clicked = Some(action);
                }
            }
        });
    }
    clicked
}

fn action_row(ui: &mut egui::Ui, action: &Action, enabled: bool, compact: bool) -> bool {
    let (title, caption) = action.labels();
    let trial = action.args.contains(&"--single-entry");
    let hint = match action.args[0] {
        "farm" => "เติมยาเมื่อเหลือต่ำกว่า 200 • แลกป้ายทุก 15 นาที",
        "gold-chain" => "ตรวจยา → รับจดหมาย → ฝาก MAX → เปลี่ยนตัว",
        _ => action.detail,
    };
    let fill = if trial {
        Color32::from_rgb(106, 73, 31)
    } else {
        Color32::from_rgb(30, 102, 83)
    };
    let ink = if trial {
        Color32::from_rgb(255, 220, 149)
    } else {
        Color32::from_rgb(202, 255, 234)
    };
    let height = if compact { 30.0 } else { 42.0 };
    egui::Frame::new()
        .fill(PANEL)
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(11, if compact { 3 } else { 8 }))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), height),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let width = if caption == action.name { 112.0 } else { 76.0 };
                    let button = egui::Button::new(RichText::new(caption).strong().color(ink))
                        .fill(fill)
                        .corner_radius(6)
                        .min_size(Vec2::new(width, 30.0));
                    let response = ui.add_enabled(enabled, button);
                    let help = format!("{title}\n{}", action.detail);
                    let clicked = response.on_hover_text(&help).clicked();
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            if compact {
                                ui.add_space(4.0);
                            }
                            ui.add(egui::Label::new(RichText::new(title).size(16.0).strong()).truncate())
                                .on_hover_text(&help);
                            if !compact {
                                ui.add(egui::Label::new(RichText::new(hint).size(13.0).color(MUTED)).truncate())
                                    .on_hover_text(action.detail);
                            }
                        },
                    );
                    clicked
                },
            ).inner
        }).inner
}

impl Action {
    fn labels(&self) -> (&'static str, &'static str) {
        if self.args[0] == "gold-chain" {
            ("กวาดล้าง → ดันทอง Pass 4.3.3", self.name)
        } else if self.args.contains(&"--pass433") {
            ("ดันทอง · Pass 4.3.3", self.name)
        } else {
            (self.name, "เริ่ม")
        }
    }
}

const QUEST: &[Action] = &[
    Action {
        name: "เดินเควสซ้ายจอ ไม่วาร์ป",
        detail: "กดรายการเควสด้านซ้าย",
        args: &["quest", "--left-tracker"],
    },
    Action {
        name: "เควสจากเมนู ไม่วาร์ป",
        detail: "เปิดเมนูและเดินไปหาเป้าหมาย",
        args: &["quest"],
    },
    Action {
        name: "เดินเควสแบบวาร์ป",
        detail: "ใช้การย้ายทันทีเมื่อมีให้ใช้",
        args: &["quest", "--warp"],
    },
    Action {
        name: "กดเควสซ้ายจอแบบวาร์ป",
        detail: "รายการเควสด้านซ้ายและวาร์ป",
        args: &["quest", "--warp-left-tracker"],
    },
    Action {
        name: "กิจกรรมรายวัน",
        detail: "รับรางวัลรายวัน เปิด Skip และหมุนจนตั๋วหมด",
        args: &["daily"],
    },
];
const FARM: &[Action] = &[
    Action {
        name: "ฟาร์มแมพ (AUTO จาก RAM)",
        detail: "อ่าน AUTO จาก RAM • เติมยาเมื่อเหลือต่ำกว่า 200 • แลกป้ายรอบแรกและทุก 15 นาที",
        args: &["farm", "--ram-auto"],
    },
    Action {
        name: "ฟาร์มดันทอง",
        detail: "เลือกชั้นล่างสุดที่ปลดล็อกแยกตามจอ",
        args: &["gold"],
    },
    Action {
        name: "ดันทองต่อเนื่อง",
        detail: "ตรวจยา HP 100 / MP 500 ก่อนลงดัน → รับจดหมายส่วนตัว → ฝาก MAX → เปลี่ยนตัว",
        args: &["gold-chain"],
    },
    Action {
        name: "ฟาร์มดันทอง (ต้นฉบับ)",
        detail: "เข้าดันแบบใหม่ • ล่าแบบต้นฉบับ • โดดคู่ 0.4 วินาที",
        args: &["gold", "--original"],
    },
    Action {
        name: "สงครามตะลุมบอน",
        detail: "จับคู่และต่อสู้ในช่วงกิจกรรม",
        args: &["battle"],
    },
    Action {
        name: "รีจอยเข้าเกม",
        detail: "กลับเข้าเกมหนึ่งครั้งจากหน้าหลุด",
        args: &["rejoin"],
    },
    Action {
        name: "ทดสอบดันทอง",
        detail: "ใช้สิทธิ์จอละ 1 รอบ • สูงสุด 9 นาที",
        args: &["gold", "--pass433", "--single-entry", "--combat-log", "--minutes", "9"],
    },
];
const MARKET: &[Action] = &[
    Action {
        name: "ขายผนึก",
        detail: "เปิดตลาด → ขาย → หมวดผนึก (ดาบ)",
        args: &["sell"],
    },
    Action {
        name: "ขายขยะในกระเป๋า",
        detail: "เปิดและขยายกระเป๋า → ขายขยะตามภาพ",
        args: &["junk"],
    },
    Action {
        name: "สรุปเงิน (ทอง)",
        detail: "อ่านยอดทองของจอที่เลือก",
        args: &["money"],
    },
    Action {
        name: "เปลี่ยนโซน",
        detail: "จอ 0 ไปโซน 1 จอ 1–10 ตามเลขจอ วนเมื่อโซนไม่พอ",
        args: &["zone"],
    },
];
const CAPTURE: Action = Action {
    name: "จับภาพ MuMu",
    detail: "บันทึกภาพ Native ลง shots",
    args: &["shot"],
};
const PRICE: Action = Action {
    name: "ดูราคาที่ตั้งไว้",
    detail: "",
    args: &["config"],
};
const NATIVE_CHECK: Action = Action {
    name: "เช็ค Native",
    detail: "ตรวจการเชื่อมต่อและความละเอียด",
    args: &["quest", "--list"],
};

enum Event {
    Devices(Result<Vec<InstanceInfo>, String>),
    Line(i32, String, bool),
    Finished(i32, bool, bool),
    Update(Result<Option<update::Release>, String>),
    Prepared(Result<PathBuf, String>),
}

#[derive(Clone)]
struct Sender {
    tx: mpsc::SyncSender<Event>,
    ctx: egui::Context,
}
impl Sender {
    fn send(&self, event: Event) {
        self.ctx.request_repaint();
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }
}

struct Job {
    label: String,
    stop: Arc<AtomicBool>,
    stopping: bool,
}

struct LogLine {
    index: i32,
    text: String,
    error: bool,
}

#[derive(Default)]
struct GoldProgress {
    counts: BTreeMap<i32, u64>,
    skipped: BTreeSet<i32>,
    interrupted: BTreeMap<i32, u64>,
}

impl GoldProgress {
    fn start(&mut self, index: i32, action: &str) {
        self.skipped.remove(&index);
        if action == "gold-chain" {
            // A group retry can include a finished device still on the roster.
            // Preserve its count until the worker confirms a new run.
            self.counts.entry(index).or_insert(0);
        } else {
            self.counts.remove(&index);
            self.interrupted.remove(&index);
        }
    }

    fn finish(&mut self, index: i32, success: bool, stopped: bool) {
        if self.skipped.contains(&index) {
            return;
        }
        if success && !stopped {
            self.interrupted.remove(&index);
        } else if let Some(&total) = self.counts.get(&index) {
            self.interrupted.insert(index, total);
        }
    }

    // Absolute totals make repeated messages harmless. Keep the last value on
    // finish, stop or error, independently of log rotation and device refresh.
    fn accept(&mut self, index: i32, line: &str) -> bool {
        let Some(count) = self.counts.get_mut(&index) else {
            return false;
        };
        if line == gold_chain::RESUMING {
            *count = self.interrupted.get(&index).copied().unwrap_or(0);
            return true;
        }
        if line == gold_chain::AT_ROSTER {
            self.skipped.insert(index);
            if *count == 0 {
                self.counts.remove(&index);
            }
            return true;
        }
        let Some(total) = line
            .strip_prefix(gold_chain::PROGRESS_PREFIX)
            .and_then(|s| s.parse::<u64>().ok())
        else {
            return false;
        };
        if total == 0 {
            self.interrupted.remove(&index);
            *count = 0;
        } else {
            let base = self.interrupted.get(&index).copied().unwrap_or(0);
            *count = (*count).max(base.saturating_add(total));
        }
        true
    }
}

fn read_pipe<R: std::io::Read + Send + 'static>(
    stream: R,
    index: i32,
    error: bool,
    sender: Sender,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut stream = BufReader::new(stream);
        let mut buffer = Vec::new();
        while let Ok(n) = stream.read_until(b'\n', &mut buffer) {
            if n == 0 {
                break;
            }
            let text = String::from_utf8_lossy(&buffer);
            let line = text
                .trim_end_matches(['\n', '\r'])
                .chars()
                .take(8192)
                .collect();
            sender.send(Event::Line(index, line, error));
            buffer.clear();
        }
    })
}

fn uses_stop_file(action: &str) -> bool {
    matches!(
        action,
        "quest" | "gold" | "gold-chain" | "battle" | "farm" | "rejoin" | "daily" | "junk"
    )
}

fn launch_worker(
    root: PathBuf,
    index: i32,
    args: &'static [&'static str],
    stop: Arc<AtomicBool>,
    sender: Sender,
) {
    thread::spawn(move || {
        let result = (|| -> Result<(bool, bool)> {
            let mut command = Command::new(std::env::current_exe()?);
            command
                .creation_flags(HIDDEN)
                .current_dir(&root)
                .arg("--worker")
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if args[0] == "gold-chain" {
                command.env(gold_chain::PROGRESS_ENV, "1");
            }
            if index != LOCAL {
                command.arg(format!("index:{index}"));
            }
            let graceful = uses_stop_file(args[0]);
            let stop_file = root.join(format!(
                "{}-stop-{}-{index}.flag",
                args[0],
                std::process::id()
            ));
            if graceful {
                if stop_file.exists() {
                    std::fs::remove_file(&stop_file)?;
                }
                command.arg("--stop-file").arg(&stop_file);
            }
            let mut child = command.spawn()?;
            let output = read_pipe(
                child
                    .stdout
                    .take()
                    .ok_or_else(|| anyhow!("stdout unavailable"))?,
                index,
                false,
                sender.clone(),
            );
            let errors = read_pipe(
                child
                    .stderr
                    .take()
                    .ok_or_else(|| anyhow!("stderr unavailable"))?,
                index,
                true,
                sender.clone(),
            );
            let mut stopping = None;
            let status = loop {
                if let Some(status) = child.try_wait()? {
                    break status;
                }
                if stop.load(Ordering::Relaxed) && stopping.is_none() {
                    stopping = Some(Instant::now());
                    if !graceful || std::fs::write(&stop_file, b"stop").is_err() {
                        let _ = child.kill();
                    }
                }
                if stopping.is_some_and(|time| time.elapsed() > Duration::from_secs(15)) {
                    let _ = child.kill();
                }
                thread::sleep(Duration::from_millis(100));
            };
            let _ = output.join();
            let _ = errors.join();
            if graceful {
                let _ = std::fs::remove_file(stop_file);
            }
            Ok((status.success(), stopping.is_some()))
        })();
        match result {
            Ok((success, stopped)) => sender.send(Event::Finished(index, success, stopped)),
            Err(error) => {
                sender.send(Event::Line(index, format!("ผิดพลาด: {error:#}"), true));
                sender.send(Event::Finished(index, false, false));
            }
        }
    });
}

struct Dashboard {
    root: PathBuf,
    sender: Sender,
    receiver: mpsc::Receiver<Event>,
    devices: Vec<InstanceInfo>,
    selected: BTreeSet<i32>,
    jobs: BTreeMap<i32, Job>,
    gold_progress: GoldProgress,
    statuses: BTreeMap<i32, String>,
    logs: VecDeque<LogLine>,
    log_bytes: usize,
    auto_scroll: bool,
    refreshing: bool,
    checked_devices: bool,
    device_error: Option<String>,
    checking: bool,
    release: Option<update::Release>,
    update_text: String,
    installing: bool,
    show_update: bool,
    closing: bool,
    tab: usize,
    accounts: accounts_ui::AccountPage,
    money: BTreeMap<i32, u64>,
}

fn device_row(
    ui: &mut egui::Ui,
    device: &InstanceInfo,
    selected: &mut bool,
    job: Option<&Job>,
    status: Option<&str>,
    count: Option<u64>,
) -> bool {
    let fill = if *selected && device.running {
        Color32::from_rgb(29, 58, 57)
    } else {
        PANEL
    };
    let (label, color) = match job {
        Some(job) if job.stopping => ("กำลังหยุด…", RED),
        Some(job) => (job.label.as_str(), GREEN),
        None if !device.running => ("ปิดอยู่", MUTED),
        None => (
            status.unwrap_or("พร้อม"),
            if status.is_some() { MUTED } else { GREEN },
        ),
    };
    let simple = job.is_none() && count.is_none() && (!device.running || status.is_none());
    let name = || egui::Label::new(RichText::new(&device.name).size(13.0).color(MUTED)).truncate();
    let mut stop = false;
    egui::Frame::new()
        .fill(fill)
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 32.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let id = RichText::new(format!("จอ {}", device.index)).strong();
                    ui.add_enabled(device.running, egui::Checkbox::new(selected, id));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(job) = job {
                            stop = ui
                                .add_enabled(
                                    !job.stopping,
                                    egui::Button::new(RichText::new("หยุด").color(RED))
                                        .min_size(Vec2::new(38.0, 25.0)),
                                )
                                .clicked();
                        }
                        if simple {
                            ui.label(RichText::new(label).size(13.0).color(color));
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(name()).on_hover_text(&device.name);
                                },
                            );
                        } else {
                            // Keep progress and Stop visible without growing a running row.
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.horizontal(|ui| {
                                    ui.set_height(16.0);
                                    if let Some(n) = count {
                                        ui.label(
                                            RichText::new(format!("สำเร็จ {n} ตัว"))
                                                .size(13.0)
                                                .color(GREEN),
                                        )
                                        .on_hover_text("ดันทองต่อเนื่อง • รับของและฝากเงินครบแล้ว");
                                    }
                                    ui.add(name()).on_hover_text(&device.name);
                                });
                                ui.add(
                                    egui::Label::new(RichText::new(label).size(13.0).color(color))
                                        .truncate(),
                                )
                                .on_hover_text(label);
                            });
                        }
                    });
                },
            );
        });
    stop
}

impl Dashboard {
    fn new(root: &Path, ctx: &egui::Context) -> Self {
        let (tx, receiver) = mpsc::sync_channel(2048);
        let mut app = Self {
            root: root.to_path_buf(),
            sender: Sender {
                tx,
                ctx: ctx.clone(),
            },
            receiver,
            devices: vec![],
            selected: BTreeSet::new(),
            jobs: BTreeMap::new(),
            gold_progress: GoldProgress::default(),
            statuses: BTreeMap::new(),
            logs: VecDeque::new(),
            log_bytes: 0,
            auto_scroll: true,
            refreshing: false,
            checked_devices: false,
            device_error: None,
            checking: false,
            release: None,
            update_text: String::new(),
            installing: false,
            show_update: false,
            closing: false,
            tab: 0,
            accounts: accounts_ui::AccountPage::default(),
            money: BTreeMap::new(),
        };
        if let Ok(message) = std::fs::read_to_string(root.join(".update-status.txt")) {
            app.log(LOCAL, message, false);
        }
        app.refresh();
        app.check_update();
        app
    }

    fn refresh(&mut self) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        let sender = self.sender.clone();
        thread::spawn(move || {
            let devices = mumu::find_install_root()
                .and_then(|root| mumu::list_instances(&root, false))
                .map_err(|error| format!("{error:#}"));
            sender.send(Event::Devices(devices));
        });
    }

    fn check_update(&mut self) {
        if self.checking || self.installing {
            return;
        }
        self.checking = true;
        self.update_text = "กำลังตรวจสอบเวอร์ชันล่าสุด…".into();
        let sender = self.sender.clone();
        thread::spawn(move || {
            sender.send(Event::Update(update::check().map_err(|e| format!("{e:#}"))))
        });
    }

    fn download_update(&mut self) {
        if self.installing || !self.jobs.is_empty() {
            return;
        }
        let Some(release) = self.release.clone() else {
            return;
        };
        self.installing = true;
        self.update_text = format!("กำลังดาวน์โหลด v{} และตรวจสอบไฟล์…", release.version);
        let root = self.root.clone();
        let sender = self.sender.clone();
        thread::spawn(move || {
            sender.send(Event::Prepared(
                update::prepare(&root, &release).map_err(|e| format!("{e:#}")),
            ))
        });
    }

    fn log(&mut self, index: i32, text: String, error: bool) {
        self.log_bytes += text.len();
        self.logs.push_back(LogLine { index, text, error });
        while self.logs.len() > MAX_LOG || self.log_bytes > MAX_LOG_BYTES {
            if let Some(first) = self.logs.pop_front() {
                self.log_bytes -= first.text.len();
            }
        }
    }

    fn start(&mut self, index: i32, action: &'static Action) {
        if self.jobs.contains_key(&index) || self.installing || self.closing {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.gold_progress.start(index, action.args[0]);
        self.log(index, format!("เริ่ม {}", action.name), false);
        self.jobs.insert(
            index,
            Job {
                label: action.name.into(),
                stop: stop.clone(),
                stopping: false,
            },
        );
        launch_worker(
            self.root.clone(),
            index,
            action.args,
            stop,
            self.sender.clone(),
        );
    }

    fn start_selected(&mut self, action: &'static Action) {
        let indices: Vec<_> = self
            .devices
            .iter()
            .filter(|d| {
                d.running && self.selected.contains(&d.index) && !self.jobs.contains_key(&d.index)
            })
            .map(|d| d.index)
            .collect();
        if action.args[0] == "money" {
            self.money.clear();
        }
        for index in indices {
            self.start(index, action);
        }
    }

    fn stop(&mut self, index: i32) {
        if let Some(job) = self.jobs.get_mut(&index) {
            job.stop.store(true, Ordering::Relaxed);
            job.stopping = true;
        }
    }

    fn stop_all(&mut self) {
        for index in self.jobs.keys().copied().collect::<Vec<_>>() {
            self.stop(index);
        }
    }

    fn process_events(&mut self, ctx: &egui::Context) {
        for _ in 0..600 {
            let Ok(event) = self.receiver.try_recv() else {
                break;
            };
            match event {
                Event::Devices(result) => {
                    self.refreshing = false;
                    match result {
                        Ok(devices) => {
                            self.selected.retain(|index| {
                                devices.iter().any(|d| d.index == *index && d.running)
                            });
                            if !self.checked_devices {
                                self.selected
                                    .extend(devices.iter().filter(|d| d.running).map(|d| d.index));
                            }
                            let first_scan = !self.checked_devices;
                            self.checked_devices = true;
                            self.device_error = None;
                            self.devices = devices;
                            if first_scan {
                                let mut args = std::env::args().skip(1);
                                if args.next().as_deref() == Some("--resume-farm") {
                                    let requested: BTreeSet<i32> = args
                                        .filter_map(|arg| arg.parse().ok())
                                        .collect();
                                    self.selected.retain(|id| requested.contains(id));
                                    // Resuming existing jobs must not replay the initial trade.
                                    const RESUME: Action = Action {
                                        args: &["farm", "--ram-auto", "--resume-field"],
                                        ..FARM[0]
                                    };
                                    self.start_selected(&RESUME);
                                }
                            }
                        }
                        Err(error) => self.device_error = Some(error),
                    }
                }
                Event::Line(index, line, error) => {
                    if !error
                        && self.jobs.contains_key(&index)
                        && self.gold_progress.accept(index, &line)
                    {
                        continue;
                    }
                    if let Some((_, amount)) = line
                        .strip_prefix("รวม 1/1 เครื่อง")
                        .and_then(|s| s.split_once(':'))
                    {
                        if let Some(value) = amount
                            .trim()
                            .strip_suffix(" ทอง")
                            .and_then(|s| s.replace(',', "").parse().ok())
                        {
                            self.money.insert(index, value);
                        }
                    }
                    self.log(index, line, error);
                }
                Event::Finished(index, success, stopped) => {
                    self.gold_progress.finish(index, success, stopped);
                    let label = self
                        .jobs
                        .remove(&index)
                        .map(|job| job.label)
                        .unwrap_or_default();
                    let status = if stopped {
                        "หยุดแล้ว"
                    } else if success && self.gold_progress.skipped.contains(&index) {
                        "ข้าม • อยู่หน้าเลือกตัวละคร"
                    } else if success {
                        "เสร็จแล้ว"
                    } else {
                        "ผิดพลาด"
                    };
                    self.statuses.insert(index, status.into());
                    self.log(index, format!("{label} — {status}"), !success && !stopped);
                }
                Event::Update(result) => {
                    self.checking = false;
                    match result {
                        Ok(Some(release)) => {
                            self.update_text = format!("มีเวอร์ชันใหม่ v{}", release.version);
                            self.release = Some(release);
                        }
                        Ok(None) => {
                            self.update_text = "ใช้เวอร์ชันล่าสุดแล้ว".into();
                            self.release = None;
                        }
                        Err(_) => self.update_text = "ตรวจสอบเวอร์ชันไม่สำเร็จ กรุณาลองใหม่".into(),
                    }
                }
                Event::Prepared(result) => match result {
                    Ok(stage) => match update::start_install(&self.root, &stage) {
                        Ok(()) => {
                            self.update_text = "กำลังติดตั้งและเปิดโปรแกรมใหม่".into();
                            self.installing = false;
                            self.closing = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        Err(error) => {
                            self.installing = false;
                            self.update_text = format!("เริ่มติดตั้งไม่ได้: {error:#}");
                        }
                    },
                    Err(error) => {
                        self.installing = false;
                        self.update_text = format!("ดาวน์โหลดไม่สำเร็จ: {error}");
                    }
                },
            }
        }
        if self.closing && self.jobs.is_empty() && !self.installing {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(150));
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(RichText::new("Quest Rust").size(27.0).strong().color(GREEN));
            ui.label(RichText::new(format!("v{}", update::VERSION)).color(MUTED));
            ui.separator();
            ui.label(RichText::new("MuMu Native").color(MUTED))
                .on_hover_text("รองรับ 960×540 และ 1920×1080 แยกตามจออัตโนมัติ");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(if self.release.is_some() {
                        "⬆ อัปเดตใหม่"
                    } else {
                        "อัปเดต"
                    })
                    .clicked()
                {
                    self.show_update = true;
                }
                let count = self.jobs.keys().filter(|&&index| index != LOCAL).count();
                ui.label(
                    RichText::new(format!("ทำงาน {count} จอ")).color(if count > 0 {
                        GREEN
                    } else {
                        MUTED
                    }),
                );
            });
        });
        let hint = if self.tab == ACCOUNTS_TAB {
            "เลือกจอในหน้าบัญชีเกมเพื่อบันทึกทีละจอ ช่องเลือกงานทางซ้ายไม่มีผลกับบัญชี"
        } else {
            "เลือกจอ แล้วกดงานที่ต้องการ แต่ละจอทำงานแยกกันได้"
        };
        ui.label(RichText::new(hint).color(MUTED));
    }

    fn device_list(&mut self, ui: &mut egui::Ui) {
        let online = self.devices.iter().filter(|d| d.running).count();
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            ui.heading("เครื่อง MuMu");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("เปิด {online}/{}", self.devices.len())).color(GREEN),
                );
                if self.refreshing {
                    ui.spinner();
                }
            });
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.spacing_mut().button_padding = Vec2::new(5.0, 3.0);
            let narrow = ui.available_width() < 215.0;
            if ui
                .button(if narrow {
                    "เลือกหมด"
                } else {
                    "เลือกทั้งหมด"
                })
                .clicked()
            {
                self.selected = self
                    .devices
                    .iter()
                    .filter(|d| d.running)
                    .map(|d| d.index)
                    .collect();
            }
            if ui
                .button(if narrow {
                    "ยกเลิก"
                } else {
                    "ยกเลิกเลือก"
                })
                .clicked()
            {
                self.selected.clear();
            }
            if ui
                .add_enabled(!self.refreshing, egui::Button::new("รีเฟรช"))
                .clicked()
            {
                self.refresh();
            }
        });
        if let Some(error) = &self.device_error {
            ui.colored_label(RED, error);
        }
        if self.devices.is_empty() && !self.refreshing {
            ui.label("ยังไม่พบเครื่องที่เปิดอยู่");
        }
        ui.separator();
        let mut stops = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt("devices")
            .show(ui, |ui| {
                for device in &self.devices {
                    let was_selected = self.selected.contains(&device.index);
                    let mut selected = was_selected;
                    let stop = ui
                        .push_id(device.index, |ui| {
                            device_row(
                                ui,
                                device,
                                &mut selected,
                                self.jobs.get(&device.index),
                                self.statuses.get(&device.index).map(String::as_str),
                                self.gold_progress.counts.get(&device.index).copied(),
                            )
                        })
                        .inner;
                    if selected != was_selected {
                        if selected {
                            self.selected.insert(device.index);
                        } else {
                            self.selected.remove(&device.index);
                        }
                    }
                    if stop {
                        stops.push(device.index);
                    }
                }
            });
        for index in stops {
            self.stop(index);
        }
    }

    fn actions(&mut self, ui: &mut egui::Ui) {
        let ready = self
            .devices
            .iter()
            .filter(|d| {
                d.running && self.selected.contains(&d.index) && !self.jobs.contains_key(&d.index)
            })
            .count();
        ui.horizontal(|ui| {
            if self.tab == ACCOUNTS_TAB {
                ui.heading("บัญชีสำหรับรีจอย");
            } else {
                ui.heading("สั่งงาน");
                ui.label(
                    RichText::new(format!("เลือก {} จอ · พร้อม {ready}", self.selected.len()))
                        .color(MUTED),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !self.jobs.is_empty(),
                        egui::Button::new(RichText::new("■ หยุดทุกงาน").color(RED)),
                    )
                    .clicked()
                {
                    self.stop_all();
                }
            });
        });
        let previous_tab = self.tab;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = Vec2::new(11.0, 4.0);
            for (i, label) in ["เควส", "ฟาร์ม / ต่อสู้", "ขาย / จัดการ", "บัญชีเกม"].iter().enumerate()
            {
                ui.selectable_value(&mut self.tab, i, *label);
            }
        });
        ui.add_space(8.0);
        if self.tab == ACCOUNTS_TAB {
            ui.add_enabled_ui(!self.installing && !self.closing, |ui| {
                self.accounts.show(ui, &self.devices);
            });
            return;
        }
        if previous_tab == ACCOUNTS_TAB {
            self.accounts = accounts_ui::AccountPage::default();
        }
        let actions = [QUEST, FARM, MARKET][self.tab];
        let enabled = ready > 0 && !self.installing && !self.closing;
        // Reserve space for tools and the log. Only the action list scrolls on short windows.
        egui::ScrollArea::vertical()
            .id_salt(("actions", self.tab))
            .max_height((ui.available_height() - 157.0).max(130.0))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if let Some(action) = action_grid(ui, actions, enabled) {
                    self.start_selected(action);
                }
            });
        ui.add_space(4.0);
        self.utility_buttons(ui, enabled);
    }

    fn utility_buttons(&mut self, ui: &mut egui::Ui, enabled: bool) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = Vec2::new(8.0, 3.0);
            if ui
                .add_enabled(enabled, egui::Button::new(NATIVE_CHECK.name))
                .clicked()
            {
                self.start_selected(&NATIVE_CHECK);
            }
            if ui
                .add_enabled(enabled, egui::Button::new(CAPTURE.name))
                .clicked()
            {
                self.start_selected(&CAPTURE);
            }
            if ui
                .add_enabled(
                    !self.jobs.contains_key(&LOCAL) && !self.installing,
                    egui::Button::new(PRICE.name),
                )
                .clicked()
            {
                self.start(LOCAL, &PRICE);
            }
            if ui.button("CropTemplate").clicked() {
                if let Err(error) = std::env::current_exe().and_then(|exe| {
                    Command::new(exe)
                        .arg("--crop")
                        .creation_flags(HIDDEN)
                        .spawn()
                }) {
                    self.log(LOCAL, error.to_string(), true);
                }
            }
        });
    }

    fn log_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("LOG รวม");
            ui.checkbox(&mut self.auto_scroll, "เลื่อนตาม");
            if ui.button("ล้าง LOG").clicked() {
                self.logs.clear();
                self.log_bytes = 0;
            }
            if ui.button("คัดลอก").clicked() {
                let text = self
                    .logs
                    .iter()
                    .map(|line| format!("[{}] {}", line.index, line.text))
                    .collect::<Vec<_>>()
                    .join("\n");
                ui.ctx().copy_text(text);
            }
        });
        if !self.money.is_empty() {
            ui.colored_label(
                GREEN,
                format!(
                    "ทองรวม {} จอ  •  {}",
                    self.money.len(),
                    crate::game::fmt(self.money.values().sum())
                ),
            );
        }
        egui::Frame::new()
            .fill(Color32::from_rgb(13, 21, 31))
            .corner_radius(8)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(
                    ui.available_width(),
                    ui.available_height().max(100.0),
                ));
                if self.logs.is_empty() {
                    ui.label(RichText::new("ผลการทำงานจะแสดงที่นี่").color(MUTED));
                }
                egui::ScrollArea::both()
                    .id_salt("log")
                    .stick_to_bottom(self.auto_scroll)
                    .auto_shrink([false, false])
                    .show_rows(ui, 18.0, self.logs.len(), |ui, range| {
                        for line in self.logs.range(range) {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "[{}] {}",
                                        if line.index == LOCAL {
                                            "โปรแกรม".into()
                                        } else {
                                            format!("จอ {}", line.index)
                                        },
                                        line.text
                                    ))
                                    .size(13.0)
                                    .color(if line.error {
                                        RED
                                    } else {
                                        Color32::from_rgb(218, 228, 237)
                                    }),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend),
                            );
                        }
                    });
            });
    }

    fn update_window(&mut self, ctx: &egui::Context) {
        if !self.show_update {
            return;
        }
        let mut open = self.show_update;
        egui::Window::new("อัปเดต Quest Rust")
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .resizable(true)
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.label(format!("เวอร์ชันที่ใช้อยู่ v{}", update::VERSION));
                ui.add_space(8.0);
                ui.label(&self.update_text);
                if self.checking || self.installing {
                    ui.spinner();
                }
                if self.release.is_some() {
                    ui.separator();
                    ui.label("โปรแกรมจะปิดและเปิดใหม่หลังติดตั้ง เสร็จงานทุกจอก่อนอัปเดต");
                    if ui
                        .add_enabled(
                            !self.installing && !self.checking && self.jobs.is_empty(),
                            egui::Button::new("ดาวน์โหลดและอัปเดต"),
                        )
                        .clicked()
                    {
                        self.download_update();
                    }
                }
                if ui
                    .add_enabled(
                        !self.checking && !self.installing,
                        egui::Button::new("ตรวจเวอร์ชันล่าสุด"),
                    )
                    .clicked()
                {
                    self.check_update();
                }
            });
        self.show_update = open;
    }
}

impl eframe::App for Dashboard {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_events(ctx);
        if ctx.input(|i| i.viewport().close_requested())
            && (!self.jobs.is_empty() || self.installing)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !self.installing {
                self.closing = true;
                self.stop_all();
            }
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(14, 8)),
            )
            .show(ui, |ui| self.header(ui));
        egui::Panel::left("devices")
            .resizable(true)
            .default_size(250.0)
            .min_size(210.0)
            .max_size(340.0)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(19, 27, 39))
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ui, |ui| self.device_list(ui));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(17, 25, 36))
                    .inner_margin(egui::Margin::same(15)),
            )
            .show(ui, |ui| {
                self.actions(ui);
                ui.add_space(4.0);
                ui.separator();
                self.log_panel(ui);
            });
        self.update_window(ui.ctx());
    }
}

fn style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(windows) = std::env::var_os("WINDIR") {
        if let Ok(data) = std::fs::read(PathBuf::from(windows).join("Fonts/tahoma.ttf")) {
            fonts
                .font_data
                .insert("Thai".into(), Arc::new(egui::FontData::from_owned(data)));
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .insert(0, "Thai".into());
            }
        }
    }
    ctx.set_fonts(fonts);
    let mut style = egui::Style {
        visuals: egui::Visuals::dark(),
        ..Default::default()
    };
    style.visuals.panel_fill = Color32::from_rgb(17, 25, 36);
    style.visuals.window_fill = PANEL;
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(42, 58, 74);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(54, 86, 91);
    style.visuals.selection.bg_fill = Color32::from_rgb(40, 91, 79);
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style
        .text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(15.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(14.0));
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_style_of(egui::Theme::Dark, style);
}

pub fn run(root: &Path) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1130.0, 760.0])
            .with_min_inner_size([800.0, 620.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let root = root.to_path_buf();
    eframe::run_native(
        "Quest Rust — MuMu Dashboard",
        options,
        Box::new(move |cc| {
            style(&cc.egui_ctx);
            Ok(Box::new(Dashboard::new(&root, &cc.egui_ctx)))
        }),
    )
    .map_err(|error| anyhow!("{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_devices_fit_the_short_dashboard_even_with_jobs() {
        let ctx = egui::Context::default();
        style(&ctx);
        let job = Job {
            label: "ดันทองต่อเนื่อง • กำลังรับจดหมายและฝากเงิน".into(),
            stop: Arc::new(AtomicBool::new(false)),
            stopping: false,
        };
        // 620pt window minus header, panel margins and device toolbar.
        for width in [186.0, 226.0, 316.0] {
            for active in [false, true] {
                let mut output = ctx.run_ui(Default::default(), |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let top = ui.cursor().top();
                    for index in 0..10 {
                        let device = InstanceInfo {
                            index,
                            name: format!("MuMu {index} ชื่อยาวสำหรับทดสอบการตัดข้อความ"),
                            adb_port: 0,
                            serial: String::new(),
                            running: active || index % 2 == 0,
                            pid: None,
                        };
                        let mut selected = device.running;
                        let row = ui.push_id(index, |ui| {
                            device_row(
                                ui,
                                &device,
                                &mut selected,
                                active.then_some(&job),
                                None,
                                active.then_some(6),
                            )
                        });
                        assert!(!row.inner);
                        assert_eq!(selected, device.running);
                        assert!(
                            row.response.rect.width() <= width + 1.0,
                            "row {:?}",
                            row.response.rect
                        );
                    }
                    let height = ui.min_rect().bottom() - top;
                    assert!(
                        height <= 445.0,
                        "width={width} active={active} height={height}"
                    );
                });
                output.textures_delta.clear();
            }
        }
    }

    #[test]
    fn farm_commands_fit_without_scrolling() {
        let ctx = egui::Context::default();
        style(&ctx);
        // Space left after the sidebar, toolbar and log at minimum and default sizes.
        for (width, height) in [(428.0, 290.0), (518.0, 290.0), (850.0, 270.0), (1200.0, 210.0)] {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                ui.set_width(width);
                let start = ui.cursor().top();
                assert!(action_grid(ui, FARM, true).is_none());
                let used = ui.min_rect().bottom() - start;
                assert!(used <= height, "width {width} used {used} of {height}");
                assert!(ui.min_rect().width() <= width + 1.0);
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn resumed_dungeon_keeps_only_the_interrupted_run() {
        let mut p = GoldProgress::default();
        let marker = |count| format!("{}{count}", gold_chain::PROGRESS_PREFIX);
        p.start(5, "gold-chain");
        p.accept(5, &marker(4));
        p.finish(5, false, false);
        p.start(5, "gold-chain");
        assert!(p.accept(5, gold_chain::RESUMING));
        assert_eq!(p.counts[&5], 4);
        p.accept(5, &marker(1));
        p.accept(5, &marker(1));
        assert_eq!(p.counts[&5], 5);
        p.finish(5, true, true);
        p.start(5, "gold-chain");
        p.accept(5, &marker(0));
        p.accept(5, &marker(1));
        assert_eq!(p.counts[&5], 1);
        p.finish(5, true, false);
        p.start(5, "gold-chain");
        p.accept(5, gold_chain::RESUMING);
        assert_eq!(p.counts[&5], 0);
    }

    #[test]
    fn gold_counts_are_absolute_and_independent_per_device() {
        let mut progress = GoldProgress::default();
        let marker = |count| format!("{}{count}", gold_chain::PROGRESS_PREFIX);
        progress.start(8, "gold-chain");
        progress.start(9, "gold-chain");
        assert_eq!(progress.counts[&8], 0);
        assert!(!progress.accept(8, "ดันทองต่อเนื่อง -> เริ่มตัวละครลำดับที่ 1"));
        assert!(!progress.accept(8, &format!("{}x", marker(5))));
        assert!(!progress.accept(1, &marker(1)));
        for (index, count) in [(8, 1), (9, 1), (8, 2), (8, 2), (8, 1)] {
            assert!(progress.accept(index, &marker(count)));
        }
        assert_eq!(progress.counts[&8], 2);
        assert_eq!(progress.counts[&9], 1);
        progress.start(8, "gold-chain");
        assert!(progress.accept(8, gold_chain::AT_ROSTER));
        assert_eq!(progress.counts[&8], 2);
        assert!(progress.skipped.contains(&8));
        progress.start(8, "gold-chain");
        assert!(!progress.skipped.contains(&8));
        assert!(progress.accept(8, &marker(0)));
        assert_eq!(progress.counts[&8], 0);
        progress.start(8, "farm");
        assert!(!progress.accept(8, &marker(3)));
        assert!(!progress.counts.contains_key(&8));
        assert_eq!(progress.counts[&9], 1);
        progress.start(7, "gold-chain");
        assert!(progress.accept(7, gold_chain::AT_ROSTER));
        assert!(!progress.counts.contains_key(&7));
    }

    #[test]
    fn gold_test_is_opt_in_and_keeps_legacy_actions() {
        let gold: Vec<_> = FARM.iter().filter(|a| a.args[0] == "gold").collect();
        assert_eq!(gold.len(), 3);
        assert_eq!(gold[0].args, ["gold"]);
        assert_eq!(gold[1].args, ["gold", "--original"]);
        for action in QUEST.iter().chain(FARM).chain(MARKET) {
            if action.name != "ทดสอบดันทอง" && action.name != "ดันทองต่อเนื่อง" {
                assert_eq!(action.labels(), (action.name, "เริ่ม"));
                assert!(!action.args.contains(&"--pass433"));
            }
        }
        assert_eq!(gold[2].labels().1, "ทดสอบดันทอง");
        let mut args: Vec<_> = gold[2].args[1..].iter().map(|s| s.to_string()).collect();
        args.extend(["index:2".into(), "--stop-file".into(), "gold-stop.flag".into()]);
        assert_eq!(crate::pos(&args), Some("index:2"));
        assert_eq!(crate::value(&args, "--minutes"), Some("9"));
        assert_eq!(crate::value(&args, "--stop-file"), Some("gold-stop.flag"));
        assert!(crate::flag(&args, "--pass433") && crate::flag(&args, "--single-entry"));
        assert!(!crate::flag(&args, "--original"));
    }

    #[test]
    fn continuous_gold_has_its_own_worker_and_stop_file() {
        let mut actions = FARM.iter().filter(|a| a.args[0] == "gold-chain");
        let chain = actions.next().expect("continuous Gold Dungeon action");
        assert!(actions.next().is_none());
        assert_eq!(chain.labels().1, "ดันทองต่อเนื่อง");
        assert_eq!(chain.args, ["gold-chain"]);
        assert!(uses_stop_file(chain.args[0]));
        let args = ["index:10", "--stop-file", "gold-chain-stop-123-10.flag"].map(String::from);
        crate::gold_chain::check_args(&args).unwrap();
        let resume = ["index:10", "--resume-next", "--stop-file", "chain.flag"].map(String::from);
        crate::gold_chain::check_args(&resume).unwrap();
        for extra in ["--look", "--dry", "--preview", "--stop-file", "index:9"] {
            let unsupported = ["index:10", extra].map(String::from);
            assert!(crate::gold_chain::check_args(&unsupported).is_err());
        }
        assert_eq!(crate::pos(&args), Some("index:10"));
        assert_eq!(crate::value(&args, "--stop-file"), Some(args[2].as_str()));
    }

    #[test]
    fn continuous_gold_does_not_default_to_every_device() {
        let args = ["gold-chain", "--stop-file", "stop.flag"].map(String::from);
        // Use a file as a root so even a broken guard cannot reach live devices.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let error = crate::run_worker(&root, &args).unwrap_err();
        assert!(error.to_string().contains("ต้องระบุจอ"));
    }
}
