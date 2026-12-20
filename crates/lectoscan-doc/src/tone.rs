//! Colour, grey or black and white, page by page.
//!
//! The iX1600 always scans in colour. A profile can keep it ([`Mode::Color`]), make every page
//! grey or black and white, or let each page decide ([`Mode::Auto`], see [`judge`]): colour when
//! the page has a real coloured area, black and white when it is plain print on paper, grey
//! otherwise. When unsure it keeps more: colour before grey before black and white.
//!
//! [`judge`] looks at the page after it was cut and cleaned (see [`crate::clean`]), where the
//! paper is white already; on a page that was not cleaned the paper's own tint is taken out
//! first, so cream or grey recycled paper does not count as colour.
//!
//! 1. The paper colour: the mean of the lightest tenth of the page (in squares of [`BLOCK_MM`]).
//!    Clearly coloured paper (a sticky note, a coloured form) keeps the page in colour. Otherwise
//!    each channel is scaled so the paper becomes neutral.
//! 2. Colour: the page in squares of [`BLOCK_MM`], each its mean colour. Averaging cancels the
//!    colour fringes at the edges of black print (the scanner's three colour lines never meet
//!    exactly, and JPEG blurs colour) and the colour noise of the paper. A square counts as
//!    coloured when its largest minus smallest channel reaches [`CHROMA`] and at least two of its
//!    four neighbours are coloured too (a lone speck does not count). Coloured squares covering
//!    [`COLOUR_MM2`] or more (a logo, a stamp, a photo, a highlighter line) make the page colour.
//! 3. Grey: the page in squares of [`CELL_MM`]. Print on paper has mid-tones only at the edges of
//!    its strokes; a photo, a grey logo or a shaded box is mid-tone all over. Squares at least
//!    [`MID_SHARE`] mid-tone, together [`GREY_MM2`] or more, make the page grey; so does a page
//!    that is less than [`LIGHT_SHARE`] light (mostly dark, no paper to speak of).
//! 4. Everything else is plain print on paper: black and white.
//!
//! Black and white pages are made with a local threshold after Sauvola ([`binarize`]): each pixel
//! is compared with the mean and spread around it within [`WINDOW_MM`], so pencil and light
//! print next to white paper stay, while a flat light area stays white. In the PDF the 1-bit
//! image is stored as CCITT Group 4 ([`ccitt_g4`], the compression of fax machines), a small
//! fraction of a JPEG of the same page.

use image::{GrayImage, RgbImage};

/// What a profile asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Colour, as scanned.
    #[default]
    Color,
    /// Every page grey.
    Gray,
    /// Each page colour, grey or black and white (see [`judge`]).
    Auto,
    /// Every page black and white.
    BlackWhite,
}

/// What a page becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Color,
    Gray,
    BlackWhite,
}

impl Tone {
    /// A short English name for the log.
    pub fn name(self) -> &'static str {
        match self {
            Tone::Color => "colour",
            Tone::Gray => "grey",
            Tone::BlackWhite => "BW",
        }
    }
}

impl Mode {
    /// The tone of the page `img` (scanned at `dpi`) in this mode; only [`Mode::Auto`] looks at
    /// the page.
    pub fn tone(self, img: &RgbImage, dpi: u16) -> Tone {
        match self {
            Mode::Color => Tone::Color,
            Mode::Gray => Tone::Gray,
            Mode::BlackWhite => Tone::BlackWhite,
            Mode::Auto => judge(img, dpi),
        }
    }
}

