//! Guard horizontal input only. Floor identity and arrival at a jump pad
//! come from the expanded map, never from how high a ledge looks on screen.
use super::{combat::Strike, floor_band, terrain::Ground, Frame, Point, MAP_EXPANDED, MAP_SCALE};

const MAX_PULSE: i32 = 45;
const BOOT_MARGIN: i32 = 44; // normalized 1920x1080 pixels
const MIN_PULSE: i32 = 4;

// Only the interior of the long, continuous floors can absorb a full
// 45-unit pulse plus drift. Split ledges and the summit always use vision.
pub(super) fn fast_lane(pin: Point) -> bool {
    match floor_band(pin.1) {
        0 | 2 => (108..=244).contains(&pin.0),
        3 => (157..=196).contains(&pin.0),
        _ => false,
    }
}

#[derive(Debug, Copy, Clone, serde::Serialize)]
pub(super) struct Limits {
    pub left: i32,
    pub right: i32,
}

#[derive(Debug, PartialEq)]
pub(super) enum Step {
    AtTarget,
    Walk(f64),
    Blocked,
}

// The marker moved ~60 units on a 45-unit command in three top-floor
// pursuits. Reserve a quarter of the measured room for that overrun.
fn budget(pixels: i32) -> i32 {
    let room = (pixels - BOOT_MARGIN).max(0);
    ((f64::from(room) * 0.75 / MAP_SCALE).floor() as i32).min(MAX_PULSE)
}

// On the highest floor the main camera is often obscured by skill effects.
// Use the *expanded* map as independent evidence. Its content scrolls, so
// align the search window to the measured marker and normalized height.
pub(super) fn top_span(f: &Frame, pin: Point, half_ui: bool) -> Option<(i32, i32)> {
    if floor_band(pin.1) != 5
        || (f.width, f.height) != (1920, 1080)
        || f.bgr.len() != 1920 * 1080 * 3
    {
        return None;
    }
    let (mx, my) = super::locked_stem(f, pin, half_ui)?;
    if mx != pin.0 {
        return None;
    }
    let row = MAP_EXPANDED.0 + 63 + my - pin.1 - 99;
    if !(148..=330).contains(&row) {
        return None;
    }
    let support = |x: i32| {
        let mut light = 0;
        let mut warm = 0;
        for y in row - 8..=row + 16 {
            let i = ((y * 1920 + MAP_EXPANDED.2 + x) * 3) as usize;
            let p = &f.bgr[i..i + 3];
            let (b, g, r) = (p[0] as i32, p[1] as i32, p[2] as i32);
            if r >= 155 && g >= 140 && g - b >= 27 && r - b >= 36 {
                light += 1;
            }
            if r >= 120 && g >= 55 && r - b >= 55 && g - b >= 18 {
                warm += 1;
            }
        }
        light >= 2 && warm >= 5
    };
    // Reject the two side walls and isolated highlights. A valid span has
    // two wide shelves separated by only the shallow middle notch.
    let left = (64..=106).find(|&x| support(x) && support(x + 2) && support(x + 4))?;
    let right = (247..=289)
        .rev()
        .find(|&x| support(x) && support(x - 2) && support(x - 4))?;
    if !(158..=205).contains(&(right - left))
        || [(left + 4, 162), (192, right - 4)].iter().any(|&(l, r)| {
            (l..=r).step_by(3).filter(|&x| support(x)).count() * 5 < (r - l) as usize
        })
    {
        return None;
    }
    Some((left, right))
}

impl Limits {
    // On floor 3 a stair riser at x=106 appears as an abrupt end of
    // the lower tread. Only a short inward approach to the continuous
    // central path is allowed here. Combat and outward steps keep the
    // original edge limits. Reacquire the player after every pulse.
    pub fn approach_stairs(mut self, pin: Point, target: f64) -> Self {
        if floor_band(pin.1) == 2 {
            match pin.0 {
                98..=107 if target >= 120. && self.right < MIN_PULSE => self.right = 8,
                245..=255 if target <= 233. && self.left < MIN_PULSE => self.left = 8,
                _ => {}
            }
        }
        self
    }
    pub fn with_span(mut self, pin: Point, span: Option<(i32, i32)>) -> Self {
        if let Some((left, right)) = span.filter(|_| floor_band(pin.1) == 5) {
            // Account for the icon width and drift. This second measurement
            // may only tighten, never relax, the screen and pursuit guards.
            self.left = self.left.min((pin.0 - left - 20).max(0) * 3 / 4);
            self.right = self.right.min((right - pin.0 - 20).max(0) * 3 / 4);
        }
        self
    }

