//! Telling blank pages apart: typically the empty back sides of a duplex scan.
//!
//! A real blank back is not white: the paper is shaded where it was folded or crumpled, creases
//! and the trailing paper edge show as dark lines, print from the front shines through faintly,
//! and stamp ink may have soaked through as a few dots. Real content, even one short line of
//! text, has dark marks of its own. So the page is shrunk to about 150 dpi, every pixel is
//! compared with the paper around it, and the dark marks are collected. Long thin marks (creases,
//! paper edges, a card's outline) and faint marks (shine-through, shading) do not count. The
//! page is blank when the remaining dark marks cover less than [`MAX_INK_MM2`]: a short line of
//! 8 pt text covers about 9 mm², a lone page number 2–4 mm², stamp dots soaked through 2–3 mm².
//! Large dark areas (a photo, dark paper) always count: there the "paper around" is dark too.
//!
//! Coloured paper (a sticky note, a coloured form) is first balanced to its own colour: when most
//! of the page is one plain, light colour, each channel is scaled so that colour becomes neutral.
//! The paper then looks white, and marks are measured against it as on white paper: a plain
//! coloured sheet is blank, writing on it is not. Pages on neutral paper, photos and pages of
//! many colours are looked at as they are.
//!
//! Filed letters have punch holes near one edge: the feeder shows through grey, and the rim's
//! shadow, torn fibres or a bent flap leave dark marks of about 5–15 mm² each. Compact marks of hole
//! size with their centre near an edge do not count, as long as there are only a few of them
//! (a few handwritten words in the margin have more). Neither do short bars right at the edge:
//! marks printed there for the mailing machine and pieces of the paper's dark edge where the
//! scan was not cut. Text near an edge still counts: its letters are smaller than a hole.

use image::RgbImage;

use crate::page::PageError;

/// Resolution the page is looked at.
const WORK_DPI: f32 = 150.0;
/// A pixel this much darker than the paper around it (0..255) belongs to a mark…
const MARK: f32 = 50.0;
/// …and a mark counts as ink only if its darkest pixel is at least this much darker: black
/// print reaches 180–220, mid-grey print (grey value 110) about 140; creases on crumpled paper
/// stayed below 115, shine-through below 50. Lighter grey print alone is not seen.
const DARK: f32 = 135.0;
/// Marks at least this long…
const LINE_MM: f32 = 15.0;
/// …and thinner than this on average are lines (paper edges, long creases), not content. A
/// trailing paper edge measured 0.9 mm.
const LINE_THICK_MM: f32 = 1.2;
/// Shorter marks from this length on…
const SLIVER_MM: f32 = 5.0;
/// …count as lines when thinner than this: pieces of creases measured 0.15–0.3 mm, a letter
/// of 8 pt text about 0.5 mm, words written by hand more.
const SLIVER_THICK_MM: f32 = 0.4;
/// Where the paper around itself is darker than this (0..255), the page has a picture or dark
/// paper: white paper measured 240–253, the feeder 238.
const DARK_PAPER: f32 = 170.0;
/// Marks within this distance of the image border are ignored (edge of the scan area).
const BORDER_MM: f32 = 2.0;
/// The paper around a pixel: the lightest value within this window…
const PAPER_MM: f32 = 2.5;
/// …averaged over this window.
const SMOOTH_MM: f32 = 5.2;
/// A page is blank when its ink covers less than this.
pub const MAX_INK_MM2: f32 = 5.0;
/// Punch holes: marks whose centre is at most this far from an edge of the image (holes sit
/// 12 mm from the paper's edge, a few mm more where the scan was not cut)…
const HOLE_EDGE_MM: f32 = 20.0;
/// …that are this long (a hole is 5–6 mm wide; its shadow, torn fibres and a flap measured
/// 4.4–10.3 mm; a letter of 12 pt print is about 3 mm tall)…
const HOLE_LONG_MM: std::ops::RangeInclusive<f32> = 4.0..=12.0;
/// …and at least this wide (compact, not a piece of a line)…
const HOLE_WIDE_MM: f32 = 1.5;
/// …do not count while a page has at most this many: four holes, each torn into two marks.
const MAX_HOLES: usize = 8;
/// Paper whose colour (largest minus smallest channel, 0..255) is at least this is coloured: the
/// feeder and white paper measured 5-10, a light cyan sticky note about 80, pale yellow or pink
/// paper 35-65.
const COLOURED_PAPER: f32 = 20.0;
/// The page is on coloured paper when at least this share of it lies within [`PLAIN`] of its
/// middle colour (a form's print or a few lines of writing leave most of it paper; a photo or a
/// page of many colours does not)…
const PAPER_SHARE: f32 = 0.5;
/// …in each channel (0..255; paper texture and the shading of a curled note stay within 10).
const PLAIN: f32 = 20.0;
/// A channel is scaled by at most this much (saturated yellow paper: blue about 2).
const MAX_GAIN: f32 = 2.5;
/// Bars right at the edge: marks lying within this distance of an edge of the image…
const BAR_EDGE_MM: f32 = 10.0;
/// …covering at least this (smaller ones are left to the ink limit)…
const BAR_MIN_MM2: f32 = 2.0;
/// …and filling at least this share of their bounding box (letters fill 0.3–0.6).
const BAR_FILL: f32 = 0.6;