/// Colour is judged in squares this size (0.35 mm: 4 pixels at 300 dpi): wider than the colour
/// fringe at an edge of black print, narrower than a pen stroke.
pub const BLOCK_MM: f32 = 0.35;
/// The paper colour is the mean of this share (percent) of the squares, the lightest ones.
const PAPER_PERCENT: usize = 10;
/// Paper darker than this (luminance 0..255) is not paper (a photo all over, dark paper): its
/// colour is not taken out.
const MIN_PAPER: f32 = 160.0;
/// Paper whose largest minus smallest channel is at least this is coloured paper (as in
/// [`crate::clean`]: cream and grey recycled paper measured 10-35, a light sticky note 80).
const COLOURED_PAPER: f32 = 50.0;
/// The paper's colour is taken out by scaling each channel at most this much.
const MAX_GAIN: f32 = 1.5;
/// A square is coloured from this largest minus smallest channel (0..255) on: faded red stamp
/// ink reaches about 80, a yellow highlighter 130, blue ballpoint half filling a square 45; the
/// fringes of black print, averaged over a square, stay below 25.
pub const CHROMA: f32 = 40.0;
/// …and the mean of it and its eight neighbours (about 1 mm) at least this: real colour keeps
/// its hue over a millimetre, the red and cyan fringes on the two sides of a black stroke cancel
/// out.
pub const AROUND_CHROMA: f32 = 25.0;
/// …and at least this share of how dark it is (255 minus its luminance): ink keeps its own
/// share however thin it lies on the paper (blue ballpoint 0.6, a red stamp 0.9, a highlighter
/// far more), what is left of the fringes of black print stays below 0.35.
pub const HUE_SHARE: f32 = 0.4;
/// Coloured squares covering this much (mm²) make a page colour: a small logo or a stamp has
/// hundreds; a few coloured specks stay below.
pub const COLOUR_MM2: f32 = 12.0;
/// Grey areas are judged in squares this size.
const CELL_MM: f32 = 1.0;
/// Mid-tones: luminance (paper 255) from this…
const MID_LOW: u8 = 72;
/// …up to this. Lighter is paper or a light tint (lost in black and white, but nothing that
/// carries content on its own), darker is ink.
const MID_HIGH: u8 = 210;
/// A square at least this share mid-tone is a grey area (photo, grey logo, shaded box); print
/// stays far below, its mid-tones are only the edges of strokes.
const MID_SHARE: f32 = 0.5;
/// Grey areas covering this much (mm²) make a page grey: a passport photo has 1500, a small
/// grey logo 100.
pub const GREY_MM2: f32 = 100.0;
/// A page less than this share light (above [`MID_HIGH`]) is no plain print on paper.
const LIGHT_SHARE: f32 = 0.5;

/// Whether the page `img` (scanned at `dpi`, cut and cleaned) is colour, grey or black and white;
/// see the module description.
pub fn judge(img: &RgbImage, dpi: u16) -> Tone {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return Tone::Gray;
    }
    let px_mm = f32::from(dpi.max(1)) / 25.4;
    let block = ((BLOCK_MM * px_mm).round() as usize).max(1);
    let means = block_means(img, block);
    let (bw, bh) = (w.div_ceil(block), h.div_ceil(block));

    // 1. the paper
    let paper = paper_colour(&means);
    let gain = if luma(paper) >= MIN_PAPER {
        if spread(paper) >= COLOURED_PAPER {
            return Tone::Color;
        }
        paper.map(|c| (255.0 / c.max(1.0)).clamp(1.0, MAX_GAIN))
    } else {
        [1.0; 3]
    };

    // 2. coloured squares
    let balanced: Vec<[f32; 3]> = means
        .iter()
        .map(|m| std::array::from_fn(|c| (m[c] * gain[c]).min(255.0)))
        .collect();
    let around = mean_3x3(&balanced, bw, bh);
    let coloured: Vec<bool> = balanced
        .iter()
        .zip(&around)
        .map(|(m, a)| {
            spread(*m) >= CHROMA
                && spread(*a) >= AROUND_CHROMA
                && spread(*a) >= HUE_SHARE * (255.0 - luma(*a))
        })
        .collect();
    // squares that are part of a coloured 2 x 2: colour at least 0.7 mm across (a fringe or a
    // speck is narrower)
    let mut wide = vec![false; bw * bh];
    for y in 1..bh {
        for x in 1..bw {
            let corners = [
                (y - 1) * bw + x - 1,
                (y - 1) * bw + x,
                y * bw + x - 1,
                y * bw + x,
            ];
            if corners.iter().all(|&i| coloured[i]) {
                for i in corners {
                    wide[i] = true;
                }
            }
        }
    }
    let count = wide.iter().filter(|&&c| c).count();
    let block_mm = block as f32 / px_mm;
    if count as f32 * block_mm * block_mm >= COLOUR_MM2 {
        return Tone::Color;
    }

    // 3. grey areas, and how much of the page is light
    let cell = ((CELL_MM * px_mm).round() as usize).max(1);
    let (cw, ch) = (w.div_ceil(cell), h.div_ceil(cell));
    // luminance of each channel value after taking out the paper colour
    let lut: [[f32; 256]; 3] = std::array::from_fn(|c| {
        let weight = [0.299, 0.587, 0.114][c];
        std::array::from_fn(|v| (v as f32 * gain[c]).min(255.0) * weight)
    });
    let mut mid = vec![0u32; cw * ch];
    let mut light = 0usize;
    for (y, row) in img.as_raw().chunks_exact(w * 3).enumerate() {
        let cy = y / cell;
        for (cx, px) in row.chunks(3 * cell).enumerate() {
            let mut n = 0;
            for p in px.as_chunks::<3>().0 {
                let l = (lut[0][usize::from(p[0])]
                    + lut[1][usize::from(p[1])]
                    + lut[2][usize::from(p[2])])
                .round() as u8;
                if l > MID_HIGH {
                    light += 1;
                } else if l >= MID_LOW {
                    n += 1;
                }
            }
            mid[cy * cw + cx] += n;
        }
    }
    let grey_cells = mid
        .iter()
        .enumerate()
        .filter(|&(i, &n)| {
            let (cx, cy) = (i % cw, i / cw);
            let cells_w = cell.min(w - cx * cell);
            let cells_h = cell.min(h - cy * cell);
            n as f32 >= MID_SHARE * (cells_w * cells_h) as f32
        })
        .count();
    let cell_mm = cell as f32 / px_mm;
    if grey_cells as f32 * cell_mm * cell_mm >= GREY_MM2 {
        return Tone::Gray;
    }
    if (light as f32) < LIGHT_SHARE * (w * h) as f32 {
        return Tone::Gray;
    }
    Tone::BlackWhite
}

