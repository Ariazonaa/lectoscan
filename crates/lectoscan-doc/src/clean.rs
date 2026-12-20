//! Cleaning the background of a page: the paper becomes white, shine-through and shading go.
//!
//! Thin paper lets the print of the other side shine through, mirrored and faint; folds leave
//! shaded bands, and recycled or old paper is grey or cream. All of it costs JPEG bytes and makes
//! a page look dirty. Three steps clean it (as Leptonica's background normalisation and common
//! document pipelines do, see `docs/research-technical.md` §2.3.1):
//!
//! 1. The paper is estimated at about 1 mm resolution: the light end of each millimetre, the
//!    lightest of those within [`PAPER_MM`] (wider than any stroke of print); then the squares
//!    that are paper themselves are averaged over [`SMOOTH_MM`]. Where the paper found is far
//!    from the page's own paper colour (a photo, a coloured logo, a dark bar), the page's paper
//!    colour is taken instead, so such areas are not flattened away. Large light areas close to the paper colour (a light tint, a broad fold
//!    shadow, shine-through of a dark area on the back) count as paper and become white.
//! 2. Each pixel is divided by the paper behind it: the paper becomes white, its shading and
//!    colour cast go with it.
//! 3. What is not paper is told apart by how dark it gets, as in [`crate::blank`]: shine-through
//!    stays below 50 grey steps under the paper, pencil and print reach 60 and more. Marks that
//!    reach [`INK`] are kept, together with the lighter pixels right next to them (the soft
//!    edges of letters, short light gaps in a pencil stroke); everything else becomes white.
//!    Kept pixels get a gentle curve that only lightens what is almost white.
//!
//! Photos and logos are left exactly as scanned: areas toned all over (print always leaves
//! paper between its strokes), at least [`PICTURE_MM`] each way and dark enough on average, are
//! copied unchanged as rectangles (with a margin of one millimetre). Very light parts at the edge
//! of a photo, as light as the paper, can fall outside and become white. A page that is mostly picture, or whose paper is dark, is not changed at
//! all. Clearly coloured paper (a sticky note, a coloured form) keeps its colour: its shading and
//! shine-through go, but it is evened out to its own colour instead of white.

use image::RgbImage;

use crate::blank::{box_mean, max_filter};

/// Resolution the page is looked at for telling paper from marks (as [`crate::blank`]).
const WORK_DPI: f32 = 150.0;
/// The paper is estimated in squares of this size…
const CELL_MM: f32 = 1.0;
/// …from the value this share (percent) of its pixels are darker than…
const LIGHT_SHARE_PERCENT: usize = 80;
/// …as the lightest square within this window (wider than strokes of print, which a bold
/// heading has up to about 1.5 mm)…
const PAPER_MM: f32 = 3.0;
/// …averaged over this window.
const SMOOTH_MM: f32 = 5.0;
/// A square is paper itself when its light end is at least this share of the lightest around.
const OWN_PAPER: f32 = 0.92;
/// A square whose paper differs from the page's paper colour by more than this in a channel
/// (0..255) is a picture, a logo or a dark area, not paper: shading of folds and light tints
/// measured below 40.
const NOT_PAPER: f32 = 45.0;
/// Paper darker than this (luminance 0..255) is no paper to clean: a photo or dark paper.
const MIN_PAPER: f32 = 160.0;
/// Paper whose largest minus smallest channel is at least this keeps its colour: cream and grey
/// recycled paper measured 10-35, a light cyan sticky note about 80.
const COLOURED_PAPER: f32 = 50.0;
/// Marks this dark are kept: shine-through and shading stay below 50 (measured for
/// [`crate::blank`]), pencil reached 60-155, print 130 and more.
const INK: u8 = 55;
/// Lighter pixels that run on from kept marks are kept while they are this dark…
const RUN_ON: u8 = 28;
/// …up to this far from them: the soft edges of strokes and short light gaps in a pencil
/// stroke. Not further: where shine-through touches print, it would run on along the mirrored
/// letters.
const RUN_ON_MM: f32 = 0.2;
/// A square is toned all over when even its lightest pixel is this much darker than the paper:
/// print always leaves paper or faint shine-through between its strokes, a photo or a filled
/// logo does not…
const TONED: u8 = 20;
/// …and toned areas at least this large each way…
const PICTURE_MM: f32 = 8.0;
/// …that are on average this dark are pictures and stay as scanned.
const PICTURE_DARK: f32 = 45.0;
/// A page whose pictures cover more than this share of it stays as it is.
const MAX_PICTURE_SHARE: f32 = 0.6;
/// Kept pixels: up to this share of the paper's brightness they stay as they are…
const KNEE: f32 = 0.75;
/// …and from this share on they become white; in between they are lightened smoothly.
const WHITE: f32 = 0.93;

