//! Small raster helpers for the test pages: filled shapes, smooth thick lines and text.
//!
//! Coordinates follow Pillow's conventions, so the pages read like their drawing code: rectangles
//! include both corners, text is placed by an anchor and font sizes are the em size in pixels.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use image::{Rgb, RgbImage};

pub type Color = [u8; 3];

/// The bundled Go fonts (BSD-3-Clause, see `fonts/LICENSE`): no system font paths.
pub struct Fonts {
    pub regular: FontRef<'static>,
    pub bold: FontRef<'static>,
    pub mono: FontRef<'static>,
    pub mono_bold: FontRef<'static>,
}

impl Fonts {
    pub fn load() -> Self {
        let load = |bytes: &'static [u8]| FontRef::try_from_slice(bytes).expect("bundled font");
        Fonts {
            regular: load(include_bytes!("fonts/Go-Regular.ttf")),
            bold: load(include_bytes!("fonts/Go-Bold.ttf")),
            mono: load(include_bytes!("fonts/Go-Mono.ttf")),
            mono_bold: load(include_bytes!("fonts/Go-Mono-Bold.ttf")),
        }
    }
}

/// A font at a size; `px` is the em size in pixels (Pillow's `truetype(size)`).
#[derive(Clone, Copy)]
pub struct Face<'a> {
    font: &'a FontRef<'static>,
    scale: PxScale,
    pub px: f32,
}

impl<'a> Face<'a> {
    pub fn new(font: &'a FontRef<'static>, px: f32) -> Self {
        let em = font.units_per_em().unwrap_or(1000.0);
        let scale = PxScale::from(px * font.height_unscaled() / em);
        Face { font, scale, px }
    }

    /// Advance width of `text` in pixels, kerning included.
    pub fn width(&self, text: &str) -> f32 {
        let sf = self.font.as_scaled(self.scale);
        let mut width = 0.0;
        let mut prev = None;
        for c in text.chars() {
            let id = sf.glyph_id(c);
            if let Some(p) = prev {
                width += sf.kern(p, id);
            }
            width += sf.h_advance(id);
            prev = Some(id);
        }
        width
    }
}

/// Where the text's reference point lies (Pillow's `la`, `ma`, `ra`, `mm`, `rs`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    LeftTop,
    CenterTop,
    RightTop,
    Center,
    RightBaseline,
}

pub struct Canvas {
    pub img: RgbImage,
}

impl Canvas {
    pub fn new(width: u32, height: u32, background: Color) -> Self {
        Canvas {
            img: RgbImage::from_pixel(width, height, Rgb(background)),
        }
    }

    pub fn width(&self) -> f32 {
        self.img.width() as f32
    }

    pub fn height(&self) -> f32 {
        self.img.height() as f32
    }

    fn blend(&mut self, x: i64, y: i64, color: Color, alpha: f32) {
        if x < 0 || y < 0 || x >= self.img.width() as i64 || y >= self.img.height() as i64 {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        let px = self.img.get_pixel_mut(x as u32, y as u32);
        for (d, s) in px.0.iter_mut().zip(color) {
            *d = (f32::from(*d) * (1.0 - a) + f32::from(s) * a).round() as u8;
        }
    }

    /// A filled rectangle, both corners included.
    pub fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Color) {
        self.rounded_rect(x0, y0, x1, y1, 0.0, color);
    }

