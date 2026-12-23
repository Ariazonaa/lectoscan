//! Dark lines dirt on the scanner's glass draws: the paper moves past the glass, a speck on it
//! stays, so it leaves a thin line along the whole scan, always at the same place.
//!
//! [`dark_streaks`] finds such lines on one sheet *as scanned* (before it is cut or turned). One
//! sheet alone proves nothing, as a printed line can look the same; the caller compares the
//! places on several sheets. A printed line moves with its sheet: on a stack of twelve the paper's
//! edge wandered by several millimetres and lay a little askew, while what came from the scanner
//! kept its place to 0.2 mm.
//!
//! The scan is looked at in [`BLOCKS`] pieces along the feed. In each, the median of every column
//! (rows of print fall out) is compared with the paper next to it on both sides. A streak is
//! darker by [`MIN_DARK`] in [`MIN_SHARE`] of the pieces. Every scanner measured has faint streaks
//! of up to 7 steps that nobody sees; those do not count. Light lines (on photos) are not found:
//! on white paper they do not show.

use image::RgbImage;

/// Pieces along the feed.
const BLOCKS: u32 = 24;
/// Rows looked at in each piece at most.
const ROWS: u32 = 48;
/// A streak is at least this much darker (0..255) than the paper on both sides.
const MIN_DARK: f32 = 10.0;
/// …in this share of the pieces.
const MIN_SHARE: f32 = 0.7;
/// The paper next to it is looked at from this far (mm)…
const NEAR_MM: f32 = 0.25;
/// …to this far.
const FAR_MM: f32 = 0.76;
/// This much at the scan's borders is left out (mm).
const BORDER_MM: f32 = 1.0;
/// Streaks closer together than this (mm) are one.
const SAME_MM: f32 = 0.8;

/// Where dark streaks run along the scan `img` (taken at `dpi`), in mm from its left border.
pub fn dark_streaks(img: &RgbImage, dpi: u16) -> Vec<f32> {
    let (w, h) = (img.width() as usize, img.height());
    let px = |mm: f32| (mm * f32::from(dpi) / 25.4).round().max(1.0) as usize;
    let near = px(NEAR_MM).max(2);
    let far = px(FAR_MM).max(near + 2);
    let border = px(BORDER_MM).max(far);
    if h < BLOCKS * 4 || w < 4 * border {
        return Vec::new();
    }
    let mut hits = vec![0u32; w];
    let mut depth = vec![0f32; w];
    for b in 0..BLOCKS {
        let (from, to) = (b * h / BLOCKS, (b + 1) * h / BLOCKS);
        let step = ((to - from) / ROWS).max(1) as usize;
        let rows: Vec<Vec<u8>> = (from..to).step_by(step).map(|y| grey_row(img, y)).collect();
        let mut column = vec![0u8; rows.len()];
        let mut sums = Vec::with_capacity(w + 1);
        sums.push(0f32);
        let mut middle = Vec::with_capacity(w);
        for x in 0..w {
            for (c, r) in column.iter_mut().zip(&rows) {
                *c = r[x];
            }
            let half = column.len() / 2;
            let m = f32::from(*column.select_nth_unstable(half).1);
            middle.push(m);
            sums.push(sums[x] + m);
        }
        let mean = |a: usize, b: usize| (sums[b] - sums[a]) / (b - a) as f32;
        for x in border..w - border {
            let left = mean(x - far, x - near + 1);
            let right = mean(x + near, x + far + 1);
            let dark = (left + right) / 2.0 - middle[x];
            // paper as light on both sides: no edge of the sheet or of a printed area
            if dark >= MIN_DARK && (left - right).abs() <= dark / 2.0 {
                hits[x] += 1;
                depth[x] += dark;
            }
        }
    }
    let need = (MIN_SHARE * BLOCKS as f32).ceil() as u32;
    let mut out: Vec<f32> = Vec::new();
    let mut x = 0;
    while x < w {
        if hits[x] < need {
            x += 1;
            continue;
        }
        // the darkest column of a run stands for it
        let end = (x..w).find(|&i| hits[i] < need).unwrap_or(w);
        let best = (x..end)
            .max_by(|&a, &b| depth[a].total_cmp(&depth[b]))
            .unwrap_or(x);
        let mm = (best as f32 + 0.5) * 25.4 / f32::from(dpi);
        if out.last().is_none_or(|l| mm - l >= SAME_MM) {
            out.push(mm);
        }
        x = end;
    }
    out
}