/// What was found on a page, in mm² of paper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    /// Dark marks that count as content.
    pub content: f32,
    /// Long thin marks: creases, paper edges.
    pub lines: f32,
    /// Marks that never get dark: shine-through, shading.
    pub faint: f32,
    /// Dark areas (pictures, dark paper); they count as content.
    pub dark: f32,
    /// Marks at the paper's edge that are not content: punch holes, bars printed at the edge.
    pub edge: f32,
}

impl Ink {
    /// Whether the page counts as blank.
    pub fn is_blank(&self) -> bool {
        self.content + self.dark < MAX_INK_MM2
    }
}

/// Whether a scanned page is blank (see the module notes). `dpi` is the scan resolution.
pub fn is_blank(img: &RgbImage, dpi: u16) -> bool {
    ink(img, dpi).is_blank()
}

/// [`is_blank`] for a JPEG.
pub fn is_blank_jpeg(jpeg: &[u8], dpi: u16) -> Result<bool, PageError> {
    Ok(is_blank(&crate::page::decode(jpeg)?, dpi))
}

/// Measures the marks on a page.
pub fn ink(img: &RgbImage, dpi: u16) -> Ink {
    let f = (f32::from(dpi.max(1)) / WORK_DPI).round().max(1.0) as u32;
    let px_mm = f32::from(dpi.max(1)) / f as f32 / 25.4;
    let (w, h) = ((img.width() / f) as usize, (img.height() / f) as usize);
    if w < 3 || h < 3 {
        return Ink {
            content: 0.0,
            lines: 0.0,
            faint: 0.0,
            dark: 0.0,
            edge: 0.0,
        };
    }
    let small = shrink(img, f, w, h);
    let paper = box_mean(
        &max_filter(&small, w, h, odd(PAPER_MM * px_mm)),
        w,
        h,
        odd(SMOOTH_MM * px_mm),
    );
    let diff: Vec<f32> = paper.iter().zip(&small).map(|(p, s)| p - s).collect();

    let border = (BORDER_MM * px_mm).round() as usize;
    let mm2 = px_mm * px_mm;
    let mut out = Ink {
        content: 0.0,
        lines: 0.0,
        faint: 0.0,
        dark: 0.0,
        edge: 0.0,
    };
    let dark_px = (border..h.saturating_sub(border))
        .flat_map(|y| (border..w.saturating_sub(border)).map(move |x| y * w + x))
        .filter(|&i| paper[i] < DARK_PAPER)
        .count();
    out.dark = dark_px as f32 / mm2;
    let mut holes = Vec::new();
    for m in marks(&diff, w, h) {
        if m.x0 < border || m.y0 < border || m.x1 + border >= w || m.y1 + border >= h {
            continue;
        }
        let (mw, mh) = ((m.x1 - m.x0 + 1) as f32, (m.y1 - m.y0 + 1) as f32);
        let area = m.area as f32 / mm2;
        let (long, thick) = (mw.max(mh), m.area as f32 / (mw + mh));
        if (long >= LINE_MM * px_mm && thick < LINE_THICK_MM * px_mm)
            || (long >= SLIVER_MM * px_mm && thick < SLIVER_THICK_MM * px_mm)
        {
            out.lines += area;
        } else if m.peak < DARK {
            out.faint += area;
        } else if is_edge_bar(&m, w, h, px_mm) {
            out.edge += area;
        } else if is_hole(&m, w, h, px_mm) {
            holes.push(area);
        } else {
            out.content += area;
        }
    }
    let sum: f32 = holes.iter().sum();
    if holes.len() <= MAX_HOLES {
        out.edge += sum;
    } else {
        out.content += sum;
    }
    out
}

