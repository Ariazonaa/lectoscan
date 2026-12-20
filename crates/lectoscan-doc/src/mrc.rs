//! Smaller PDFs: quality levels and mixed raster content (MRC, "high compression").
//!
//! [`Quality`] is the profile's file size, from smallest to highest, like ScanSnap Home's
//! compression levels 5 to 1. "Normal" is what Lectoscan always wrote: the scanner's JPEG as it
//! is, a changed page at [`crate::crop::QUALITY`] and a grey page at [`crate::page::GRAY_QUALITY`].
//! "High" and "highest" encode changed pages with a higher JPEG quality when they are prepared
//! (the scanner's own JPEG cannot get better), "small" and "smallest" encode each colour and grey
//! page again for the PDF with a lower JPEG quality (the page in the window and the text
//! recognition keep the normal quality).
//!
//! With high compression ([`Compression::mrc`]) a colour or grey page that is mostly print on
//! paper is split into three layers, as DjVu and the MRC model of ITU-T T.44 do:
//!
//! 1. a **mask** at full resolution: one bit per pixel, set where there is text or line art. It
//!    is the black and white page of [`crate::tone::binarize`], stored as CCITT Group 4 like a
//!    black and white page (no maintained JBIG2 encoder in pure Rust exists).
//! 2. a **foreground** at [`FG_DPI`]: the colour of the text, each square the mean of the masked
//!    pixels in and around it (dark ones weigh more, so the soft edges of strokes do not pale the
//!    colour); squares without text take the colour of the squares around them, so the image
//!    stays flat.
//! 3. a **background** at a low resolution ([`Quality::background`]): the page without the text
//!    (the masked pixels and a seam around them are left out and filled from around), with the
//!    noise on blank paper taken out, as a JPEG with strong compression.
//!
//! Foreground and background are each stored as JPEG or as Flate, whichever is smaller (see
//! [`Filter`]).
//!
//! The PDF draws the background, then the foreground with the mask as its soft mask (`/SMask`),
//! so the text keeps the full resolution of the mask in the colours of the foreground. Pages that
//! are mostly picture ([`MAX_PICTURE`], see [`crate::kind::picture_share`]) or mostly dark
//! ([`MAX_INK`]) stay one JPEG, and so does any page whose layers would not be smaller than its
//! JPEG.

use image::{GrayImage, Luma, Rgb, RgbImage};

use crate::page::PageError;
use crate::tone::{Bilevel, binarize, ccitt_g4};

/// How large the PDF may get: the JPEG quality of the pages and of the background with high
/// compression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Quality {
    Smallest,
    Small,
    /// As Lectoscan always wrote its PDFs.
    #[default]
    Normal,
    High,
    Highest,
}

impl Quality {
    /// JPEG quality for a colour page that was changed (cut, cleaned, straightened).
    pub fn colour_quality(self) -> u8 {
        match self {
            Quality::High => 92,
            Quality::Highest => 97,
            _ => crate::crop::QUALITY,
        }
    }

    /// JPEG quality for a grey page (and the grey image of a black and white page).
    pub fn gray_quality(self) -> u8 {
        match self {
            Quality::High => 88,
            Quality::Highest => 95,
            _ => crate::page::GRAY_QUALITY,
        }
    }

    /// JPEG quality a colour or grey page is encoded with again for the PDF; `None`: it goes in
    /// as it is.
    pub fn pdf_quality(self) -> Option<u8> {
        match self {
            Quality::Smallest => Some(40),
            Quality::Small => Some(55),
            _ => None,
        }
    }

    /// Resolution (dpi) and JPEG quality of the background with high compression.
    pub fn background(self) -> (u16, u8) {
        match self {
            Quality::Smallest => (50, 30),
            Quality::Small => (75, 35),
            Quality::Normal => (100, 40),
            Quality::High => (150, 55),
            Quality::Highest => (150, 75),
        }
    }
}

/// How a profile's pages go into the PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Compression {
    pub quality: Quality,
    /// High compression: pages that are mostly print as three layers (see the module
    /// description).
    pub mrc: bool,
}

