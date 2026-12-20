//! Straightening a page by its lines of text.
//!
//! [`crate::crop`] straightens a page by the paper's edges. Where it finds none (a sheet as wide
//! as the scan, paper as light as the feeder all round) or where the print itself is askew on
//! the paper (a crooked copy), the text stays askew. Here the angle comes from the text itself,
//! by the projection-profile method that Leptonica uses (`pixFindSkew`, Postl's method): the
//! page is made black and white at about 150 dpi, and for each angle in ±[`MAX_DEG`] the dark
//! pixels are summed along lines of that slope. Where the slope matches the text lines, the
//! sums jump between full rows (text) and empty ones (the gaps between lines): the sum of the
//! squared differences between neighbouring rows is largest. A coarse sweep in
//! [`COARSE_STEP`] steps finds the peak, a fine one in [`FINE_STEP`] steps around it and a
//! parabola through the best three refine it.
//!
//! Only pages that clearly are text are turned: at least [`MIN_LINES`] lines at the angle
//! found, a peak at least [`MIN_CONFIDENCE`] times the weakest score of the sweep, and not a
//! picture: a page must be mostly paper ([`MIN_PAPER_SHARE`]), and dense areas (where a photo
//! or a filled logo would be) are left out of the sums; a page mostly made of them is not
//! looked at. A blank page or one with a few words has too few lines.
//!
//! A page already cut along its paper edges is turned again only when its text is askew by at
//! least [`MIN_TURN_CUT`] and runs at least [`MIN_TEXT_WIDTH_MM`] wide: the short lines of a
//! business card give an angle only to about half a degree (measured on real cards: the same
//! card's text differed from its edges by -0.7° to +0.6° from scan to scan), less exact than
//! its edges. The page keeps its size; corners that turn in are filled with the paper's colour.

use image::{Rgb, RgbImage};

use crate::crop::Paper;

/// Resolution the text lines are looked for at.
const WORK_DPI: f32 = 150.0;
/// Largest angle looked for, in degrees either way.
pub const MAX_DEG: f32 = 5.0;
/// Step of the first sweep over all angles (the score's peak is about 0.7° wide on an A4 page
/// of text at 150 dpi, so a step of 0.2° cannot miss it)…
const COARSE_STEP: f32 = 0.2;
/// …and of the second around its best angle.
const FINE_STEP: f32 = 0.02;
/// A peak at the end of the range may lie beyond it: not trusted.
const EDGE_DEG: f32 = 0.1;
/// Ink is darker than this share of the paper's brightness (paper 250: darker than 175).
const INK_SHARE: f32 = 0.7;
/// The paper's brightness is the value this share (percent) of the work pixels are darker than.
const PAPER_PERCENT: usize = 90;
/// Paper darker than this (0..255) is a photo or dark paper: not looked at.
const MIN_PAPER: u8 = 140;
/// Pixels within this many grey steps of the paper's brightness count as paper…
const PAPER_RANGE: u8 = 25;
/// …and a page with less paper than this share is a picture (a photo, a full-page graphic,
/// whose tones spread wide): a page of text is mostly even paper. Strong shading of folds
/// (up to about 40 grey steps, see [`crate::clean`]) can also fail it while the background is
/// not cleaned: such a page stays as it is.
const MIN_PAPER_SHARE: f32 = 0.6;
/// Squares of this size (mm)…
const TILE_MM: f32 = 3.0;
/// …that are dark over more than this share are a picture or a filled area, not text, and are
/// left out of the sums.
const DENSE_TILE: f32 = 0.45;
/// A page whose dense squares cover more than this share is a picture: not looked at.
const MAX_DENSE_SHARE: f32 = 0.3;
/// A strip this wide (mm) along the border is left out: shadows of the paper's edges and the
/// scanner's dark borders are no text.
const BORDER_MM: f32 = 2.0;
/// Fewer lines of text than this (at the angle found) are too few to judge the page by.
pub const MIN_LINES: usize = 5;
/// A row counts as part of a line of text when its dark pixels reach this share of the page's
/// usual full row (the 90th percentile of the rows with ink).
const LINE_ROW: f32 = 0.12;
/// The best score must be at least this many times the weakest of the sweep: pages of text
/// measured 18 and more (real cards and letters), scattered marks stay near 1, and a card
/// turned further than [`MAX_DEG`] gave 4.
pub const MIN_CONFIDENCE: f32 = 8.0;
/// After a cut along the paper's edges, the text must run at least this wide (mm) to turn the
/// page again: letters, forms and receipts' full lines, not business cards.
pub const MIN_TEXT_WIDTH_MM: f32 = 100.0;
/// A page cut along its paper edges is turned again only from this angle (degrees) on: the
/// edges already set it straight to about that.
pub const MIN_TURN_CUT: f32 = 0.3;
/// A page whose paper edges were not found is turned from this angle on; below it the turn is
/// not worth a second JPEG compression.
pub const MIN_TURN: f32 = 0.2;

