//! The carrier sheet: a clear pocket for receipts and torn or dirty papers. Across its closed end
//! runs a row of black squares with a solid black bar beside it, at its other end pictograms show
//! how to use it. Between the two lies the paper, up to A4.
//!
//! The row of squares with its bar is on both sides of the sheet and on no ordinary page, so a
//! scan without it is never touched. Sizes come from one scan of such a sheet.

use crate::crop::Paper;
use image::{GrayImage, RgbImage};

/// Width the scan is looked at in, about 4 px per millimetre.
const WIDTH: u32 = 880;
/// From one square to the next, in millimetres.
const PERIOD: f32 = 8.1;
/// So many squares in a row, evenly spaced (the sheet has 26).
const MIN_SQUARES: usize = 20;
/// How far from the scan's end the squares can lie, in millimetres.
const REACH: f32 = 45.0;
/// The steepest a sheet lies in the feeder, as rise over run.
const MAX_SLANT: f32 = 0.05;
/// A sheet turned less than this (rise over run) counts as straight.
const STRAIGHT: f32 = 0.0025;
/// Darker than this is the black of squares and bar.
const BLACK: u8 = 120;
/// The bar ends at most this far past the middle of the squares, in millimetres.
const BAR_WITHIN: f32 = 16.0;
/// The bar is at least this thick, in millimetres (really 4).
const MIN_BAR: f32 = 2.0;
/// Kept free past the bar, in millimetres.
const PAST_BAR: f32 = 1.5;
/// The paper's room ends this far past the bar, in millimetres (an A4 sheet is 297 long).
const ROOM: f32 = 303.0;
/// The pictograms lie within this stretch past the bar, in millimetres.
const PICTOGRAMS: (f32, f32) = (307.0, 333.0);
/// The pictograms differ from the sheet by this much grey at least (on the back they show
/// through).
const PICTOGRAM_STEP: f32 = 12.0;
/// The share of their stretch the pictograms darken at least.
const MIN_PICTOGRAMS: f32 = 0.01;

/// The part of a carrier sheet that can hold paper, straight, without the squares and the
/// pictograms; `None` when the scan shows no carrier sheet.
pub fn paper_room(rgb: &RgbImage) -> Option<Paper> {
    if rgb.width() < WIDTH / 2 || rgb.height() < rgb.width() {
        return None;
    }
    let scale = rgb.width() as f32 / WIDTH as f32;
    let height = (rgb.height() as f32 / scale).round() as u32;
    let gray = image::imageops::grayscale(&image::imageops::thumbnail(rgb, WIDTH, height));
    let (bar, turned) = match find_bar(&gray) {
        Some(b) => (b, false),
        None => (find_bar(&image::imageops::rotate180(&gray))?, true),
    };
    let upright;
    let seen = if turned {
        upright = image::imageops::rotate180(&gray);
        &upright
    } else {
        &gray
    };
    // along the feed, from the bar's edge at the scan's middle
    let (sin, cos) = bar.slope.atan().sin_cos();
    let left = (height as f32 - bar.middle) / cos;
    let from = PAST_BAR * bar.mm;
    let to = if pictograms(seen, &bar) {
        (ROOM * bar.mm).min(left)
    } else {
        left
    };
    if to - from < 50.0 * bar.mm {
        return None;
    }
    let along = (from + to) / 2.0;
    let mid = WIDTH as f32 / 2.0;
    let (mut cx, mut cy) = (mid - along * sin, bar.middle + along * cos);
    if turned {
        (cx, cy) = (WIDTH as f32 - cx, height as f32 - cy);
    }
    let (cy, half) = (cy * scale, (to - from) * scale / 2.0);
    if bar.slope.abs() < STRAIGHT {
        // cut along the pixels: resampling would soften the text
        let tilt = bar.slope.abs() * rgb.width() as f32 / 2.0;
        let (top, bottom) = ((cy - half + tilt).ceil(), (cy + half - tilt).floor());
        return Some(Paper {
            angle: 0.0,
            width: rgb.width() as f32,
            height: bottom - top,
            cx: rgb.width() as f32 / 2.0,
            cy: (top + bottom) / 2.0,
        });
    }
    Some(Paper {
        angle: bar.slope.atan().to_degrees(),
        width: rgb.width() as f32,
        height: 2.0 * half,
        cx: cx * scale,
        cy,
    })
}

/// The bar beside the squares, with the sheet's closed end at the top.
struct Bar {
    /// Where its edge towards the paper crosses the scan's middle column.
    middle: f32,
    /// Its rise over run (positive: down to the right).
    slope: f32,
    /// Pixels per millimetre, measured at the squares.
    mm: f32,
}

