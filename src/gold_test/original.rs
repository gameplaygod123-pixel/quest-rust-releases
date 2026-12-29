//! Port of hunter.py for combat after dungeon entry. No survey or
//! jump-confirmation state from the newer route planner is used here.
use super::*;

const CLEAR_FRAMES: u32 = 5;

fn legacy_hud((x, y): Point) -> bool {
    const ORIGINAL_HUD: &[Region] = &[
        (0, 200, 0, 560),
        (120, 350, 0, 75),
        (0, 95, 780, 1120),
        (0, 330, 1500, 1920),
        (640, 1080, 1450, 1920),
        (890, 1080, 760, 1180),
        (950, 1070, 560, 780),
        (1030, 1080, 0, 330),
    ];
    ORIGINAL_HUD.iter().any(|&(top, bottom, left, right)| {
        (left..=right).contains(&x) && (top..=bottom).contains(&y)
    })
}

fn marks(v: &Templates, f: &Frame) -> Result<Vec<Point>> {
    let t = v.get("gold/lv_prefix").context("ไม่พบภาพป้าย Lv. ต้นฉบับ")?;
    let mut all: Vec<Point> = level_hits(v, f, t, 0.65)
        .into_iter()
        .map(|(_, (x, y))| (x - t.width as i32 / 2, y - t.height as i32 / 2))
        .collect();
    all.sort_unstable();
    let mut out = Vec::new();
    for (x, y) in all {
        if !out
            .iter()
            .any(|&(px, py): &Point| (x - px).abs() < 25 && (y - py).abs() < 10)
        {
            out.push((x, y));
        }
    }
    Ok(out)
}

fn player_label(
    v: &Templates,
    f: &Frame,
    levels: &[Point],
    previous: Option<Point>,
) -> Option<Point> {
    let mask: Vec<u8> = f
        .bgr
        .chunks_exact(3)
        .map(|p| {
            let lo = p[0].min(p[1]).min(p[2]);
            let hi = p[0].max(p[1]).max(p[2]);
            if hi - lo < 18 && p[1] > 100 && p[1] < 190 {
                255
            } else {
                0
            }
        })
        .collect();
    let mut best = None;
    let mut score = f64::NEG_INFINITY;
    for b in label_blobs(v, &mask, f.width as usize) {
        if !(45..=260).contains(&b.w) || !(8..=30).contains(&b.h) || b.area < 180. {
            continue;
        }
        let cx = b.x + b.w / 2;
        if legacy_hud((cx, b.y))
            || levels.iter().any(|&(x, y)| {
                (b.x - 8..=b.x + 34).contains(&x) && (b.y - 8..=b.y + 10).contains(&y)
            })
        {
            continue;
        }
        let point = (cx, b.y + b.h);
        let mut ink = 0;
        let mut dark = 0;
        for row in b.y..point.1 {
            let i = (row * f.width as i32 + b.x) as usize;
            ink += mask[i..i + b.w as usize]
                .iter()
                .filter(|&&x| x != 0)
                .count();
            dark += f.bgr[i * 3..(i + b.w as usize) * 3]
                .chunks_exact(3)
                .filter(|p| p.iter().all(|&c| c < 75))
                .count();
        }
        let area = (b.w * b.h) as f64;
        let density = ink as f64 / area;
        if density < 0.16 || (dark as f64) < 0.18 * area {
            continue;
        }
        let rank = previous.map_or(density, |(x, y)| {
            -f64::from((x - cx).pow(2) + (y - point.1).pow(2))
        });
        if rank > score {
            best = Some(point);
            score = rank;
        }
    }
    best
}