/// The foreground's resolution (dpi): the colour of text changes little within a millimetre.
pub const FG_DPI: u16 = 50;
/// JPEG quality of the foreground: flat colours.
const FG_QUALITY: u8 = 50;
/// A page with more picture than this share (see [`crate::kind::picture_share`]) stays one
/// JPEG: a photo is no print on paper. A letter with a logo or a small photo stays below.
pub const MAX_PICTURE: f32 = 0.25;
/// A page with more than this share of masked pixels stays one JPEG: dark all over, the mask
/// would be large and the layers no gain. A dense page of small print has about 0.08.
pub const MAX_INK: f32 = 0.3;

/// A page as three layers (see the module description).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mrc {
    /// The mask: CCITT Group 4 data of the page's `width` × `height` pixels; black (set) is
    /// text.
    pub mask: Vec<u8>,
    /// The text colours.
    pub foreground: Layer,
    /// The page without its text.
    pub background: Layer,
}

/// The foreground or the background of a page with layers: an image of its own size, stretched
/// over the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// One grey component per pixel; else RGB.
    pub grey: bool,
    /// How `data` is compressed.
    pub filter: Filter,
}

/// How a layer is compressed: whichever is smaller. A background of blank paper costs a JPEG
/// a few bits for every 8 x 8 pixels, Flate almost nothing; a picture is the other way round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// A JPEG (`/DCTDecode`).
    Jpeg,
    /// The pixels as they are (8 bits per component), zlib-compressed (`/FlateDecode`).
    Flate,
}

impl Layer {
    /// The smaller of a JPEG with `quality` and Flate of `img`, grey with `grey`.
    fn of(img: &RgbImage, grey: bool, quality: u8) -> Result<Layer, PageError> {
        let (jpeg, raw) = if grey {
            let g = luma_of(img);
            (encode_luma(&g, quality)?, g.into_raw())
        } else {
            (encode_rgb(img, quality)?, img.as_raw().clone())
        };
        let flate = miniz_oxide::deflate::compress_to_vec_zlib(&raw, FLATE_LEVEL);
        let (data, filter) = if flate.len() < jpeg.len() {
            (flate, Filter::Flate)
        } else {
            (jpeg, Filter::Jpeg)
        };
        Ok(Layer {
            data,
            width: img.width(),
            height: img.height(),
            grey,
            filter,
        })
    }

    /// The layer's pixels, for checks (the writer never needs them); `None` if they cannot be
    /// read.
    pub fn pixels(&self) -> Option<RgbImage> {
        match self.filter {
            Filter::Jpeg => crate::page::decode(&self.data).ok(),
            Filter::Flate => {
                let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&self.data).ok()?;
                if self.grey {
                    let g = GrayImage::from_raw(self.width, self.height, raw)?;
                    Some(image::DynamicImage::ImageLuma8(g).to_rgb8())
                } else {
                    RgbImage::from_raw(self.width, self.height, raw)
                }
            }
        }
    }
}

/// zlib's compression level for Flate layers (6 is its default; the layers are small).
const FLATE_LEVEL: u8 = 9;

impl Mrc {
    /// Bytes of the three layers together.
    pub fn len(&self) -> usize {
        self.mask.len() + self.foreground.data.len() + self.background.data.len()
    }

    /// The page of `width` × `height` pixels as a viewer draws it from the layers: the
    /// background stretched (bilinear), the foreground's colour where the mask is set. For checks
    /// and measurements (the writer never needs it); `None` if a layer cannot be read.
    pub fn draw(&self, width: u32, height: u32) -> Option<RgbImage> {
        let (w, h) = (width, height);
        let mask = crate::tone::decode_g4(&self.mask, w, h)?;
        let fg = self.foreground.pixels()?;
        let bg = self.background.pixels()?;
        let (sx, sy) = (bg.width() as f32 / w as f32, bg.height() as f32 / h as f32);
        Some(RgbImage::from_fn(w, h, |x, y| {
            if mask.black(x, y) {
                return *fg.get_pixel(
                    (x * fg.width() / w).min(fg.width() - 1),
                    (y * fg.height() / h).min(fg.height() - 1),
                );
            }
            let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, bg.width() as f32 - 1.0);
            let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0.0, bg.height() as f32 - 1.0);
            let (x0, y0) = (fx as u32, fy as u32);
            let (x1, y1) = ((x0 + 1).min(bg.width() - 1), (y0 + 1).min(bg.height() - 1));
            let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
            let p = |x, y| bg.get_pixel(x, y).0.map(f32::from);
            let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
            Rgb(std::array::from_fn(|i| {
                let top = a[i] * (1.0 - ax) + b[i] * ax;
                let bottom = c[i] * (1.0 - ax) + d[i] * ax;
                (top * (1.0 - ay) + bottom * ay).round() as u8
            }))
        }))
    }

    /// Whether all three layers are empty (never for a page made by [`split`]).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// How a page goes into the PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Encoded {
    /// Its JPEG (or its CCITT data) as it is.
    Keep,
    /// A new JPEG of the same size.
    Jpeg(Vec<u8>),
    /// Three layers.
    Mrc(Mrc),
}

