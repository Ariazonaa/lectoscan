//! The carrier sheet: a clear pocket for receipts and torn or dirty papers. Across its closed end
//! runs a row of black squares with a solid black bar beside it, at its other end pictograms show
//! how to use it. Between the two lies the paper, up to A4.
//!
//! The row of squares with its bar is on both sides of the sheet and on no ordinary page, so a
//! scan without it is never touched. Sizes come from scans of such a sheet.
//!
//! The sheet is grey in a scan and the papers in it are lighter, so they are cut out of it.

use crate::crop::Paper;
use image::{GrayImage, Rgb, RgbImage};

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
const PAST_BAR: f32 = 1.0;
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
fn paper_room(rgb: &RgbImage) -> Option<Paper> {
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
    // wide enough to leave out nothing of the scan at either end
    let aside = (cx * scale - rgb.width() as f32 / 2.0).abs() + half * sin.abs();
    Some(Paper {
        angle: bar.slope.atan().to_degrees(),
        width: rgb.width() as f32 + 2.0 * aside,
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

/// The grey a sheet with nothing in it has in a scan. A scan whose sheet is lighter was
/// whitened, and white paper cannot be told from it.
const SHEET_GREY: std::ops::Range<f32> = 140.0..225.0;
/// Paper differs from the sheet by this much in one colour channel at least.
const PAPER_STEP: i32 = 14;
/// Blobs smaller than this in both directions are dust, in millimetres.
const DUST: f32 = 3.0;
/// What touches the scan's side and is narrower than this is the scan past the sheet, in
/// millimetres.
const PAST_SIDE: f32 = 8.0;
/// Kept around the papers, in millimetres.
const AROUND: f32 = 1.0;
/// The sheet is painted white from this far outside the papers, in millimetres.
const KEPT: f32 = 0.6;
/// A paper filling this share of its rectangle is turned straight by it.
const RECTANGLE: f32 = 0.9;

/// The papers in a carrier sheet, and what is cut out for them.
struct Found {
    paper: Paper,
    /// The outline of each paper in the scan's pixels.
    outlines: Vec<Vec<(f32, f32)>>,
}

/// What [`cut`] cuts out.
pub fn paper(rgb: &RgbImage) -> Option<Paper> {
    Some(find(rgb)?.paper)
}

/// The papers of a carrier sheet cut out of its scan; `None` when the scan shows no carrier
/// sheet. One paper is turned straight, several stay as they lie beside each other. The sheet
/// around them becomes white.
pub fn cut(rgb: &RgbImage) -> Option<(RgbImage, Paper)> {
    let found = find(rgb)?;
    let p = found.paper;
    let mut out = crate::crop::cut_filled(rgb, &p, Rgb([255; 3]));
    if found.outlines.is_empty() {
        return Some((out, p));
    }
    let mm = rgb.width() as f32 / 221.0;
    let (sin, cos) = p.angle.to_radians().sin_cos();
    let outlines: Vec<Vec<(f32, f32)>> = found
        .outlines
        .iter()
        .map(|o| {
            let to_cut = |&(x, y): &(f32, f32)| {
                let (dx, dy) = (x - p.cx, y - p.cy);
                (
                    dx * cos + dy * sin + p.width / 2.0,
                    -dx * sin + dy * cos + p.height / 2.0,
                )
            };
            o.iter().map(to_cut).collect()
        })
        .collect();
    let width = out.width() as usize;
    let mut keep = vec![false; width];
    for (y, row) in out.rows_mut().enumerate() {
        keep.fill(false);
        for o in &outlines {
            if let Some((a, b)) = span(o, y as f32 + 0.5, KEPT * mm) {
                let a = (a.max(0.0) as usize).min(width);
                let b = (b.max(0.0).ceil() as usize).min(width);
                keep[a..b.max(a)].fill(true);
            }
        }
        for (px, keep) in row.zip(&keep) {
            if !keep {
                *px = Rgb([255; 3]);
            }
        }
    }
    Some((out, p))
}

/// From where to where the outline, widened by `m`, covers the row `y`.
fn span(outline: &[(f32, f32)], y: f32, m: f32) -> Option<(f32, f32)> {
    let mut range: Option<(f32, f32)> = None;
    let mut add = |x: f32| {
        let (a, b) = range.unwrap_or((x, x));
        range = Some((a.min(x), b.max(x)));
    };
    for (i, &(x0, y0)) in outline.iter().enumerate() {
        let (x1, y1) = outline[(i + 1) % outline.len()];
        // the part of this side within `m` of the row
        let (lo, hi) = (y - m, y + m);
        if y0.max(y1) < lo || y0.min(y1) > hi {
            continue;
        }
        if (y1 - y0).abs() < 1e-3 {
            add(x0);
            add(x1);
            continue;
        }
        for yy in [lo, hi] {
            let t = ((yy - y0) / (y1 - y0)).clamp(0.0, 1.0);
            add(x0 + t * (x1 - x0));
        }
    }
    range.map(|(a, b)| (a - m, b + m))
}

fn find(rgb: &RgbImage) -> Option<Found> {
    let room = paper_room(rgb)?;
    Some(papers(rgb, &room).unwrap_or(Found {
        paper: room,
        outlines: Vec::new(),
    }))
}

/// The papers in the `room` of the sheet; `None` when they cannot be told from it, and then the
/// whole room stays.
fn papers(rgb: &RgbImage, room: &Paper) -> Option<Found> {
    // a small picture of the scan, about 4 px per millimetre
    let scale = rgb.width() as f32 / WIDTH as f32;
    let height = (rgb.height() as f32 / scale).round() as u32;
    let small = image::imageops::thumbnail(rgb, WIDTH, height);
    let mm = WIDTH as f32 / 221.0;
    let (w, h) = (small.width() as i32, small.height() as i32);
    let (rs, rc) = room.angle.to_radians().sin_cos();
    let in_room = |x: u32, y: u32| {
        let (dx, dy) = (
            (x as f32 + 0.5) * scale - room.cx,
            (y as f32 + 0.5) * scale - room.cy,
        );
        (dy * rc - dx * rs).abs() < room.height / 2.0
    };
    let sheet = sheet_colour(&small, mm, in_room)?;
    let differs = GrayImage::from_fn(small.width(), small.height(), |x, y| {
        let p = small.get_pixel(x, y).0;
        let step = (0..3).map(|k| (i32::from(p[k]) - sheet[k]).abs()).max();
        image::Luma([u8::from(step > Some(PAPER_STEP) && in_room(x, y))])
    });
    // print as grey as the sheet leaves holes in a paper, streaks on the sheet are thin lines:
    // what counts is most of the 2 mm around
    let solid = most_around(&differs, mm.round() as i32);
    // the same close up, for the edge: a streak that meets a paper is not part of it
    let near = most_around(&differs, 1);
    let mut blobs: Vec<Vec<(f32, f32)>> = Vec::new();
    for blob in components(&solid) {
        let (x0, x1) = bounds(blob.iter().map(|p| p.0));
        let (y0, y1) = bounds(blob.iter().map(|p| p.1));
        let (bw, bh) = ((x1 - x0) as f32 / mm, (y1 - y0) as f32 / mm);
        let at_side = x0 <= 1 || x1 >= w - 2;
        if bw.max(bh) < DUST || (at_side && bw < PAST_SIDE) {
            continue;
        }
        // back to the paper's own edge, which the look around has rounded off
        let r = mm.ceil() as i32;
        let mut edge = Vec::new();
        for (x, y) in outer(&blob) {
            for yy in (y - r).max(0)..=(y + r).min(h - 1) {
                for xx in (x - r).max(0)..=(x + r).min(w - 1) {
                    if near.get_pixel(xx as u32, yy as u32)[0] == 1 {
                        edge.push((xx as f32, yy as f32));
                        edge.push((xx as f32 + 1.0, yy as f32 + 1.0));
                    }
                }
            }
        }
        blobs.push(hull(edge));
    }
    let all = hull(blobs.iter().flatten().copied().collect());
    if all.len() < 3 {
        return None;
    }
    let turn = match &blobs[..] {
        [one] => straight(one),
        _ => room.angle.to_radians(),
    };
    let turn = if turn.abs() < STRAIGHT { 0.0 } else { turn };
    let (sin, cos) = turn.sin_cos();
    let (u0, u1) = bounds_f(all.iter().map(|&(x, y)| x * cos + y * sin));
    let (v0, v1) = bounds_f(all.iter().map(|&(x, y)| -x * sin + y * cos));
    let (u, v) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
    let to_scan = |(x, y): (f32, f32)| (x * scale, y * scale);
    let (cx, cy) = to_scan((u * cos - v * sin, u * sin + v * cos));
    let around = 2.0 * AROUND * mm;
    let mut paper = Paper {
        angle: turn.to_degrees(),
        width: (u1 - u0 + around) * scale,
        height: (v1 - v0 + around) * scale,
        cx,
        cy,
    };
    if turn == 0.0 {
        // along the pixels, as above
        let whole = |middle: f32, size: f32| {
            let (a, b) = ((middle - size / 2.0).floor(), (middle + size / 2.0).ceil());
            ((a + b) / 2.0, b - a)
        };
        (paper.cx, paper.width) = whole(cx, paper.width);
        (paper.cy, paper.height) = whole(cy, paper.height);
    }
    Some(Found {
        paper,
        outlines: blobs
            .into_iter()
            .map(|b| b.into_iter().map(to_scan).collect())
            .collect(),
    })
}

/// The colour of the sheet itself, taken beside the papers; `None` when both sides do not show
/// the same plain grey.
fn sheet_colour(small: &RgbImage, mm: f32, in_room: impl Fn(u32, u32) -> bool) -> Option<[i32; 3]> {
    let strip = |from: f32| {
        let mut channels = [const { Vec::new() }; 3];
        for y in (0..small.height()).step_by(3) {
            for x in (from * mm) as u32..((from + 3.0) * mm) as u32 {
                if !in_room(x, y) {
                    continue;
                }
                let p = small.get_pixel(x, y).0;
                for k in 0..3 {
                    channels[k].push(i32::from(p[k]));
                }
            }
        }
        for c in &mut channels {
            c.sort_unstable();
        }
        if channels[0].is_empty() {
            return None;
        }
        let part = |q: f32| -> [i32; 3] {
            std::array::from_fn(|k| channels[k][(channels[k].len() as f32 * q) as usize])
        };
        let (low, mid, high) = (part(0.2), part(0.5), part(0.8));
        (0..3).all(|k| high[k] - low[k] <= 10).then_some(mid)
    };
    let (a, b) = (strip(5.0)?, strip(213.0)?);
    if (0..3).any(|k| (a[k] - b[k]).abs() > 12) {
        return None;
    }
    let mid = std::array::from_fn(|k| (a[k] + b[k]) / 2);
    SHEET_GREY
        .contains(&(mid.iter().sum::<i32>() as f32 / 3.0))
        .then_some(mid)
}

/// Which pixels have mostly ones within `r` around them.
fn most_around(ones: &GrayImage, r: i32) -> GrayImage {
    let (w, h) = (ones.width() as i32, ones.height() as i32);
    let mut sum = vec![0i32; ((w + 1) * (h + 1)) as usize];
    let i = |x: i32, y: i32| (y * (w + 1) + x) as usize;
    for y in 0..h {
        for x in 0..w {
            sum[i(x + 1, y + 1)] = i32::from(ones.get_pixel(x as u32, y as u32)[0])
                + sum[i(x, y + 1)]
                + sum[i(x + 1, y)]
                - sum[i(x, y)];
        }
    }
    GrayImage::from_fn(ones.width(), ones.height(), |x, y| {
        let (x, y) = (x as i32, y as i32);
        let (x0, x1) = ((x - r).max(0), (x + r + 1).min(w));
        let (y0, y1) = ((y - r).max(0), (y + r + 1).min(h));
        let n = sum[i(x1, y1)] - sum[i(x0, y1)] - sum[i(x1, y0)] + sum[i(x0, y0)];
        image::Luma([u8::from(2 * n > (x1 - x0) * (y1 - y0))])
    })
}

/// The connected ones.
fn components(ones: &GrayImage) -> Vec<Vec<(i32, i32)>> {
    let (w, h) = (ones.width() as i32, ones.height() as i32);
    let mut left = ones.clone();
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if left.get_pixel(x as u32, y as u32)[0] == 0 {
                continue;
            }
            left.put_pixel(x as u32, y as u32, image::Luma([0]));
            let (mut blob, mut next) = (Vec::new(), vec![(x, y)]);
            while let Some((x, y)) = next.pop() {
                blob.push((x, y));
                for (a, b) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                    if a >= 0
                        && b >= 0
                        && a < w
                        && b < h
                        && left.get_pixel(a as u32, b as u32)[0] == 1
                    {
                        left.put_pixel(a as u32, b as u32, image::Luma([0]));
                        next.push((a, b));
                    }
                }
            }
            out.push(blob);
        }
    }
    out
}

