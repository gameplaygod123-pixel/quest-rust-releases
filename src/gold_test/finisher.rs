//! At 960x540 the last hit points can round down to zero red pixels.
//! Check the still-visible plate in the current frame, never swing at
//! the last known position of an enemy that may have died.
use super::{floor_band, in_hud, pixels, platform_range, Frame, Point, Survey};

fn dark(p: &[u8]) -> bool {
    p[0].max(p[1]).max(p[2]) <= 38
}

// The HP track is ~160 normalized pixels wide. Effects and the last
// sliver of red often cover its left end. Anchor to the exposed right end.
fn plate(f: &Frame, cx: i32, y: i32) -> bool {
    let badge = pixels(f, (y - 60, y - 36, cx - 12, cx + 12))
        .filter(|p| p[0].min(p[1]).min(p[2]) > 160)
        .count();
    if badge < 130 {
        return false;
    }
    let mut glyphs = [0; 4];
    for (i, p) in pixels(f, (y - 29, y - 13, cx - 68, cx + 68)).enumerate() {
        if p[0].min(p[1]).min(p[2]) > 145 {
            glyphs[i % 136 / 34] += 1;
        }
    }
    glyphs.iter().sum::<usize>() >= 630
        && glyphs.iter().all(|&n| n >= 90)
        && super::mob_plate(f, (cx, y - 4))
}

// On the upper split a turtle's bar can show through the guild strip.
// The translucent red fill ends near its blue badge. Require the exposed
// black track and right-hand lettering too; a red patch is insufficient.
fn covered_bar(f: &Frame, pin: Point, (px, py): Point) -> Option<Point> {
    if floor_band(pin.1) != 4 || !(160..=1750).contains(&px) || !(90..=990).contains(&py) {
        return None;
    }
    let red =
        |p: &[u8]| (108..=151).contains(&p[2]) && p[1].max(p[0]) <= 64 && p[1].abs_diff(p[0]) < 15;
    for y in py + 22..=py + 40 {
        let row = &f.bgr[(y * 1920 * 3) as usize..];
        for x in px - 60..=px + 94 {
            let i = x as usize * 3;
            if !dark(&row[i..i + 3])
                || !red(&row[i - 9..i - 6])
                || row[i - 144..i - 6]
                    .chunks_exact(3)
                    .filter(|p| red(p))
                    .count()
                    < 40
                || pixels(f, (y - 1, y + 1, x + 2, x + 42))
                    .filter(|p| dark(p))
                    .count()
                    < 72
            {
                continue;
            }
            let badge = (y - 62, y - 39, x - 25, x + 3);
            let blue = pixels(f, badge)
                .filter(|p| p[0] > 145 && p[0].saturating_sub(p[2]) > 58)
                .count();
            let white = |p: &&[u8]| p[0].min(p[1]).min(p[2]) > 150;
            if blue >= 95
                && pixels(f, badge).filter(white).count() >= 95
                && pixels(f, (y - 27, y - 14, x + 2, x + 46))
                    .filter(white)
                    .count()
                    >= 142
            {
                let point = (x - 35, y - 4);
                if !in_hud(point) && !Survey::across(pin, point.0 - px) {
                    return Some(point);
                }
            }
        }
    }
    None
}

// On the second floor the cave can be as dark as the empty HP track,
// hiding both ends. Anchor the track to the level prefix instead.
pub(super) fn dark_plate(
    v: &super::Templates,
    f: &Frame,
    pin: Point,
    (px, py): Point,
) -> Option<Point> {
    if floor_band(pin.1) != 1 {
        return None;
    }
    let range = platform_range(Some(pin));
    let area = (
        py + range.start() - 32,
        py + range.end(),
        (px - 800).max(80),
        (px + 740).min(1820),
    );
    let (score, (x, y)) = v.best(f, v.get("gold/lv_native")?, area, true)?;
    let (cx, row) = (x + 58, y + 22);
    let mob = (cx - 25, row - 4);
    if score < 0.81
        || !range.contains(&(mob.1 - py))
        || in_hud(mob)
        || Survey::across(pin, mob.0 - px)
        || !plate(f, cx, row)
    {
        return None;
    }
    (row - 1..=row + 1)
        .all(|r| {
            pixels(f, (r, r + 1, cx - 70, cx + 70))
                .filter(|p| dark(p))
                .count()
                >= 130
        })
        .then_some(mob)
}