// The original uses the yellow marker's X centroid only; Y follows the camera.
pub(super) fn marker(v: &Templates, f: &Frame) -> Option<f64> {
    // The compact view cuts off the yellow stem on the bottom floor.
    // X does not need a floor anchor. Prefer the stem when the compact
    // minimap clips it, or the outline merges with terrain.
    let large = expanded(v, f);
    if let Some((x, _)) = yellow_stem(f, large, v.half_ui()) {
        return Some(f64::from(x));
    }
    // A transient banner can hide the toggle without hiding the pin below it.
    if !large && on_gold_map(v, f) && v.find(f, "gold/map_plus", MAP_TOGGLE, 0.90, true).is_none() {
        if let Some((x, _)) = yellow_stem(f, true, v.half_ui()) {
            return Some(f64::from(x));
        }
    }
    let minimap = crop(f, MINIMAP);
    let yellow = mask(&v.hsv(&minimap), |p| {
        in_range(p, [22, 170, 190], [34, 255, 255])
    });
    let w = minimap.width as usize;
    let mut best = None;
    let mut area = 0.;
    for b in v.blobs(&yellow, w as i32, minimap.height as i32, 0, true) {
        if b.w > 12 || b.h > 20 || b.h < b.w || b.area < 40. || b.area <= area {
            continue;
        }
        let mut xsum = 0;
        let mut count = 0;
        for y in b.y..b.y + b.h {
            for x in b.x..b.x + b.w {
                if yellow[y as usize * w + x as usize] != 0 {
                    xsum += x;
                    count += 1;
                }
            }
        }
        if count > 0 {
            best = Some(xsum as f64 / f64::from(count));
            area = b.area;
        }
    }
    best
}

pub(super) fn cleared(f: &Frame) -> bool {
    let (mut blue, mut red, mut n) = (0u32, 0u32, 0u32);
    for p in pixels(f, EXIT_AREA) {
        blue += u32::from(p[0]);
        red += u32::from(p[2]);
        n += 1;
    }
    n > 0 && blue > 180 * n && blue > red + 60 * n
}

pub(super) fn detect(v: &Templates, f: &Frame, prev: Option<Point>) -> Result<Observation> {
    ensure!(landscape(f), "ต้องใช้ภาพ 1920×1080 หรือ 960×540");
    // Both modes receive the same reconstructed frame on small screens.
    // Keep the original movement strategy but use the calibrated labels.
    if v.half_ui() {
        let mut obs = observe(v, f, prev)?;
        obs.mobs.retain(|&p| !legacy_hud(p));
        obs.marker = None;
        obs.cleared = cleared(f);
        return Ok(obs);
    }
    let mut lv = marks(v, f)?;
    lv.retain(|&(x, y)| mob_plate(f, (x + 50, y + 22)));
    let mobs: Vec<Point> = lv
        .iter()
        .map(|&(x, y)| (x + 50, y + 22))
        .filter(|&p| !legacy_hud(p))
        .collect();
    Ok(Observation {
        player: player_label(v, f, &lv, prev)
            .filter(|&(x, y)| {
                !in_hud((x, y))
                    && !mobs
                        .iter()
                        .any(|&(cx, cy)| (cx - x).abs() < 50 && (cy - y).abs() < 26)
            })
            .or_else(|| player(v, f, &lv, prev)),
        mobs,
        marker: None,
        cleared: cleared(f),
    })
}

#[derive(Default)]
pub(super) struct Hunter {
    me: Option<Point>,
    streak: u32,
    empty: u32,
    skill: usize,
}
#[derive(Debug, PartialEq)]
enum Step {
    Attack(Option<f64>),
    Search,
    Change(i32),
    Empty,
}

impl Hunter {
    pub(super) fn previous(&self) -> Option<Point> {
        self.me
    }
    fn step(&mut self, obs: &Observation, x: Option<f64>) -> Step {
        self.me = obs.player.or(self.me);
        if obs.mobs.is_empty() {
            self.empty += 1;
            return if self.empty >= EMPTY_LIMIT {
                Step::Empty
            } else {
                Step::Search
            };
        }
        self.empty = 0;
        let Some((mx, my)) = self.me else {
            return Step::Attack(None);
        };
        if let Some(&(cx, _)) = obs
            .mobs
            .iter()
            .filter(|&&(_, y)| (y - my).abs() <= SAME_FLOOR)
            .min_by_key(|&&(x, _)| (x - mx).abs())
        {
            self.streak = 0;
            return Step::Attack(x.map(|pin| {
                let target = pin + f64::from(cx - mx) / MAP_SCALE;
                if target >= (JUMP_POINTS[0] + JUMP_POINTS[1]) / 2. {
                    JUMP_POINTS[1]
                } else {
                    JUMP_POINTS[0]
                }
            }));
        }
        self.streak += 1;
        if self.streak < CLEAR_FRAMES {
            return Step::Attack(None);
        }
        // The selected enemy determines the direction of travel.
        // Any monster above takes priority over all lower floors.
        let up = obs.mobs.iter().any(|&(_, y)| y < my - SAME_FLOOR);
        let &(_, cy) = obs
            .mobs
            .iter()
            .filter(|&&(_, y)| !up || y < my - SAME_FLOOR)
            .min_by_key(|&&(x, y)| {
                (
                    (f64::from((y - my).abs()) / FLOOR_HEIGHT).round_ties_even() as i32,
                    (x - mx).abs(),
                )
            })
            .expect("at least one target on the chosen side");
        Step::Change(cy - my)
    }
}