/// Row `y` in grey.
fn grey_row(img: &RgbImage, y: u32) -> Vec<u8> {
    let w = img.width() as usize * 3;
    let at = y as usize * w;
    img.as_raw()[at..at + w]
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| ((u16::from(p[0]) + u16::from(p[1]) + u16::from(p[2])) / 3) as u8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A letter at 200 dpi, turned by `deg`: print in rows and a printed line down its margin at
    /// `rule` px; a streak of the glass at column `glass`, `depth` darker and 3 px wide.
    fn letter(deg: f32, rule: Option<f32>, glass: Option<(u32, u8)>) -> RgbImage {
        let (s, c) = deg.to_radians().sin_cos();
        RgbImage::from_fn(1740, 2360, |x, y| {
            let (dx, dy) = (x as f32 - 870.0, y as f32 - 1180.0);
            let (u, v) = (dx * c + dy * s + 800.0, -dx * s + dy * c + 1150.0);
            let paper = (0.0..1600.0).contains(&u) && (0.0..2300.0).contains(&v);
            let print = (150.0..1450.0).contains(&u) && v % 40.0 < 14.0 && u % 16.0 < 10.0;
            let mut g: u8 = match (paper, print) {
                (false, _) => 238,
                (_, true) => 50,
                _ => 248 - ((x * 7 + y * 13) % 4) as u8,
            };
            if paper && rule.is_some_and(|r| (r..r + 3.0).contains(&u)) {
                g = 40;
            }
            if let Some((at, depth)) = glass
                && paper
                && (at..at + 3).contains(&x)
            {
                g = g.saturating_sub(depth);
            }
            Rgb([g; 3])
        })
    }

    #[test]
    fn a_streak_of_the_glass_is_found_where_it_is() {
        for deg in [0.0f32, 1.0, -1.5] {
            for at in [140u32, 700, 1500] {
                let found = dark_streaks(&letter(deg, None, Some((at, 20))), 200);
                let mm = (at as f32 + 1.5) * 25.4 / 200.0;
                assert_eq!(found.len(), 1, "{deg} {at}: {found:?}");
                assert!((found[0] - mm).abs() <= 0.2, "{deg} {at}: {found:?} {mm}");
            }
        }
    }

    #[test]
    fn a_clean_sheet_and_faint_streaks_give_nothing() {
        assert_eq!(dark_streaks(&letter(0.0, None, None), 200), [0f32; 0]);
        assert_eq!(dark_streaks(&letter(0.6, None, None), 200), [0f32; 0]);
        let faint = letter(0.0, None, Some((700, 7)));
        assert_eq!(dark_streaks(&faint, 200), [0f32; 0]);
    }

    #[test]
    fn a_printed_line_counts_only_on_a_sheet_that_lies_straight() {
        // straight it looks the same: several sheets tell (see the module)
        assert_eq!(dark_streaks(&letter(0.0, Some(90.0), None), 200).len(), 1);
        for deg in [-1.0f32, 0.4, 2.0] {
            let found = dark_streaks(&letter(deg, Some(90.0), None), 200);
            assert_eq!(found, [0f32; 0], "{deg}");
        }
    }

    #[test]
    fn a_tiny_scan_is_no_problem() {
        for (w, h) in [(1, 1), (30, 4000), (2000, 20)] {
            assert_eq!(dark_streaks(&RgbImage::new(w, h), 300), [0f32; 0]);
        }
    }
}
