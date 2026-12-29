//! Return to the last confirmed floor after a fall. The caller still checks
//! enemies, footing and the launch pad before sending any input.
use super::{floor_band, point_for, side, JumpCheck, Point, Route};

fn split(band: usize) -> bool {
    matches!(band, 1 | 4)
}

// Every known upward edge gains exactly one band. A monotone ascent achieves
// the minimum jump count. Among those paths, minimize total walking between
// pad centers. Re-evaluate from the actual pin after every walk and landing.
fn shortest(x: f64, band: usize, goal: Point) -> Option<(f64, f64)> {
    let destination = floor_band(goal.1);
    let here = side(x.round() as i32);
    if band == destination {
        return (!split(band) || here == side(goal.0)).then_some((0., x));
    }
    if band > destination {
        return None;
    }
    // Representative heights select the same nominal pads as JumpCheck.
    // It alone chooses retries, handles alignment and commits a real jump.
    let y = [70, 40, -13, -46, -76][band];
    [here, 1 - here]
        .into_iter()
        .filter(|&s| !split(band) || s == here)
        .filter_map(|s| {
            let marker = (point_for(s) as i32, y);
            let (pad, _) = JumpCheck::default().launch_plan(marker, true);
            let (remaining, _) = shortest(pad, band + 1, goal)?;
            Some(((x - pad).abs() + remaining, pad))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

struct Climb {
    goal: Point,
    band: usize,
    launched: bool,
    decisions: u8,
}

#[derive(Default)]
pub(super) struct Recovery {
    last: Option<Point>,
    origin: Option<Point>,
    lower_samples: u8,
    climb: Option<Climb>,
}

impl Recovery {
    pub(super) fn active(&self) -> bool {
        self.climb.is_some()
    }

    /// Called only on locked pins outside JumpCheck's airborne/settling window.
    pub(super) fn observe(&mut self, pin: Point) {
        let last = self.last.replace(pin);
        let band = floor_band(pin.1);
        if let Some(c) = &mut self.climb {
            // A failed jump, drift to the other ledge or an unexpected floor
            // change invalidates the route. Hand control back to Survey.
            if band != c.band + usize::from(c.launched)
                || band >= floor_band(c.goal.1)
                || (split(band) && last.is_some_and(|p| side(p.0) != side(pin.0)))
            {
                self.climb = None;
            } else if c.launched {
                c.band = band;
                c.launched = false;
                c.decisions = 0;
            }
            return;
        }

        let Some(prev) = last else { return };
        let same = floor_band(prev.1) == band;
        if let Some(from) = self.origin.filter(|p| band < floor_band(p.1)) {
            self.lower_samples += 1;
            if same
                && pin.0.abs_diff(prev.0) <= 4
                && pin.1.abs_diff(prev.1) <= 3
                && pin.1 - from.1 >= 13
            {
                self.climb = Some(Climb {
                    goal: from,
                    band,
                    launched: false,
                    decisions: 0,
                });
                self.origin = None;
            } else if self.lower_samples >= 16 {
                self.origin = None;
            }
            return;
        }
        // Horizontal travel is expected at the lip. Confirm the floor by
        // height before the fall, then require a stationary landing above.
        self.lower_samples = 0;
        if same && pin.1.abs_diff(prev.1) <= 7 {
            self.origin = Some(pin);
        }
    }

    /// Called on a committed jump only, never while walking to its pad.
    pub(super) fn planned_jump(&mut self, up: bool) {
        if let Some(c) = self.climb.as_mut().filter(|_| up) {
            c.launched = true;
        } else {
            *self = Self::default();
        }
    }

    /// Only request a step after the normal combat and clear-view gates.
    pub(super) fn next(&mut self, pin: Point) -> Option<Route> {
        let c = self.climb.as_mut()?;
        if c.launched {
            return None;
        }
        if floor_band(pin.1) != c.band || c.decisions >= 16 {
            self.climb = None;
            return None;
        }
        c.decisions += 1;
        let Some((_, pad)) = shortest(f64::from(pin.0), c.band, c.goal) else {
            self.climb = None;
            return None;
        };
        if side(pin.0) == side(pad.round() as i32) {
            Some(Route::Jump(true))
        } else {
            Some(Route::Walk(pad))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fall(from: Point, to: Point) -> Recovery {
        let mut r = Recovery::default();
        for p in [from, from, to, to] {
            r.observe(p);
        }
        assert!(r.active());
        r
    }

    #[test]
    fn archived_right_falls_use_three_right_hand_launches() {
        // normal-1798573441727-mumu1: the historical bot crossed band 3
        // to the left. The return planner can instead use the right pad.
        for (start, lip, first, landing) in [
            (204, 264, (275, 0), (275, 0)),
            (207, 267, (264, 1), (247, -7)),
            (206, 267, (275, -7), (250, -6)),
        ] {
            let mut r = Recovery::default();
            for p in [(start, -111), (lip, -105), first] {
                r.observe(p);
                assert!(!r.active());
            }
            r.observe(landing);
            r.observe(landing);
            for (p, pad, after) in [
                (landing, 208., (209, -46)),
                ((209, -46), 208., (209, -76)),
                ((209, -76), 214., (214, -111)),
            ] {
                assert_eq!(r.next(p), Some(Route::Jump(true)));
                assert_eq!(JumpCheck::default().launch_plan(p, true).0, pad);
                r.observe((pad as i32, p.1));
                r.planned_jump(true);
                r.observe(after);
            }
            assert!(!r.active());
        }
    }

    #[test]
    fn split_destinations_restore_the_correct_ledge_via_the_floor_below() {
        for (from, to, pad) in [
            ((140, -76), (210, -46), 145.),
            ((220, -76), (145, -46), 208.),
            ((130, 40), (210, 70), 128.),
            ((220, 40), (145, 70), 225.),
        ] {
            let mut r = fall(from, to);
            assert_eq!(r.next(to), Some(Route::Walk(pad)));
            let aligned = (pad as i32, to.1);
            r.observe(aligned);
            assert_eq!(r.next(aligned), Some(Route::Jump(true)));
        }
    }

    #[test]
    fn shortest_path_accounts_for_later_pads_and_does_not_cross_gaps() {
        assert_eq!(shortest(90., 0, (215, -111)).unwrap().1, 128.);
        assert_eq!(shortest(240., 0, (145, -111)).unwrap().1, 225.);
        assert_eq!(shortest(130., 1, (240, -111)).unwrap().1, 66.);
        assert_eq!(shortest(210., 4, (125, -111)).unwrap().1, 214.);
        // At x=176 the side threshold favors right but left is shorter.
        assert_eq!(shortest(176., 2, (210, -111)).unwrap().1, 145.);
    }

    #[test]
    fn ignores_noise_and_intentional_descent_and_abandons_failed_routes() {
        let top = (204, -111);
        let lower = (209, -13);
        let mut r = Recovery::default();
        for p in [top, top, lower, top, top] {
            r.observe(p);
            assert!(!r.active());
        }
        r.planned_jump(false);
        for _ in 0..4 {
            r.observe(lower);
            assert!(!r.active());
        }
        let mut r = fall(top, lower);
        r.planned_jump(true);
        r.observe(lower);
        assert!(!r.active());
        let mut r = fall(top, lower);
        for _ in 0..17 {
            r.next(lower);
        }
        assert!(!r.active());
    }
}