fn find_bar(gray: &GrayImage) -> Option<Bar> {
    let rough = WIDTH as f32 / 221.0;
    let steps = (MAX_SLANT / 0.005) as i32;
    let slants = (0..=steps).flat_map(|k| [k as f32 * 0.005, k as f32 * -0.005]);
    for slant in slants {
        let mut y = rough;
        while y < REACH * rough {
            if let Some(period) = squares(gray, y, slant)
                && let Some(bar) = bar_past(gray, y, slant, period / PERIOD)
            {
                return Some(bar);
            }
            y += rough;
        }
    }
    None
}

fn at(gray: &GrayImage, x: f32, y: f32) -> Option<u8> {
    (x >= 0.0 && y >= 0.0 && x < gray.width() as f32 && y < gray.height() as f32)
        .then(|| gray.get_pixel(x as u32, y as u32)[0])
}

/// The distance between the squares when the line through `y` in the scan's middle crosses a row
/// of them.
fn squares(gray: &GrayImage, y: f32, slant: f32) -> Option<f32> {
    let rough = WIDTH as f32 / 221.0;
    let mid = WIDTH as f32 / 2.0;
    // where dark begins and how long it lasts
    let mut runs: Vec<(f32, f32)> = Vec::new();
    let mut start = None;
    for x in 0..=WIDTH {
        let fx = x as f32;
        let dark = x < WIDTH && at(gray, fx, y + slant * (fx - mid)).is_some_and(|g| g < BLACK);
        match (dark, start) {
            (true, None) => start = Some(fx),
            (false, Some(s)) => {
                runs.push((s, fx - s));
                start = None;
            }
            _ => {}
        }
    }
    let square = |len: f32| (2.0..5.0).contains(&(len / rough));
    let step = |d: f32| (0.85..1.15).contains(&(d / rough / PERIOD));
    let mut row: Vec<f32> = Vec::new();
    let mut best: Vec<f32> = Vec::new();
    for (s, len) in runs {
        let centre = s + len / 2.0;
        if !square(len) {
            row.clear();
            continue;
        }
        if row.last().is_some_and(|&last| !step(centre - last)) {
            row.clear();
        }
        row.push(centre);
        if row.len() > best.len() {
            best.clone_from(&row);
        }
    }
    if best.len() < MIN_SQUARES {
        return None;
    }
    let n = best.len() - 1;
    let period = (best[n] - best[0]) / n as f32;
    // evenly spaced over the whole row, which print is not by chance
    let even = best
        .iter()
        .enumerate()
        .all(|(i, c)| (c - best[0] - i as f32 * period).abs() < 0.8 * rough);
    even.then_some(period)
}

/// The solid bar on the paper's side of the squares found at `y`.
fn bar_past(gray: &GrayImage, y: f32, slant: f32, mm: f32) -> Option<Bar> {
    let mid = WIDTH as f32 / 2.0;
    let mut edge: Vec<(f32, f32)> = Vec::new();
    let columns: Vec<f32> = (10..WIDTH - 10).step_by(6).map(|x| x as f32).collect();
    for &x in &columns {
        let from = y + slant * (x - mid);
        let mut dark = 0.0;
        let mut found = None;
        for d in 0..=(BAR_WITHIN * mm) as u32 {
            let yy = from + d as f32;
            if at(gray, x, yy).is_some_and(|g| g < BLACK) {
                dark += 1.0;
            } else {
                // the last such run: a square comes before the bar
                if dark >= MIN_BAR * mm {
                    found = Some(yy);
                }
                dark = 0.0;
            }
        }
        edge.extend(found.map(|yy| (x, yy)));
    }
    let third = WIDTH as f32 / 3.0;
    let side = |keep: &dyn Fn(f32) -> bool| {
        let mut ys: Vec<f32> = edge.iter().filter(|p| keep(p.0)).map(|p| p.1).collect();
        ys.sort_by(f32::total_cmp);
        ys.get(ys.len() / 2).copied()
    };
    // the medians of the outer thirds lie at their middles
    let (a, b) = (side(&|x| x < third)?, side(&|x| x > WIDTH as f32 - third)?);
    let slope = (b - a) / (WIDTH as f32 - third);
    let middle = (a + b) / 2.0;
    let on_line = edge
        .iter()
        .filter(|(x, yy)| (yy - middle - slope * (x - mid)).abs() < 0.8 * mm)
        .count();
    (on_line as f32 >= 0.9 * columns.len() as f32 && slope.abs() <= MAX_SLANT + 0.01)
        .then_some(Bar { middle, slope, mm })
}