/// How the page `jpeg` (scanned at `dpi`) goes into the PDF with `c`. A black and white page
/// (`bilevel`: it has CCITT data) is kept; so is every page with the normal quality and no high
/// compression, without even being decoded.
pub fn encode(jpeg: &[u8], bilevel: bool, dpi: u16, c: Compression) -> Result<Encoded, PageError> {
    let again = c.quality.pdf_quality();
    if bilevel || !(c.mrc || again.is_some()) {
        return Ok(Encoded::Keep);
    }
    let img = crate::page::decode(jpeg)?;
    let grey = crate::page::jpeg_components(jpeg) == Some(1);
    if c.mrc
        && let Some(m) = split(&img, dpi, c.quality, grey)?
        && m.len() < jpeg.len()
    {
        return Ok(Encoded::Mrc(m));
    }
    match again {
        Some(q) => {
            let out = if grey {
                encode_luma(&crate::page::to_gray(&img), q)?
            } else {
                encode_rgb(&img, q)?
            };
            Ok(if out.len() < jpeg.len() {
                Encoded::Jpeg(out)
            } else {
                Encoded::Keep
            })
        }
        None => Ok(Encoded::Keep),
    }
}

/// The page `img` (scanned at `dpi`) as three layers, the background as `quality` says; grey
/// layers with `grey`. `None` when the page is mostly picture or mostly dark (see the module
/// description).
pub fn split(
    img: &RgbImage,
    dpi: u16,
    quality: Quality,
    grey: bool,
) -> Result<Option<Mrc>, PageError> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || dpi == 0 {
        return Ok(None);
    }
    let cells = crate::kind::picture_cells(img, dpi);
    let pictures = cells.picture.iter().filter(|&&p| p).count();
    if pictures as f32 > MAX_PICTURE * cells.picture.len() as f32 {
        return Ok(None);
    }
    let gray = crate::page::to_gray(img);
    let mut broad = binarize(&gray, dpi);
    keep_photos_out(&mut broad, &cells);
    if broad.black_count() as f64 > f64::from(MAX_INK) * f64::from(w) * f64::from(h) {
        return Ok(None);
    }
    let (bg_dpi, bg_quality) = quality.background();
    let bg_block = block(dpi, bg_dpi);
    let bg = background(img, &dilate(&broad, seam(dpi)), bg_block);
    let mask = strokes(&gray, &broad, &bg, bg_block, seam(dpi));
    let fg = foreground(img, &mask, block(dpi, FG_DPI));
    Ok(Some(Mrc {
        mask: ccitt_g4(&mask),
        foreground: Layer::of(&fg, grey, FG_QUALITY)?,
        background: Layer::of(&bg, grey, bg_quality)?,
    }))
}

/// Pixels of a page at `dpi` per pixel of a layer at `layer_dpi` (at least 1).
fn block(dpi: u16, layer_dpi: u16) -> u32 {
    ((f32::from(dpi) / f32::from(layer_dpi.max(1))).round() as u32).max(1)
}

/// How far around the text the background leaves the pixels out: the soft edges of the strokes
/// and the JPEG's ringing around them (3 pixels at 300 dpi).
fn seam(dpi: u16) -> u32 {
    (f32::from(dpi) / 100.0).round().max(1.0) as u32
}

/// Picture (see [`crate::kind::picture_cells`]) at least this many millimetres across each way
/// is a photo: bold print, a logo, a line or a stamp is narrower.
const PHOTO_MM: u32 = 9;