    pub fn new(g: Ground, pin: Point) -> Self {
        let band = floor_band(pin.1);
        let allowance = |dir: i32, edge: Option<i32>, clear: i32| {
            // An occlusion is neither positive support nor evidence of a
            // cliff. Allow a short probe on the existing minimap route.
            // Retain long strides inside the known sweep corridors. Taking
            // a 10-unit step on the entire bottom floor would repeatedly
            // restart the four-frame enemy check after *each* short walk.
            let (start, end, probe) = match (band, pin.0 < 175) {
                (0 | 2, _) => (98, 253, 20),
                (1, true) => (70, 145, 10),
                (1, false) => (208, 280, 10),
                (3 | 5, _) => (145, 208, 10),
                _ => (pin.0, pin.0, 10),
            };
            let inside = if dir > 0 { end - pin.0 } else { pin.0 - start };
            let probe = if fast_lane(pin) {
                MAX_PULSE
            } else {
                probe.max(inside.max(0) * 3 / 4).min(MAX_PULSE)
            };
            let mut limit = match (g.foot, edge) {
                (Some((x, _)), Some(end)) => budget((end - x) * dir),
                (Some(_), None) => budget(clear).max(probe),
                _ => probe,
            };
            // No blind shortcut across the central hole, including the
            // recovery walk when a sweep stalls. Leave room for the pads.
            if matches!(band, 1 | 4) {
                if pin.0 < 175 && dir > 0 {
                    limit = limit.min((158 - pin.0).max(0) * 3 / 4);
                } else if pin.0 >= 175 && dir < 0 {
                    limit = limit.min((pin.0 - 195).max(0) * 3 / 4);
                }
            }
            // This is a braking zone on the actual highest floor (band 5).
            // x=264..267 was the last reading before falling; it is not a
            // measured collision boundary. Keep an inward retreat possible.
            if band == 5 {
                let room = if dir > 0 { 246 - pin.0 } else { pin.0 - 107 };
                limit = limit.min(room.max(0) * 3 / 4);
                if room <= 58 {
                    limit = limit.min(14);
                }
            }
            limit
        };
        Self {
            left: allowance(-1, g.left, g.clear_left),
            right: allowance(1, g.right, g.clear_right),
        }
    }

    pub fn delta(self, dx: i32) -> i32 {
        let step = dx.clamp(-self.left, self.right);
        if step.abs() < MIN_PULSE {
            0
        } else {
            step
        }
    }

    pub fn step(self, x: i32, target: f64, tolerance: f64) -> Step {
        let dx = target - f64::from(x);
        if dx.abs() <= tolerance {
            return Step::AtTarget;
        }
        let travel = dx.clamp(-f64::from(self.left), f64::from(self.right));
        if travel.abs() < f64::from(MIN_PULSE) {
            Step::Blocked
        } else {
            Step::Walk(f64::from(x) + travel)
        }
    }

    pub fn strike(self, x: i32, desired: Strike) -> Strike {
        match desired {
            Strike::Approach(dest) => match self.step(x, dest, super::JUMP_TOLERANCE) {
                Step::Walk(end) => Strike::Approach(end),
                _ => Strike::Attack,
            },
            Strike::Face(dx) if dx != 0 && self.delta(dx) == dx => Strike::Face(dx),
            Strike::Reposition(dx) if self.delta(dx) != 0 => Strike::Reposition(self.delta(dx)),
            _ => Strike::Attack,
        }
    }
}

// Keep only restrictive evidence for two more readings if a sprite briefly
// hides an edge. Never carry a *permission* to move to a new frame.
#[derive(Default)]
pub(super) struct EdgeMemory {
    last: Option<Point>,
    limits: [Option<(i32, u8)>; 2],
}

