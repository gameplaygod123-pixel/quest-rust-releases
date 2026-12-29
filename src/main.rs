mod accounts;
mod reader;
mod battle;
mod channel;
mod crop;
mod daily;
mod desktop;
mod farm;
mod auto_ram;
mod exchange;
mod supply;
mod frame;
mod game;
mod gold;
mod gold_test;
mod gui;
mod junk;
mod market;
mod mumu;
mod quest;
mod update;
mod vision;
mod viewport;
mod zone;
use anyhow::{ensure, Context, Result};
use game::Screen;
use mumu::Runtime;
use std::{
    path::{Path, PathBuf},
    thread,
};
use vision::*;

fn root() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    for p in exe.ancestors().skip(1) {
        if p.join("templates").is_dir() && p.join("runtime").is_dir() {
            return Ok(p.to_path_buf());
        }
    }
    anyhow::bail!("ไม่พบโฟลเดอร์โปรเจกต์ Quest Rust")
}
fn flag(args: &[String], opt: &str) -> bool {
    args.iter().any(|s| s == opt)
}
fn value<'a>(args: &'a [String], opt: &str) -> Option<&'a str> {
    args.iter()
        .position(|s| s == opt)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}
fn pos(args: &[String]) -> Option<&str> {
    let mut skip = 0;
    for s in args {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if s == "--crop" {
            skip = 4;
            continue;
        }
        if [
            "--loops",
            "--delay",
            "--timeout",
            "--check",
            "--out",
            "-o",
            "--scale",
            "--tap",
            "--combo",
            "--hold-ms",
            "--stop-file",
            "--minutes",
        ]
        .contains(&s.as_str())
        {
            skip = 1;
            continue;
        }
        if !s.starts_with('-') {
            return Some(s);
        }
    }
    None
}
fn shot(root: &Path, s: &Screen, args: &[String]) -> Result<u64> {
    let mut f = s.shot()?;
    if let Some(name) = value(args, "--check") {
        let key = name.trim_end_matches(".png").replace('\\', "/");
        let t = s.v.get(&key).context("ไม่พบ template")?;
        let (score, p) =
            s.v.best(&f, t, WHOLE, true)
                .context("หาไม่ได้ (ภาพต้นแบบใหญ่กว่าจอ?)")?;
        s.say(format!(
            "คะแนน {score:.3} ที่ {p:?} {}",
            if score >= 0.85 {
                "✅ ถือว่าเจอ"
            } else {
                "❌ ยังไม่ถึงเกณฑ์ 0.85"
            }
        ));
        return Ok(1);
    }
    if let Some(i) = args.iter().position(|a| a == "--crop") {
        let rect: Vec<i32> = args
            .get(i + 1..i + 5)
            .context("ระบุ --crop X1 Y1 X2 Y2")?
            .iter()
            .map(|s| s.parse())
            .collect::<std::result::Result<_, _>>()?;
        let [x1, y1, x2, y2] = [rect[0], rect[1], rect[2], rect[3]];
        ensure!(
            x1 >= 0
                && y1 >= 0
                && x2 > x1
                && y2 > y1
                && x2 <= f.width as i32
                && y2 <= f.height as i32,
            "พิกัด crop ไม่ถูกต้อง"
        );
        let default = format!("crop_{x1}_{y1}_{x2}_{y2}.png");
        let name = value(args, "--out")
            .or_else(|| value(args, "-o"))
            .unwrap_or(&default);
        let path = root.join("templates").join(name);
        std::fs::create_dir_all(path.parent().unwrap())?;
        crop(&f, (y1, y2, x1, x2)).save_png(&path)?;
        s.say(format!("ตัดภาพ -> {}", path.display()));
        return Ok(1);
    }
    let grid = flag(args, "--grid");
    if grid {
        s.v.draw_grid(&mut f)?;
    }
    let dir = root.join("shots");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!(
        "index{}{}.png",
        s.device.info.index,
        if grid { "_grid" } else { "" }
    ));
    f.save_png(&path)?;
    s.say(format!("📸 {}", path.display()));
    Ok(1)
}
fn run_worker(root: &Path, args: &[String]) -> Result<()> {
    let action = args.first().context("ระบุคำสั่ง")?.as_str();
    let args = &args[1..];
    if action == "crop-list" {
        return crop::list();
    }
    if action == "crop-grab" {
        return crop::grab(args);
    }
    let v = Templates::load(&root.join("templates"))?;
    // Offline inspection must use the same coordinates as live workers.
    // Do not scale individual PNG templates or arbitrary crops.
    let reduced_templates = std::cell::OnceCell::new();
    let read_shot = |path: &Path| -> Result<(frame::Frame, &Templates)> {
        let supply = action == "supply-inspect";
        let mut f = if supply { v.decode_image(path)? } else { read_png(path)? };
        let half = (f.width, f.height) == viewport::HALF;
        if half || (matches!(action, "supply-inspect" | "gold-inspect" | "battle-inspect" | "auto-inspect") && flag(args, "--half-ui")) {
            if half && !supply {
                f.bgr = viewport::expand(&v, &f.bgr, 3);
                (f.width, f.height) = viewport::FULL;
            }
            if reduced_templates.get().is_none() {
                let mut half = Templates::load(&root.join("templates"))?;
                half.prepare_half_ui();
                reduced_templates.set(half).ok();
            }
            return Ok((f, reduced_templates.get().unwrap()));
        }
        Ok((f, &v))
    };
    if action == "screen-inspect" {
        for file in args {
            let path = Path::new(file);
            let dir = root.join("shots").join("reader").join(path.file_stem().context("ชื่อไฟล์")?);
            let (frame, v) = read_shot(path)?;
            println!("{}",reader::scan(v, &frame, &dir)?);
        }
        return Ok(());
    }
    if action == "exchange-inspect" {
        for file in args {
            let (f, v) = read_shot(Path::new(file))?;
            println!("{file}: {}",exchange::inspect(&v,&f));
        }
        return Ok(());
    }
    if action == "battle-inspect" {
        let mut files = args.iter().filter(|a| a.as_str() != "--half-ui").peekable();
        ensure!(files.peek().is_some(), "ระบุภาพ Native PNG");
        for file in files {
            let (f, v) = read_shot(Path::new(file))?;
            println!("{file}: {}", battle::inspect(&v, &f));
        }
        return Ok(());
    }
    if action=="supply-inspect" {
        for path in args.iter().filter(|arg| arg.as_str() != "--half-ui") {
            let (f, v) = read_shot(Path::new(path))?;
            println!("{path}: {}",supply::inspect(&v,&f));
        }
        return Ok(());
    }
    if action == "gold-inspect" {
        let original = flag(args, "--original");
        let pass433 = flag(args, "--pass433");
        let mut tracker = gold::Tracker::default();
        let mut test_tracker = gold_test::Tracker::default();
        let mut files = args.iter().filter(|file| !matches!(file.as_str(), "--original" | "--half-ui" | "--pass433")).peekable();
        ensure!(files.peek().is_some(), "ระบุภาพ Native PNG");
        for file in files {
            let (f, v) = read_shot(Path::new(file))?;
            let result = if original {
                gold::inspect_original(&v, &f)?
            } else if pass433 {
                gold_test::inspect(&v, &f, &mut test_tracker)?
            } else {
                gold::inspect(&v, &f, &mut tracker)?
            };
            println!("{file}: {result}");
        }
        return Ok(());
    }
    if action == "daily-inspect" {
        ensure!(!args.is_empty(), "ระบุภาพ Native PNG");
        for file in args {
            let (frame, v) = read_shot(Path::new(file))?;
            println!("{file}: {}", daily::inspect(&v, &frame));
        }
        return Ok(());
    }
    if action == "auto-inspect" {
        let mut files = args.iter().filter(|a| a.as_str() != "--half-ui").peekable();
        ensure!(files.peek().is_some(), "ระบุภาพ Native PNG");
        for file in files {
            let (f, v) = read_shot(Path::new(file))?;
            ensure!(game::landscape(&f), "รองรับภาพ 960×540 หรือ 1920×1080");
            println!("{file}: {}", game::inspect_auto(v, &f));
        }
        return Ok(());
    }
    if action == "rejoin-inspect" {
        ensure!(!args.is_empty(), "ระบุภาพ Native PNG");
        for file in args {
            let (frame, v) = read_shot(Path::new(file))?;
            println!(
                "{file}: {}",
                serde_json::json!({
                    "login": game::login_stage(&v, &frame),
                    "auto": game::farm_auto(&v, &frame),
                    "loading": game::loading_screen(&v, &frame),
                })
            );
        }
        return Ok(());
    }
    let cfg = if ["config", "offline", "compare", "detect", "sell"].contains(&action) {
        Some(market::Config::load(root, &v)?)
    } else {
        None
    };
    if action == "config" {
        cfg.as_ref().unwrap().show();
        return Ok(());
    }
    if action == "offline" {
        let cfg = cfg.as_ref().unwrap();
        let file = args.first().context("ระบุภาพ PNG")?;
        let (f, v) = read_shot(Path::new(file))?;
        println!("{} | {}x{}", v.backend_info(), f.width, f.height);
        let start = std::time::Instant::now();
        let hits = market::detect(&v, &f, cfg, cfg.detect.scale, false);
        market::print_hits(&hits);
        println!(
            "Gold {:?}, price {:?}, keypad {:?}, popup {:?}",
            market::read_gold(&v, &f),
            market::read_price(&v, &f),
            market::pad(&v, &f),
            market::popup(&v, &f)
        );
        for hit in junk::hits(&v, &f) {
            println!("Junk {} at {:?} ({:.3})", hit.name, hit.point, hit.score)
        }
        for name in v.names("quest/") {
            let score = v.score(&f, name, WHOLE).unwrap_or(-1.);
            if score >= 0.90 {
                println!("{}: {:.3}", name, score)
            }
        }
        println!("elapsed {:.3}s", start.elapsed().as_secs_f64());
        return Ok(());
    }
    if action == "compare" {
        let cfg = cfg.as_ref().unwrap();
        for file in args {
            let (f, v) = read_shot(Path::new(file))?;
            if !game::landscape(&f) {
                continue;
            }
            let start = std::time::Instant::now();
            let seals = market::detect(&v, &f, cfg, cfg.detect.scale, false);
            let junk = junk::hits(&v, &f);
            let mut row = quest::inspect(&v, &f);
            row["file"] = serde_json::json!(Path::new(file)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy());
            row["gold"] = serde_json::json!(market::read_gold(&v, &f));
            row["price"] = serde_json::json!(market::read_price(&v, &f));
            row["pad"] = serde_json::json!(market::pad(&v, &f).is_some());
            row["popup"] = serde_json::json!(market::popup(&v, &f));
            row["seals"] = serde_json::json!(seals
                .iter()
                .map(|h| (
                    &h.name,
                    h.point.0,
                    h.point.1,
                    h.full,
                    (h.score * 1000.).round() / 1000.,
                    (h.purple * 1000.).round() / 1000.
                ))
                .collect::<Vec<_>>());
            row["junk"] = serde_json::json!(junk
                .iter()
                .map(|h| (h.name.rsplit('/').next().unwrap(), h.point))
                .collect::<Vec<_>>());
            row["ms"] = serde_json::json!(start.elapsed().as_millis());
            println!("{row}");
        }
        return Ok(());
    }
    if action == "self-test" {
        println!("{}", v.backend_info());
        println!("Templates: {}", v.names("").len());
        let mut required = vec![];
        for d in 0..10 {
            required.push(format!("digits/{d}"));
            ensure!(
                v.names(&format!("money_digits/{d}")).len() > 0,
                "missing money digit {d}"
            )
        }
        for name in required {
            v.require(&[&name])?;
        }
        v.require(&[
            "quest/qmenu_title",
            "quest/accept_quest",
            "quest/menu_proceed",
            "quest/page_exit_door",
            "quest/event_popup_close",
            "quest/event_popup_check",
            "quest/event_popup_check_blue",
            "quest/event_popup_check_cyan",
            "quest/npc_dialogue_close",
            "quest/warp_instant_move",
            "ui/ตลาดซื้อขาย",
            "ui/แท็บขาย",
            "bag_junk/levels/lv10","bag_junk/levels/lv30","bag_junk/levels/lv50",
            "bag_junk/ui/rare_warning_title","bag_junk/ui/rare_warning_body","bag_junk/ui/rare_warning_body_alt",
            "bag_junk/levels/lv70","bag_junk/ui/selected","bag_junk/ui/selected_crystal","bag_junk/ui/selected_sword",
            "bag_junk/ui/clear_items","bag_junk/ui/chest_active","bag_junk/ui/chest_inactive",
            "channel/channel_list_title",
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
            "launch/press_start",
            "daily/menu_activity",
            "daily/activity_header",
            "daily/claim_all",
            "daily/claim_green",
            "daily/claim_purple",
            "daily/sweet_title","daily/sweet_star","daily/sweet_daily","daily/sweet_prizes",
            "daily/sweet_zero","daily/sweet_one","daily/sweet_two","daily/sweet_three",
            "daily/wheel_title",
            "daily/wheel_icon",
            "daily/wheel_spin",
            "daily/wheel_unchecked",
            "daily/wheel_checked",
            "daily/wheel_currency",
            "daily/wheel_zero",
            "daily/wheel_x",
            "daily/wheel_nav",
            "daily/wheel_reward",
            "daily/tree_ready",
            "daily/claim_tree",
            "daily/claim_xmas",
            "daily/online_title",
            "daily/level_title",
            "daily/tree_title",
            "daily/xmas_title",
            "daily/loading",
            "daily/claimed_toast",
            "daily/exit",
            "launch/disconnect_message",
            "launch/disconnect_confirm",
            "launch/duplicate_connection",
            "launch/field_server_unavailable",
            "launch/account_method",
            "launch/account_provider",
            "launch/account_id_option",
            "launch/account_rgs",
            "launch/account_active",
            "launch/account_submit",
            "launch/account_email",
            "launch/account_pass",
            "launch/account_hidden",
            "launch/rejoin_press_start",
            "launch/announce_close",
            "launch/announce_today",
            "launch/now_loading",
            "launch/now_loading_alt",
            "launch/now_loading_third",
            "launch/game_icon",
            "supply/menux","exchange/icon","exchange/title","exchange/tab","exchange/select","exchange/submit","exchange/exit","exchange/mark","exchange/check",
            "supply/hp", "supply/mp", "supply/menu", "supply/shop", "supply/header",
            "supply/close", "supply/hp_tab","supply/mp_tab", "supply/hp_item","supply/mp_item",
            "supply/hp_title","supply/mp_title","supply/hp_effect","supply/mp_effect",
            "supply/hp_count","supply/mp_count",
            "supply/hp_field","supply/mp_field",
            "half/supply/mp_bottle","half/supply/mp_shaded","half/supply/mp_dark",
            "supply/input_1","supply/input_10","supply/input_100","supply/input_1000","supply/input_10000",
            "supply/key_start","supply/key","supply/pad","supply/empty","supply/cancel","supply/purchase",
            "half/launch/farm_sky_label",
            "half/launch/farm_dark_label",
            "half/launch/farm_field_label",
            "launch/farm_label",
            "launch/farm_field_label",
            "launch/ingame_menu",
            "template_1",
            "template_7",
            "template_8",
            "template_9",
        ])?;
        println!("Self-test OK");
        return Ok(());
    }
    let runtime = Runtime::discover()?;
    ensure!(
        action != "battle-probe" || pos(args).is_some(),
        "battle-probe ต้องระบุ index เครื่อง"
    );
    let (mut devices, errors) = runtime.open_matching(None, pos(args))?;
    for e in errors {
        eprintln!("{e}")
    }
    if ["sell", "detect"].contains(&action)
        && pos(args).is_none()
        && !flag(args, "--parallel")
        && !flag(args, "--all")
    {
        devices.truncate(1)
    }
    ensure!(!devices.is_empty(), "ไม่พบเครื่อง MuMu");
    if action == "list" || flag(args, "--list") {
        println!(" MuMu Native ที่พร้อมใช้ {} เครื่อง", devices.len());
        for d in &devices {
            let (w, h) = d.connect()?;
            println!("  index {:<3} {}  {}x{}", d.info.index, d.info.serial, w, h)
        }
        return Ok(());
    }
    let options = quest::Options {
        warp: flag(args, "--warp") || flag(args, "--warp-left-tracker"),
        left: flag(args, "--left-tracker") || flag(args, "--warp-left-tracker"),
        npc_first: flag(args, "--npc-first-test"),
        trigger: !flag(args, "--no-trigger") && !flag(args, "--no-accept"),
        loops: if flag(args, "--once") {
            1
        } else {
            value(args, "--loops")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        },
        delay: value(args, "--delay")
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.)
            .unwrap_or(1.5),
        accept_only: flag(args, "--accept-quests") || flag(args, "--accept"),
    };
    println!(
        "=========== {action} | {} เครื่อง | {} ===========",
        devices.len(),
        v.backend_info()
    );
    // A parallel command may include both sizes. Keep the native templates
    // unchanged and share a single half-size set across small devices.
    let half_templates = if devices.iter().any(|d| d.connect().ok() == Some(viewport::HALF)) {
        let mut half = Templates::load(&root.join("templates"))?;
        half.prepare_half_ui();
        Some(half)
    } else {
        None
    };
    let job = |d: &mumu::Device| -> Result<u64> {
        let size = d.connect()?;
        let v = if size == viewport::HALF {
            half_templates.as_ref().context("ขนาดจอเปลี่ยน กรุณาเริ่มงานใหม่")?
        } else {
            &v
        };
        let s = Screen {
            device: d,
            runtime: &runtime,
            v,
        };
        match action {
            "quest" => quest::run(&s, options, value(args, "--stop-file").map(Path::new)),
            "daily" if flag(args,"--sweet-only") => daily::sweet(&s,s.ensure_landscape()?,value(args,"--stop-file").map(Path::new)).map(|(_,n)|n),
            "daily" if flag(args,"--open-only") => daily::open(&s,value(args,"--stop-file").map(Path::new)).map(|_|1),
            "daily" => daily::run(root, &s, value(args, "--stop-file").map(Path::new),flag(args,"--wheel-only")),
            "farm" if flag(args,"--supply-preview") => supply::preview(&s,value(args,"--stop-file").map(Path::new)),
            "farm" => farm::run(
                root,
                flag(args, "--resume-field"),
                &s,
                flag(args, "--once"),
                flag(args, "--ram-auto"),
                value(args, "--stop-file").map(Path::new),
            ),
            "battle" => battle::run(
                root,
                &s,
                options.loops,
                value(args, "--stop-file").map(Path::new),
            ),
            "battle-probe" => battle::probe(root, &s, args),
            "gold" if flag(args,"--jump-test") => gold::test_jump(&s,flag(args,"--down"),flag(args,"--left")),
            "gold" if flag(args, "--pass433") && !flag(args, "--original") => gold_test::run(
                root,
                &s,
                flag(args, "--look"),
                value(args, "--minutes")
                    .map(str::parse::<f64>)
                    .transpose()?
                    .unwrap_or(30.0),
                flag(args, "--bottom-test"),
                flag(args, "--route-test"),
                flag(args, "--preview-floor"),
                false,
                flag(args, "--in-dungeon"),
                flag(args, "--single-entry"),
                flag(args, "--combat-log"),
                value(args, "--name-frame").map(Path::new),
                value(args, "--stop-file").map(Path::new),
            ),
            "gold" => gold::run(
                root,
                &s,
                flag(args, "--look"),
                value(args, "--minutes")
                    .map(str::parse::<f64>)
                    .transpose()?
                    .unwrap_or(30.0),
                flag(args, "--bottom-test"),
                flag(args, "--route-test"),
                flag(args, "--preview-floor"),
                flag(args, "--original"),
                flag(args, "--in-dungeon"),
                value(args, "--stop-file").map(Path::new),
            ),
            "sell" => market::sell(
                &s,
                cfg.as_ref().unwrap(),
                flag(args, "--once"),
                flag(args, "--dry"),
            ),
            "junk" if flag(args,"--preview") => junk::preview(&s),
            "junk" => junk::run(&s, flag(args, "--dry"), value(args, "--stop-file").map(Path::new)),
            "channel" => channel::run(&s),
            "zone" => zone::run(&s),
            "money" => market::money(&s, flag(args, "--fast")),
            "launch" => Ok(s.enter_game(
                value(args, "--timeout")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(240.),
            )? as u64),
            "rejoin" => {
                let stop_file = value(args, "--stop-file").map(Path::new);
                let joined = s.enter_game_cancellable(
                    value(args, "--timeout")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(240.),
                    stop_file,
                )?;
                ensure!(joined || game::stopped(stop_file), "รีจอยเข้าเกมไม่สำเร็จ");
                Ok(joined as u64)
            }
            "screen-read" => {
                let dir = root.join("shots").join("reader").join(format!("index{}",d.info.index));
                let report = reader::scan(&v,&s.ensure_landscape()?,&dir)?;
                println!("{report}");
                Ok(1)
            }
            "supply-read" => supply::read_only(&s),
            "shot" => shot(root, &s, args),
            "detect" => {
                let cfg = cfg.as_ref().unwrap();
                let f = s.ensure_landscape()?;
                let scale = if flag(args, "--scan-scale") {
                    market::scale(&v, &f)
                } else {
                    cfg.detect.scale
                };
                println!("สเกล {scale}");
                let hits = market::detect(&v, &f, cfg, scale, !flag(args, "--all"));
                market::print_hits(&hits);
                if flag(args, "--debug") {
                    market::draw_hits(f, &hits, &root.join("detect_seals_debug.png"))?
                }
                Ok(hits.iter().filter(|h| h.full).count() as u64)
            }
            _ => anyhow::bail!("ไม่รู้จักคำสั่ง {action}"),
        }
    };
    let count = devices.len();
    let results: Vec<_> = if action == "sell" && !flag(args, "--parallel") {
        devices.iter().map(|d| (d.info.index, job(d))).collect()
    } else {
        thread::scope(|scope| {
            let jobs: Vec<_> = devices
                .iter()
                .map(|d| (d.info.index, scope.spawn(|| job(d))))
                .collect();
            jobs.into_iter()
                .map(|(i, j)| {
                    (
                        i,
                        j.join()
                            .unwrap_or_else(|_| Err(anyhow::anyhow!("worker panic"))),
                    )
                })
                .collect()
        })
    };
    let (mut ok, mut sum) = (0, 0);
    for (i, r) in results {
        match r {
            Ok(n) => {
                ok += 1;
                sum += n
            }
            Err(e) => eprintln!("[จอ {i}] ผิดพลาด: {e:#}"),
        }
    }
    println!("----------- จบการทำงาน ({ok}/{count} เครื่อง) ------------");
    if action == "money" {
        println!("รวม {ok}/{count} เครื่อง : {} ทอง", game::fmt(sum))
    } else if ["sell", "junk", "channel", "zone", "gold", "launch"].contains(&action)
        && !flag(args, "--look")
    {
        println!("รวมทุกเครื่อง: {sum}")
    }
    if ok < count {
        anyhow::bail!("บางเครื่องทำงานไม่สำเร็จ")
    }
    Ok(())
}
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--version") {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.first().is_some_and(|a| a == "--apply-update") {
        if let Err(error) = update::apply_from_args(&args[1..]) {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().is_some_and(|a| a == "--update-check") {
        match update::check() {
            Ok(release) => println!("{}", serde_json::to_string_pretty(&release).unwrap()),
            Err(error) => {
                eprintln!("{error:#}");
                std::process::exit(1);
            }
        }
        return;
    }
    let result = root().and_then(|root| {
        if args.first().is_some_and(|a| a == "--crop") {
            gui::run_gui(&root, "crop.tcl")
        } else if args.first().is_some_and(|a| a == "--worker") {
            run_worker(&root, &args[1..])
        } else if args.first().is_some_and(|a| a == "--resume-farm") {
            desktop::run(&root)
        } else if !args.is_empty() {
            run_worker(&root, &args)
        } else {
            desktop::run(&root)
        }
    });
    if let Err(e) = result {
        eprintln!("{e:#}");
        std::process::exit(1)
    }
}