/// Takes photos out of the mask: in a photo the local threshold finds its dark parts, which
/// would come out flat in the foreground's colours with hard edges; the photo stays in the
/// background instead. A photo is where the picture squares (1 mm) still cover the page after
/// shrinking them by half of [`PHOTO_MM`], grown back by that and one square more.
fn keep_photos_out(mask: &mut Bilevel, cells: &crate::kind::Cells) {
    let cols = cells.columns;
    if cols == 0 {
        return;
    }
    let rows = cells.picture.len() / cols;
    let r = (PHOTO_MM / 2) as usize;
    // shrink: a square stays when every square within r is picture
    let core = grow(
        &cells.picture.iter().map(|p| !p).collect::<Vec<_>>(),
        cols,
        rows,
        r,
    );
    let core: Vec<bool> = core.iter().map(|other| !other).collect();
    if !core.iter().any(|&c| c) {
        return;
    }
    let photo = grow(&core, cols, rows, r + 1);
    let (w, h) = (mask.width, mask.height);
    let c = cells.cell;
    let stride = mask.stride();
    for (i, _) in photo.iter().enumerate().filter(|(_, p)| **p) {
        let (x0, y0) = ((i % cols) as u32 * c, (i / cols) as u32 * c);
        for y in y0..(y0 + c).min(h) {
            for x in x0..(x0 + c).min(w) {
                mask.bits[y as usize * stride + x as usize / 8] &= !(0x80 >> (x % 8));
            }
        }
    }
}

/// `set` of a `cols` × `rows` grid grown by `r` cells each way (a square).
fn grow(set: &[bool], cols: usize, rows: usize, r: usize) -> Vec<bool> {
    let mut across = vec![false; set.len()];
    for y in 0..rows {
        for x in 0..cols {
            across[y * cols + x] =
                (x.saturating_sub(r)..=(x + r).min(cols - 1)).any(|xx| set[y * cols + xx]);
        }
    }
    let mut out = vec![false; set.len()];
    for y in 0..rows {
        for x in 0..cols {
            out[y * cols + x] =
                (y.saturating_sub(r)..=(y + r).min(rows - 1)).any(|yy| across[yy * cols + x]);
        }
    }
    out
}

/// Masked pixels must be at least this much darker (0..255) than the paper around them: fainter
/// specks are the paper's own grain, a highlighter stroke (about 25 darker) stays in the
/// background, light pencil (about 60) is text.
const MIN_CONTRAST: i32 = 40;

/// The mask: of the pixels the local threshold found (`broad`, which takes in the soft edges of
/// the strokes), those at least half as dark as their stroke, both measured from the paper
/// around them (the background `bg`, one pixel per `bg_block` page pixels); the stroke's
/// darkness is the darkest pixel within `r`. So strokes keep their width, as a rasteriser draws
/// them at half coverage, instead of growing by their soft edges (bolder small print reads
/// worse); specks fainter than [`MIN_CONTRAST`] go.
fn strokes(gray: &GrayImage, broad: &Bilevel, bg: &RgbImage, bg_block: u32, r: u32) -> Bilevel {
    let (w, h) = gray.dimensions();
    let (wu, hu, ru) = (w as usize, h as usize, r as usize);
    let raw = gray.as_raw();
    let paper_row: Vec<i32> = bg.pixels().map(|p| luma(p.0) as i32).collect();
    let (bw, bh) = (bg.width() as usize, bg.height() as usize);
    let b = bg_block as usize;
    let mut out = Bilevel::new(w, h);
    let stride = broad.stride();
    for y in 0..hu {
        let bits = &broad.bits[y * stride..(y + 1) * stride];
        let paper_line = &paper_row[(y / b).min(bh - 1) * bw..][..bw];
        for (byte_x, &byte) in bits.iter().enumerate() {
            if byte == 0 {
                continue;
            }
            for bit in 0..8 {
                let x = byte_x * 8 + bit;
                if x >= wu || byte & (0x80 >> bit) == 0 {
                    continue;
                }
                let mut core = 255u8;
                for yy in y.saturating_sub(ru)..=(y + ru).min(hu - 1) {
                    let line = &raw[yy * wu..(yy + 1) * wu];
                    for &v in &line[x.saturating_sub(ru)..=(x + ru).min(wu - 1)] {
                        core = core.min(v);
                    }
                }
                let paper = paper_line[(x / b).min(bw - 1)];
                let (core, v) = (i32::from(core), i32::from(raw[y * wu + x]));
                if paper - core >= MIN_CONTRAST && 2 * v <= core + paper {
                    out.set_black(x as u32, y as u32);
                }
            }
        }
    }
    out
}