    /// A filled rectangle with round corners of radius `r`.
    pub fn rounded_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, color: Color) {
        let (x0, y0, x1, y1) = (x0.round(), y0.round(), x1.round(), y1.round());
        for y in y0 as i64..=y1 as i64 {
            for x in x0 as i64..=x1 as i64 {
                let (fx, fy) = (x as f32, y as f32);
                let cx = fx.clamp(x0 + r, x1 - r);
                let cy = fy.clamp(y0 + r, y1 - r);
                if r > 0.0 && (fx - cx).hypot(fy - cy) > r {
                    continue;
                }
                self.blend(x, y, color, 1.0);
            }
        }
    }

    /// A line through `points`, `width` pixels thick, with smooth edges and round joints.
    pub fn line(&mut self, points: &[(f32, f32)], width: f32, color: Color) {
        let half = width / 2.0;
        let pad = half + 1.0;
        let min_x = points.iter().map(|p| p.0).fold(f32::INFINITY, f32::min) - pad;
        let min_y = points.iter().map(|p| p.1).fold(f32::INFINITY, f32::min) - pad;
        let max_x = points.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max) + pad;
        let max_y = points.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max) + pad;
        let (ox, oy) = (min_x.floor() as i64, min_y.floor() as i64);
        let bw = (max_x.ceil() as i64 - ox + 1) as usize;
        let bh = (max_y.ceil() as i64 - oy + 1) as usize;
        // the strongest coverage per pixel, so overlapping segments do not darken the edges
        let mut cover = vec![0f32; bw * bh];
        for seg in points.windows(2) {
            let ((ax, ay), (bx, by)) = (seg[0], seg[1]);
            let sx0 = (ax.min(bx) - pad).floor() as i64;
            let sx1 = (ax.max(bx) + pad).ceil() as i64;
            let sy0 = (ay.min(by) - pad).floor() as i64;
            let sy1 = (ay.max(by) + pad).ceil() as i64;
            for y in sy0..=sy1 {
                for x in sx0..=sx1 {
                    let d = segment_distance((x as f32, y as f32), (ax, ay), (bx, by));
                    let a = (half + 0.5 - d).clamp(0.0, 1.0);
                    let i = (y - oy) as usize * bw + (x - ox) as usize;
                    cover[i] = cover[i].max(a);
                }
            }
        }
        for (i, a) in cover.into_iter().enumerate() {
            if a > 0.0 {
                self.blend(ox + (i % bw) as i64, oy + (i / bw) as i64, color, a);
            }
        }
    }

    /// A filled polygon, edges smoothed by 4 x 4 samples per pixel.
    pub fn polygon(&mut self, points: &[(f32, f32)], color: Color) {
        let min_x = points
            .iter()
            .map(|p| p.0)
            .fold(f32::INFINITY, f32::min)
            .floor() as i64;
        let min_y = points
            .iter()
            .map(|p| p.1)
            .fold(f32::INFINITY, f32::min)
            .floor() as i64;
        let max_x = points
            .iter()
            .map(|p| p.0)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil() as i64;
        let max_y = points
            .iter()
            .map(|p| p.1)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil() as i64;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let mut hits = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let p = (
                            x as f32 - 0.375 + sx as f32 * 0.25,
                            y as f32 - 0.375 + sy as f32 * 0.25,
                        );
                        if inside(points, p) {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    self.blend(x, y, color, hits as f32 / 16.0);
                }
            }
        }
    }

    /// Draws `text` at `(x, y)`, placed by `anchor`.
    pub fn text(&mut self, x: f32, y: f32, text: &str, face: Face, color: Color, anchor: Anchor) {
        let sf = face.font.as_scaled(face.scale);
        let width = face.width(text);
        let left = match anchor {
            Anchor::LeftTop => x,
            Anchor::CenterTop | Anchor::Center => x - width / 2.0,
            Anchor::RightTop | Anchor::RightBaseline => x - width,
        };
        let baseline = match anchor {
            Anchor::LeftTop | Anchor::CenterTop | Anchor::RightTop => y + sf.ascent(),
            Anchor::Center => y + (sf.ascent() + sf.descent()) / 2.0,
            Anchor::RightBaseline => y,
        };
        let mut pen = left;
        let mut prev = None;
        for c in text.chars() {
            let id = sf.glyph_id(c);
            if let Some(p) = prev {
                pen += sf.kern(p, id);
            }
            let glyph = id.with_scale_and_position(face.scale, point(pen, baseline));
            if let Some(outline) = face.font.outline_glyph(glyph) {
                let b = outline.px_bounds();
                outline.draw(|gx, gy, cov| {
                    self.blend(
                        b.min.x as i64 + gx as i64,
                        b.min.y as i64 + gy as i64,
                        color,
                        cov,
                    );
                });
            }
            pen += sf.h_advance(id);
            prev = Some(id);
        }
    }
}

fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// Even-odd rule.
fn inside(points: &[(f32, f32)], p: (f32, f32)) -> bool {
    let mut odd = false;
    let mut j = points.len() - 1;
    for i in 0..points.len() {
        let (a, b) = (points[i], points[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            odd = !odd;
        }
        j = i;
    }
    odd
}