/// Whether a mark is a short dark bar right at an edge of the image (see [`BAR_EDGE_MM`]).
fn is_edge_bar(m: &Mark, w: usize, h: usize, px_mm: f32) -> bool {
    let (mw, mh) = ((m.x1 - m.x0 + 1) as f32, (m.y1 - m.y0 + 1) as f32);
    // distance from each edge to the far side of the mark
    let reach = [m.x1 + 1, w - m.x0, m.y1 + 1, h - m.y0]
        .into_iter()
        .min()
        .unwrap_or(usize::MAX) as f32;
    reach <= BAR_EDGE_MM * px_mm
        && m.area as f32 >= BAR_MIN_MM2 * px_mm * px_mm
        && m.area as f32 >= BAR_FILL * mw * mh
}

/// Whether a mark has the size of a punch hole and its centre near an edge (see
/// [`HOLE_EDGE_MM`]).
fn is_hole(m: &Mark, w: usize, h: usize, px_mm: f32) -> bool {
    let (mw, mh) = ((m.x1 - m.x0 + 1) as f32, (m.y1 - m.y0 + 1) as f32);
    let (cx, cy) = ((m.x0 + m.x1) as f32 / 2.0, (m.y0 + m.y1) as f32 / 2.0);
    let near = cx.min(w as f32 - 1.0 - cx).min(cy).min(h as f32 - 1.0 - cy);
    near <= HOLE_EDGE_MM * px_mm
        && HOLE_LONG_MM.contains(&(mw.max(mh) / px_mm))
        && mw.min(mh) >= HOLE_WIDE_MM * px_mm
}

/// Grey values (darkest of the three channels, so coloured ink counts like black) averaged over
/// `f` × `f` blocks. On coloured paper (see [`paper_gains`]) each channel is scaled first so the
/// paper's own colour becomes neutral.
fn shrink(img: &RgbImage, f: u32, w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    // the paper's colour, from the middle pixel of every fourth block each way
    let mut colour = Vec::with_capacity(w.div_ceil(4) * h.div_ceil(4));
    let n = (f * f) as f32;
    for (y, row) in out.chunks_mut(w).enumerate() {
        for (x, v) in row.iter_mut().enumerate() {
            let mut sum = 0u32;
            for dy in 0..f {
                for dx in 0..f {
                    let p = img.get_pixel(x as u32 * f + dx, y as u32 * f + dy).0;
                    sum += u32::from(p[0].min(p[1]).min(p[2]));
                }
            }
            *v = sum as f32 / n;
            if x % 4 == 0 && y % 4 == 0 {
                let p = img.get_pixel(x as u32 * f + f / 2, y as u32 * f + f / 2).0;
                colour.push(p.map(f32::from));
            }
        }
    }
    let Some(gain) = paper_gains(&colour) else {
        return out;
    };
    for (y, row) in out.chunks_mut(w).enumerate() {
        for (x, v) in row.iter_mut().enumerate() {
            let mut sum = 0.0f32;
            for dy in 0..f {
                for dx in 0..f {
                    let p = img.get_pixel(x as u32 * f + dx, y as u32 * f + dy).0;
                    sum += (0..3)
                        .map(|c| (f32::from(p[c]) * gain[c]).min(255.0))
                        .fold(f32::MAX, f32::min);
                }
            }
            *v = sum / n;
        }
    }
    out
}

/// How much to scale each channel so that the page's paper becomes neutral; `None` when the
/// page is not on coloured paper: its middle colour (the median of each channel) is neutral or
/// dark, or less than [`PAPER_SHARE`] of the page lies within [`PLAIN`] of it.
fn paper_gains(colour: &[[f32; 3]]) -> Option<[f32; 3]> {
    if colour.is_empty() {
        return None;
    }
    let paper: [f32; 3] = std::array::from_fn(|c| {
        let mut hist = [0usize; 256];
        for p in colour {
            hist[p[c].round().clamp(0.0, 255.0) as usize] += 1;
        }
        let (mut seen, half) = (0, colour.len() / 2);
        hist.iter()
            .position(|&k| {
                seen += k;
                seen > half
            })
            .unwrap_or(255) as f32
    });
    let (lo, hi) = (
        paper.iter().copied().fold(f32::MAX, f32::min),
        paper.iter().copied().fold(f32::MIN, f32::max),
    );
    if hi - lo < COLOURED_PAPER || hi < DARK_PAPER {
        return None;
    }
    let plain = colour
        .iter()
        .filter(|p| (0..3).all(|c| (p[c] - paper[c]).abs() <= PLAIN))
        .count();
    if (plain as f32) < PAPER_SHARE * colour.len() as f32 {
        return None;
    }
    Some(paper.map(|v| (hi / v.max(1.0)).min(MAX_GAIN)))
}