fn luma([r, g, b]: [u8; 3]) -> u32 {
    (u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000
}

/// The text colours: per `block` × `block` square the mean of its masked pixels, a pixel
/// weighing by the square of its darkness; squares without text filled from around.
fn foreground(img: &RgbImage, mask: &Bilevel, block: u32) -> RgbImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let b = block as usize;
    let (fw, fh) = (w.div_ceil(b), h.div_ceil(b));
    let mut sums = vec![[0f64; 4]; fw * fh];
    let stride = mask.stride();
    for (y, row) in img.as_raw().chunks_exact(w * 3).enumerate() {
        let bits = &mask.bits[y * stride..(y + 1) * stride];
        let line = &mut sums[(y / b) * fw..(y / b + 1) * fw];
        for (byte_x, &byte) in bits.iter().enumerate() {
            if byte == 0 {
                continue;
            }
            for bit in 0..8 {
                let x = byte_x * 8 + bit;
                if x >= w || byte & (0x80 >> bit) == 0 {
                    continue;
                }
                let p = [row[x * 3], row[x * 3 + 1], row[x * 3 + 2]];
                let dark = f64::from(256 - luma(p));
                let weight = dark * dark;
                let s = &mut line[x / b];
                for c in 0..3 {
                    s[c] += f64::from(p[c]) * weight;
                }
                s[3] += weight;
            }
        }
    }
    // the colour of ink changes little within a few squares: each square takes the weighted
    // mean of the squares around it, so the noise of the scan does not reach the JPEG
    let smooth = box_sum(&sums, fw, fh, INK_REACH);
    let mut values: Vec<[f32; 3]> = smooth
        .iter()
        .map(|s| {
            let n = s[3].max(1e-9);
            [(s[0] / n) as f32, (s[1] / n) as f32, (s[2] / n) as f32]
        })
        .collect();
    let known: Vec<bool> = sums.iter().map(|s| s[3] > 0.0).collect();
    fill(&mut values, &known, fw, fh, [0.0; 3]);
    to_image(&values, fw, fh)
}

/// The foreground's colours are averaged over this many squares to each side.
const INK_REACH: usize = 1;

/// Each cell of a `w` × `h` grid summed with the cells up to `r` away each way.
fn box_sum(v: &[[f64; 4]], w: usize, h: usize, r: usize) -> Vec<[f64; 4]> {
    let mut across = vec![[0f64; 4]; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut s = [0f64; 4];
            for xx in x.saturating_sub(r)..=(x + r).min(w - 1) {
                let c = v[y * w + xx];
                for k in 0..4 {
                    s[k] += c[k];
                }
            }
            across[y * w + x] = s;
        }
    }
    let mut out = vec![[0f64; 4]; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut s = [0f64; 4];
            for yy in y.saturating_sub(r)..=(y + r).min(h - 1) {
                let c = across[yy * w + x];
                for k in 0..4 {
                    s[k] += c[k];
                }
            }
            out[y * w + x] = s;
        }
    }
    out
}

/// The page without its text: per `block` × `block` square the mean of the pixels outside
/// `seam` (the dilated mask); squares that are mostly text filled from around.
fn background(img: &RgbImage, seam: &Bilevel, block: u32) -> RgbImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let b = block as usize;
    let (bw, bh) = (w.div_ceil(b), h.div_ceil(b));
    let mut sums = vec![[0u32; 4]; bw * bh];
    let stride = seam.stride();
    for (y, row) in img.as_raw().chunks_exact(w * 3).enumerate() {
        let bits = &seam.bits[y * stride..(y + 1) * stride];
        let line = &mut sums[(y / b) * bw..(y / b + 1) * bw];
        for (x, p) in row.as_chunks::<3>().0.iter().enumerate() {
            if bits[x / 8] & (0x80 >> (x % 8)) != 0 {
                continue;
            }
            let s = &mut line[x / b];
            s[0] += u32::from(p[0]);
            s[1] += u32::from(p[1]);
            s[2] += u32::from(p[2]);
            s[3] += 1;
        }
    }
    let mut values: Vec<[f32; 3]> = sums
        .iter()
        .map(|s| {
            let n = s[3].max(1) as f32;
            [s[0] as f32 / n, s[1] as f32 / n, s[2] as f32 / n]
        })
        .collect();
    // a square more than half text keeps nothing of the paper but the soft edges of the text
    let known: Vec<bool> = sums
        .iter()
        .map(|s| s[3] > 0 && 2 * s[3] as usize > b * b)
        .collect();
    fill(&mut values, &known, bw, bh, [255.0; 3]);
    flatten_paper(&mut values);
    to_image(&values, bw, bh)
}