/// What the text lines of a page say about its angle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Skew {
    /// How far the text is turned, in degrees (positive: clockwise on screen, as
    /// [`Paper::angle`]).
    pub angle: f32,
    /// Lines of text at that angle.
    pub lines: usize,
    /// Best score of the sweep divided by the weakest.
    pub confidence: f32,
    /// How wide the text runs (mm, from the 2nd to the 98th percentile of its dark pixels).
    pub width_mm: f32,
}

impl Skew {
    /// Whether the page should be turned by [`Skew::angle`]: clearly text, and askew by enough
    /// for the case (`after_cut`: the page was already cut along its paper edges).
    pub fn turns(&self, after_cut: bool) -> bool {
        let clear = self.lines >= MIN_LINES && self.confidence >= MIN_CONFIDENCE;
        let enough = if after_cut {
            self.angle.abs() >= MIN_TURN_CUT && self.width_mm >= MIN_TEXT_WIDTH_MM
        } else {
            self.angle.abs() >= MIN_TURN
        };
        clear && enough
    }
}

/// The page's dark pixels at the work resolution, relative to its middle column.
struct Ink {
    /// (x from the middle, y) of each dark pixel outside dense squares.
    points: Vec<(f32, f32)>,
    /// Work image size.
    w: usize,
    h: usize,
    /// Work pixels per millimetre.
    px_mm: f32,
}

/// The angle of the text lines on a page scanned at `dpi`, or `None` when the page is not
/// clearly text (see the module notes). The angle is measured, not yet judged: also tiny
/// angles are returned.
pub fn find_skew(img: &RgbImage, dpi: u16) -> Option<Skew> {
    let ink = ink(img, dpi)?;
    let span = (ink.w as f32 / 2.0) * MAX_DEG.to_radians().tan();
    let mut hist = Hist::new(ink.h, span);
    // coarse sweep over the whole range
    let steps = (MAX_DEG / COARSE_STEP).round() as i32;
    let mut best = (f32::MIN, 0.0f32);
    let mut weakest = f32::MAX;
    for i in -steps..=steps {
        let deg = i as f32 * COARSE_STEP;
        let s = hist.score(&ink.points, deg);
        weakest = weakest.min(s);
        if s > best.0 {
            best = (s, deg);
        }
    }
    // fine sweep around the best
    let fine = (COARSE_STEP / FINE_STEP).round() as i32;
    let scores: Vec<(f32, f32)> = (-fine..=fine)
        .map(|i| best.1 + i as f32 * FINE_STEP)
        .filter(|d| d.abs() <= MAX_DEG)
        .map(|d| (d, hist.score(&ink.points, d)))
        .collect();
    let k = (0..scores.len()).max_by(|&a, &b| scores[a].1.total_cmp(&scores[b].1))?;
    let mut angle = scores[k].0;
    if k > 0 && k + 1 < scores.len() {
        // vertex of the parabola through the best and its neighbours
        let (a, b, c) = (scores[k - 1].1, scores[k].1, scores[k + 1].1);
        let d = a - 2.0 * b + c;
        if d < 0.0 {
            angle += FINE_STEP * (0.5 * (a - c) / d).clamp(-0.5, 0.5);
        }
    }
    if angle.abs() > MAX_DEG - EDGE_DEG {
        return None;
    }
    let peak = scores[k].1.max(best.0);
    let confidence = if weakest > 0.0 { peak / weakest } else { 0.0 };
    hist.fill(&ink.points, angle);
    let lines = hist.lines(ink.px_mm);
    Some(Skew {
        angle,
        lines,
        confidence,
        width_mm: text_width(&ink) / ink.px_mm,
    })
}