/// "Sharper text": the edges of print are sharpened by an unsharp mask of this radius (sigma, mm;
/// under two pixels at 300 dpi, about the width of a stroke of 8 pt text)…
const SHARP_SIGMA_MM: f32 = 0.15;
/// …this strong (the difference to the blurred page is added this many times)…
const SHARP_AMOUNT: f32 = 0.8;
/// …where it is at least this large (0..255): the paper's noise is not sharpened.
const SHARP_THRESHOLD: f32 = 2.0;
/// Then ink gets darker by a slight curve: luminance `l` below [`CURVE_TOP`] loses up to this
/// share of `l * (CURVE_TOP - l) / CURVE_TOP` (grey 115 becomes about 101, black and paper stay).
const CURVE: f32 = 0.25;
/// Paper (luminance from this on) keeps its tone.
const CURVE_TOP: f32 = 230.0;
/// Pictures are looked for in squares this size (mm)…
const PICTURE_CELL_MM: f32 = 3.0;
/// …that are less than this share light (above [`MID_HIGH`]): print of any colour, also soft or
/// grey, leaves far more of a square paper.
const PICTURE_LIGHT: f32 = 0.3;

/// Makes the print on a text page sharper and a little darker (the profile's "Sharper text"):
/// an unsharp mask on the luminance and a slight curve that darkens ink and keeps the paper.
/// Pictures stay as they are: squares of [`PICTURE_CELL_MM`] with little paper
/// ([`PICTURE_LIGHT`]), and those next to them, are left out. Gives whether anything changed.
pub fn sharpen_text(img: &mut RgbImage, dpi: u16) -> bool {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w < 3 || h < 3 {
        return false;
    }
    let px_mm = f32::from(dpi.max(1)) / 25.4;
    let lum: Vec<f32> = img
        .as_raw()
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| luma([f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]))
        .collect();

    // pictures: squares with little paper, and their neighbours (print, also grey or soft,
    // leaves most of a square paper; a photo or a dark area does not)
    let cell = ((PICTURE_CELL_MM * px_mm).round() as usize).max(1);
    let (cw, ch) = (w.div_ceil(cell), h.div_ceil(cell));
    let mut counts = vec![(0u32, 0u32); cw * ch];
    for (i, &l) in lum.iter().enumerate() {
        let c = &mut counts[(i / w / cell) * cw + (i % w) / cell];
        c.0 += u32::from(l > f32::from(MID_HIGH));
        c.1 += 1;
    }
    let grey: Vec<bool> = counts
        .iter()
        .map(|&(light, n)| (light as f32) < PICTURE_LIGHT * n as f32)
        .collect();
    let picture: Vec<bool> = (0..cw * ch)
        .map(|i| {
            let (cx, cy) = (i % cw, i / cw);
            (cy.saturating_sub(1)..=(cy + 1).min(ch - 1))
                .any(|y| (cx.saturating_sub(1)..=(cx + 1).min(cw - 1)).any(|x| grey[y * cw + x]))
        })
        .collect();
    if picture.iter().all(|&p| p) {
        return false;
    }

    // the luminance blurred (Gaussian, rows then columns)
    let sigma = (SHARP_SIGMA_MM * px_mm).max(0.5);
    let r = (3.0 * sigma).ceil() as usize;
    let kernel: Vec<f32> = {
        let k: Vec<f32> = (0..=2 * r)
            .map(|i| (-((i as f32 - r as f32).powi(2)) / (2.0 * sigma * sigma)).exp())
            .collect();
        let sum: f32 = k.iter().sum();
        k.iter().map(|v| v / sum).collect()
    };
    let blur_line = |src: &[f32], step: usize, len: usize, out: &mut [f32]| {
        for i in 0..len {
            let mut v = 0.0;
            for (j, k) in kernel.iter().enumerate() {
                let at = (i + j).saturating_sub(r).min(len - 1);
                v += k * src[at * step];
            }
            out[i * step] = v;
        }
    };
    let mut rows = vec![0.0f32; w * h];
    for y in 0..h {
        blur_line(
            &lum[y * w..(y + 1) * w],
            1,
            w,
            &mut rows[y * w..(y + 1) * w],
        );
    }
    let mut blur = vec![0.0f32; w * h];
    for x in 0..w {
        blur_line(&rows[x..], w, h, &mut blur[x..]);
    }

    let mut changed = false;
    for (i, p) in img.as_mut().as_chunks_mut::<3>().0.iter_mut().enumerate() {
        if picture[(i / w / cell) * cw + (i % w) / cell] {
            continue;
        }
        let l = lum[i];
        let d = l - blur[i];
        let s = if d.abs() < SHARP_THRESHOLD {
            l
        } else {
            (l + SHARP_AMOUNT * d).clamp(0.0, 255.0)
        };
        let out = s - CURVE * s * (CURVE_TOP - s).max(0.0) / CURVE_TOP;
        let delta = out - l;
        if delta.abs() < 0.5 {
            continue;
        }
        for v in p.iter_mut() {
            *v = (f32::from(*v) + delta).round().clamp(0.0, 255.0) as u8;
        }
        changed = true;
    }
    changed
}