/// Nearest odd window size, at least 3.
fn odd(v: f32) -> usize {
    let n = v.round().max(3.0) as usize;
    n | 1
}

/// Largest value within a `k` × `k` window (shrunk at the borders).
fn max_filter(src: &[f32], w: usize, h: usize, k: usize) -> Vec<f32> {
    let r = k / 2;
    let mut tmp = vec![0.0f32; w * h];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        for x in 0..w {
            let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
            tmp[y * w + x] = row[a..=b].iter().copied().fold(f32::MIN, f32::max);
        }
    }
    let mut out = vec![0.0f32; w * h];
    for x in 0..w {
        for y in 0..h {
            let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
            out[y * w + x] = (a..=b).map(|yy| tmp[yy * w + x]).fold(f32::MIN, f32::max);
        }
    }
    out
}

/// Mean within a `k` × `k` window (shrunk at the borders).
fn box_mean(src: &[f32], w: usize, h: usize, k: usize) -> Vec<f32> {
    let r = k / 2;
    let mut tmp = vec![0.0f32; w * h];
    let mut prefix = vec![0.0f64; w.max(h) + 1];
    for y in 0..h {
        for x in 0..w {
            prefix[x + 1] = prefix[x] + f64::from(src[y * w + x]);
        }
        for x in 0..w {
            let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
            tmp[y * w + x] = ((prefix[b + 1] - prefix[a]) / (b - a + 1) as f64) as f32;
        }
    }
    let mut out = vec![0.0f32; w * h];
    for x in 0..w {
        for y in 0..h {
            prefix[y + 1] = prefix[y] + f64::from(tmp[y * w + x]);
        }
        for y in 0..h {
            let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
            out[y * w + x] = ((prefix[b + 1] - prefix[a]) / (b - a + 1) as f64) as f32;
        }
    }
    out
}

/// A connected group of mark pixels.
struct Mark {
    area: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    /// Largest darkness of its pixels.
    peak: f32,
}