/// A background square this close to the paper's colour (each channel, 0..255) is paper: the
/// scan's noise on blank paper, which would cost the JPEG, goes; light tints (a shaded table
/// head, a highlighter) differ far more.
const PAPER_NOISE: f32 = 8.0;

/// Sets the squares of the background that are paper (see [`PAPER_NOISE`]) to the paper's
/// colour, the mean of the lightest tenth of the squares.
fn flatten_paper(values: &mut [[f32; 3]]) {
    let lum = |v: &[f32; 3]| 0.299 * v[0] + 0.587 * v[1] + 0.114 * v[2];
    let mut order: Vec<f32> = values.iter().map(lum).collect();
    order.sort_by(|a, b| b.total_cmp(a));
    let Some(&level) = order.get(order.len() / 10) else {
        return;
    };
    let (mut sum, mut n) = ([0f64; 3], 0f64);
    for v in values.iter().filter(|v| lum(v) >= level) {
        for c in 0..3 {
            sum[c] += f64::from(v[c]);
        }
        n += 1.0;
    }
    let paper = sum.map(|s| (s / n.max(1.0)) as f32);
    for v in values.iter_mut() {
        if v.iter()
            .zip(paper)
            .all(|(a, b)| (a - b).abs() <= PAPER_NOISE)
        {
            *v = paper;
        }
    }
}

/// Fills the cells of a `w` × `h` grid that are not `known` from the known cells around them
/// (push-pull: a grid of half the size, each cell the mean of the known cells below it, is
/// filled the same way and fills the unknown cells). Nothing known at all: `none` everywhere.
fn fill(values: &mut [[f32; 3]], known: &[bool], w: usize, h: usize, none: [f32; 3]) {
    if known.iter().all(|&k| k) {
        return;
    }
    if !known.iter().any(|&k| k) {
        values.fill(none);
        return;
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut coarse = vec![[0f32; 3]; cw * ch];
    let mut count = vec![0u32; cw * ch];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if known[i] {
                let c = (y / 2) * cw + x / 2;
                for k in 0..3 {
                    coarse[c][k] += values[i][k];
                }
                count[c] += 1;
            }
        }
    }
    for (v, &n) in coarse.iter_mut().zip(&count) {
        if n > 0 {
            *v = v.map(|s| s / n as f32);
        }
    }
    let coarse_known: Vec<bool> = count.iter().map(|&n| n > 0).collect();
    fill(&mut coarse, &coarse_known, cw, ch, none);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if !known[i] {
                values[i] = coarse[(y / 2) * cw + x / 2];
            }
        }
    }
}

fn to_image(values: &[[f32; 3]], w: usize, h: usize) -> RgbImage {
    RgbImage::from_fn(w as u32, h as u32, |x, y| {
        let v = values[y as usize * w + x as usize];
        Rgb(v.map(|c| c.round().clamp(0.0, 255.0) as u8))
    })
}

fn luma_of(img: &RgbImage) -> GrayImage {
    GrayImage::from_fn(img.width(), img.height(), |x, y| {
        Luma([luma(img.get_pixel(x, y).0) as u8])
    })
}

/// `mask` with every set pixel grown to a square of `2 r + 1` pixels.
fn dilate(mask: &Bilevel, r: u32) -> Bilevel {
    let stride = mask.stride();
    let h = mask.height as usize;
    // across: shift each row by one pixel left and right, `r` times
    let mut across = mask.bits.clone();
    for _ in 0..r {
        for row in across.chunks_exact_mut(stride) {
            let src = row.to_vec();
            for i in 0..stride {
                let left = if i > 0 { src[i - 1] << 7 } else { 0 };
                let right = if i + 1 < stride { src[i + 1] >> 7 } else { 0 };
                row[i] = src[i] | (src[i] >> 1) | (src[i] << 1) | left | right;
            }
        }
    }
    // down: each row the union of the rows within `r`
    let r = r as usize;
    let mut out = Bilevel::new(mask.width, mask.height);
    for y in 0..h {
        let dst = &mut out.bits[y * stride..(y + 1) * stride];
        for yy in y.saturating_sub(r)..=(y + r).min(h.saturating_sub(1)) {
            for (d, s) in dst.iter_mut().zip(&across[yy * stride..(yy + 1) * stride]) {
                *d |= s;
            }
        }
    }
    out
}

