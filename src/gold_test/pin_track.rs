//! Minimap coordinates can survive an obscured nameplate. Only a confirmed
//! screen location can seed a projection. A projection can authorize a
//! stationary cast, never a step, a cleared floor or a jump.
use super::*;

pub(super) struct Reference {
    name: Frame,
    guild: Frame,
    pair: Option<Frame>,
}

impl Reference {
    // Keep a tightly cropped, clean pre-entry name only if it matches
    // the two confirmed spawn frames. The portal can light up the margins
    // of the in-dungeon crop and hide part of a short name in combat.
    pub(super) fn confirmed(self, v: &Templates, outside: Option<Self>) -> Self {
        if let Some(old) = outside {
            if self.pair.is_none()
                && self.name.width == 60
                && v.best(&self.name, &old.name, (0, 24, 0, 60), true)
                    .is_some_and(|(score, _)| score >= 0.83)
            {
                return old;
            }
        }
        self
    }

    pub(super) fn read(f: &Frame) -> Option<Self> {
        Some(Self {
            name: name_reference(f)?,
            guild: crop(f, (672, 704, 896, 1024)),
            pair: None,
        })
    }
}

// Players on the fishing pier can stand on top of one another. Recheck
// the visible plate at the fixed dungeon spawn before the first walk.
// Two screenshots must agree while the pin is on the start platform.
#[derive(Default)]
pub(super) struct Spawn {
    first: Option<(i32, Frame, Option<Frame>)>,
    done: bool,
}