// Reuse the current Native joystick pulse and jump timing. The choice of
// direction, target and transition remains local to this hunter.
impl Hunter {
    pub(super) fn step_live(
        &mut self,
        s: &Screen,
        obs: &Observation,
        x: Option<f64>,
        stop: Option<&Path>,
    ) -> Result<Option<String>> {
        match self.step(obs, x) {
            Step::Attack(want) => {
                if let (Some(here), Some(target)) = (x, want) {
                    toward_jump(s, here, target)?;
                }
                if !stopped(stop) {
                    let (x, y) = SKILLS[self.skill];
                    s.device.tap(x, y, Duration::from_millis(50))?;
                    self.skill = (self.skill + 1) % SKILLS.len();
                }
                Ok(Some(format!(
                    "ตีมอนที่พบ {} ตัว | ตำแหน่ง {:?} จุดเดิน {:?}",
                    obs.mobs.len(),
                    self.me,
                    want
                )))
            }
            Step::Empty => Ok(None),
            mode => {
                let searching = mode == Step::Search;
                let up = !matches!(mode, Step::Change(dy) if dy > 0);
                let ready = if let Some(position) = x {
                    toward_jump(s, position, nearest_jump(position))?
                } else {
                    !searching
                };
                if ready && !stopped(stop) {
                    if !searching {
                        self.streak = 0;
                    }
                    jump(s, up)?;
                }
                Ok(Some(format!(
                    "{} | หมุด {:?} | {}",
                    if searching {
                        "ค้นหามอน"
                    } else if up {
                        "ขึ้นชั้น"
                    } else {
                        "ลงชั้น"
                    },
                    x,
                    if x.is_none() && searching {
                        "รออ่านหมุด"
                    } else if ready {
                        "ถึงจุดกระโดด"
                    } else {
                        "รอเข้าจุด"
                    }
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scene(mobs: Vec<Point>) -> Observation {
        Observation {
            mobs,
            player: Some((950, 500)),
            marker: Some((150, 75)),
            cleared: false,
        }
    }
    #[test]
    fn empty_scene_does_not_require_player_label() {
        let mut h = Hunter::default();
        let mut obs = scene(vec![]);
        obs.player = None;
        assert_eq!(h.step(&obs, Some(142.0)), Step::Search);
        assert!((nearest_jump(142.0) - 142.0).abs() <= JUMP_TOLERANCE);
    }
    #[test]
    fn same_floor_uses_nearest_monster_and_previous_player() {
        let mut h = Hunter::default();
        let mut obs = scene(vec![(500, 490), (1130, 590), (953, 300)]);
        assert_eq!(
            h.step(&obs, Some(153.0)),
            Step::Attack(Some(JUMP_POINTS[1]))
        );
        obs.player = None;
        assert_eq!(h.step(&obs, None), Step::Attack(None));
        assert_eq!(h.me, Some((950, 500)));
        assert_eq!(h.streak, 0);
    }
    #[test]
    fn prefer_up_after_five_frames_and_restart_after_combat() {
        let mut h = Hunter::default();
        let both = scene(vec![(980, 715), (1260, 310)]);
        for _ in 0..4 {
            assert_eq!(h.step(&both, None), Step::Attack(None));
        }
        assert_eq!(h.step(&both, None), Step::Change(-190));
        h.step(&scene(vec![(995, 500)]), None);
        for _ in 0..4 {
            assert_eq!(h.step(&both, None), Step::Attack(None));
        }
        assert_eq!(h.step(&scene(vec![(990, 710)]), None), Step::Change(210));
    }
    #[test]
    fn search_forty_without_monsters() {
        let mut h = Hunter::default();
        for _ in 1..40 {
            assert_eq!(h.step(&scene(vec![]), None), Step::Search);
        }
        assert_eq!(h.step(&scene(vec![]), None), Step::Empty);
        assert_eq!(h.step(&scene(vec![(910, 500)]), None), Step::Attack(None));
        assert_eq!(h.empty, 0);
    }
}
