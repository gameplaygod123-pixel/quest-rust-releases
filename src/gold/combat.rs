use super::*;

// Only a real map pin can authorize combat, count clearance or start a jump.
// A faint stem backed by both ledges can authorize one small horizontal
// correction away from the outside edge of the upper split platform.
fn faint_outer_pin(v: &Templates, frame: &Frame) -> Option<Point> {
    if !v.half_ui() {
        return None;
    }
    let (upper, (_, y)) = v.best(
        frame,
        v.get("gold/upper_ledge")?,
        (208, 283, 1625, 1840),
        true,
    )?;
    let (floor, (_, anchor)) = v.best(
        frame,
        v.get("gold/floor_anchor")?,
        (129, 350, 1625, 1840),
        true,
    )?;
    if upper < 0.82 || floor < 0.78 || (anchor - y - 84).abs() > 5 {
        return None;
    }
    let mut scores = [(0, (0, 0)); 2];
    for (i, range) in [105..=130, 223..=248].into_iter().enumerate() {
        for x in range {
            let col = MINIMAP.2 + x;
            for dy in -86..=-70 {
                let row = y + 95 + dy;
                let mut strong = 0;
                let mut rows = 0;
                let mut total = 0;
                for r in row - 5..=row + 5 {
                    let mut count = 0;
                    for p in pixels(frame, (r, r + 1, col - 2, col + 3)) {
                        if p[0] < 100 && p[1] >= 182 && p[2] >= 210 && p[2].abs_diff(p[1]) < 50 {
                            count += 1;
                            strong += i32::from(p[0] < 85 && p[2].abs_diff(p[1]) < 36);
                        }
                    }
                    total += count;
                    rows += i32::from(count >= 2);
                }
                if strong >= 11 && total >= 19 && rows >= 5 && total + strong > scores[i].0 {
                    scores[i] = (total + strong, (x, dy));
                }
            }
        }
    }
    match scores {
        [(0, _), (0, _)] => None,
        [(_, p), (0, _)] | [(0, _), (_, p)] => Some(p),
        _ => None,
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Location {
    Locked(Point),
    Wait,
    Nudge(i32),
}

#[derive(Default)]
pub(super) struct PinGuard {
    since: Option<Instant>,
    hint: Option<Point>,
    nudged: bool,
    refreshed: bool,
}

impl PinGuard {
    pub(super) fn timed_out(&self) -> bool {
        self.since
            .is_some_and(|t| t.elapsed() >= Duration::from_secs(20))
    }

    pub(super) fn refresh(
        &mut self,
        s: &Screen,
        frame: &Frame,
        stop: Option<&Path>,
    ) -> Result<bool> {
        if self.refreshed
            || self
                .since
                .is_none_or(|t| t.elapsed() < Duration::from_secs(5))
        {
            return Ok(false);
        }
        let minus = |f: &Frame| s.v.find(f, "gold/map_minus", MAP_TOGGLE, 0.90, true);
        if minus(frame).is_none() {
            return Ok(false);
        }
        let next = s.ensure_landscape()?;
        if let Some(p) = minus(&next).filter(|_| {
            !stopped(stop)
                && on_gold_map(s.v, &next)
                && gold_field(s.v, &next)
                && !dungeon_cleared(&next)
                && map_pin(s.v, &next).is_none()
        }) {
            // MapRecovery reopens the map only after verifying the plus icon.
            self.refreshed = true;
            self.hint = None;
            s.say("ดันทอง -> หมุดยังไม่ชัด ย่อแล้วเปิดแผนที่ใหม่");
            s.tap(p)?;
            wait(0.6);
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn read(&mut self, obs: &Observation, v: &Templates, f: &Frame) -> Location {
        let hint = if obs.marker.is_none() && obs.player.is_some() && !self.nudged {
            faint_outer_pin(v, f)
        } else {
            None
        };
        self.locate(obs, hint)
    }

    fn locate(&mut self, obs: &Observation, hint: Option<Point>) -> Location {
        if let Some(pin) = obs.marker {
            let interrupted = self.since.is_some();
            *self = Self::default();
            // An occasional solid reading at the edge is enough to walk
            // back in, even if four consecutive clear readings are impossible.
            if interrupted
                && floor_band(pin.1) == 4
                && toward_pad(pin).abs() >= 10
                && across_only(obs, pin)
            {
                return Location::Nudge(toward_pad(pin));
            }
            return Location::Locked(pin);
        }
        self.since.get_or_insert_with(Instant::now);
        let previous = std::mem::replace(&mut self.hint, hint);
        if let (Some(p), Some(q)) = (previous, hint) {
            if !self.nudged
                && (p.0 - q.0).abs() <= 3
                && (p.1 - q.1).abs() <= 3
                && across_only(obs, q)
            {
                self.nudged = true;
                return Location::Nudge(toward_pad(q));
            }
        }
        Location::Wait
    }
}

fn toward_pad(pin: Point) -> i32 {
    (JUMP_POINTS[side(pin.0)].round() as i32 - pin.0).clamp(-14, 14)
}

fn across_only(obs: &Observation, pin: Point) -> bool {
    let Some((px, py)) = obs.player else {
        return false;
    };
    let range = platform_range(Some(pin));
    let mut found = false;
    for &(x, y) in &obs.mobs {
        if range.contains(&(y - py)) {
            if !Survey::across(pin, x - px) {
                return false;
            }
            found = true;
        }
    }
    found
}

pub(super) fn reachable(
    survey: &mut Survey,
    pin: Point,
    (px, py): Point,
    mobs: &[Point],
) -> Vec<Point> {
    let range = platform_range(Some(pin));
    let mut same = Vec::new();
    for &(x, y) in mobs {
        if range.contains(&(y - py)) {
            survey.enemy(pin, x - px);
            if !Survey::across(pin, x - px) {
                same.push((x, y));
            }
        }
    }
    same
}

pub(super) fn walk_delta(s: &Screen, dx: i32) -> Result<()> {
    let hold = Duration::from_secs_f64(f64::from(dx.abs()) / MAP_SPEED);
    s.device.joystick_taps(
        JOY,
        (JOY.0 + dx.signum() * REACH, JOY.1),
        Duration::ZERO,
        &[],
        hold,
    )
}

// Approximate the visible HP fill only to notice progress on the current
// target. A short/obscured bar never authorizes clearing a floor.
pub(super) fn fill(f: &Frame, (x, y): Point) -> i32 {
    (y + 2..=y + 7)
        .map(|r| {
            pixels(f, (r, r + 1, x - 58, x + 155))
                .skip_while(|p| !health_pixel(p))
                .take_while(|p| health_pixel(p))
                .count() as i32
        })
        .max()
        .unwrap_or(0)
}

#[derive(Default)]
pub(super) struct Fight {
    heading: i32,
    anchor: Option<(Point, i32, i32)>,
    stalled: u8,
}

#[derive(Debug, PartialEq)]
pub(super) enum Strike {
    Attack,
    Face(i32),
    Approach(f64),
    Reposition(i32),
}

impl Fight {
    pub(super) fn plan(&mut self, pin: Point, dx: i32, hp: i32) -> Strike {
        let pos = pin.0;
        let (left, right) = match (floor_band(pin.1), side(pos)) {
            (0, _) => (BOTTOM_SWEEP[0] as i32, BOTTOM_SWEEP[1] as i32),
            (1, 0) => (70, LEFT as i32),
            (1, _) => (RIGHT as i32, 280),
            (4, 0) => (130, 148),
            (4, _) => (205, 223),
            _ => (70, 280),
        };
        let dir = dx.signum();
        if self.anchor.is_some_and(|(p, old_dx, old_hp)| {
            (p.0 - pos).abs() <= 4
                && (p.1 - pin.1).abs() <= 3
                && (old_dx - dx).abs() <= 60
                && !(hp > 0 && (old_hp == 0 || old_hp - hp >= 3))
        }) {
            self.stalled += 1;
        } else {
            self.anchor = Some((pin, dx, hp));
            self.stalled = 0;
        }
        if self.stalled >= 8 {
            // Make room to face the target again, without crossing a gap.
            let away = if dir >= 0 { -10 } else { 10 };
            let mut step = (pos + away).clamp(left, right) - pos;
            if step.abs() < 5 {
                step = (pos - away).clamp(left, right) - pos;
            }
            *self = Self::default();
            return Strike::Reposition(step.clamp(-12, 12));
        }
        if dx.abs() > 160 {
            let target = (pos as f64 + f64::from(dx) / MAP_SCALE).clamp(left as f64, right as f64);
            if (target - pos as f64).abs() > JUMP_TOLERANCE {
                if (target - pos as f64).signum() != f64::from(dir) {
                    *self = Self::default();
                    return Strike::Reposition((target as i32 - pos).clamp(-12, 12));
                }
                self.heading = dir;
                return Strike::Approach(target);
            }
        }
        // Do not keep swinging in the direction of the previous target.
        if dx.abs() >= 50 && dir != self.heading {
            if !(left..=right).contains(&(pos + dir * 5)) {
                // Make space for a turn without stepping over the lip.
                let inside = (pos - dir * 10).clamp(left + 5, right - 5);
                *self = Self::default();
                return Strike::Reposition((inside - pos).clamp(-12, 12));
            }
            self.heading = dir;
            return Strike::Face(dir * 5);
        }
        Strike::Attack
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left_ledge() -> Observation {
        Observation {
            marker: None,
            player: Some((770, 471)),
            mobs: vec![(1481, 517)],
            cleared: false,
        }
    }

    #[test]
    fn faint_pin_cannot_authorize_a_strike_or_jump() {
        let obs = left_ledge();
        let mut lock = PinGuard::default();
        let hint = Some((116, -80));
        assert_eq!(lock.locate(&obs, hint), Location::Wait);
        assert_eq!(lock.locate(&obs, hint), Location::Nudge(14));
        for _ in 0..20 {
            assert_eq!(lock.locate(&obs, hint), Location::Wait);
        }
        let mut right = Observation {
            player: Some((1160, 471)),
            mobs: vec![(444, 517)],
            ..obs
        };
        assert_eq!(lock.locate(&right, Some((237, -77))), Location::Wait);
        let mut guard = PinGuard::default();
        assert_eq!(guard.locate(&right, Some((237, -77))), Location::Wait);
        assert_eq!(guard.locate(&right, Some((238, -76))), Location::Nudge(-14));
        right.marker = Some((213, -77));
        assert_eq!(guard.locate(&right, None), Location::Locked((213, -77)));
    }

    #[test]
    fn intermittent_pin_leads_to_a_same_side_walk_then_a_confirmed_drop() {
        let mut obs = left_ledge();
        let mut guard = PinGuard::default();
        for _ in 0..18 {
            assert_eq!(guard.locate(&obs, None), Location::Wait);
        }
        obs.marker = Some((116, -79));
        assert_eq!(guard.locate(&obs, None), Location::Nudge(14));
        let pin = (138, -76);
        obs.marker = Some(pin);
        let player = obs.player.unwrap();
        let mut survey = Survey::default();
        let mut clear = ClearWindow::default();
        for i in 1..=CLEAR_FRAMES {
            assert_eq!(guard.locate(&obs, None), Location::Locked(pin));
            assert!(reachable(&mut survey, pin, player, &obs.mobs).is_empty());
            assert_eq!(
                survey.clear_view(&mut clear, pin, player, &obs.mobs),
                i == CLEAR_FRAMES
            );
        }
        assert_eq!(survey.next_step(pin, player, &obs.mobs), Route::Jump(false));
        assert_eq!(survey.cross_to, Some(1));
        assert_eq!(survey.seen[4], [true, false]);
    }

    #[test]
    fn do_not_reposition_on_a_guess_near_a_reachable_enemy() {
        let mut obs = left_ledge();
        obs.mobs.push((830, 522));
        let mut lock = PinGuard::default();
        for _ in 0..5 {
            assert_eq!(lock.locate(&obs, Some((116, -80))), Location::Wait);
        }
        obs.marker = Some((116, -79));
        assert_eq!(lock.locate(&obs, None), Location::Locked((116, -79)));
        let mut survey = Survey::default();
        assert_eq!(
            reachable(&mut survey, (116, -79), obs.player.unwrap(), &obs.mobs),
            [(830, 522)]
        );
        assert_eq!(
            reachable(&mut survey, (116, -47), obs.player.unwrap(), &obs.mobs).len(),
            2
        );
    }

    #[test]
    fn refaces_on_a_side_change_and_repositions_only_when_stalled() {
        let mut fight = Fight::default();
        let p = (140, -76);
        assert_eq!(fight.plan(p, 110, 140), Strike::Face(5));
        assert_eq!(fight.plan(p, 100, 139), Strike::Attack);
        assert_eq!(fight.plan(p, -92, 120), Strike::Face(-5));
        for hp in (10..120).rev().step_by(4) {
            assert_eq!(fight.plan(p, -88, hp), Strike::Attack);
        }
        let next = (0..10)
            .map(|_| fight.plan(p, -88, 10))
            .find(|s| matches!(s, Strike::Reposition(_)));
        assert_eq!(next, Some(Strike::Reposition(8)));
        assert_eq!(fight.plan((148, -76), -90, 10), Strike::Face(-5));
        assert_eq!(fight.plan((148, -76), 110, 10), Strike::Reposition(-10));
        assert_eq!(fight.plan((138, -76), 150, 10), Strike::Face(5));
    }

    #[test]
    fn hp_measurement_tracks_short_and_long_bars() {
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![0; 1920 * 1080 * 3],
        };
        for length in [0, 3, 22, 120] {
            for x in 840..840 + length {
                f.bgr[(540 * 1920 + x) * 3 + 2] = 230;
            }
            assert_eq!(fill(&f, (895, 536)), length as i32);
        }
    }
}