impl Spawn {
    pub(super) fn verify(
        &mut self,
        v: &Templates,
        f: &Frame,
        obs: &Observation,
    ) -> Option<Reference> {
        if self.done || !v.half_ui() {
            return None;
        }
        let Some(pin) = obs.marker else {
            self.first = None;
            return None;
        };
        let fallback = obs.player.is_none() && matches!(pin, (175, 70..=71));
        // The portal flash sometimes produces a false label far above
        // the player. Never relax the guard for enemies near this floor.
        if !matches!(pin, (172..=178, 68..=75))
            || obs.mobs.iter().any(|&(_, y)| !fallback || y >= 580)
        {
            self.done = true;
            self.first = None;
            return None;
        }
        let ink = |p: &&[u8]| {
            let lo = p[0].min(p[1]).min(p[2]);
            lo >= 135 && p[0].max(p[1]).max(p[2]) - lo < 44
        };
        let half = |x: i32| {
            [32, 36, 40].into_iter().find(|&w| {
                let (l, r) = (x - w, x + w);
                let text = pixels(f, (759, 775, l, r)).filter(ink).count();
                (280..=19 * w as usize).contains(&text)
                    && pixels(f, (759, 775, l - 7, l))
                        .chain(pixels(f, (759, 775, r, r + 7)))
                        .filter(ink)
                        .count()
                        < 18
                    && dark_ratio(f, (755, 759, l, r)) >= 0.8
                    && dark_ratio(f, (775, 779, l, r)) >= 0.8
            })
        };
        let paired = |x: i32, w: i32| {
            w > 32 && pixels(f, (789, 805, x - 40, x + 40)).filter(ink).count() >= 180
        };
        let centres = [800, 960];
        let candidate = match obs.player {
            Some((px @ 760..=1160, 762..=788)) => {
                let x = centres
                    .into_iter()
                    .find(|c| px.abs_diff(*c) <= 4)
                    .unwrap_or(px);
                half(x).map(|w| (x, w))
            }
            None if fallback => {
                // Require exactly one wide, two-line plate at a known spawn
                // centre. Do not override a player seen somewhere else.
                let mut valid = centres.into_iter().filter_map(|x| {
                    let w = half(x)?;
                    (paired(x, w)
                        && dark_ratio(f, (782, 787, x - 40, x + 40)) >= 0.8
                        && dark_ratio(f, (805, 809, x - 40, x + 40)) >= 0.8)
                        .then_some((x, w))
                });
                valid.next().filter(|_| valid.next().is_none())
            }
            _ => None,
        };
        let Some((x, w)) = candidate else {
            self.first = None;
            return None;
        };
        let name = crop(f, (755, 779, x - w + 2, x + w - 2));
        let proof = fallback.then(|| crop(f, (755, 807, x - 40, x + 40)));
        let (old_x, previous, old_proof) = self.first.replace((x, name, proof))?;
        if old_x.abs_diff(x) > 4
            || previous.width as i32 != 2 * w - 4
            || old_proof.is_some() != fallback
            || old_proof.is_some_and(|pair| {
                !v.best(f, &pair, (752, 810, x - 43, x + 43), true)
                    .is_some_and(|(score, _)| score >= 0.90)
            })
            || v.best(f, &previous, (752, 782, x - w - 1, x + w + 1), true)?
                .0
                < 0.90
        {
            return None;
        }
        self.done = true;
        Some(Reference {
            name: self.first.take()?.1,
            guild: crop(f, (781, 813, x - 64, x + 64)),
            pair: paired(x, w).then(|| crop(f, (755, 807, x - 40, x + 40))),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Read {
    Direct(Point),
    Verify,
    Standing { player: Point, mob: Point },
    Missing,
}

#[derive(Default)]
pub(super) struct Track {
    anchor: Option<(Point, Point)>,
    pending: Option<(Point, Point, Point)>,
    backup: Option<(Point, Point, Point)>,
    misses: u8,
}

pub(super) const PIXELS_PER_PIN_X: i32 = 8;
pub(super) const PIXELS_PER_PIN_Y: i32 = 6;

// Measured in the normalized 1920x1080 image, distinct from MAP_SCALE
// used for routing. The camera may follow part or all of a movement.
// Bound the search by the two endpoints, then locate the actual labels.
fn projection((old, player): (Point, Point), pin: Point) -> Option<Point> {
    let band = floor_band(old.1);
    if floor_band(pin.1) != band
        || (matches!(band, 1 | 4) && side(old.0) != side(pin.0))
        || pin.0.abs_diff(old.0) > 24
        || pin.1.abs_diff(old.1) > 6
    {
        return None;
    }
    let p = (
        player.0 + PIXELS_PER_PIN_X * (pin.0 - old.0),
        player.1 + PIXELS_PER_PIN_Y * (pin.1 - old.1),
    );
    (!in_hud(p) && (280..=1640).contains(&p.0) && (250..=925).contains(&p.1)).then_some(p)
}

fn window(old: Point, p: Point) -> Region {
    (
        old.1.min(p.1) - 76,
        old.1.max(p.1) + 92,
        old.0.min(p.0) - 132,
        old.0.max(p.0) + 132,
    )
}

// A level prefix and its plate with a horizontal HP track are still
// visible when the red fill has rounded down to zero. Never extrapolate
// the monster itself. A guild tag or the previous hit alone cannot fire.
fn close_enemy(v: &Templates, f: &Frame, player: Point, mobs: &[Point]) -> Option<Point> {
    let (x, y) = player;
    let near =
        |&(mx, my): &Point| !in_hud((mx, my)) && x.abs_diff(mx) <= 125 && y.abs_diff(my) <= 60;
    if let Some(mob) = mobs
        .iter()
        .filter(|p| near(p))
        .filter(|&&(mx, my)| {
            x.abs_diff(mx) > 32 || !(22..=38).contains(&(my - y)) || enemy_bar(f, (mx, my), 7)
        })
        .min_by_key(|p| p.0.abs_diff(x))
    {
        return Some(*mob);
    }
    let lv = v.get("gold/lv_native")?;
    let (score, (cx, cy)) = v.best(f, lv, (y - 90, y + 55, x - 180, x + 112), true)?;
    let mob = (cx + 33, cy + 17);
    if score < 0.84 || !near(&mob) || !mob_plate(f, mob) {
        return None;
    }
    let track = |row| {
        pixels(f, (row, row + 1, mob.0 + 12, mob.0 + 88))
            .filter(|p| p[0].max(p[1]).max(p[2]) < 48 || health_pixel(p))
            .count()
            >= 69
    };
    (mob.1 + 1..=mob.1 + 7)
        .any(|r| track(r) && track(r + 1))
        .then_some(mob)
}

// Reacquire even after the last reliable projection has expired. The raw
// label may itself be a monster, so require a separate current HP strip,
// then match the exposed side of our own name at that label.
fn backup_target(
    v: &Templates,
    f: &Frame,
    r: &Reference,
    pin: Point,
    player @ (x, y): Point,
    mobs: &[Point],
) -> Option<Point> {
    if in_hud(player)
        || !(340..=1580).contains(&x)
        || !(312..=880).contains(&y)
        || (pin.1 >= 65 && !BOTTOM_PLATE_Y.contains(&y))
        || mobs
            .iter()
            .any(|&(mx, my)| x.abs_diff(mx) <= 40 && y.abs_diff(my) <= 38)
    {
        return None;
    }
    // Only small_enemies results: the normal projection's plate-only
    // fallback is too weak when both positions have to be reacquired.
    let mob = mobs
        .iter()
        .copied()
        .filter(|&(mx, my)| {
            !in_hud((mx, my)) && (41..=125).contains(&x.abs_diff(mx)) && y.abs_diff(my) <= 60
        })
        .min_by_key(|m| x.abs_diff(m.0))?;
    let w = r.name.width as i32 / 2;
    let h = r.name.height as i32;
    let (score, (cx, cy)) = v.best(f, &r.name, (y - 31, y + 15, x - w - 12, x + w + 12), true)?;
    if score < 0.64 || in_hud((cx, cy + 7)) {
        return None;
    }
    let offset = if mob.0 > x { 0 } else { w };
    let half = crop(&r.name, (0, h, offset, offset + w));
    let left = cx - w + offset;
    let top = cy - h / 2;
    let (visible, _) = v.best(
        f,
        &half,
        (top - 3, top + h + 3, left - 3, left + w + 3),
        true,
    )?;
    (visible >= 0.85).then_some(mob)
}

// Some monsters hide the entire name and the top edge of the guild.
// A short strip of the second line is only meaningful inside the last
// confirmed projection, with a fresh enemy bar overlapping the name.
fn covered_name(
    v: &Templates,
    f: &Frame,
    r: &Reference,
    projected: Point,
    mobs: &[Point],
) -> Option<(Point, Point)> {
    r.pair.as_ref()?;
    let (x, y) = projected;
    let lower = crop(&r.guild, (13, 25, 8, 120));
    // The centre of this crop lies 26px below the name baseline.
    let (score, (gx, gy)) = v.best(f, &lower, (y - 10, y + 62, x - 80, x + 80), true)?;
    let player = (gx, gy - 26);
    if score < 0.85 || in_hud(player) || in_hud((gx, gy)) {
        return None;
    }
    let mob = mobs
        .iter()
        .copied()
        .filter(|&(mx, my)| {
            !in_hud((mx, my))
                && player.0.abs_diff(mx) <= 80
                && player.1.abs_diff(my) <= 18
                && enemy_bar(f, (mx, my), 7)
        })
        .min_by_key(|m| player.0.abs_diff(m.0))?;
    Some((player, mob))
}

impl Track {
    pub(super) fn using_backup(&self) -> bool {
        self.backup.is_some()
    }

    fn confirm_backup(&mut self, pin: Point, player: Point, mob: Point) -> Read {
        let prior = self.backup.replace((pin, player, mob));
        if prior.is_some_and(|(q, p, m)| {
            projection((q, p), pin).is_some()
                && q.0.abs_diff(pin.0) <= 2
                && q.1.abs_diff(pin.1) <= 2
                && p.0.abs_diff(player.0) <= 16
                && p.1.abs_diff(player.1) <= 10
                && m.0.abs_diff(mob.0) <= 24
                && m.1.abs_diff(mob.1) <= 12
        }) {
            Read::Standing { player, mob }
        } else {
            Read::Verify
        }
    }

    pub(super) fn name(
        &self,
        v: &Templates,
        f: &Frame,
        r: &Reference,
        pin: Point,
    ) -> Option<Point> {
        // A long name alone can look like a level label. Prefer a current
        // match on both text lines before trying the single-line reader.
        if let Some(pair) = &r.pair {
            let area = if pin.1 >= 65 {
                (655, 895, 340, 1489)
            } else {
                (312, 910, 340, 1580)
            };
            if let Some((score, (x, y))) = v.best(f, pair, area, true) {
                let p = (x, y - 7);
                if score >= 0.76 && !in_hud(p) && (pin.1 < 65 || BOTTOM_PLATE_Y.contains(&p.1)) {
                    return Some(p);
                }
            }
        }
        if let Some(a) = self.anchor {
            if let Some(p) = projection(a, pin) {
                if let Some((score, (x, y))) = v.best(f, &r.name, window(a.1, p), true) {
                    let name = (x, y + 7);
                    if score >= 0.87 && !in_hud(name) {
                        return Some(name);
                    }
                }
            }
        }
        locate_name(v, f, &r.name, pin)
    }

    fn candidate(
        &self,
        v: &Templates,
        f: &Frame,
        r: Option<&Reference>,
        pin: Point,
        obs: &Observation,
    ) -> Option<(Point, Point)> {
        let a = self.anchor?;
        let (previous_pin, _) = a;
        let projected = projection(a, pin)?;
        let mut p = projected;
        let mut aligned = false;
        if let Some(r) = r {
            if let Some((score, (gx, gy))) = v.best(f, &r.guild, window(a.1, projected), true) {
                // The lower line can win a global name match. The true
                // name lies one line above it, even when partially covered.
                let pos = (gx, gy - 23);
                let half = r.name.width as i32 / 2 + 8;
                if score >= 0.83
                    && !in_hud(pos)
                    && !in_hud((gx, gy))
                    && v.best(f, &r.name, (gy - 47, gy - 13, gx - half, gx + half), true)
                        .is_some_and(|(n, _)| n >= 0.68)
                {
                    aligned = true;
                    p = pos;
                }
            }
        }
        // Without the second line, only small motion from a recent
        // unambiguous reading is reliable enough to try standing combat.
        if !aligned
            && (obs.player.is_some()
                || pin.0.abs_diff(previous_pin.0) > 6
                || pin.1.abs_diff(previous_pin.1) > 3)
        {
            return None;
        }
        if let Some(direct) = obs.player {
            if direct.0.abs_diff(p.0) <= 16 && direct.1.abs_diff(p.1) <= 12 {
                return None;
            }
        }
        let mob = close_enemy(v, f, p, &obs.mobs)?;
        Some((p, mob))
    }

    fn confirm(&mut self, pin: Point, player: Point, mob: Point) -> Read {
        let prior = self.pending.replace((pin, player, mob));
        if prior.is_some_and(|(q, p, m)| {
            floor_band(q.1) == floor_band(pin.1)
                && q.0.abs_diff(pin.0) <= 4
                && q.1.abs_diff(pin.1) <= 3
                && p.0.abs_diff(player.0) <= 44
                && p.1.abs_diff(player.1) <= 28
                && m.0.abs_diff(mob.0) <= 48
                && m.1.abs_diff(mob.1) <= 24
        }) {
            Read::Standing { player, mob }
        } else {
            Read::Verify
        }
    }

    pub(super) fn read(
        &mut self,
        v: &Templates,
        f: &Frame,
        r: Option<&Reference>,
        pin: Point,
        obs: &Observation,
        raw: Option<Point>,
    ) -> Read {
        if obs.cleared || obs.marker != Some(pin) {
            *self = Self::default();
            return Read::Missing;
        }
        if self.anchor.is_some_and(|a| projection(a, pin).is_none()) {
            *self = Self::default();
        }
        if v.half_ui() && (obs.player.is_none() || r.is_some()) {
            if let Some((player, mob)) = self.candidate(v, f, r, pin, obs) {
                self.misses = 0;
                self.backup = None;
                return self.confirm(pin, player, mob);
            }
        }
        self.pending = None;
        if let Some(p) = obs.player {
            self.misses = 0;
            self.backup = None;
            self.anchor = Some((pin, p));
            return Read::Direct(p);
        }
        self.misses = self.misses.saturating_add(1);
        if v.half_ui() && self.misses >= 3 {
            if let (Some(plate), Some(p)) = (r, self.anchor.and_then(|a| projection(a, pin))) {
                if let Some((player, mob)) = covered_name(v, f, plate, p, &obs.mobs) {
                    self.misses = 3;
                    return self.confirm_backup(pin, player, mob);
                }
            }
        }
        if self.misses >= 5 {
            self.anchor = None;
        }
        if v.half_ui() && self.misses >= 3 {
            if let (Some(plate), Some(player)) = (r, raw) {
                if let Some(mob) = backup_target(v, f, plate, pin, player, &obs.mobs) {
                    return self.confirm_backup(pin, player, mob);
                }
            }
        }
        self.backup = None;
        Read::Missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_projection_stays_on_the_confirmed_ledge() {
        let a = ((223, 42), (1060, 577));
        assert_eq!(projection(a, (226, 42)), Some((1084, 577)));
        assert_eq!(projection(a, (222, 41)), Some((1052, 571)));
        assert_eq!(projection(a, (250, 42)), None);
        assert_eq!(projection(((223, 57), a.1), (223, 58)), None);
        assert_eq!(projection(((170, -77), a.1), (178, -77)), None);
        assert_eq!(projection(((220, -110), (1445, 645)), (222, -110)), None);
    }

    #[test]
    fn reacquire_after_a_pin_or_target_change() {
        let mut track = Track::default();
        let (pin, player, mob) = ((226, 42), (1096, 548), (1118, 556));
        assert_eq!(track.confirm(pin, player, mob), Read::Verify);
        assert_eq!(
            track.confirm(pin, player, mob),
            Read::Standing { player, mob }
        );
        assert_eq!(track.confirm((220, 42), (1049, 548), mob), Read::Verify);
        assert_eq!(
            track.confirm((220, 42), (1049, 548), (990, 555)),
            Read::Verify
        );
        assert_eq!(track.anchor, None);
    }

    fn read(v: &Templates, name: &str) -> Result<Frame> {
        let path = format!("shots/route-pass3-1798581338209/mumu3/{name}.png");
        load(v, &path)
    }

    fn load(v: &Templates, path: &str) -> Result<Frame> {
        let mut f = v.decode_image(Path::new(&path))?;
        f.bgr = crate::viewport::expand(v, &f.bgr, 3);
        (f.width, f.height) = crate::viewport::FULL;
        Ok(f)
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_spawn_pair_without_raw_player() -> Result<()> {
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        let sample = |id| {
            load(
                &v,
                &format!("shots/route-pass43-1798583615757/mumu2/sample-{id}.png"),
            )
        };
        let mut one = sample(8023)?;
        let two = sample(9820)?;
        let a = observe(&v, &one, None)?;
        let b = observe(&v, &two, None)?;
        assert_eq!((a.player, b.player), (None, None));
        assert_eq!(a.marker, Some((175, 71)));
        assert_eq!(b.marker, Some((175, 70)));
        assert_eq!(b.mobs, [(964, 499)]);
        let mut seed = Spawn::default();
        assert!(seed.verify(&v, &one, &a).is_none());
        let r = seed.verify(&v, &two, &b).context("spawn pair")?;
        assert!(r.pair.is_some());
        let p = Track::default()
            .name(&v, &two, &r, (175, 70))
            .context("tracked")?;
        assert!(p.0.abs_diff(960) < 4 && p.1.abs_diff(774) < 4);
        assert!(seed.verify(&v, &two, &b).is_none());
        for (marker, player, mobs) in [
            ((175, 70), None, vec![(930, 690)]),
            ((178, 70), None, vec![]),
            ((175, 70), Some((1210, 774)), vec![]),
        ] {
            let invalid = Observation {
                marker: Some(marker),
                player,
                mobs,
                cleared: false,
            };
            let mut seed = Spawn::default();
            assert!(seed.verify(&v, &one, &a).is_none());
            assert!(seed.verify(&v, &two, &invalid).is_none());
            assert!(seed.first.is_none());
        }
        // Two plausible plates are ambiguous. Removing the guild from
        // both must not permit a name-only fallback either.
        for y in 750..815 {
            let at = (1920 * y + 900) * 3;
            one.bgr.copy_within(at..at + 360, at - 480);
        }
        let mut seed = Spawn::default();
        assert!(seed.verify(&v, &one, &a).is_none());
        assert!(seed.first.is_none());
        for y in 781..813 {
            let at = (1920 * y + 730) * 3;
            one.bgr[at..at + 900].fill(0);
        }
        assert!(seed.verify(&v, &one, &a).is_none());
        assert!(seed.first.is_none());
        Ok(())
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_centered_spawn_and_wider_names() -> Result<()> {
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        for (i, a, b, combat, expected) in [
            (1, 8020, 9745, 23840, (767, 776)),
            (2, 8034, 9760, 13237, (950, 765)),
            (3, 8090, 9882, 23959, (1127, 761)),
            (4, 7996, 9722, 18359, (1034, 761)),
        ] {
            let read = |t| {
                load(
                    &v,
                    &format!("shots/route-pass41-1798582731137/mumu{i}/sample-{t}.png"),
                )
            };
            let (first, second) = (read(a)?, read(b)?);
            let mut seed = Spawn::default();
            let mut obs = observe(&v, &first, None)?;
            assert!(seed.verify(&v, &first, &obs).is_none());
            obs.marker = None;
            assert!(seed.verify(&v, &first, &obs).is_none());
            assert!(seed.first.is_none());
            let obs = observe(&v, &second, None)?;
            assert!(seed.verify(&v, &second, &obs).is_none());
            let r = seed
                .verify(&v, &first, &observe(&v, &first, None)?)
                .with_context(|| format!("spawn {i}"))?;
            assert!(r.pair.is_some(), "no paired name {i}");
            let f = read(combat)?;
            let pin = map_pin(&v, &f).context("combat pin")?;
            let p = Track::default()
                .name(&v, &f, &r, pin)
                .with_context(|| format!("missing name {i}"))?;
            assert!(
                p.0.abs_diff(expected.0) <= 6 && p.1.abs_diff(expected.1) <= 6,
                "{i} {p:?}"
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_names_at_spawn_override_stacked_pier_labels() -> Result<()> {
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        for (i, a, b) in [
            (1, 8035, 9765),
            (2, 8035, 9764),
            (3, 8033, 9761),
            (4, 7999, 9722),
        ] {
            let read = |id| {
                load(
                    &v,
                    &format!("shots/route-pass4-1798582052006/mumu{i}/sample-{id}.png"),
                )
            };
            let mut seed = Spawn::default();
            let one = read(a)?;
            let two = read(b)?;
            let obs1 = observe(&v, &one, None)?;
            let obs2 = observe(&v, &two, None)?;
            assert!(seed.verify(&v, &one, &obs1).is_none());
            let r = seed.verify(&v, &two, &obs2).with_context(|| {
                format!(
                    "spawn {i} {:?} {:?} {:?} {:?}",
                    obs1.marker, obs2.marker, obs1.player, obs2.player
                )
            })?;
            let p = locate_name(&v, &two, &r.name, obs2.marker.unwrap()).unwrap();
            assert!(p.0.abs_diff(800) < 4 && p.1.abs_diff(774) < 4);
            assert!(seed.verify(&v, &two, &obs2).is_none());
            let samples: &[(i32, i32, i32)] = match i {
                2 => &[(34384, 904, 761), (57223, 1069, 780), (89188, 1069, 780)],
                3 => &[
                    (32255, 769, 788),
                    (44346, 798, 779),
                    (56477, 664, 775),
                    (88188, 950, 763),
                ],
                _ => &[],
            };
            for &(id, x, y) in samples {
                let f = read(id)?;
                let pin = map_pin(&v, &f).context("missing pin")?;
                let p =
                    locate_name(&v, &f, &r.name, pin).with_context(|| format!("name {i}/{id}"))?;
                assert!(
                    p.0.abs_diff(x) <= 10 && p.1.abs_diff(y) <= 12,
                    "name {i}/{id} {p:?}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn backup_needs_two_consistent_reads_on_one_ledge() {
        let (pin, player, mob) = ((138, -47), (808, 590), (876, 614));
        for (other, label, target) in [
            ((141, -47), player, mob),
            ((138, -43), player, mob),
            (pin, (918, 603), mob),
            (pin, player, (740, 614)),
        ] {
            let mut t = Track::default();
            assert_eq!(t.confirm_backup(pin, player, mob), Read::Verify);
            assert_eq!(t.confirm_backup(other, label, target), Read::Verify);
            assert_eq!(t.confirm_backup(pin, player, mob), Read::Verify);
            assert_eq!(
                t.confirm_backup(pin, player, mob),
                Read::Standing { player, mob }
            );
            assert!(t.anchor.is_none());
        }
        let mut t = Track::default();
        assert_eq!(t.confirm_backup((174, -77), player, mob), Read::Verify);
        assert_eq!(t.confirm_backup((176, -77), player, mob), Read::Verify);
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_guild_recovery() -> Result<()> {
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        let path = "shots/route-pass432-1798584905585/mumu3";
        let sample = |id| load(&v, &format!("{path}/sample-{id}.png"));
        let one = sample(8082)?;
        let two = sample(9877)?;
        let mut spawn = Spawn::default();
        spawn.verify(&v, &one, &observe(&v, &one, None)?);
        let r = spawn
            .verify(&v, &two, &observe(&v, &two, None)?)
            .context("spawn")?;
        assert!(r.pair.is_some());
        let anchor = ((84, 35), (628, 489));
        let mut t = Track {
            anchor: Some(anchor),
            ..Track::default()
        };
        for id in [
            67981, 69779, 71501, 73222, 74944, 76666, 78389, 80184, 81983, 83777,
        ] {
            let f = sample(id)?;
            let mut o = observe(&v, &f, None)?;
            let raw = o.player;
            let pin = o.marker.unwrap();
            o.player = t.name(&v, &f, &r, pin);
            remove_guild_tag(&f, &mut o);
            let a = t.read(&v, &f, Some(&r), pin, &o, raw);
            match id {
                67981 | 69779 => assert_eq!(a, Read::Missing),
                71501 | 76666 => assert_eq!(a, Read::Verify),
                83777 => assert!(matches!(a, Read::Direct(_))),
                _ => {
                    let Read::Standing { player, mob } = a else {
                        panic!("{id} {a:?}")
                    };
                    assert!(t.using_backup());
                    assert_eq!(player, if id < 76666 { (567, 472) } else { (596, 493) });
                    assert!(mob.0.abs_diff(532) <= 1 && mob.1 == 483);
                    assert_eq!(covered_name(&v, &f, &r, player, &[]), None);
                    assert_eq!(covered_name(&v, &f, &r, (1200, 500), &o.mobs), None);
                }
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_raw_recovery() -> Result<()> {
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        let path = "shots/route-pass431-1798584133298/mumu3";
        let sample = |id| load(&v, &format!("{path}/sample-{id}.png"));
        let start = load(&v, &format!("{path}/start.png"))?;
        // The recording retained only one clean spawn. Reuse it to build
        // the name template; all combat reads below use distinct frames.
        let f = sample(7994)?;
        let obs = observe(&v, &f, None)?;
        let mut spawn = Spawn::default();
        spawn.verify(&v, &f, &obs);
        let r = spawn
            .verify(&v, &f, &obs)
            .context("spawn")?
            .confirmed(&v, Reference::read(&start));
        let mut track = Track::default();
        let pin = (138, -47);
        let player = (808, 590);
        let mob = (876, 614);
        let f = sample(165407)?;
        let mut hidden = observe(&v, &f, None)?;
        assert_eq!(hidden.player, Some(player));
        assert!(track.name(&v, &f, &r, pin).is_none());
        hidden.player = None;
        for _ in 0..2 {
            assert_eq!(
                track.read(&v, &f, Some(&r), pin, &hidden, Some(player)),
                Read::Missing
            );
        }
        assert_eq!(backup_target(&v, &f, &r, pin, player, &[]), None);
        assert_eq!(
            backup_target(&v, &f, &r, pin, player, &[(808, 620), mob]),
            None
        );
        assert_eq!(backup_target(&v, &f, &r, pin, mob, &[mob]), None);
        assert_eq!(
            backup_target(&v, &f, &r, pin, (1629, 390), &[(1540, 390)]),
            None
        );
        assert_eq!(
            track.read(&v, &f, Some(&r), pin, &hidden, Some(player)),
            Read::Verify
        );
        hidden.marker = None;
        assert_eq!(
            track.read(&v, &f, Some(&r), pin, &hidden, Some(player)),
            Read::Missing
        );
        assert!(!track.using_backup());
        // Simulate the long outage after expiry of the projection.
        track.misses = 5;
        let mut strikes = 0;
        for id in [
            165407, 167197, 168986, 170779, 172575, 174367, 176157, 177948, 179738, 181534, 183329,
            185123, 186915, 188704, 190498, 192291, 194081, 195868, 197662, 199456, 201251, 203047,
            204770, 206558, 208352, 210141, 211932, 213720, 215511, 217306, 219098, 220890, 226488,
        ] {
            let f = sample(id)?;
            let mut obs = observe(&v, &f, None)?;
            let pin = obs.marker.context("pin")?;
            let raw = obs.player;
            obs.player = track.name(&v, &f, &r, pin);
            remove_guild_tag(&f, &mut obs);
            let action = track.read(&v, &f, Some(&r), pin, &obs, raw);
            if id == 226488 {
                assert!(matches!(action, Read::Direct(_)));
                assert!(!track.using_backup());
                continue;
            }
            assert_eq!(pin, (138, -47));
            assert!(obs.player.is_none() && track.anchor.is_none());
            if matches!(id, 165407 | 170779 | 174367 | 181534 | 204770 | 215511) {
                assert_eq!(action, Read::Verify, "{id}");
            }
            if matches!(id, 172575 | 179738 | 194081 | 203047 | 213720) {
                assert_eq!(action, Read::Missing, "{id}");
            }
            if matches!(id, 167197 | 176157) {
                assert_eq!(action, Read::Standing { player, mob }, "{id}");
            }
            if let Read::Standing {
                player: (x, y),
                mob: (mx, my),
            } = action
            {
                assert!(track.using_backup());
                assert!(x.abs_diff(808) <= 6 && y.abs_diff(590) <= 2);
                assert!(mx.abs_diff(876) <= 1 && my == 614);
                assert!(skills::choose(0, skills::read(&f)).is_some());
                strikes += 1;
            }
        }
        println!("MuMu 3: {strikes} stationary attack decisions in 32 samples");
        assert!(strikes >= 10);
        Ok(())
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_overlay() -> Result<()> {
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        let mut spawn = Spawn::default();
        let mut r = Reference::read(&read(&v, "start")?).unwrap();
        for id in [8003, 9734] {
            let f = read(&v, &format!("sample-{id}"))?;
            let obs = observe(&v, &f, None)?;
            if let Some(inside) = spawn.verify(&v, &f, &obs) {
                println!("confirmed at {id}");
                r = inside.confirmed(&v, Some(r));
            }
        }
        let mut track = Track::default();
        // Last confirmed reading from the live combat log at 95.749 s.
        track.anchor = Some(((223, 42), (1060, 577)));
        let mut ids: Vec<u32> = std::fs::read_dir("shots/route-pass3-1798581338209/mumu3")?
            .filter_map(|e| {
                e.ok()?
                    .file_name()
                    .to_str()?
                    .strip_prefix("sample-")?
                    .strip_suffix(".png")?
                    .parse()
                    .ok()
            })
            .filter(|t| (96095..=202008).contains(t))
            .collect();
        ids.sort_unstable();
        let mut results = vec![];
        for id in ids {
            let f = read(&v, &format!("sample-{id}"))?;
            let pin = map_pin(&v, &f).unwrap();
            let mut obs = Observation {
                marker: Some(pin),
                player: track.name(&v, &f, &r, pin),
                mobs: small_enemies(&f),
                cleared: false,
            };
            remove_guild_tag(&f, &mut obs);
            let action = track.read(&v, &f, Some(&r), pin, &obs, None);
            println!(
                "{id} {pin:?} {:?} {action:?} {:?}",
                obs.player,
                skills::read(&f)
            );
            results.push((id, action));
        }
        assert_eq!(results.len(), 61);
        assert_eq!(results[0], (96095, Read::Verify));
        assert!(matches!(results[1], (97816, Read::Standing { .. })));
        assert_eq!(results[5], (104782, Read::Verify));
        assert!(matches!(results[60], (202008, Read::Direct(_))));
        // Damage numbers sometimes cover the prefix as well. A single
        // unusable frame is fine, but never cast on that or the next one.
        let mut strikes = 0;
        for (i, &(id, action)) in results[..60].iter().enumerate() {
            match action {
                Read::Missing => assert_eq!(results[i + 1].1, Read::Verify),
                Read::Standing { player, mob } => {
                    assert!(player.0.abs_diff(if id < 104782 { 1096 } else { 1049 }) <= 4);
                    assert!(player.1.abs_diff(548) <= 4 && mob.0.abs_diff(1118) <= 3);
                    strikes += 1;
                }
                Read::Verify => (),
                Read::Direct(_) => panic!("mistook occlusion for a clear view at {id}"),
            }
        }
        assert!(strikes >= 45);
        let f = read(&v, "sample-202008")?;
        assert_eq!(close_enemy(&v, &f, (1049, 549), &[]), None);
        let invalid = Observation {
            marker: None,
            player: None,
            mobs: vec![(1118, 556)],
            cleared: false,
        };
        assert_eq!(
            track.read(&v, &f, Some(&r), (220, 42), &invalid, None),
            Read::Missing
        );
        assert_eq!(track.anchor, None);
        Ok(())
    }
}