/// How wide the dark pixels run (work pixels), from the 2nd to the 98th percentile across.
fn text_width(ink: &Ink) -> f32 {
    let mut columns = vec![0usize; ink.w + 1];
    let mid = ink.w as f32 / 2.0;
    for &(x, _) in &ink.points {
        columns[((x + mid) as usize).min(ink.w)] += 1;
    }
    let total = ink.points.len();
    let (lo, hi) = (total / 50, total - total / 50);
    let (mut seen, mut left, mut right) = (0usize, None, 0usize);
    for (i, &c) in columns.iter().enumerate() {
        seen += c;
        if left.is_none() && seen > lo {
            left = Some(i);
        }
        if seen >= hi {
            right = i;
            break;
        }
    }
    left.map_or(0.0, |l| right.saturating_sub(l) as f32)
}

/// The page turned so its text lines are level, the same size, with the corners that turn in
/// filled with the paper's colour; `None` when it should stay as it is (see [`Skew::turns`];
/// `after_cut`: the page was already cut along its paper edges).
pub fn straighten(img: &RgbImage, dpi: u16, after_cut: bool) -> Option<RgbImage> {
    let skew = find_skew(img, dpi)?;
    if !skew.turns(after_cut) {
        return None;
    }
    Some(level(img, &skew))
}

/// The page turned back by the angle of its text lines measured as `skew` (as [`straighten`]
/// does once it decided to turn it).
pub fn level(img: &RgbImage, skew: &Skew) -> RgbImage {
    rotate(img, skew.angle, paper_colour(img))
}

/// `img` turned back by `angle` degrees (clockwise on screen) around its middle, the same size,
/// bilinear; what turns in from outside is `fill`.
pub fn rotate(img: &RgbImage, angle: f32, fill: Rgb<u8>) -> RgbImage {
    let (w, h) = (img.width() as f32, img.height() as f32);
    crate::crop::cut_filled(
        img,
        &Paper {
            angle,
            width: w,
            height: h,
            cx: w / 2.0,
            cy: h / 2.0,
        },
        fill,
    )
}

