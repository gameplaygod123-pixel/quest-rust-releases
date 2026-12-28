//! The HUD uses a fixed 3 by 5 pixel font. Sample the centres of its cells
//! directly from the renderer. The brightness of the cooldown sector can
//! change even within a glyph, so test both strokes and gaps.
use super::Item;
use crate::{frame::Frame, viewport};

const FONT: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7], // 0
    [2, 2, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

// Positions relative to the 88 px strip. The thousands separator takes
// extra space, and the five-digit font has a slightly shorter baseline.
const LAYOUTS: [&[usize]; 5] = [
    &[38],
    &[30, 47],
    &[22, 38, 55],
    &[10, 35, 52, 69],
    &[3, 19, 42, 58, 74],
];

struct Label {
    light: [[u8; 88]; 20],
    white: [usize; 88],
    outer_ink: [u8; 88],
}

impl Label {
    fn from_frame(f: &Frame, item: Item) -> Option<Self> {
        let scale = match (f.width, f.height) {
            viewport::FULL => 1,
            viewport::HALF => 2,
            _ => return None,
        };
        let left = match item {
            Item::Hp => 636 - 44,
            Item::Mp => 726 - 44,
        };
        let mut label = Self {
            light: [[0; 88]; 20],
            white: [0; 88],
            outer_ink: [0; 88],
        };
        for (y, line) in label.light.iter_mut().enumerate() {
            let row = (980 + y) / scale * f.width as usize;
            for (x, value) in line.iter_mut().enumerate() {
                let i = (row + (left + x) / scale) * 3;
                let p = &f.bgr[i..i + 3];
                *value = p[0].min(p[1]).min(p[2]);
                // Neutral strokes stay neutral under the cooldown mask.
                let chroma = p[0].max(p[1]).max(p[2]) - *value;
                if *value >= 82 && chroma <= 5 {
                    label.white[x] += 1;
                    // Pale terrain can form a horizontal stripe along the
                    // very top of the label. A fourth/fifth digit also has
                    // neutral strokes below it outside the three-digit box.
                    if y >= 2 && !(18..70).contains(&x) && chroma <= 2 {
                        label.outer_ink[x] += 1;
                    }
                }
            }
        }
        Some(label)
    }

    fn cell(&self, x: usize, y: usize) -> i32 {
        let mut sum = 0;
        for row in &self.light[y..y + 2] {
            sum += i32::from(row[x]) + i32::from(row[x + 1]);
        }
        sum / 4
    }

    // A cooldown can leave the top of a 1 bright and the rest dim. Unlike
    // a 7 it has a centred stem and a foot extending to both sides.
    fn has_one_stem(&self, start: usize) -> bool {
        (start + 4..=start + 7).any(|x| {
            let foot = &self.light[18];
            foot[x - 4..=x + 4].iter().all(|&p| p >= 90)
                && self.light[6..14].iter().all(|row| {
                    row[x] >= 90 && row[x].saturating_sub(row[x - 4].max(row[x + 4])) >= 32
                })
                && [x - 4, x + 4]
                    .iter()
                    .all(|&side| foot[side].saturating_sub(self.light[12][side]) >= 16)
        })
    }

    fn digit(&self, start: usize, compact: bool) -> Option<u32> {
        let rows = if compact {
            [1, 4, 8, 12, 16]
        } else {
            [1, 5, 9, 13, 17]
        };
        let mut scores = [i32::MIN; 10];
        for x in start - 2..=start + 2 {
            let cells = rows.map(|y| [1, 5, 9].map(|dx| self.cell(x + dx, y)));
            // The white rim of the bottle can cover the bottom-left
            // corner of a 7. Only ignore that corner if all three rows
            // below the top bar have a clearly isolated right stroke.
            let right_stem = cells[1..4]
                .iter()
                .all(|r| r[0].max(r[1]) + 55 <= r[2].min(cells[0][0]).min(cells[0][1]));
            for (d, mask) in FONT.iter().enumerate() {
                let mut stroke = 255;
                let mut gap = 0;
                let mut missing_gap = 0;
                let (mut bright, mut dark, mut on, mut off) = (0, 0, 0, 0);
                for (y, line) in cells.iter().enumerate() {
                    for (col, &p) in line.iter().enumerate() {
                        if mask[y] & (4 >> col) != 0 {
                            stroke = stroke.min(p);
                            bright += p;
                            on += 1;
                        } else if !matches!((d, y, col), (1, 0, 0) | (4, 4, 0..=1) | (7, 4, 1))
                            && !(d == 7 && y == 4 && col == 0 && right_stem)
                        {
                            // The serif of 1 and the icon under 4/7 can intrude here.
                            gap = gap.max(p);
                            dark += p;
                            off += 1;
                            // A genuine break in a vertical stroke stays darker
                            // than the bars above and below it, even under a
                            // cooldown. Distinguish a shaded 8 or 9 from 3.
                            let bit = 4 >> col;
                            if col != 1
                                && (y == 1 || y == 3)
                                && mask[y - 1] & mask[y + 1] & bit != 0
                            {
                                let bars = (cells[y - 1][col] + cells[y + 1][col]) / 2;
                                missing_gap += (28 - (bars - p)).max(0);
                            }
                        }
                    }
                }
                // The weakest stroke and strongest gap distinguish e.g. 5/9.
                // Cap mean brightness so an unshaded side cannot dominate.
                let mut score = stroke - gap + 2 * ((bright / on).min(160) - dark / off) / 3
                    - (100 - stroke).max(0)
                    - missing_gap;
                // When the lower half of 9 is shaded, the top hole can
                // be brighter than the bottom bar. Check local contrast
                // around the hole and in the open lower-left corner.
                if d == 9
                    && stroke < gap
                    && [cells[0][1], cells[1][0], cells[1][2], cells[2][1]]
                        .iter()
                        .all(|&p| p >= cells[1][1] + 40)
                    && cells[4][0] >= cells[3][0] + 24
                    && cells[3][2] >= cells[3][1] + 32
                {
                    score += (gap - stroke).min(24);
                }
                if stroke >= 88 {
                    scores[d] = scores[d].max(score);
                }
            }
        }
        let (d, &best) = scores.iter().enumerate().max_by_key(|(_, score)| *score)?;
        if matches!(d, 1 | 7) && self.has_one_stem(start) {
            return Some(1);
        }
        if best < 32
            || (d == 7 && best < 50)
            || scores
                .iter()
                .enumerate()
                .any(|(k, &s)| k != d && s > best - 10)
        {
            return None;
        }
        Some(d as u32)
    }

    fn matches_width(&self, len: usize) -> bool {
        if len == 3 {
            let ink = self
                .outer_ink
                .iter()
                .map(|&p| usize::from(p))
                .sum::<usize>();
            // Isolated specks on pale scenery do not form a vertical stem.
            ink <= 32 || (ink <= 72 && self.outer_ink.iter().all(|&h| h <= 6))
        } else if len < 3 {
            // Reject clipped prefixes/suffixes even when only the centre
            // digit matches. Include dim neutral strokes, not coloured scenery.
            let margin = 42 - len * 8;
            let max_spill = if len == 1 { 64 } else { 40 };
            self.white[..margin]
                .iter()
                .chain(&self.white[88 - margin..])
                .sum::<usize>()
                <= max_spill
        } else {
            let x = if len == 4 { 25 } else { 34 };
            self.light[16..]
                .iter()
                .any(|r| r[x..x + 6].iter().any(|&p| p >= 90))
                && self.white[x..x + 6].iter().sum::<usize>() >= 4
        }
    }
}

pub(super) fn read(f: &Frame, item: Item) -> Option<u32> {
    let label = Label::from_frame(f, item)?;
    let mut found = None;
    for layout in LAYOUTS {
        let len = layout.len();
        if !label.matches_width(len) {
            continue;
        }
        let shift = usize::from(item == Item::Mp && len == 4);
        let value = layout.iter().try_fold(0u32, |n, &x| {
            let d = label.digit(x - shift, len == 5)?;
            Some(n * 10 + d)
        });
        if let Some(n) = value {
            if len > 1 && n < 10u32.pow(len as u32 - 1) {
                continue;
            }
            // Two complete adjacent glyphs can also outline a narrow
            // centred 1 (e.g. 71). Their outer strokes rule out a single.
            if found.is_some() && !(len == 2 && found == Some(1)) {
                return None;
            }
            found = Some(n);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise all decimal transitions and the two post-refill ranges on
    // clean strokes. Real antialiasing, shadows and icons use PNG fixtures.
    #[test]
    fn small_balances_and_receipts_keep_all_digits() {
        let mut frame = Frame {
            width: 960,
            height: 540,
            bgr: vec![0; 960 * 540 * 3],
        };
        for n in (0..=205).chain(1000..1200).chain(10000..10200) {
            let text = n.to_string();
            let (item, left, offsets): (_, usize, &[usize]) = match text.len() {
                1 => (Item::Mp, 341, &[19]),
                2 => (Item::Mp, 341, &[15, 23]),
                3 => (Item::Mp, 341, &[11, 19, 27]),
                4 => (Item::Hp, 296, &[5, 17, 26, 34]),
                _ => (Item::Mp, 341, &[1, 9, 21, 29, 37]),
            };
            for y in 490..500 {
                let i = (y * 960 + left) * 3;
                let row = &mut frame.bgr[i..i + 44 * 3];
                row.fill(20);
                for (digit, &start) in text.bytes().zip(offsets) {
                    let bits = FONT[(digit - b'0') as usize][(y - 490) / 2];
                    for col in 0..3 {
                        if bits & (4 >> col) != 0 {
                            let x = (start + 2 * col) * 3;
                            row[x..x + 6].fill(230);
                        }
                    }
                }
                if y >= 498 && text.len() >= 4 {
                    let x = if text.len() == 4 { 13 } else { 17 };
                    row[x * 3..(x + 2) * 3].fill(230);
                }
            }
            assert_eq!(read(&frame, item), Some(n), "balance {n}");
        }
    }
}