pub(super) fn detect(f: &Frame, pin: Point, player: Point) -> Option<Point> {
    if (f.width, f.height) != (1920, 1080) {
        return None;
    }
    let range = platform_range(Some(pin));
    let lo = (player.1 + range.start() + 4).max(110);
    let hi = (player.1 + range.end() + 4).min(1018);
    let mut nearest: Option<Point> = None;
    for y in lo..=hi {
        let offset = y as usize * 1920 * 3;
        let row = &f.bgr[offset..offset + 1920 * 3];
        let at = |x: usize| dark(&row[x * 3..x * 3 + 3]);
        for x in 170..1920 {
            if at(x) || !at(x - 1) || !at(x - 40) || !at(x - 68) || !at(x - 105) || at(x - 170) {
                continue;
            }
            let cx = x as i32 - 80;
            // Use the same reference point as small_enemies, +55 from
            // the start of the track, so the combat distances agree.
            let point = (cx - 25, y - 4);
            let dx = point.0 - player.0;
            if in_hud(point)
                || (point.0 >= 1530 && (350..=438).contains(&point.1))
                || Survey::across(pin, dx)
                || nearest.is_some_and(|p| p.0.abs_diff(player.0) <= dx.unsigned_abs())
                || row[(x - 105) * 3..x * 3]
                    .chunks_exact(3)
                    .filter(|p| !dark(p))
                    .count()
                    > 5
            {
                continue;
            }
            if plate(f, cx, y) {
                nearest = Some(point);
            }
        }
    }
    nearest.or_else(|| covered_bar(f, pin, player))
}

#[derive(Debug, PartialEq, Clone, Copy, serde::Serialize)]
pub(super) enum Decision {
    None,
    Verify(Point),
    Strike(Point),
}

#[derive(Default)]
pub(super) struct Guard {
    last: Option<(Point, Point)>,
    strikes: u8,
}

impl Guard {
    pub(super) fn interrupt(&mut self) {
        *self = Self::default();
    }