fn encode_rgb(img: &RgbImage, quality: u8) -> Result<Vec<u8>, PageError> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(img)
        .map_err(|e| PageError::Encode(e.to_string()))?;
    Ok(out)
}

fn encode_luma(img: &GrayImage, quality: u8) -> Result<Vec<u8>, PageError> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(img)
        .map_err(|e| PageError::Encode(e.to_string()))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tone::decode_g4;

    const DPI: u16 = 300;
    const PAPER: [u8; 3] = [250, 249, 246];
    const INK: [u8; 3] = [25, 25, 30];
    const BLUE: [u8; 3] = [30, 50, 170];
    const RED: [u8; 3] = [200, 35, 45];

    /// A made-up letter of 100 x 70 mm at 300 dpi: lines of black "words", a blue signature
    /// stroke and a red stamp frame.
    fn letter() -> RgbImage {
        RgbImage::from_fn(1181, 827, |x, y| {
            let line = (100..600).contains(&y) && (y / 25) % 2 == 0 && (y % 25) < 9;
            let word = (80..1100).contains(&x) && (x / 60) % 5 != 4 && x % 7 < 4;
            let signature = (680..690).contains(&y) && (100..500).contains(&x);
            let stamp = (650..800).contains(&x)
                && (640..760).contains(&y)
                && !((656..794).contains(&x) && (646..754).contains(&y));
            Rgb(if line && word {
                INK
            } else if signature {
                BLUE
            } else if stamp {
                RED
            } else {
                PAPER
            })
        })
    }

    fn jpeg(img: &RgbImage, quality: u8) -> Vec<u8> {
        encode_rgb(img, quality).unwrap()
    }

    fn close(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tolerance)
    }

    #[test]
    fn a_letter_splits_into_mask_text_colours_and_a_clean_background() {
        let img = letter();
        let m = split(&img, DPI, Quality::Normal, false)
            .unwrap()
            .expect("layers");
        // the mask has the page's size and holds the print, not the paper
        let mask = decode_g4(&m.mask, img.width(), img.height()).expect("G4");
        assert!(mask.black(84, 102), "a word");
        assert!(mask.black(300, 685), "the signature");
        assert!(mask.black(652, 700), "the stamp");
        assert!(!mask.black(40, 40) && !mask.black(600, 300), "paper");
        // foreground at 50 dpi (6 pixels per pixel), background at 100 dpi (3 per pixel)
        assert_eq!((m.foreground.width, m.foreground.height), (197, 138));
        assert_eq!((m.background.width, m.background.height), (394, 276));
        assert!(!m.foreground.grey && !m.background.grey);
        let fg = m.foreground.pixels().unwrap();
        let at = |x: u32, y: u32| fg.get_pixel(x / 6, y / 6).0;
        assert!(close(at(84, 102), INK, 40), "{:?}", at(84, 102));
        assert!(close(at(300, 685), BLUE, 40), "{:?}", at(300, 685));
        assert!(close(at(652, 700), RED, 40), "{:?}", at(652, 700));
        // the background is paper also where the text was
        let bg = m.background.pixels().unwrap();
        for (x, y) in [(84, 102), (300, 685), (652, 700), (40, 40)] {
            let p = bg.get_pixel(x / 3, y / 3).0;
            assert!(close(p, PAPER, 12), "({x},{y}): {p:?}");
        }
    }

    #[test]
    fn the_layers_are_far_smaller_than_the_jpeg() {
        let img = letter();
        let full = jpeg(&img, crate::crop::QUALITY);
        let m = split(&img, DPI, Quality::Normal, false).unwrap().unwrap();
        assert!(m.len() * 3 < full.len(), "{} vs {}", m.len(), full.len());
        let Encoded::Mrc(e) = encode(
            &full,
            false,
            DPI,
            Compression {
                quality: Quality::Normal,
                mrc: true,
            },
        )
        .unwrap() else {
            panic!("not split");
        };
        assert!(e.len() < full.len() / 3);
    }

    #[test]
    fn a_grey_page_gets_grey_layers() {
        let img = letter();
        let g = crate::page::encode_gray(&img).unwrap();
        let Encoded::Mrc(m) = encode(
            &g,
            false,
            DPI,
            Compression {
                quality: Quality::Small,
                mrc: true,
            },
        )
        .unwrap() else {
            panic!("not split");
        };
        assert!(m.foreground.grey && m.background.grey);
        // small: background at 75 dpi
        assert_eq!((m.background.width, m.background.height), (296, 207));
        let bg = m.background.pixels().unwrap();
        assert_eq!(bg.dimensions(), (296, 207));
    }

    /// A photo all over: smooth colours, no paper.
    fn photo() -> RgbImage {
        RgbImage::from_fn(900, 600, |x, y| {
            Rgb([(x / 4) as u8, (y / 3) as u8, ((x + y) % 256) as u8 / 2 + 60])
        })
    }

    #[test]
    fn a_photo_stays_one_jpeg() {
        assert_eq!(split(&photo(), DPI, Quality::Normal, false).unwrap(), None);
        let j = jpeg(&photo(), 90);
        let c = Compression {
            quality: Quality::Normal,
            mrc: true,
        };
        assert_eq!(encode(&j, false, DPI, c).unwrap(), Encoded::Keep);
        // with a smaller size it is encoded again, at the same size in pixels
        let c = Compression {
            quality: Quality::Smallest,
            mrc: true,
        };
        let Encoded::Jpeg(out) = encode(&j, false, DPI, c).unwrap() else {
            panic!("kept");
        };
        assert!(out.len() < j.len());
        assert_eq!(crate::page::decode(&out).unwrap().dimensions(), (900, 600));
    }

    #[test]
    fn a_dark_page_stays_one_jpeg() {
        let dark = RgbImage::from_fn(600, 600, |x, _| {
            if x < 400 {
                Rgb([20, 20, 20])
            } else {
                Rgb(PAPER)
            }
        });
        assert_eq!(split(&dark, DPI, Quality::Normal, false).unwrap(), None);
    }

    #[test]
    fn normal_quality_without_high_compression_never_decodes() {
        let c = Compression::default();
        assert_eq!(encode(b"no jpeg", false, DPI, c).unwrap(), Encoded::Keep);
        // black and white pages keep their CCITT data whatever the profile says
        let c = Compression {
            quality: Quality::Smallest,
            mrc: true,
        };
        assert_eq!(encode(b"no jpeg", true, DPI, c).unwrap(), Encoded::Keep);
        assert!(encode(b"no jpeg", false, DPI, c).is_err());
    }

    #[test]
    fn levels_order_quality() {
        let all = [
            Quality::Smallest,
            Quality::Small,
            Quality::Normal,
            Quality::High,
            Quality::Highest,
        ];
        for pair in all.windows(2) {
            let (a, b) = (pair[0].background(), pair[1].background());
            assert!(a.0 <= b.0 && a.1 < b.1, "{pair:?}");
            assert!(pair[0].colour_quality() <= pair[1].colour_quality());
            assert!(pair[0].gray_quality() <= pair[1].gray_quality());
        }
        // normal is what Lectoscan always wrote
        assert_eq!(Quality::Normal.colour_quality(), crate::crop::QUALITY);
        assert_eq!(Quality::Normal.gray_quality(), crate::page::GRAY_QUALITY);
        assert_eq!(Quality::Normal.pdf_quality(), None);
    }

    #[test]
    fn dilating_grows_each_pixel_to_a_square_across_byte_borders() {
        let mut m = Bilevel::new(20, 9);
        m.set_black(8, 4);
        let d = dilate(&m, 2);
        for y in 0..9 {
            for x in 0..20 {
                let want = (6..=10).contains(&x) && (2..=6).contains(&y);
                assert_eq!(d.black(x, y), want, "({x},{y})");
            }
        }
    }

    #[test]
    fn filling_takes_the_known_cells_around() {
        // a 4 x 1 row: known 10 and 30 at the ends
        let mut v = vec![[10.0; 3], [0.0; 3], [0.0; 3], [30.0; 3]];
        let known = [true, false, false, true];
        fill(&mut v, &known, 4, 1, [255.0; 3]);
        assert_eq!(v, [[10.0; 3], [10.0; 3], [30.0; 3], [30.0; 3]]);
        let mut v = vec![[0.0; 3]; 3];
        fill(&mut v, &[false; 3], 3, 1, [255.0; 3]);
        assert_eq!(v, [[255.0; 3]; 3]);
    }
}