/// Mean colour of each `block` × `block` square, row by row (smaller at the right and bottom).
fn block_means(img: &RgbImage, block: usize) -> Vec<[f32; 3]> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let (bw, bh) = (w.div_ceil(block), h.div_ceil(block));
    let mut sums = vec![[0u32; 4]; bw * bh];
    for (y, row) in img.as_raw().chunks_exact(w * 3).enumerate() {
        let line = &mut sums[(y / block) * bw..(y / block + 1) * bw];
        for (s, px) in line.iter_mut().zip(row.chunks(3 * block)) {
            for p in px.as_chunks::<3>().0 {
                s[0] += u32::from(p[0]);
                s[1] += u32::from(p[1]);
                s[2] += u32::from(p[2]);
                s[3] += 1;
            }
        }
    }
    sums.iter()
        .map(|s| {
            let n = s[3].max(1) as f32;
            [s[0] as f32 / n, s[1] as f32 / n, s[2] as f32 / n]
        })
        .collect()
}

/// The mean of each square and its eight neighbours (fewer at the edges).
fn mean_3x3(v: &[[f32; 3]], w: usize, h: usize) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0f32; 3];
            let mut n = 0.0f32;
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let p = v[yy * w + xx];
                    sum = std::array::from_fn(|c| sum[c] + p[c]);
                    n += 1.0;
                }
            }
            out[y * w + x] = sum.map(|s| s / n);
        }
    }
    out
}

/// The paper's colour: the mean of the lightest [`PAPER_PERCENT`] of the squares.
fn paper_colour(means: &[[f32; 3]]) -> [f32; 3] {
    let mut hist = [0usize; 256];
    for m in means {
        hist[luma(*m).round().clamp(0.0, 255.0) as usize] += 1;
    }
    let want = (means.len() * PAPER_PERCENT / 100).max(1);
    let mut seen = 0;
    let mut level = 0usize;
    for l in (0..256).rev() {
        seen += hist[l];
        if seen >= want {
            level = l;
            break;
        }
    }
    let mut sum = [0.0f64; 3];
    let mut n = 0usize;
    for m in means {
        if luma(*m).round() as usize >= level {
            for c in 0..3 {
                sum[c] += f64::from(m[c]);
            }
            n += 1;
        }
    }
    let n = n.max(1) as f64;
    sum.map(|s| (s / n) as f32)
}