impl EdgeMemory {
    pub fn needs_scan(&self, pin: Point) -> bool {
        !fast_lane(pin) || self.limits.iter().any(Option::is_some)
    }

    pub fn update(&mut self, g: Ground, pin: Point) -> Limits {
        if !self.last.is_some_and(|p| {
            floor_band(p.1) == floor_band(pin.1)
                && p.0.abs_diff(pin.0) <= 65
                && p.1.abs_diff(pin.1) <= 12
        }) {
            self.limits = [None; 2];
        }
        self.last = Some(pin);
        let mut moves = Limits::new(g, pin);
        for (i, edge, dir, limit) in [
            (0, g.left, -1, &mut moves.left),
            (1, g.right, 1, &mut moves.right),
        ] {
            if let Some(((x, _), end)) = g.foot.zip(edge) {
                let distance = ((end - x) * dir - BOOT_MARGIN).max(0);
                let room = (f64::from(distance) / MAP_SCALE).floor() as i32;
                self.limits[i] = Some((pin.0 + dir * room, 2));
            } else if let Some((stop, age)) = self.limits[i] {
                let room = ((stop - pin.0) * dir).max(0);
                *limit = (*limit).min(room * 3 / 4);
                self.limits[i] = (age > 1).then_some((stop, age - 1));
            }
        }
        moves
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::combat::Fight;

    fn clear_ground() -> Ground {
        Ground {
            foot: Some((960, 510)),
            clear_left: 600,
            clear_right: 600,
            ..Default::default()
        }
    }

    #[test]
    fn step_up_only_toward_the_interior_on_floor_three() {
        let p = (106, 2);
        let g = Ground { foot: Some((797, 553)), right: Some(865), ..clear_ground() };
        let l = Limits::new(g, p);
        assert_eq!(l.step(106, 145., 6.), Step::Blocked);
        assert_eq!(l.approach_stairs(p, 145.).step(106, 145., 6.), Step::Walk(114.));
        let blocked = Limits { left: 0, right: 0 };
        for y in [70, 42, -47, -78, -110] {
            assert_eq!(blocked.approach_stairs((106, y), 145.).right, 0);
        }
        assert_eq!(blocked.approach_stairs(p, 90.).left, 0);
        assert_eq!(blocked.approach_stairs((247,-6), 208.).left, 8);
        assert_eq!(blocked.approach_stairs((247,-6), 208.).right, 0);
    }

    #[test]
    fn cruise_only_on_open_interiors_with_no_recent_cliff() {
        let mut mem = EdgeMemory::default();
        for p in [(110, 70), (190, -10), (180, -46)] {
            assert!(!mem.needs_scan(p));
            let safe = mem.update(Ground::default(), p);
            assert_eq!((safe.left, safe.right), (45, 45));
        }
        for p in [
            (90, 70),
            (145, 40),
            (265, 0),
            (210, -46),
            (147, -76),
            (188, -111),
        ] {
            assert!(mem.needs_scan(p));
        }
        let p = (180, -46);
        let edge = Ground {
            right: Some(1010),
            ..clear_ground()
        };
        assert_eq!(mem.update(edge, p).delta(45), 0);
        assert!(mem.needs_scan(p));
        assert_eq!(mem.update(Ground::default(), p).delta(45), 0);
    }

    #[test]
    fn recorded_top_pursuits_cannot_repeat_the_long_pulse() {
        for (x, dx, last) in [(204, 437, 264), (207, 413, 267), (206, 414, 267)] {
            for g in [Ground::default(), clear_ground()] {
                let p = (x, -111);
                let mut fight = Fight::default();
                let limits = Limits::new(g, p);
                let Strike::Approach(end) = fight.grounded(p, dx, 100, limits) else {
                    panic!("should still pursue the target");
                };
                assert!(end > x as f64 && end <= (x + 14) as f64);
                let at_lip = Limits::new(g, (last, -105));
                assert_eq!(at_lip.delta(12), 0);
                assert_eq!(at_lip.delta(-5), -5);
            }
        }
        // A high-looking platform in the lower part of the dungeon is
        // not the highest floor, even at the exact same screen coordinates.
        assert_eq!(Limits::new(clear_ground(), (207, 72)).right, 45);
        assert_eq!(Limits::new(clear_ground(), (207, -47)).right, 45);
    }

    #[test]
    fn only_the_true_pad_can_authorize_arrival() {
        let l = Limits { left: 21, right: 0 };
        assert_eq!(l.step(125, 145., 4.), Step::Blocked);
        assert_eq!(l.step(142, 145., 4.), Step::AtTarget);
        assert_eq!(l.step(185, 145., 4.), Step::Walk(164.));
        assert_eq!(l.strike(125, Strike::Face(5)), Strike::Attack);
        assert_eq!(l.strike(125, Strike::Reposition(12)), Strike::Attack);
        assert_eq!(l.strike(125, Strike::Approach(145.)), Strike::Attack);
    }

    #[test]
    fn stale_edges_can_only_reduce_motion_and_expire_after_two_frames() {
        let g = Ground {
            right: Some(1008),
            ..clear_ground()
        };
        let mut m = EdgeMemory::default();
        let p = (130, 42);
        assert_eq!(m.update(g, p).delta(10), 0);
        for _ in 0..2 {
            assert_eq!(m.update(Ground::default(), p).delta(10), 0);
        }
        assert_eq!(m.update(Ground::default(), p).delta(10), 10);
        m.update(g, p);
        assert_eq!(m.update(clear_ground(), (130, 72)).right, 45);
        assert_eq!(m.update(Ground::default(), (130, 72)).right, 45);
    }

    #[test]
    fn split_floors_and_top_have_margin_on_both_sides() {
        for y in [43, -77] {
            assert_eq!(Limits::new(clear_ground(), (155, y)).delta(10), 0);
            assert_eq!(Limits::new(clear_ground(), (198, y)).delta(-10), 0);
        }
        let edge = Limits::new(clear_ground(), (105, -108));
        assert_eq!(edge.delta(-5), 0);
        assert_eq!(edge.delta(10), 10);
    }

    #[test]
    fn minimap_can_tighten_only_the_highest_floor() {
        let limits = Limits {
            left: 10,
            right: 12,
        };
        let span = Some((86, 262));
        assert_eq!(limits.with_span((240, -105), span).delta(10), 0);
        assert_eq!(limits.with_span((240, -105), span).delta(-10), -10);
        assert_eq!(limits.with_span((240, -47), span).delta(10), 10);
        assert_eq!(limits.with_span((180, -105), span).delta(20), 12);
    }

    #[test]
    fn evidence_of_a_gap_overrides_even_a_known_sweep_corridor() {
        for p in [(100, 70), (100, -10), (71, 30)] {
            assert_eq!(Limits::new(Ground::default(), p).right, 45);
            let gap = Ground {
                right: Some(993),
                ..clear_ground()
            };
            assert_eq!(Limits::new(gap, p).delta(45), 0);
        }
    }

    #[test]
    fn simulate_repeated_top_chase_with_observed_drift() {
        // Replay the original pursuit requests and worst observed overshoot
        // (61 map units after a 45-unit pulse), including obscured frames.
        for start in [204, 206, 207] {
            let mut x = start;
            for i in 0..12 {
                let p = (x, -105);
                let g = if i % 2 == 0 {
                    clear_ground()
                } else {
                    Ground::default()
                };
                let limits = Limits::new(g, p);
                let step = match limits.step(x, 280., 6.) {
                    Step::Walk(end) => end - x as f64,
                    Step::Blocked => 0.,
                    Step::AtTarget => panic!("reached the unsafe target"),
                };
                x += (step * 61. / 45.).ceil() as i32;
                assert!(x <= 246);
            }
            assert!(x > start);
            assert_eq!(Limits::new(clear_ground(), (x, -105)).delta(5), 0);
        }
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_highest_platform_has_two_edges_in_the_expanded_map() {
        let f = crate::vision::read_png(std::path::Path::new(
            "GoldAI/runs/1798570609671-mumu1/000022-look.png",
        ))
        .unwrap();
        assert!(matches!(
            top_span(&f, (212, -99), true),
            Some((76..=97, 260..=277))
        ));
        assert_eq!(top_span(&f, (212, -47), true), None);
    }
}