/// Whitens the background of `img` (scanned at `dpi`) in place. Returns whether anything was
/// changed: a page whose paper is dark or that is mostly a picture stays as it is.
pub fn clean(img: &mut RgbImage, dpi: u16) -> bool {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w < 4 || h < 4 {
        return false;
    }
    let f = (f32::from(dpi.max(1)) / WORK_DPI).round().max(1.0) as usize;
    let px_mm = f32::from(dpi.max(1)) / f as f32 / 25.4;
    let work = Work::new(img, f);
    let cell = ((CELL_MM * px_mm).round() as usize).max(1);
    let Some(paper) = Paper::estimate(&work, cell, px_mm) else {
        return false;
    };
    let dark = darkness(&work, &paper);
    let pictures = pictures(&dark, &work, cell, px_mm);
    let picture_area: usize = pictures
        .iter()
        .map(|b| (b.x1 - b.x0) * (b.y1 - b.y0) * f * f)
        .sum();
    if picture_area as f32 > MAX_PICTURE_SHARE * (w * h) as f32 {
        return false;
    }
    let keep = kept(&dark, work.w, work.h, (RUN_ON_MM * px_mm).round() as u16);
    // the pictures in full-size pixels
    let boxes: Vec<Rect> = pictures
        .iter()
        .map(|b| Rect {
            x0: b.x0 * f,
            y0: b.y0 * f,
            x1: (b.x1 * f).min(w),
            y1: (b.y1 * f).min(h),
        })
        .collect();
    let target = paper.target;
    let mut bg_row = vec![[0.0f32; 3]; work.w];
    let raw: &mut [u8] = img;
    for (y, row) in raw.chunks_exact_mut(w * 3).enumerate() {
        let wy = y / f;
        if y % f == 0 {
            paper.row(wy, &mut bg_row);
        }
        let spans: Vec<(usize, usize)> = boxes
            .iter()
            .filter(|b| (b.y0..b.y1).contains(&y))
            .map(|b| (b.x0, b.x1))
            .collect();
        for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            if spans.iter().any(|&(a, b)| (a..b).contains(&x)) {
                continue;
            }
            let wx = x / f;
            if !keep[wy * work.w + wx] {
                px.copy_from_slice(&target.map(|t| t.round() as u8));
                continue;
            }
            let bg = bg_row[wx];
            for c in 0..3 {
                let n = f32::from(px[c]) / bg[c].max(1.0);
                px[c] = (curve(n) * target[c]).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    true
}

/// The tone curve for kept pixels: `n` is the pixel's share of the paper's brightness.
fn curve(n: f32) -> f32 {
    if n >= WHITE {
        1.0
    } else if n <= KNEE {
        n.max(0.0)
    } else {
        KNEE + (n - KNEE) * (1.0 - KNEE) / (WHITE - KNEE)
    }
}

/// The page shrunk by averaging `f` × `f` blocks.
struct Work {
    w: usize,
    h: usize,
    px: Vec<[u8; 3]>,
}

impl Work {
    fn new(img: &RgbImage, f: usize) -> Work {
        let (iw, ih) = (img.width() as usize, img.height() as usize);
        let (w, h) = (iw.div_ceil(f), ih.div_ceil(f));
        let raw: &[u8] = img;
        let mut px = Vec::with_capacity(w * h);
        let mut sums = vec![[0u32; 4]; w];
        for wy in 0..h {
            sums.iter_mut().for_each(|s| *s = [0; 4]);
            for y in wy * f..((wy + 1) * f).min(ih) {
                let row = &raw[y * iw * 3..(y + 1) * iw * 3];
                for (x, p) in row.as_chunks::<3>().0.iter().enumerate() {
                    let s = &mut sums[x / f];
                    s[0] += u32::from(p[0]);
                    s[1] += u32::from(p[1]);
                    s[2] += u32::from(p[2]);
                    s[3] += 1;
                }
            }
            px.extend(sums.iter().map(|s| {
                let n = s[3].max(1);
                [0, 1, 2].map(|c| ((s[c] + n / 2) / n) as u8)
            }));
        }
        Work { w, h, px }
    }
}

/// The paper behind each part of the page, in squares of `cell` work pixels.
struct Paper {
    /// Squares across and down.
    gw: usize,
    gh: usize,
    cell: usize,
    /// Paper colour per square and channel.
    bg: [Vec<f32>; 3],
    /// What the paper becomes: white, or the paper's own colour on coloured paper.
    target: [f32; 3],
}

impl Paper {
    /// `None` when the page's paper is too dark to be cleaned.
    fn estimate(work: &Work, cell: usize, px_mm: f32) -> Option<Paper> {
        let (gw, gh) = (work.w.div_ceil(cell), work.h.div_ceil(cell));
        // the light end of each square, short of its very lightest pixels (scanner noise)
        let mut lightest: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.0f32; gw * gh]);
        let mut values: [Vec<u8>; 3] = std::array::from_fn(|_| Vec::with_capacity(cell * cell));
        for gy in 0..gh {
            for gx in 0..gw {
                values.iter_mut().for_each(Vec::clear);
                for y in gy * cell..((gy + 1) * cell).min(work.h) {
                    let row = &work.px[y * work.w..(y + 1) * work.w];
                    for p in &row[gx * cell..((gx + 1) * cell).min(work.w)] {
                        for c in 0..3 {
                            values[c].push(p[c]);
                        }
                    }
                }
                for c in 0..3 {
                    let at = values[c].len() * LIGHT_SHARE_PERCENT / 100;
                    let at = at.min(values[c].len() - 1);
                    lightest[c][gy * gw + gx] = f32::from(*values[c].select_nth_unstable(at).1);
                }
            }
        }
        let cell_mm = cell as f32 / px_mm;
        let window = odd(PAPER_MM / cell_mm);
        let mut bg = lightest.clone().map(|ch| max_filter(&ch, gw, gh, window));
        let paper: [f32; 3] = std::array::from_fn(|c| median(&bg[c]));
        if 0.299 * paper[0] + 0.587 * paper[1] + 0.114 * paper[2] < MIN_PAPER {
            return None;
        }
        // pictures, logos and dark areas are no paper: the page's paper colour stands in
        for g in 0..gw * gh {
            if (0..3).any(|c| (bg[c][g] - paper[c]).abs() > NOT_PAPER) {
                for c in 0..3 {
                    bg[c][g] = paper[c];
                }
            }
        }
        // The lightest square around overestimates the paper in a shaded band (a fold) by the
        // shading within the window. Averaging the squares that are paper themselves (their
        // light end close to that estimate) does not; where there are none, the estimate stays.
        let smooth = odd(SMOOTH_MM / cell_mm);
        let rough = bg.clone().map(|ch| box_mean(&ch, gw, gh, smooth));
        let own: Vec<f32> = (0..gw * gh)
            .map(|g| {
                let paper_here = (0..3).all(|c| lightest[c][g] >= OWN_PAPER * bg[c][g])
                    && (0..3).all(|c| (bg[c][g] - paper[c]).abs() <= NOT_PAPER);
                f32::from(u8::from(paper_here))
            })
            .collect();
        let share = box_mean(&own, gw, gh, smooth);
        let bg: [Vec<f32>; 3] = std::array::from_fn(|c| {
            let weighted: Vec<f32> = (0..gw * gh).map(|g| lightest[c][g] * own[g]).collect();
            let sum = box_mean(&weighted, gw, gh, smooth);
            (0..gw * gh)
                .map(|g| {
                    if share[g] >= 0.1 {
                        sum[g] / share[g]
                    } else {
                        rough[c][g]
                    }
                })
                .collect()
        });
        let spread = paper.iter().copied().fold(f32::MIN, f32::max)
            - paper.iter().copied().fold(f32::MAX, f32::min);
        let target = if spread >= COLOURED_PAPER {
            paper
        } else {
            [255.0; 3]
        };
        Some(Paper {
            gw,
            gh,
            cell,
            bg,
            target,
        })
    }

    /// Where work pixel `v` lies between the centres of squares: the two squares and the
    /// weight of the second (`n` squares in that direction).
    fn between(&self, v: usize, n: usize) -> (usize, usize, f32) {
        let p = ((v as f32 + 0.5) / self.cell as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        let i = (p as usize).min(n.saturating_sub(2));
        (i, (i + 1).min(n - 1), p - i as f32)
    }

    /// The paper along work row `y` (`out` has one entry per work pixel across), interpolated
    /// between the squares' centres.
    fn row(&self, y: usize, out: &mut [[f32; 3]]) {
        let (y0, y1, fy) = self.between(y, self.gh);
        let line: [Vec<f32>; 3] = std::array::from_fn(|c| {
            let (a, b) = (
                &self.bg[c][y0 * self.gw..(y0 + 1) * self.gw],
                &self.bg[c][y1 * self.gw..(y1 + 1) * self.gw],
            );
            a.iter()
                .zip(b)
                .map(|(a, b)| a * (1.0 - fy) + b * fy)
                .collect()
        });
        for (x, o) in out.iter_mut().enumerate() {
            let (x0, x1, fx) = self.between(x, self.gw);
            *o = std::array::from_fn(|c| line[c][x0] * (1.0 - fx) + line[c][x1] * fx);
        }
    }
}

/// How much darker than the paper behind it each work pixel is (0..255, darkest channel
/// relative to the paper, so coloured ink counts like black).
fn darkness(work: &Work, paper: &Paper) -> Vec<u8> {
    let mut out = vec![0u8; work.w * work.h];
    let mut bg = vec![[0.0f32; 3]; work.w];
    for (y, (row, px)) in out
        .chunks_exact_mut(work.w)
        .zip(work.px.chunks_exact(work.w))
        .enumerate()
    {
        paper.row(y, &mut bg);
        for ((o, p), bg) in row.iter_mut().zip(px).zip(&bg) {
            let n = (0..3)
                .map(|c| f32::from(p[c]) / bg[c].max(1.0))
                .fold(f32::MAX, f32::min);
            *o = (255.0 * (1.0 - n)).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// A rectangle in pixels, `x1` and `y1` excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

/// The pictures on the page (in work pixels, with a margin of one square): connected areas of
/// squares toned all over, large and dark enough.
fn pictures(dark: &[u8], work: &Work, cell: usize, px_mm: f32) -> Vec<Rect> {
    let (gw, gh) = (work.w.div_ceil(cell), work.h.div_ceil(cell));
    let mut lightest = vec![u8::MAX; gw * gh];
    let mut sum = vec![0u32; gw * gh];
    let mut count = vec![0u32; gw * gh];
    for (i, &d) in dark.iter().enumerate() {
        let g = (i / work.w / cell) * gw + (i % work.w) / cell;
        count[g] += 1;
        sum[g] += u32::from(d);
        lightest[g] = lightest[g].min(d);
    }
    let toned: Vec<bool> = lightest.iter().map(|&d| d >= TONED).collect();
    let min_cells = (PICTURE_MM * px_mm / cell as f32).ceil() as usize;
    let mut seen = vec![false; gw * gh];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..gw * gh {
        if seen[start] || !toned[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut x0, mut y0, mut x1, mut y1) = (gw, gh, 0, 0);
        let (mut total, mut n) = (0u64, 0u64);
        while let Some(g) = stack.pop() {
            let (x, y) = (g % gw, g / gw);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            total += u64::from(sum[g]);
            n += u64::from(count[g]);
            for ny in y.saturating_sub(1)..=(y + 1).min(gh - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(gw - 1) {
                    let k = ny * gw + nx;
                    if !seen[k] && toned[k] {
                        seen[k] = true;
                        stack.push(k);
                    }
                }
            }
        }
        let big = x1 + 1 - x0 >= min_cells && y1 + 1 - y0 >= min_cells;
        if big && total as f32 >= PICTURE_DARK * n.max(1) as f32 {
            out.push(Rect {
                x0: x0.saturating_sub(1) * cell,
                y0: y0.saturating_sub(1) * cell,
                x1: ((x1 + 2) * cell).min(work.w),
                y1: ((y1 + 2) * cell).min(work.h),
            });
        }
    }
    out
}

/// Which work pixels keep their marks: those at least [`INK`] dark, the pixels of at least
/// [`RUN_ON`] that run on from them up to `reach` pixels away, and one pixel around all of
/// them (the soft edges of strokes).
fn kept(dark: &[u8], w: usize, h: usize, reach: u16) -> Vec<bool> {
    let mut dist = vec![u16::MAX; w * h];
    let mut queue = std::collections::VecDeque::new();
    for (i, &d) in dark.iter().enumerate() {
        if d >= INK {
            dist[i] = 0;
            queue.push_back(i);
        }
    }
    while let Some(i) = queue.pop_front() {
        let next = dist[i] + 1;
        if next > reach {
            continue;
        }
        let (x, y) = (i % w, i / w);
        for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                let k = ny * w + nx;
                if dist[k] > next && dark[k] >= RUN_ON {
                    dist[k] = next;
                    queue.push_back(k);
                }
            }
        }
    }
    // one pixel around: across, then down
    let core: Vec<bool> = dist.iter().map(|&d| d != u16::MAX).collect();
    let mut across = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let row = &core[y * w..(y + 1) * w];
            across[y * w + x] = row[x.saturating_sub(1)..=(x + 1).min(w - 1)]
                .iter()
                .any(|&b| b);
        }
    }
    let mut out = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] =
                (y.saturating_sub(1)..=(y + 1).min(h - 1)).any(|yy| across[yy * w + x]);
        }
    }
    out
}