/// The outermost pixels of a blob in every row and column.
fn outer(blob: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut rows = std::collections::BTreeMap::new();
    let mut columns = std::collections::BTreeMap::new();
    for &(x, y) in blob {
        let r = rows.entry(y).or_insert((x, x));
        *r = (r.0.min(x), r.1.max(x));
        let c = columns.entry(x).or_insert((y, y));
        *c = (c.0.min(y), c.1.max(y));
    }
    let rows = rows.into_iter().flat_map(|(y, (a, b))| [(a, y), (b, y)]);
    let columns = columns.into_iter().flat_map(|(x, (a, b))| [(x, a), (x, b)]);
    rows.chain(columns).collect()
}

fn bounds(v: impl Iterator<Item = i32>) -> (i32, i32) {
    v.fold((i32::MAX, i32::MIN), |(a, b), x| (a.min(x), b.max(x)))
}

fn bounds_f(v: impl Iterator<Item = f32>) -> (f32, f32) {
    v.fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)))
}

/// The convex outline around the points.
fn hull(mut pts: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    pts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let half = |pts: &mut dyn Iterator<Item = (f32, f32)>| {
        let mut out: Vec<(f32, f32)> = Vec::new();
        for p in pts {
            while let [.., a, b] = out[..]
                && (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) <= 0.0
            {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut out = half(&mut pts.iter().copied());
    out.extend(half(&mut pts.iter().rev().copied()));
    out
}

/// How far a rectangular paper with this outline is turned, in radians; 0 for another shape.
fn straight(outline: &[(f32, f32)]) -> f32 {
    let n = outline.len();
    let twice: f32 = (0..n)
        .map(|i| {
            let ((x0, y0), (x1, y1)) = (outline[i], outline[(i + 1) % n]);
            x0 * y1 - x1 * y0
        })
        .sum();
    let area = |turn: f32| {
        let (sin, cos) = turn.sin_cos();
        let (u0, u1) = bounds_f(outline.iter().map(|&(x, y)| x * cos + y * sin));
        let (v0, v1) = bounds_f(outline.iter().map(|&(x, y)| -x * sin + y * cos));
        (u1 - u0) * (v1 - v0)
    };
    // the smallest rectangle around it, a tenth of a degree fine
    let best = (-450..450)
        .map(|k| (k as f32 / 10.0).to_radians())
        .min_by(|a, b| area(*a).total_cmp(&area(*b)))
        .unwrap_or(0.0);
    if twice.abs() / 2.0 >= RECTANGLE * area(best) {
        best
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                assert!((p.height / MM - 302.0).abs() < 2.5, "{p:?}");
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
        assert!((p.height / MM - 302.0).abs() < 2.5, "{p:?}");
    }

    #[test]
    fn without_pictograms_everything_past_the_bar_stays() {
        let p = paper_room(&scan(&Sheet {
            pictograms: None,
            ..Sheet::default()
        }))
        .unwrap();
        assert!((p.height / MM - 339.0).abs() < 2.5, "{p:?}");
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

    #[test]
    fn a_turned_sheet_loses_nothing_at_its_sides() {
        let mut img = scan(&Sheet {
            slope: 0.03,
            ..Sheet::default()
        });
        let (w, green) = (img.width(), Rgb([20, 200, 20]));
        let rows = (45.0 * MM) as u32..(310.0 * MM) as u32;
        for y in rows {
            for x in (0..12).chain(w - 12..w) {
                img.put_pixel(x, y, green);
            }
        }
        let out = crate::crop::crop_image(&img).unwrap();
        let is = |p: &Rgb<u8>| p[1] > 150 && p[0] < 110;
        let (all, kept) = (count(&img, is), count(&out, is));
        assert!(kept as f32 > 0.93 * all as f32, "{kept} of {all}");
    }

    /// A paper in the sheet: its middle (millimetres from the scan's left side and past the
    /// bar), its size, its turn in degrees and its grey.
    struct Slip {
        at: (f32, f32),
        size: (f32, f32),
        turn: f32,
        grey: u8,
    }

    const SHEET: u8 = 196;

    /// The sheet as the scanner gives it: grey, a little uneven, with streaks along the feed
    /// and the white of the scan past its left side. Each paper has a red frame just inside its
    /// edge and dark lines of print.
    fn raw(slope: f32, slips: &[Slip]) -> RgbImage {
        let mut img = scan(&Sheet {
            slope,
            ..Sheet::default()
        });
        for (x, y, p) in img.enumerate_pixels_mut() {
            let noise = (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)) % 7;
            let (mx, my) = (x as f32 / MM, y as f32 / MM);
            let v = my - 26.0 - slope * (mx - 110.0);
            if !(0.0..305.0).contains(&v) {
                continue;
            }
            let mut g = SHEET + noise as u8;
            if mx < 2.0 {
                g = 255;
            } else if x % 217 == 0 {
                g += 25;
            }
            *p = Rgb([g - 4, g, g.saturating_add(4)]);
            for s in slips {
                let (sin, cos) = s.turn.to_radians().sin_cos();
                let (dx, dy) = (mx - s.at.0, v - s.at.1);
                let (a, b) = (dx * cos + dy * sin, -dx * sin + dy * cos);
                let inside = (s.size.0 / 2.0 - a.abs()).min(s.size.1 / 2.0 - b.abs());
                if inside < 0.0 {
                    continue;
                }
                let line = inside > 5.0 && b.rem_euclid(6.0) < 1.5;
                *p = if (0.5..1.0).contains(&inside) {
                    Rgb([220, 20, 20])
                } else if line {
                    Rgb([40; 3])
                } else {
                    Rgb([s.grey - noise as u8; 3])
                };
            }
        }
        img
    }

    fn red(p: &Rgb<u8>) -> bool {
        i32::from(p[0]) - i32::from(p[2]) > 60
    }

    #[test]
    fn a_receipt_is_cut_out_straight() {
        for (slope, turn, grey) in [
            (0.0, 0.0, 240),
            (0.0, 7.0, 240),
            (0.02, -3.0, 235),
            (-0.03, 12.0, 228),
        ] {
            let slip = Slip {
                at: (90.0, 140.0),
                size: (80.0, 150.0),
                turn,
                grey,
            };
            let img = raw(slope, &[slip]);
            let (out, p) = cut(&img).unwrap();
            let at = format!("{slope} {turn} {grey}: {p:?}");
            assert!((p.width / MM - 82.0).abs() < 1.5, "{at}");
            // the drawing shears a paper on a turned sheet a little
            let sheared = 80.0 * slope.abs();
            assert!((p.height / MM - 152.0).abs() < 1.5 + sheared, "{at}");
            assert!((p.angle - turn).abs() < 0.4, "{at}");
            assert_eq!(paper(&img), Some(p));
            // the whole frame just inside the paper's edge is there
            let (all, kept) = (count(&img, red), count(&out, red));
            assert!(kept as f32 > 0.93 * all as f32, "{at}: {kept} of {all}");
        }
    }

    #[test]
    fn receipts_beside_each_other_stay_together_on_white() {
        let slip = |x, y, w, h, turn| Slip {
            at: (x, y),
            size: (w, h),
            turn,
            grey: 238,
        };
        let img = raw(
            0.0,
            &[
                slip(60.0, 180.0, 70.0, 120.0, 3.0),
                slip(150.0, 170.0, 70.0, 140.0, -4.0),
                slip(100.0, 60.0, 130.0, 40.0, 0.0),
                // a stamp-sized one
                slip(190.0, 40.0, 14.0, 9.0, 0.0),
            ],
        );
        let (out, p) = cut(&img).unwrap();
        assert_eq!(p.angle, 0.0);
        let (all, kept) = (count(&img, red), count(&out, red));
        assert!(kept as f32 > 0.97 * all as f32, "{kept} of {all}");
        // nothing of the sheet's grey but the rim around the papers
        let grey = count(&out, |p| {
            (190..=206).contains(&p[1]) && p[2] > p[0] + 5 && p[0] > 150
        });
        assert!((grey as f32) < 0.03 * (out.width() * out.height()) as f32);
    }

    #[test]
    fn a_long_receipt_reaching_both_ends_keeps_them() {
        let img = raw(
            0.0,
            &[Slip {
                at: (100.0, 151.5),
                size: (80.0, 298.0),
                turn: 0.0,
                grey: 238,
            }],
        );
        let (out, p) = cut(&img).unwrap();
        assert!((p.height / MM - 300.0).abs() < 1.5, "{p:?}");
        assert!(count(&out, red) as f32 > 0.98 * count(&img, red) as f32);
    }

    #[test]
    fn what_cannot_be_told_from_the_sheet_leaves_all_of_it() {
        // nothing in it, and a paper as wide as the sheet
        let whole = Slip {
            at: (110.0, 150.0),
            size: (219.0, 296.0),
            turn: 0.0,
            grey: 240,
        };
        for slips in [vec![], vec![whole]] {
            let p = paper(&raw(0.0, &slips)).unwrap();
            assert!((p.height / MM - 302.0).abs() < 2.5, "{p:?}");
            assert!((p.width / MM - 220.0).abs() < 1.0, "{p:?}");
        }
    }
}