    pub(super) fn observe(&mut self, pin: Point, candidate: Option<Point>) -> Decision {
        let Some(p) = candidate else {
            self.interrupt();
            return Decision::None;
        };
        let prior = self.last.replace((pin, p));
        // Reacquire after a burst or a camera change. A retry limit must
        // never turn a visible enemy into permission to leave the floor.
        if self.strikes < 8
            && prior.is_some_and(|(from, q)| {
                floor_band(from.1) == floor_band(pin.1)
                    && pin.0.abs_diff(from.0) <= 50
                    && pin.1.abs_diff(from.1) <= 8
                    && p.0.abs_diff(q.0) <= 92
                    && p.1.abs_diff(q.1) <= 44
            })
        {
            self.strikes += 1;
            Decision::Strike(p)
        } else {
            self.strikes = 0;
            Decision::Verify(p)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{viewport, vision::Templates};
    use std::path::Path;

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_empty_bar_in_cave_keeps_floor_two_open() -> anyhow::Result<()> {
        use super::super::{combat, Tracker};
        let mut v = Templates::load(Path::new("templates"))?;
        v.prepare_half_ui();
        let mut tracker = Tracker::default();
        for id in [75119, 76842] {
            let f = v.decode_image(Path::new(&format!(
                "shots/route-pass432-1798584905585/mumu2/sample-{id}.png"
            )))?;
            let f = Frame {
                width: 1920,
                height: 1080,
                bgr: viewport::expand(&v, &f.bgr, 3),
            };
            let o = super::super::observe(&v, &f, None)?;
            let pin = o.marker.unwrap();
            let player = o.player.unwrap();
            let mob = dark_plate(&v, &f, pin, player).expect("near-dead flower on the right");
            assert!(mob.0.abs_diff(831) <= 3);
            let outcome = tracker.finish_check(&f, Some(&v), pin, player, &o.mobs);
            if id == 75119 {
                assert_eq!(outcome, Decision::Verify(mob));
            } else {
                assert_eq!(outcome, Decision::Strike(mob));
                let mut survey = Survey::default();
                survey.cleared[1] = true;
                assert_eq!(combat::reachable(&mut survey, pin, player, &[mob]), [mob]);
                assert!(!survey.cleared[1]);
            }
            assert_eq!(dark_plate(&v, &f, (140, 42), (430, 488)), None);
            assert_eq!(dark_plate(&v, &f, (264, -47), player), None);
        }
        Ok(())
    }

    #[test]
    fn red_guild_strip_requires_exposed_track_badge_and_label() {
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![85; 1920 * 1080 * 3],
        };
        let pin = (215, -77);
        let player = (1154, 474);
        let paint = |f: &mut Frame,
                     ys: std::ops::Range<usize>,
                     xs: std::ops::Range<usize>,
                     color: [u8; 3]| {
            for y in ys {
                for x in xs.clone() {
                    let i = (y * 1920 + x) * 3;
                    f.bgr[i..i + 3].copy_from_slice(&color);
                }
            }
        };
        paint(&mut f, 504..507, 1110..1206, [10, 10, 130]);
        paint(&mut f, 504..507, 1206..1272, [5; 3]);
        assert_eq!(covered_bar(&f, pin, player), None);
        paint(&mut f, 445..464, 1181..1194, [200, 110, 30]);
        paint(&mut f, 445..464, 1194..1208, [240; 3]);
        assert_eq!(covered_bar(&f, pin, player), None);
        paint(&mut f, 480..490, 1212..1245, [200; 3]);
        assert_eq!(covered_bar(&f, pin, player), Some((1171, 501)));
        assert_eq!(covered_bar(&f, (215, -111), player), None);
        assert_eq!(covered_bar(&f, pin, (970, 474)), None);
        paint(&mut f, 504..507, 1206..1272, [85; 3]);
        assert_eq!(covered_bar(&f, pin, player), None);
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_turtle_under_guild_strip_requires_live_evidence() -> anyhow::Result<()> {
        let v = Templates::load_backend(Path::new("."))?;
        let dir = Path::new("shots/route-pass-1798579674535/mumu2");
        let read = |id: i32| -> anyhow::Result<Frame> {
            let f = v.decode_image(&dir.join(format!("sample-{id}.png")))?;
            Ok(Frame {
                width: 1920,
                height: 1080,
                bgr: viewport::expand(&v, &f.bgr, 3),
            })
        };
        let mut g = Guard::default();
        let pin = (215, -77);
        for id in [229318, 229907, 231079, 231669, 232256, 232841] {
            let f = read(id)?;
            let p = detect(&f, pin, (1154, 474)).unwrap_or_else(|| panic!("lost turtle {id}"));
            assert!((1150..1190).contains(&p.0) && (490..520).contains(&p.1));
            assert_eq!(
                g.observe(pin, Some(p)),
                if id == 229318 {
                    Decision::Verify(p)
                } else {
                    Decision::Strike(p)
                }
            );
        }
        for id in [218721, 219308] {
            assert_eq!(detect(&read(id)?, (144, -77), (824, 488)), None);
        }
        Ok(())
    }

    #[test]
    fn requires_matching_fresh_coordinates_on_the_same_floor() {
        let mut g = Guard::default();
        let top = (224, -111);
        let p = (1363, 646);
        assert_eq!(g.observe(top, Some(p)), Decision::Verify(p));
        assert_eq!(g.observe(top, None), Decision::None);
        assert_eq!(g.observe(top, Some(p)), Decision::Verify(p));
        g.interrupt();
        assert_eq!(g.observe(top, Some(p)), Decision::Verify(p));
        let far = (724, 641);
        assert_eq!(g.observe(top, Some(far)), Decision::Verify(far));
        assert_eq!(g.observe((211, -74), Some(far)), Decision::Verify(far));
        let moved = (731, 632);
        assert_eq!(g.observe((211, -74), Some(moved)), Decision::Strike(moved));
    }

    #[test]
    fn repeated_evidence_rechecks_instead_of_authorizing_a_drop() {
        let mut g = Guard::default();
        let pin = (222, -111);
        let p = (1362, 646);
        for _ in 0..3 {
            assert_eq!(g.observe(pin, Some(p)), Decision::Verify(p));
            for _ in 0..8 {
                assert_eq!(g.observe(pin, Some(p)), Decision::Strike(p));
            }
        }
        assert_eq!(g.observe(pin, None), Decision::None);
        assert_eq!(g.observe(pin, Some(p)), Decision::Verify(p));
        assert_eq!(g.observe((134, -111), Some(p)), Decision::Verify(p));
    }

    #[test]
    fn dark_line_and_letters_alone_cannot_authorize_follow_up() {
        let mut f = Frame {
            width: 1920,
            height: 1080,
            bgr: vec![85; 1920 * 1080 * 3],
        };
        let top = (224, -111);
        let player = (1151, 589);
        let paint = |f: &mut Frame, ys: std::ops::Range<usize>, x1: usize, x2: usize, value: u8| {
            for y in ys {
                f.bgr[(y * 1920 + x1) * 3..(y * 1920 + x2) * 3].fill(value);
            }
        };
        paint(&mut f, 650..652, 1308, 1468, 10);
        paint(&mut f, 622..635, 1320, 1456, 194);
        assert_eq!(detect(&f, top, player), None);
        paint(&mut f, 594..608, 1380, 1396, 220);
        assert_eq!(detect(&f, top, player), Some((1363, 646)));
        assert_eq!(detect(&f, (140, -76), (765, 589)), None);
        assert_eq!(detect(&f, top, (1151, 390)), None);
        paint(&mut f, 622..635, 1320, 1456, 85);
        assert_eq!(detect(&f, top, player), None);
    }

    #[test]
    fn masked_dungeon_fixtures_do_not_trigger() -> anyhow::Result<()> {
        let v = Templates::load_backend(Path::new("."))?;
        for (kind, pin, py) in [("bottom", (167, 70), 782), ("ledge", (111, -46), 580)] {
            let f = v.decode_image(Path::new(&format!("tests/fixtures/gold_{kind}_540.png")))?;
            let full = Frame {
                width: 1920,
                height: 1080,
                bgr: viewport::expand(&v, &f.bgr, 3),
            };
            assert_eq!(detect(&full, pin, (770, py)), None);
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires the local MuMu capture archive"]
    fn archived_flower_blocks_both_departures_and_clears_after_death() -> anyhow::Result<()> {
        use super::super::{combat, footing::Limits, small_enemies, Tracker};
        let dir = Path::new("GoldAI/runs/route-1798576961415-mumu1");
        let v = Templates::load_backend(Path::new("."))?;
        let read = |id: i32| -> anyhow::Result<Frame> {
            let f = v.decode_image(&dir.join(format!("sample-{id}.png")))?;
            Ok(Frame {
                width: 1920,
                height: 1080,
                bgr: viewport::expand(&v, &f.bgr, 3),
            })
        };
        for (first, second, pin, player) in [
            (165197, 165619, (224, -111), (1151, 589)),
            (175361, 175784, (143, -111), (768, 586)),
            (179581, 180002, (152, -99), (844, 683)),
        ] {
            let mut t = Tracker::default();
            let a = read(first)?;
            let b = read(second)?;
            assert!(
                matches!(
                    t.finish_check(&a, Some(&v), pin, player, &small_enemies(&a)),
                    Decision::Verify(_)
                ),
                "capture {first}"
            );
            let decision = t.finish_check(&b, Some(&v), pin, player, &small_enemies(&b));
            let Decision::Strike(p) = decision else {
                panic!("capture {second}: {decision:?}")
            };
            assert!((1310..=1460).contains(&p.0) && (601..=660).contains(&p.1));
            let mut survey = Survey::default();
            survey.cleared[5] = true;
            assert_eq!(combat::reachable(&mut survey, pin, player, &[p]), [p]);
            assert!(!survey.cleared[5]);
            let dx = p.0 - player.0;
            let near_edge = Limits { left: 20, right: 0 };
            assert_eq!(
                combat::Fight::default().grounded(pin, dx, 0, near_edge),
                combat::Strike::Attack
            );
            assert_eq!(
                t.finish_check(&b, Some(&v), pin, player, &[(1146, 622)]),
                Decision::None
            );
            assert_eq!(t.finish_check(&b, None, pin, player, &[]), Decision::None);
        }
        for id in [182531, 182952] {
            assert_eq!(detect(&read(id)?, (152, -73), (844, 690)), None);
        }
        Ok(())
    }
}