/// Nearest odd window size, at least 3.
fn odd(v: f32) -> usize {
    (v.round().max(3.0) as usize) | 1
}

/// The median of `v` (0 when empty).
fn median(v: &[f32]) -> f32 {
    let mut s = v.to_vec();
    if s.is_empty() {
        return 0.0;
    }
    let mid = s.len() / 2;
    let (_, m, _) = s.select_nth_unstable_by(mid, f32::total_cmp);
    *m
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    const DPI: u16 = 300;

    fn mm(v: f32) -> u32 {
        (v * f32::from(DPI) / 25.4).round() as u32
    }

    /// A small deterministic noise source (scanner noise, paper texture).
    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        }
    }

    /// Ink of a made-up page: blocks of "words" (dark bars with gaps) in lines, as a front or a
    /// back side. 1.0 is full ink, 0.0 paper.
    fn words(w: u32, h: u32, seed: u64, top_mm: f32) -> Vec<f32> {
        let mut out = vec![0.0f32; (w * h) as usize];
        let mut rnd = Noise(seed);
        let mut y = mm(top_mm);
        while y + mm(3.0) < h - mm(20.0) {
            let mut x = mm(20.0);
            while x < w - mm(25.0) {
                let len = mm(4.0 + 12.0 * (rnd.next() + 0.5));
                // letters: strokes 0.35 mm wide, 2.5 mm tall, 1.2 mm apart
                let mut sx = x;
                while sx < (x + len).min(w - mm(20.0)) {
                    for yy in y..y + mm(2.5) {
                        for xx in sx..sx + mm(0.35) {
                            out[(yy * w + xx) as usize] = 1.0;
                        }
                    }
                    // a bar across the top of every other letter
                    if (sx / mm(1.2)).is_multiple_of(2) {
                        for yy in y..y + mm(0.35) {
                            for xx in sx..(sx + mm(1.0)).min(w - 1) {
                                out[(yy * w + xx) as usize] = 1.0;
                            }
                        }
                    }
                    sx += mm(1.2);
                }
                x += len + mm(3.0);
            }
            y += mm(6.0);
        }
        out
    }

    /// Cream paper with a fold shadow across the middle, the mirrored print of the back shining
    /// through faintly (`shine` grey steps at full ink), and the front's print on top.
    fn letter(w: u32, h: u32, shine: f32) -> (RgbImage, Vec<f32>, Vec<f32>) {
        let front = words(w, h, 7, 30.0);
        let back = words(w, h, 99, 33.0);
        let paper = [243.0f32, 236.0, 214.0];
        let ink = [28.0f32, 30.0, 40.0];
        let mut rnd = Noise(3);
        let fold = h as f32 * 0.5;
        let img = RgbImage::from_fn(w, h, |x, y| {
            let i = (y * w + x) as usize;
            // the back seen from the front: mirrored left to right
            let b = back[(y * w + (w - 1 - x)) as usize];
            let shade = 1.0
                - 0.12 * (-((y as f32 - fold) / mm(6.0) as f32).powi(2)).exp()
                - 0.04 * x as f32 / w as f32;
            let noise = rnd.next() * 6.0;
            Rgb(std::array::from_fn(|c| {
                let base = paper[c] * shade * (1.0 - b * shine / 240.0);
                let v = base * (1.0 - front[i]) + ink[c] * front[i] + noise;
                v.round().clamp(0.0, 255.0) as u8
            }))
        });
        (img, front, back)
    }

    /// Whether the front has ink within `r` pixels of (`x`, `y`).
    fn near(front: &[f32], w: u32, h: u32, x: u32, y: u32, r: u32) -> bool {
        (y.saturating_sub(r)..=(y + r).min(h - 1)).any(|yy| {
            (x.saturating_sub(r)..=(x + r).min(w - 1)).any(|xx| front[(yy * w + xx) as usize] > 0.0)
        })
    }

    fn luma(p: &Rgb<u8>) -> f32 {
        0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
    }

    #[test]
    fn shine_through_and_fold_shading_on_cream_paper_go_white() {
        let (w, h) = (mm(105.0), mm(148.0));
        let (mut img, front, back) = letter(w, h, 45.0);
        let before = img.clone();
        assert!(clean(&mut img, DPI));
        let (mut paper, mut n_paper, mut shine_max, mut n_shine) = (0.0f64, 0u32, 0.0f32, 0u32);
        let (mut ink_before, mut ink_after, mut n_ink) = (0.0f64, 0.0f64, 0u32);
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let p = img.get_pixel(x, y);
                if front[i] > 0.0 {
                    ink_before += f64::from(luma(before.get_pixel(x, y)));
                    ink_after += f64::from(luma(p));
                    n_ink += 1;
                } else if !near(&front, w, h, x, y, mm(0.7)) {
                    // shine-through touching print stays for up to 0.5 mm
                    paper += f64::from(luma(p));
                    n_paper += 1;
                    if back[(y * w + (w - 1 - x)) as usize] > 0.0 {
                        shine_max = shine_max.max(255.0 - luma(p));
                        n_shine += 1;
                    }
                }
            }
        }
        let paper = paper / f64::from(n_paper);
        assert!(paper >= 250.0, "paper {paper:.1}");
        assert!(
            n_shine > 10_000,
            "the test page has shine-through: {n_shine}"
        );
        assert!(shine_max <= 10.0, "shine-through left: {shine_max}");
        // the print keeps its darkness
        let (ib, ia) = (ink_before / f64::from(n_ink), ink_after / f64::from(n_ink));
        assert!(ia <= ib + 8.0, "ink {ib:.1} -> {ia:.1}");
        // the darkest of the shine-through before cleaning, for the record: 45 steps
        let mut darkest = 0.0f32;
        for y in 0..h {
            for x in 0..w {
                if back[(y * w + (w - 1 - x)) as usize] > 0.0 && !near(&front, w, h, x, y, mm(0.5))
                {
                    darkest = darkest.max(236.0 - luma(before.get_pixel(x, y)));
                }
            }
        }
        assert!(darkest > 40.0, "{darkest}");
    }

    /// A photo (a smooth gradient with texture) and a coloured logo on white paper with text.
    fn photo_page() -> (RgbImage, Rect, Rect) {
        let (w, h) = (mm(105.0), mm(148.0));
        let front = words(w, h, 5, 90.0);
        let photo = Rect {
            x0: mm(15.0) as usize,
            y0: mm(15.0) as usize,
            x1: mm(75.0) as usize,
            y1: mm(55.0) as usize,
        };
        let logo = Rect {
            x0: mm(82.0) as usize,
            y0: mm(15.0) as usize,
            x1: mm(97.0) as usize,
            y1: mm(27.0) as usize,
        };
        let mut rnd = Noise(11);
        let img = RgbImage::from_fn(w, h, |x, y| {
            let (xs, ys) = (x as usize, y as usize);
            let noise = rnd.next() * 6.0;
            let px = if (photo.x0..photo.x1).contains(&xs) && (photo.y0..photo.y1).contains(&ys) {
                // a light blue sky fading into a field, with light and dark patches
                let t = (ys - photo.y0) as f32 / (photo.y1 - photo.y0) as f32;
                let patch = 30.0 * ((x as f32 / 37.0).sin() * (y as f32 / 23.0).cos());
                [
                    190.0 - 120.0 * t + patch,
                    215.0 - 80.0 * t + patch,
                    245.0 - 200.0 * t + patch * 0.5,
                ]
            } else if (logo.x0..logo.x1).contains(&xs) && (logo.y0..logo.y1).contains(&ys) {
                let cx = (logo.x0 + logo.x1) as f32 / 2.0;
                let cy = (logo.y0 + logo.y1) as f32 / 2.0;
                if (x as f32 - cx).hypot(y as f32 - cy) < mm(5.5) as f32 {
                    [200.0, 30.0, 40.0]
                } else {
                    [250.0, 205.0, 60.0]
                }
            } else {
                let f = front[(y * w + x) as usize];
                [250.0 - 220.0 * f, 250.0 - 220.0 * f, 247.0 - 215.0 * f]
            };
            Rgb(px.map(|v| (v + noise).round().clamp(0.0, 255.0) as u8))
        });
        (img, photo, logo)
    }

    #[test]
    fn photos_and_coloured_logos_stay_as_they_are() {
        let (mut img, photo, logo) = photo_page();
        let before = img.clone();
        assert!(clean(&mut img, DPI));
        for r in [photo, logo] {
            let mut most = 0u8;
            for y in r.y0..r.y1 {
                for x in r.x0..r.x1 {
                    let (a, b) = (
                        img.get_pixel(x as u32, y as u32),
                        before.get_pixel(x as u32, y as u32),
                    );
                    for c in 0..3 {
                        most = most.max(a[c].abs_diff(b[c]));
                    }
                }
            }
            assert!(most <= 2, "{r:?}: changed by up to {most}");
        }
        // the paper around still becomes white
        assert!(luma(img.get_pixel(mm(50.0), mm(140.0))) >= 254.0);
    }

    #[test]
    fn a_pencil_note_stays_visible() {
        // white paper, a few letters in light pencil (60-75 steps darker than the paper,
        // 0.3 mm strokes) next to faint shine-through (35 steps)
        let (w, h) = (mm(80.0), mm(60.0));
        let mut rnd = Noise(1);
        let mut img = RgbImage::from_fn(w, h, |_, _| {
            let v = (247.0 + rnd.next() * 6.0).round() as u8;
            Rgb([v, v, v - 2])
        });
        let mut pencil = Vec::new();
        for k in 0..6 {
            let x0 = mm(10.0 + 9.0 * k as f32) as f32;
            for s in 0..400 {
                let t = s as f32 / 400.0;
                // a loop and a downstroke per letter
                let (x, y) = (
                    x0 + mm(3.0) as f32 * (t * 6.3).sin(),
                    mm(25.0) as f32 + mm(4.0) as f32 * (t * 6.3).cos() + mm(6.0) as f32 * t,
                );
                pencil.push((x as u32, y as u32));
            }
        }
        for &(x, y) in &pencil {
            for dy in 0..mm(0.3) {
                for dx in 0..mm(0.3) {
                    let dark = 60 + ((x + y) % 16) as u8;
                    img.put_pixel(x + dx, y + dy, Rgb([247 - dark, 247 - dark, 245 - dark]));
                }
            }
        }
        for y in mm(45.0)..mm(48.0) {
            for x in mm(10.0)..mm(70.0) {
                if (x / mm(1.0)).is_multiple_of(2) {
                    img.put_pixel(x, y, Rgb([212, 212, 210]));
                }
            }
        }
        assert!(clean(&mut img, DPI));
        let darkest = pencil
            .iter()
            .map(|&(x, y)| 255.0 - luma(img.get_pixel(x + 1, y + 1)))
            .fold(0.0f32, f32::max);
        let visible = pencil
            .iter()
            .filter(|&&(x, y)| luma(img.get_pixel(x + 1, y + 1)) < 215.0)
            .count();
        assert!(darkest >= 60.0, "{darkest}");
        assert!(
            visible * 10 >= pencil.len() * 9,
            "{visible} of {}",
            pencil.len()
        );
        // the shine-through bars went
        assert!(luma(img.get_pixel(mm(10.0) + 2, mm(46.0))) >= 250.0);
    }

    #[test]
    fn coloured_paper_keeps_its_colour() {
        let mut img = RgbImage::from_fn(mm(70.0), mm(70.0), |x, y| {
            if (mm(10.0)..mm(60.0)).contains(&x) && (mm(30.0)..mm(32.0)).contains(&y) && x % 20 < 4
            {
                Rgb([30, 30, 30])
            } else if (mm(10.0)..mm(60.0)).contains(&x) && (mm(50.0)..mm(52.0)).contains(&y) {
                // shine-through
                Rgb([150, 215, 228])
            } else {
                Rgb([170, 240, 252])
            }
        });
        assert!(clean(&mut img, DPI));
        let p = img.get_pixel(mm(35.0), mm(51.0));
        assert!(p[0].abs_diff(170) <= 3 && p[1].abs_diff(240) <= 3, "{p:?}");
    }

    #[test]
    fn dark_pages_and_photos_stay_untouched() {
        let mut dark = RgbImage::from_pixel(mm(50.0), mm(50.0), Rgb([90, 80, 70]));
        let copy = dark.clone();
        assert!(!clean(&mut dark, DPI));
        assert_eq!(dark, copy);
        let mut photo = RgbImage::from_fn(mm(60.0), mm(40.0), |x, y| {
            Rgb([(x % 256) as u8, (y % 200) as u8, 120])
        });
        let copy = photo.clone();
        assert!(!clean(&mut photo, DPI));
        assert_eq!(photo, copy);
        let mut tiny = RgbImage::new(2, 2);
        assert!(!clean(&mut tiny, DPI));
    }

    #[test]
    fn the_curve_keeps_dark_tones_and_whitens_near_white() {
        assert_eq!(curve(0.2), 0.2);
        assert_eq!(curve(KNEE), KNEE);
        assert_eq!(curve(WHITE), 1.0);
        assert_eq!(curve(1.3), 1.0);
        let mid = curve((KNEE + WHITE) / 2.0);
        assert!(mid > (KNEE + WHITE) / 2.0 && mid < 1.0);
    }

    #[test]
    fn an_a4_page_at_300_dpi_is_cleaned_fast() {
        let (w, h) = (mm(210.0), mm(297.0));
        let (mut img, _, _) = letter(w, h, 40.0);
        let start = std::time::Instant::now();
        assert!(clean(&mut img, DPI));
        let took = start.elapsed();
        // text recognition of such a page takes a second or more
        assert!(took < std::time::Duration::from_millis(1500), "{took:?}");
    }
}