/// Whether the pictograms lie where they belong, with nothing printed right before them.
fn pictograms(gray: &GrayImage, bar: &Bar) -> bool {
    let share = |from: f32, to: f32| {
        let mid = WIDTH as f32 / 2.0;
        let mut all = Vec::new();
        let mut d = from * bar.mm;
        while d < to * bar.mm {
            for x in (20..WIDTH - 20).step_by(2) {
                let x = x as f32;
                all.extend(at(gray, x, bar.middle + bar.slope * (x - mid) + d));
            }
            d += 1.0;
        }
        if all.is_empty() {
            return None;
        }
        let mut sorted = all.clone();
        sorted.sort_unstable();
        let sheet = f32::from(sorted[sorted.len() * 3 / 4]);
        let dark = all
            .iter()
            .filter(|&&g| sheet - f32::from(g) > PICTOGRAM_STEP)
            .count();
        Some(dark as f32 / all.len() as f32)
    };
    share(PICTOGRAMS.0, PICTOGRAMS.1).is_some_and(|s| s >= MIN_PICTOGRAMS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// Pixels per millimetre of the drawn scans.
    const MM: f32 = 6.0;

    struct Sheet {
        slope: f32,
        /// The squares are fed in last.
        turned: bool,
        /// Grey of the pictograms (`None`: a sheet without).
        pictograms: Option<u8>,
        squares: bool,
        bar: bool,
    }

    impl Default for Sheet {
        fn default() -> Self {
            Sheet {
                slope: 0.0,
                turned: false,
                pictograms: Some(60),
                squares: true,
                bar: true,
            }
        }
    }

    /// A carrier sheet with a receipt from 100 to 180 mm past the bar, its first line of text
    /// in red, its last in blue.
    fn scan(s: &Sheet) -> RgbImage {
        let (w, h) = ((220.0 * MM) as u32, (366.0 * MM) as u32);
        let img = RgbImage::from_fn(w, h, |x, y| {
            let (x, y) = (x as f32 / MM, y as f32 / MM);
            // millimetres past the bar's edge
            let v = y - 26.0 - s.slope * (x - 110.0);
            let grey = |g: u8| Rgb([g, g, g]);
            if s.bar && (-4.5..0.0).contains(&v) {
                return grey(30);
            }
            if s.squares && (-13.0..-8.5).contains(&v) && (x - 5.0).rem_euclid(PERIOD) < 3.5 {
                return grey(30);
            }
            if let Some(g) = s.pictograms
                && (308.0..331.0).contains(&v)
                && x.rem_euclid(45.0) < 20.0
                && (x + v).rem_euclid(5.0) < 1.0
            {
                return grey(g);
            }
            if (70.0..150.0).contains(&x) {
                if (105.0..108.0).contains(&v) {
                    return Rgb([220, 20, 20]);
                }
                if (172.0..175.0).contains(&v) {
                    return Rgb([20, 20, 220]);
                }
            }
            grey(244)
        });
        if s.turned {
            image::imageops::rotate180(&img)
        } else {
            img
        }
    }

    fn count(img: &RgbImage, f: impl Fn(&Rgb<u8>) -> bool) -> usize {
        img.pixels().filter(|p| f(p)).count()
    }

    fn black(p: &Rgb<u8>) -> bool {
        p.0.iter().all(|&c| c < 110)
    }

    #[test]
    fn both_ends_of_the_sheet_go_and_the_receipt_stays() {
        for turned in [false, true] {
            for slope in [0.0, 0.002, -0.0024, 0.012, -0.03, 0.045] {
                let img = scan(&Sheet {
                    slope,
                    turned,
                    ..Sheet::default()
                });
                let p = paper_room(&img).unwrap_or_else(|| panic!("{turned} {slope}"));
                let out = crate::crop::crop_image(&img).unwrap();
                assert_eq!(count(&out, black), 0, "{turned} {slope}: {p:?}");
                assert!((p.height / MM - 301.5).abs() < 2.5, "{p:?}");
                let red = |p: &Rgb<u8>| p[0] > 180 && p[2] < 90;
                let blue = |p: &Rgb<u8>| p[2] > 180 && p[0] < 90;
                for (all, kept) in [
                    (count(&img, red), count(&out, red)),
                    (count(&img, blue), count(&out, blue)),
                ] {
                    // turning blends the outermost pixels of a bar with the sheet
                    let least = if slope == 0.0 { 1.0 } else { 0.9 };
                    assert!(kept as f32 >= least * all as f32, "{kept} of {all}");
                }
            }
        }
    }

    #[test]
    fn pictograms_showing_through_from_the_front_count() {
        let p = paper_room(&scan(&Sheet {
            pictograms: Some(215),
            ..Sheet::default()
        }))
        .unwrap();
        assert!((p.height / MM - 301.5).abs() < 2.5, "{p:?}");
    }

    #[test]
    fn without_pictograms_everything_past_the_bar_stays() {
        let p = paper_room(&scan(&Sheet {
            pictograms: None,
            ..Sheet::default()
        }))
        .unwrap();
        assert!((p.height / MM - 338.5).abs() < 2.5, "{p:?}");
    }

    #[test]
    fn squares_or_a_bar_alone_are_print_on_a_page() {
        for (squares, bar) in [(true, false), (false, true), (false, false)] {
            let img = scan(&Sheet {
                squares,
                bar,
                ..Sheet::default()
            });
            assert_eq!(paper_room(&img), None, "{squares} {bar}");
        }
    }
}