fn luma(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// Largest minus smallest channel.
fn spread(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// A black and white image: one bit per pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bilevel {
    pub width: u32,
    pub height: u32,
    /// Rows of `(width + 7) / 8` bytes, the first pixel in the highest bit; 1 is black.
    pub bits: Vec<u8>,
}

impl Bilevel {
    /// An all-white image.
    pub fn new(width: u32, height: u32) -> Bilevel {
        Bilevel {
            width,
            height,
            bits: vec![0; Bilevel::stride_of(width) * height as usize],
        }
    }

    fn stride_of(width: u32) -> usize {
        (width as usize).div_ceil(8)
    }

    /// Bytes per row.
    pub fn stride(&self) -> usize {
        Bilevel::stride_of(self.width)
    }

    /// Whether the pixel at (`x`, `y`) is black.
    pub fn black(&self, x: u32, y: u32) -> bool {
        let i = y as usize * self.stride() + x as usize / 8;
        self.bits[i] & (0x80 >> (x % 8)) != 0
    }

    /// Makes the pixel at (`x`, `y`) black.
    pub fn set_black(&mut self, x: u32, y: u32) {
        let i = y as usize * self.stride() + x as usize / 8;
        self.bits[i] |= 0x80 >> (x % 8);
    }

    /// How many pixels are black.
    pub fn black_count(&self) -> usize {
        self.bits.iter().map(|b| b.count_ones() as usize).sum()
    }
}

/// The local threshold looks this far around each pixel (a square this wide): wider than a
/// stroke of print, narrow enough to follow a pencil line on white paper.
pub const WINDOW_MM: f32 = 2.5;
/// Sauvola's `k`: how far below the local mean a pixel must be where the area is flat. 0.2 keeps
/// light pencil (about 190 next to white paper) and makes flat paper white even with some noise.
const SAUVOLA_K: f64 = 0.2;
/// Sauvola's `R`: the largest spread of grey values to expect.
const SAUVOLA_R: f64 = 128.0;
/// Pixels this dark are black wherever they are (inside a large black area the local threshold
/// alone would leave pale holes).
const ALWAYS_BLACK: u8 = 80;

/// The page `gray` (scanned at `dpi`) in black and white, with Sauvola's local threshold (see
/// the module description).
pub fn binarize(gray: &GrayImage, dpi: u16) -> Bilevel {
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    let mut out = Bilevel::new(gray.width(), gray.height());
    if w == 0 || h == 0 {
        return out;
    }
    let px_mm = f64::from(dpi.max(1)) / 25.4;
    let r = ((f64::from(WINDOW_MM) * px_mm / 2.0).round() as usize).max(1);
    let raw = gray.as_raw();
    let row = |y: usize| &raw[y * w..(y + 1) * w];
    // sums of the values and their squares over the window's rows, per column
    let mut col = vec![0u32; w];
    let mut col_sq = vec![0u32; w];
    let add = |col: &mut [u32], col_sq: &mut [u32], y: usize, sign: bool| {
        for ((c, q), &v) in col.iter_mut().zip(col_sq.iter_mut()).zip(row(y)) {
            let v = u32::from(v);
            if sign {
                *c += v;
                *q += v * v;
            } else {
                *c -= v;
                *q -= v * v;
            }
        }
    };
    for y in 0..=r.min(h - 1) {
        add(&mut col, &mut col_sq, y, true);
    }
    for y in 0..h {
        if y > 0 {
            if y + r < h {
                add(&mut col, &mut col_sq, y + r, true);
            }
            if y > r {
                add(&mut col, &mut col_sq, y - r - 1, false);
            }
        }
        let rows = ((y + r).min(h - 1) - y.saturating_sub(r) + 1) as u64;
        let (mut s, mut q) = (0u64, 0u64);
        for x in 0..=r.min(w - 1) {
            s += u64::from(col[x]);
            q += u64::from(col_sq[x]);
        }
        let line = row(y);
        for x in 0..w {
            if x > 0 {
                if x + r < w {
                    s += u64::from(col[x + r]);
                    q += u64::from(col_sq[x + r]);
                }
                if x > r {
                    s -= u64::from(col[x - r - 1]);
                    q -= u64::from(col_sq[x - r - 1]);
                }
            }
            let v = line[x];
            if v <= ALWAYS_BLACK {
                out.set_black(x as u32, y as u32);
                continue;
            }
            let n = (rows * ((x + r).min(w - 1) - x.saturating_sub(r) + 1) as u64) as f64;
            let mean = s as f64 / n;
            let sd = (q as f64 / n - mean * mean).max(0.0).sqrt();
            let t = mean * (1.0 + SAUVOLA_K * (sd / SAUVOLA_R - 1.0));
            if f64::from(v) < t {
                out.set_black(x as u32, y as u32);
            }
        }
    }
    out
}

/// `img` as CCITT Group 4 data (ITU-T T.6, ending with the end-of-block code), as a PDF's
/// `/CCITTFaxDecode` filter reads it with `/K -1`: black pixels as black runs, so the default
/// `/BlackIs1 false` shows them black.
pub fn ccitt_g4(img: &Bilevel) -> Vec<u8> {
    use fax::{Color, VecWriter, encoder::Encoder};
    let mut enc = Encoder::new(VecWriter::with_capacity(img.bits.len()));
    for y in 0..img.height {
        let pels = (0..img.width).map(|x| {
            if img.black(x, y) {
                Color::Black
            } else {
                Color::White
            }
        });
        let Ok(()) = enc.encode_line(pels, img.width);
    }
    let Ok(writer) = enc.finish();
    writer.finish()
}

/// CCITT Group 4 data of a `width` × `height` image back to its pixels; `None` if it cannot be
/// read. For checks: the writer never needs it.
pub fn decode_g4(data: &[u8], width: u32, height: u32) -> Option<Bilevel> {
    let mut out = Bilevel::new(width, height);
    let mut y = 0u32;
    fax::decoder::decode_g4(data.iter().copied(), width, Some(height), |changes| {
        if y < height {
            for (x, c) in fax::decoder::pels(changes, width).enumerate() {
                if c == fax::Color::Black {
                    out.set_black(x as u32, y);
                }
            }
        }
        y += 1;
    })?;
    (y == height).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Luma, Rgb};

    const DPI: u16 = 300;

    fn mm(v: f32) -> u32 {
        (v * f32::from(DPI) / 25.4).round() as u32
    }

    /// A small page (60 x 40 mm) of white paper with rows of black "words".
    fn print(paper: [u8; 3]) -> RgbImage {
        RgbImage::from_fn(mm(60.0), mm(40.0), |x, y| {
            let line = (y / 12) % 3 == 1 && y > 30 && y < mm(36.0);
            let word = (x / 40) % 4 != 3 && x % 5 != 0 && x > 30 && x < mm(56.0);
            if line && word {
                Rgb([20, 20, 24])
            } else {
                Rgb(paper)
            }
        })
    }

    #[test]
    fn plain_print_is_black_and_white_also_on_cream_paper() {
        assert_eq!(judge(&print([255, 255, 255]), DPI), Tone::BlackWhite);
        assert_eq!(judge(&print([242, 235, 213]), DPI), Tone::BlackWhite);
    }

    #[test]
    fn coloured_paper_stays_colour() {
        assert_eq!(judge(&print([255, 240, 170]), DPI), Tone::Color);
    }

    #[test]
    fn colour_fringes_at_black_print_are_no_colour() {
        // every stroke gets a red fringe on its left and a cyan one on its right, one pixel wide
        let mut img = print([255, 255, 255]);
        let plain = img.clone();
        for y in 0..img.height() {
            for x in 1..img.width() - 1 {
                let here = plain.get_pixel(x, y)[0] < 100;
                if !here && plain.get_pixel(x + 1, y)[0] < 100 {
                    img.put_pixel(x, y, Rgb([230, 120, 120]));
                }
                if !here && plain.get_pixel(x - 1, y)[0] < 100 {
                    img.put_pixel(x, y, Rgb([120, 220, 230]));
                }
            }
        }
        assert_eq!(judge(&img, DPI), Tone::BlackWhite);
    }

    #[test]
    fn a_small_red_stamp_makes_colour_a_speck_does_not() {
        let mut img = print([255, 255, 255]);
        let (x0, y0) = (mm(40.0), mm(25.0));
        // a ring of 8 mm with 0.6 mm thick red line
        let (r_out, r_in) = (mm(4.0) as i32, mm(3.4) as i32);
        for dy in -r_out..=r_out {
            for dx in -r_out..=r_out {
                let d = dx * dx + dy * dy;
                if d <= r_out * r_out && d >= r_in * r_in {
                    img.put_pixel(
                        (x0 as i32 + dx) as u32,
                        (y0 as i32 + dy) as u32,
                        Rgb([200, 40, 50]),
                    );
                }
            }
        }
        assert_eq!(judge(&img, DPI), Tone::Color);

        let mut speck = print([255, 255, 255]);
        for y in 0..mm(1.5) {
            for x in 0..mm(1.5) {
                speck.put_pixel(x0 + x, y0 + y, Rgb([200, 40, 50]));
            }
        }
        assert_eq!(judge(&speck, DPI), Tone::BlackWhite);
    }

    #[test]
    fn a_grey_picture_makes_grey() {
        let mut img = print([255, 255, 255]);
        // a 15 x 15 mm grey gradient
        for y in 0..mm(15.0) {
            for x in 0..mm(15.0) {
                let v = 90 + (x * 100 / mm(15.0)) as u8;
                img.put_pixel(mm(40.0) + x, mm(2.0) + y, Rgb([v, v, v]));
            }
        }
        assert_eq!(judge(&img, DPI), Tone::Gray);
    }

    #[test]
    fn a_dark_page_is_not_black_and_white() {
        let img = RgbImage::from_pixel(mm(30.0), mm(30.0), Rgb([30, 30, 30]));
        assert_eq!(judge(&img, DPI), Tone::Gray);
    }

    #[test]
    fn fixed_modes_do_not_look() {
        let img = print([255, 240, 170]);
        assert_eq!(Mode::Gray.tone(&img, DPI), Tone::Gray);
        assert_eq!(Mode::BlackWhite.tone(&img, DPI), Tone::BlackWhite);
        assert_eq!(Mode::Color.tone(&img, DPI), Tone::Color);
        assert_eq!(Mode::Auto.tone(&img, DPI), Tone::Color);
    }

    #[test]
    fn light_marks_stay_and_flat_areas_go() {
        // white paper, a light pencil line (190), a flat light tint (232) and a black block
        let g = GrayImage::from_fn(mm(40.0), mm(20.0), |x, y| {
            let v = if (100..104).contains(&y) && x < mm(15.0) {
                190
            } else if x > mm(20.0) && y < mm(10.0) {
                232
            } else if x > mm(25.0) && y > mm(12.0) {
                30
            } else {
                255
            };
            Luma([v])
        });
        let b = binarize(&g, DPI);
        assert!(b.black(50, 101) && b.black(150, 102), "pencil kept");
        assert!(!b.black(50, 90) && !b.black(50, 115), "paper stays white");
        // the middle of the tint, away from its edges
        assert!(!b.black(mm(30.0), mm(5.0)), "a flat tint becomes white");
        // the middle of the black block, also far from the light around it
        assert!(b.black(mm(33.0), mm(16.0)) && b.black(mm(26.0), mm(19.0)));
    }

    #[test]
    fn group_4_reads_back_to_the_same_pixels() {
        // odd width, lines starting and ending black, runs of every length, an empty line
        let (w, h) = (1237u32, 97u32);
        let mut b = Bilevel::new(w, h);
        let mut seed = 7u64;
        for y in 0..h {
            if y == 50 {
                continue;
            }
            let mut x = 0;
            let mut black = y % 3 == 0;
            while x < w {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let run = 1 + ((seed >> 33) % if y % 7 == 0 { 3000 } else { 90 }) as u32;
                if black {
                    for xx in x..(x + run).min(w) {
                        b.set_black(xx, y);
                    }
                }
                x += run;
                black = !black;
            }
        }
        b.set_black(w - 1, 10);
        let data = ccitt_g4(&b);
        assert!(data.len() < b.bits.len());
        assert_eq!(decode_g4(&data, w, h).as_ref(), Some(&b));
        let white = Bilevel::new(w, h);
        assert_eq!(decode_g4(&ccitt_g4(&white), w, h), Some(white));
    }
}