/// Groups the pixels darker than [`MARK`] into 8-connected marks.
fn marks(diff: &[f32], w: usize, h: usize) -> Vec<Mark> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if seen[start] || diff[start] < MARK {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut m = Mark {
            area: 0,
            x0: usize::MAX,
            y0: usize::MAX,
            x1: 0,
            y1: 0,
            peak: 0.0,
        };
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            m.area += 1;
            m.x0 = m.x0.min(x);
            m.x1 = m.x1.max(x);
            m.y0 = m.y0.min(y);
            m.y1 = m.y1.max(y);
            m.peak = m.peak.max(diff[i]);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = ny * w + nx;
                    if !seen[j] && diff[j] >= MARK {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        out.push(m);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A synthetic scan drawn in millimetres.
    struct Scan {
        dpi: u16,
        img: RgbImage,
    }

    impl Scan {
        /// Paper that is not quite white: soft shading like a crumpled sheet and sensor noise.
        fn paper(dpi: u16, w_mm: f32, h_mm: f32) -> Scan {
            let k = f32::from(dpi) / 25.4;
            let (w, h) = ((w_mm * k) as u32, (h_mm * k) as u32);
            let mut seed = 12345u32;
            let img = RgbImage::from_fn(w, h, |x, y| {
                let (u, v) = (x as f32 / k, y as f32 / k);
                let shade =
                    6.0 * (u / 23.0).sin() * (v / 31.0).cos() + 4.0 * ((u + v) / 17.0).sin();
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let noise = ((seed >> 16) % 9) as f32 - 4.0;
                let g = (244.0 + shade + noise).clamp(0.0, 255.0) as u8;
                Rgb([g, g, g.saturating_add(3)])
            });
            Scan { dpi, img }
        }

        /// Darkens pixels inside the shape by `dark` (towards `tint` when given).
        fn paint(&mut self, dark: u8, tint: Option<[u8; 3]>, inside: impl Fn(f32, f32) -> bool) {
            let k = f32::from(self.dpi) / 25.4;
            for (x, y, p) in self.img.enumerate_pixels_mut() {
                if inside(x as f32 / k, y as f32 / k) {
                    let t = tint.unwrap_or([0, 0, 0]);
                    for c in 0..3 {
                        let from = f32::from(p.0[c]);
                        let to = f32::from(t[c]);
                        let a = f32::from(dark) / 255.0;
                        p.0[c] = (from + (to - from) * a) as u8;
                    }
                }
            }
        }

        fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, dark: u8) {
            self.paint(dark, None, |u, v| {
                u >= x && u < x + w && v >= y && v < y + h
            });
        }

        /// A line from (x0, y0) to (x1, y1), `t` mm thick.
        fn line(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32), t: f32, dark: u8) {
            let (dx, dy) = (x1 - x0, y1 - y0);
            let len2 = dx * dx + dy * dy;
            self.paint(dark, None, |u, v| {
                let s = (((u - x0) * dx + (v - y0) * dy) / len2).clamp(0.0, 1.0);
                let (px, py) = (x0 + s * dx - u, y0 + s * dy - v);
                px * px + py * py <= t * t / 4.0
            });
        }

        /// A row of letter-like shapes (an outlined box with a stem), `size` mm tall, from x.
        fn text(
            &mut self,
            x: f32,
            y: f32,
            size: f32,
            letters: usize,
            dark: u8,
            tint: Option<[u8; 3]>,
        ) {
            let stroke = size * 0.13;
            let wid = size * 0.6;
            self.paint(dark, tint, |u, v| {
                if v < y || v >= y + size || u < x {
                    return false;
                }
                let i = ((u - x) / (wid * 1.35)) as usize;
                let lx = (u - x) - i as f32 * wid * 1.35;
                if i >= letters || lx >= wid {
                    return false;
                }
                let ly = v - y;
                let bowl = ly > size * 0.35
                    && (lx < stroke
                        || lx > wid - stroke
                        || ly < size * 0.35 + stroke
                        || ly > size - stroke);
                let stem = i.is_multiple_of(3) && lx < stroke;
                bowl || stem
            });
        }

        /// Creases of a folded and crumpled sheet and the dark trailing edge of the paper
        /// (darkness as measured on a real crumpled back: creases 65–115, edge 170).
        fn crumple(&mut self, w: f32, h: f32) {
            self.line((5.0, h * 0.33), (w - 5.0, h * 0.335), 0.3, 95);
            self.line((5.0, h * 0.66), (w - 5.0, h * 0.655), 0.3, 95);
            for i in 0..8 {
                let x = 12.0 + i as f32 * (w - 30.0) / 8.0;
                let y = 20.0 + (i * 37 % 11) as f32 * (h - 40.0) / 11.0;
                self.line((x, y), (x + 9.0, y + 2.5), 0.2, 85);
            }
            self.line((4.0, h - 9.0), (w - 4.0, h - 8.5), 0.9, 165);
        }

        /// A punch hole centred at (cx, cy), `d` mm wide and `tall` mm long: the grey feeder shows
        /// through, the paper casts a dark shadow inside the upper rim. A torn hole has a ragged,
        /// wider shadow and a paper flap bent back below it.
        fn hole(&mut self, (cx, cy): (f32, f32), d: f32, tall: f32, torn: bool) {
            let (a, b) = (d / 2.0, tall / 2.0);
            let r = move |u: f32, v: f32| (((u - cx) / a).powi(2) + ((v - cy) / b).powi(2)).sqrt();
            self.paint(255, Some([226, 232, 236]), |u, v| r(u, v) <= 1.0);
            let rim = if torn { 0.32 } else { 0.18 };
            self.paint(170, None, |u, v| {
                let ragged = if torn {
                    0.08 * ((u - cx) * 5.0).sin()
                } else {
                    0.0
                };
                let q = r(u, v);
                v < cy + b * 0.2 && q <= 1.0 && q > 1.0 - rim - ragged
            });
            if torn {
                // the flap: a bent piece of paper with a shaded fold line
                self.paint(60, None, |u, v| {
                    v > cy + b
                        && v < cy + b + 3.0
                        && (u - cx).abs() < a * (1.0 - (v - cy - b) / 3.0)
                });
                self.line((cx - a, cy + b), (cx + a, cy + b + 0.3), 0.7, 160);
            }
        }

        /// Two punch holes 80 mm apart near the left edge of an A4 sheet.
        fn punch(&mut self, torn: bool) {
            for cy in [108.5, 188.5] {
                if torn {
                    self.hole((12.0, cy), 6.0, 9.5, true);
                } else {
                    self.hole((12.0, cy), 5.5, 5.5, false);
                }
            }
        }

        fn jpeg(&self) -> Vec<u8> {
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
                .encode_image(&self.img)
                .unwrap();
            out
        }

        fn ink(&self) -> Ink {
            let back = crate::page::decode(&self.jpeg()).unwrap();
            ink(&back, self.dpi)
        }
    }

    /// An A5 back side at 150 dpi with creases, shading and the paper edge.
    fn crumpled_back(dpi: u16) -> Scan {
        let mut s = Scan::paper(dpi, 148.0, 210.0);
        s.crumple(148.0, 210.0);
        s
    }

    #[test]
    fn shaded_crumpled_paper_with_creases_and_edge_is_blank() {
        for dpi in [150, 300] {
            let i = crumpled_back(dpi).ink();
            assert!(i.is_blank(), "{dpi} dpi: {i:?}");
            assert!(i.lines > 10.0, "creases and edge are seen as lines: {i:?}");
        }
    }

    #[test]
    fn stamp_ink_soaked_through_and_faint_shine_through_are_blank() {
        let mut s = crumpled_back(150);
        // the stamp on the front: dots soaked through, its text only faintly and mirrored
        for i in 0..8 {
            let y = 150.0 + i as f32 * 2.2;
            s.paint(170, Some([20, 40, 200]), |u, v| {
                (u - 40.0).powi(2) + (v - y).powi(2) < 0.09
            });
        }
        s.text(45.0, 165.0, 4.0, 10, 40, Some([40, 60, 220]));
        s.text(45.0, 158.0, 3.0, 8, 35, Some([220, 30, 30]));
        let i = s.ink();
        assert!(i.is_blank(), "{i:?}");
    }

    #[test]
    fn faint_shine_through_of_a_full_page_is_blank() {
        let mut s = crumpled_back(150);
        for row in 0..30 {
            s.text(15.0, 20.0 + row as f32 * 5.5, 2.6, 40, 45, None);
        }
        let i = s.ink();
        assert!(i.is_blank(), "{i:?}");
        assert!(i.faint > 50.0, "{i:?}");
    }

    #[test]
    fn one_short_line_of_text_is_not_blank() {
        for dpi in [150, 300, 600] {
            // A6 keeps the 600 dpi image small
            let mut s = Scan::paper(dpi, 105.0, 148.0);
            s.crumple(105.0, 148.0);
            s.text(60.0, 130.0, 2.0, 7, 230, None);
            let i = s.ink();
            assert!(!i.is_blank(), "{dpi} dpi: {i:?}");
        }
    }

    #[test]
    fn a_short_line_in_grey_or_coloured_print_is_not_blank() {
        let mut s = crumpled_back(150);
        s.text(20.0, 100.0, 2.2, 8, 150, None);
        assert!(!s.ink().is_blank(), "{:?}", s.ink());
        let mut s = crumpled_back(150);
        s.text(20.0, 100.0, 2.2, 8, 230, Some([30, 60, 230]));
        assert!(!s.ink().is_blank(), "{:?}", s.ink());
    }

    #[test]
    fn a_stamp_printed_on_this_side_is_content() {
        let mut s = crumpled_back(150);
        s.rect(40.0, 150.0, 40.0, 0.5, 200);
        s.rect(40.0, 165.0, 40.0, 0.5, 200);
        s.text(45.0, 156.0, 4.0, 9, 200, Some([30, 50, 200]));
        assert!(!s.ink().is_blank(), "{:?}", s.ink());
    }

    #[test]
    fn a_printed_page_is_not_blank() {
        let mut s = crumpled_back(150);
        for row in 0..25 {
            s.text(15.0, 20.0 + row as f32 * 6.5, 2.6, 38, 220, None);
        }
        assert!(s.ink().content > 500.0, "{:?}", s.ink());
    }

    #[test]
    fn an_uncropped_blank_card_on_the_feeder_is_blank() {
        // feeder background with a white card whose edge shows as a thin grey outline
        let mut s = Scan::paper(300, 221.0, 75.0);
        s.paint(255, Some([238, 238, 238]), |u, v| {
            !(60.0..=145.0).contains(&u) || !(10.0..=65.0).contains(&v)
        });
        for (a, b) in [
            ((60.0, 10.0), (145.0, 10.0)),
            ((145.0, 10.0), (145.0, 65.0)),
            ((145.0, 65.0), (60.0, 65.0)),
            ((60.0, 65.0), (60.0, 10.0)),
        ] {
            s.line(a, b, 0.25, 90);
        }
        let i = s.ink();
        assert!(i.is_blank(), "{i:?}");
    }

    #[test]
    fn a_dark_smooth_picture_is_not_blank() {
        let mut s = Scan::paper(150, 148.0, 210.0);
        s.paint(255, None, |u, v| {
            (20.0..120.0).contains(&u)
                && (30.0..110.0).contains(&v)
                && ((u + v) as u32).is_multiple_of(2)
        });
        s.paint(200, Some([60, 70, 90]), |u, v| {
            (20.0..120.0).contains(&u) && (30.0..110.0).contains(&v)
        });
        let i = s.ink();
        assert!(!i.is_blank(), "{i:?}");
        assert!(i.dark > 1000.0, "{i:?}");
    }

    /// An A4 back side with creases and the paper edge.
    fn a4_back(dpi: u16) -> Scan {
        let mut s = Scan::paper(dpi, 210.0, 297.0);
        s.crumple(210.0, 297.0);
        s
    }

    #[test]
    fn punch_holes_clean_or_torn_on_a_blank_back_are_blank() {
        for (dpi, torn) in [(150, false), (150, true), (300, false), (300, true)] {
            let mut s = a4_back(dpi);
            s.punch(torn);
            let i = s.ink();
            assert!(i.is_blank(), "{dpi} dpi, torn {torn}: {i:?}");
            assert!(i.edge > 5.0, "the holes are seen: {i:?}");
        }
    }

    #[test]
    fn punch_holes_with_a_short_text_line_or_page_number_are_not_blank() {
        for torn in [false, true] {
            let mut s = a4_back(150);
            s.punch(torn);
            s.text(60.0, 130.0, 2.0, 7, 230, None);
            assert!(!s.ink().is_blank(), "text line: {:?}", s.ink());
            // "Seite 2 von 3" at the foot of the page, 13 mm from its lower edge
            let mut s = a4_back(150);
            s.punch(torn);
            s.text(88.0, 282.0, 2.2, 10, 230, None);
            assert!(!s.ink().is_blank(), "page number: {:?}", s.ink());
            // a page number in the corner, inside the strip of the holes
            let mut s = a4_back(150);
            s.punch(torn);
            s.text(8.0, 282.0, 2.4, 6, 230, None);
            assert!(
                !s.ink().is_blank(),
                "page number in the corner: {:?}",
                s.ink()
            );
        }
    }

    #[test]
    fn a_pencil_note_or_signature_near_the_holes_is_not_blank() {
        // a few words in pencil in the margin next to the holes: letters of hole size, but many
        let mut s = a4_back(150);
        s.punch(false);
        s.paint(170, None, |u, v| {
            (0..12).any(|k| {
                let (cx, cy) = (7.0 + (k % 3) as f32 * 6.0, 130.0 + (k / 3) as f32 * 9.0);
                let r = (((u - cx) / 2.0).powi(2) + ((v - cy) / 3.0).powi(2)).sqrt();
                (r - 1.0).abs() < 0.12
            })
        });
        assert!(!s.ink().is_blank(), "pencil note: {:?}", s.ink());
        // a signature next to the holes: overlapping loops written in one stroke
        let mut s = a4_back(150);
        s.punch(false);
        s.paint(210, None, |u, v| {
            (0..8).any(|k| {
                let (cx, cy) = (8.0 + k as f32 * 3.5, 150.0);
                let r = (((u - cx) / 2.0).powi(2) + ((v - cy) / 4.0).powi(2)).sqrt();
                (r - 1.0).abs() < 0.1
            })
        });
        assert!(!s.ink().is_blank(), "signature: {:?}", s.ink());
    }

    #[test]
    fn printed_bars_and_edge_pieces_at_the_paper_edge_are_blank() {
        // uncut at the top: the feeder above the paper, a piece of the paper's dark top edge at
        // a corner, and short black bars printed at the side edge for the mailing machine
        let mut s = a4_back(150);
        s.punch(false);
        s.line((3.0, 4.0), (13.0, 4.2), 1.0, 210);
        s.line((197.0, 6.5), (207.0, 6.6), 1.1, 210);
        for k in 0..3 {
            s.rect(1.5, 40.0 + k as f32 * 4.0, 3.5, 1.6, 220);
        }
        let i = s.ink();
        assert!(i.is_blank(), "{i:?}");
        // the same bars away from the edge are content
        let mut s = a4_back(150);
        for k in 0..3 {
            s.rect(60.0, 40.0 + k as f32 * 4.0, 3.5, 1.6, 220);
        }
        assert!(!s.ink().is_blank(), "{:?}", s.ink());
    }

    /// The shaded, noisy paper of [`Scan::paper`] in colour `rgb` (its plain colour).
    fn coloured(dpi: u16, w_mm: f32, h_mm: f32, rgb: [f32; 3]) -> Scan {
        let mut s = Scan::paper(dpi, w_mm, h_mm);
        for p in s.img.pixels_mut() {
            for c in 0..3 {
                p.0[c] = (f32::from(p.0[c]) * rgb[c] / 244.0).min(255.0) as u8;
            }
        }
        s
    }

    /// Light cyan, yellow, pink and light green paper.
    const COLOURS: [[f32; 3]; 4] = [
        [160.0, 232.0, 238.0],
        [250.0, 236.0, 135.0],
        [250.0, 188.0, 208.0],
        [200.0, 235.0, 200.0],
    ];

    #[test]
    fn plain_coloured_paper_is_blank() {
        for rgb in COLOURS {
            for dpi in [150, 300] {
                let i = coloured(dpi, 76.0, 76.0, rgb).ink();
                assert!(i.is_blank(), "{rgb:?} {dpi} dpi: {i:?}");
            }
            let mut s = coloured(150, 148.0, 210.0, rgb);
            s.crumple(148.0, 210.0);
            assert!(s.ink().is_blank(), "{rgb:?} crumpled: {:?}", s.ink());
        }
    }

    #[test]
    fn writing_or_a_short_line_on_coloured_paper_is_not_blank() {
        for rgb in COLOURS {
            // a few words by hand in blue ballpoint on a sticky note
            let mut s = coloured(300, 76.0, 76.0, rgb);
            s.paint(220, Some([20, 40, 160]), |u, v| {
                (0..10).any(|k| {
                    let (cx, cy) = (15.0 + k as f32 * 3.5, 38.0);
                    let r = (((u - cx) / 2.0).powi(2) + ((v - cy) / 3.0).powi(2)).sqrt();
                    (r - 1.0).abs() < 0.12
                })
            });
            assert!(!s.ink().is_blank(), "{rgb:?} writing: {:?}", s.ink());
            // one short line of 8 pt print on a coloured form, in black and in grey
            for dark in [230, 150] {
                let mut s = coloured(150, 148.0, 210.0, rgb);
                s.text(20.0, 100.0, 2.2, 8, dark, None);
                assert!(!s.ink().is_blank(), "{rgb:?} print {dark}: {:?}", s.ink());
            }
        }
    }

    #[test]
    fn a_colourful_picture_is_not_blank() {
        // a photo of many colours over most of the page is not taken for coloured paper
        let mut s = Scan::paper(150, 148.0, 210.0);
        let k = 150.0 / 25.4;
        for (x, y, p) in s.img.enumerate_pixels_mut() {
            let (u, v) = (x as f32 / k, y as f32 / k);
            if (10.0..138.0).contains(&u) && (10.0..190.0).contains(&v) {
                let hue = |t: f32| (150.0 + 90.0 * t.sin()).clamp(0.0, 255.0) as u8;
                p.0 = [hue(u / 9.0), hue(v / 13.0 + 1.0), hue((u + v) / 17.0 + 2.0)];
            }
        }
        let i = s.ink();
        assert!(!i.is_blank(), "{i:?}");
    }

    #[test]
    fn neutral_paper_is_looked_at_as_before() {
        // white paper with a coloured header band: no colour balance, the band counts
        let mut s = crumpled_back(150);
        s.paint(255, Some([40, 90, 200]), |_, v| v < 30.0);
        assert_eq!(paper_gains_of(&s), None);
        assert!(!s.ink().is_blank(), "{:?}", s.ink());
    }

    /// [`paper_gains`] of a scan, sampled as [`shrink`] does at 150 dpi.
    fn paper_gains_of(s: &Scan) -> Option<[f32; 3]> {
        let colour: Vec<[f32; 3]> = s
            .img
            .pixels()
            .step_by(7)
            .map(|p| p.0.map(f32::from))
            .collect();
        paper_gains(&colour)
    }

    #[test]
    fn tiny_images_are_blank_and_broken_jpegs_an_error() {
        assert!(is_blank(&RgbImage::new(2, 2), 300));
        assert!(is_blank_jpeg(&[0xff, 0xd8, 1, 2], 300).is_err());
    }
}