/// Grey value (0..255) of an RGB pixel.
fn luma(p: [u8; 3]) -> u32 {
    (u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000
}

/// The colour of the paper: the mean of the pixels at least as light as the page's paper
/// brightness, on every fourth pixel each way.
fn paper_colour(img: &RgbImage) -> Rgb<u8> {
    let mut counts = [0usize; 256];
    for y in (0..img.height()).step_by(4) {
        for x in (0..img.width()).step_by(4) {
            counts[luma(img.get_pixel(x, y).0) as usize] += 1;
        }
    }
    let level = percentile(&counts, PAPER_PERCENT) as u32;
    let (mut sum, mut n) = ([0u64; 3], 0u64);
    for y in (0..img.height()).step_by(4) {
        for x in (0..img.width()).step_by(4) {
            let p = img.get_pixel(x, y).0;
            if luma(p) >= level {
                for k in 0..3 {
                    sum[k] += u64::from(p[k]);
                }
                n += 1;
            }
        }
    }
    if n == 0 {
        return Rgb([255, 255, 255]);
    }
    Rgb(sum.map(|s| (s / n) as u8))
}

/// The value `percent` of the counted values lie below.
fn percentile(counts: &[usize; 256], percent: usize) -> u8 {
    let total: usize = counts.iter().sum();
    let want = total * percent / 100;
    let mut seen = 0;
    for (v, &c) in counts.iter().enumerate() {
        seen += c;
        if seen > want {
            return v as u8;
        }
    }
    255
}

/// The page's dark pixels at about [`WORK_DPI`], without dense squares and the border; `None`
/// for dark paper, pictures and pages too small to look at.
fn ink(img: &RgbImage, dpi: u16) -> Option<Ink> {
    let f = (f32::from(dpi.max(1)) / WORK_DPI).round().max(1.0) as usize;
    let (w, h) = (img.width() as usize / f, img.height() as usize / f);
    let px_mm = f32::from(dpi.max(1)) / f as f32 / 25.4;
    if w < 32 || h < 32 {
        return None;
    }
    // grey at the work resolution: the mean of each f x f square
    let raw: &[u8] = img.as_raw();
    let stride = img.width() as usize * 3;
    let mut grey = vec![0u8; w * h];
    let mut counts = [0usize; 256];
    for wy in 0..h {
        for wx in 0..w {
            let mut sum = 0u32;
            for y in wy * f..(wy + 1) * f {
                let row = &raw[y * stride..];
                for x in wx * f..(wx + 1) * f {
                    sum += luma([row[x * 3], row[x * 3 + 1], row[x * 3 + 2]]);
                }
            }
            let v = (sum / (f * f) as u32) as u8;
            grey[wy * w + wx] = v;
            counts[v as usize] += 1;
        }
    }
    let paper = percentile(&counts, PAPER_PERCENT);
    let paper_like: usize = counts[usize::from(paper.saturating_sub(PAPER_RANGE))..]
        .iter()
        .sum();
    if paper < MIN_PAPER || (paper_like as f32) < MIN_PAPER_SHARE * (w * h) as f32 {
        return None;
    }
    let limit = (f32::from(paper) * INK_SHARE) as u8;
    let dark: Vec<bool> = grey.iter().map(|&v| v < limit).collect();
    // dense squares: pictures and filled areas
    let tile = ((TILE_MM * px_mm).round() as usize).max(4);
    let (tw, th) = (w.div_ceil(tile), h.div_ceil(tile));
    let mut dense = vec![false; tw * th];
    let mut dense_area = 0usize;
    for ty in 0..th {
        for tx in 0..tw {
            let (x0, y0) = (tx * tile, ty * tile);
            let (x1, y1) = ((x0 + tile).min(w), (y0 + tile).min(h));
            let n = (y0..y1)
                .map(|y| dark[y * w + x0..y * w + x1].iter().filter(|&&d| d).count())
                .sum::<usize>();
            let area = (x1 - x0) * (y1 - y0);
            if n as f32 > DENSE_TILE * area as f32 {
                dense[ty * tw + tx] = true;
                dense_area += area;
            }
        }
    }
    if dense_area as f32 > MAX_DENSE_SHARE * (w * h) as f32 {
        return None;
    }
    let border = (BORDER_MM * px_mm).round() as usize;
    let mid = w as f32 / 2.0;
    let mut points = Vec::new();
    for y in border..h.saturating_sub(border) {
        for x in border..w.saturating_sub(border) {
            if dark[y * w + x] && !dense[(y / tile) * tw + x / tile] {
                points.push((x as f32 + 0.5 - mid, y as f32 + 0.5));
            }
        }
    }
    Some(Ink {
        points,
        w,
        h,
        px_mm,
    })
}

/// Dark pixels summed along rows of a slope.
struct Hist {
    bins: Vec<f32>,
    /// Added to each row so rows above the page (at the steepest slope) stay in range.
    offset: f32,
}

impl Hist {
    fn new(h: usize, span: f32) -> Hist {
        let offset = span.ceil() + 2.0;
        Hist {
            bins: vec![0.0; h + 2 * offset as usize + 2],
            offset,
        }
    }

    /// Sums the points along rows sloping by `deg` (each point split between the two rows it
    /// falls between, so the score changes smoothly with the angle).
    fn fill(&mut self, points: &[(f32, f32)], deg: f32) {
        self.bins.fill(0.0);
        let t = deg.to_radians().tan();
        let last = self.bins.len() - 2;
        for &(x, y) in points {
            let r = (y - x * t + self.offset).clamp(0.0, last as f32);
            let i = r as usize;
            let frac = r - i as f32;
            self.bins[i] += 1.0 - frac;
            self.bins[i + 1] += frac;
        }
    }

    /// The sum of squared differences between neighbouring rows at slope `deg`.
    fn score(&mut self, points: &[(f32, f32)], deg: f32) -> f32 {
        self.fill(points, deg);
        self.bins
            .windows(2)
            .map(|p| {
                let d = p[1] - p[0];
                d * d
            })
            .sum()
    }

    /// Lines of text in the rows as last filled: runs of rows that reach [`LINE_ROW`] of the
    /// page's usual full row, at least 0.5 mm high.
    fn lines(&self, px_mm: f32) -> usize {
        let mut full: Vec<f32> = self.bins.iter().copied().filter(|&v| v >= 1.0).collect();
        if full.is_empty() {
            return 0;
        }
        full.sort_by(f32::total_cmp);
        let usual = full[full.len() * 9 / 10];
        let limit = (LINE_ROW * usual).max(2.0);
        let least = (0.5 * px_mm).round().max(2.0) as usize;
        let mut lines = 0;
        let mut run = 0;
        for &v in self.bins.iter().chain(std::iter::once(&0.0)) {
            if v >= limit {
                run += 1;
            } else {
                if run >= least {
                    lines += 1;
                }
                run = 0;
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of `rows` lines of "words" (groups of upright strokes) at 150 dpi, turned by
    /// `deg`.
    fn bars(rows: usize, deg: f32) -> RgbImage {
        let (w, h) = (1240u32, 1754u32);
        let (s, c) = deg.to_radians().sin_cos();
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        RgbImage::from_fn(w, h, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            // into the page's own frame
            let u = dx * c + dy * s + cx;
            let v = -dx * s + dy * c + cy;
            let row = ((v - 200.0) / 36.0).floor();
            let text = (0.0..rows as f32).contains(&row)
                && ((v - 200.0) / 36.0).fract() < 0.4
                && (150.0..1090.0).contains(&u)
                && (u / 23.0).fract() < 0.75
                // strokes, not solid blocks: print leaves paper between them
                && (u / 5.0).fract() < 0.45;
            if text {
                Rgb([30, 30, 30])
            } else {
                Rgb([250, 250, 250])
            }
        })
    }

    #[test]
    fn the_angle_of_bars_of_text_is_found() {
        for deg in [-3.3f32, -0.8, 0.0, 1.7, 4.2] {
            let skew = find_skew(&bars(30, deg), 150).expect("text found");
            assert!((skew.angle - deg).abs() < 0.1, "{deg}: {skew:?}");
            assert!(skew.lines >= 25, "{deg}: {skew:?}");
            assert!(skew.confidence >= MIN_CONFIDENCE, "{deg}: {skew:?}");
        }
    }

    #[test]
    fn a_few_lines_are_too_few() {
        let skew = find_skew(&bars(2, 2.0), 150).expect("measured");
        assert!(skew.lines < MIN_LINES, "{skew:?}");
        assert!(straighten(&bars(2, 2.0), 150, false).is_none());
    }

    #[test]
    fn a_blank_page_is_left_alone() {
        let blank = RgbImage::from_pixel(1240, 1754, Rgb([248, 248, 246]));
        assert!(straighten(&blank, 150, false).is_none());
    }

    #[test]
    fn turning_back_keeps_the_size_and_fills_with_the_paper() {
        let img = RgbImage::from_pixel(400, 300, Rgb([240, 236, 220]));
        let out = rotate(&img, 4.0, paper_colour(&img));
        assert_eq!((out.width(), out.height()), (400, 300));
        assert_eq!(*out.get_pixel(0, 0), Rgb([240, 236, 220]));
    }
}
