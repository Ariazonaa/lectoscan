//! Changes the user makes to a page by hand: a frame of their own instead of the automatic cut
//! (four corners and a fine turn), two pages joined into one, and pages taken from image files.
//!
//! A frame lives in the scan turned by its angle around the scan's middle (the scan keeps its
//! size): there the user draws the four corners. Cutting it out maps the frame onto a rectangle
//! (a perspective correction when the corners do not form one) and samples the scan as it came
//! from the scanner, once, bilinear.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgb, RgbImage, imageops};

/// The largest turn of a frame in degrees (the window offers ±10°).
pub const MAX_ANGLE: f32 = 45.0;
/// The shortest side of a frame, in pixels of the scan.
pub const MIN_SIDE: f32 = 16.0;
/// How far a corner may lie outside the scan, as a share of its width or height (what lies
/// outside becomes white).
const MAX_OUTSIDE: f32 = 0.5;
/// Resolutions an image file may claim; outside them it is guessed (see [`guess_dpi`]).
const DPI_RANGE: std::ops::RangeInclusive<u16> = 50..=1200;
/// Quality of the JPEG a picture from a file is kept as.
pub const PICTURE_QUALITY: u8 = 92;

/// Why a page could not be changed or read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    /// The frame's corners do not make a usable quadrilateral (crossed, too small, far outside).
    #[error("the frame is not a usable quadrilateral")]
    Frame,
    /// The image could not be read.
    #[error("image unreadable: {0}")]
    Decode(String),
    /// The image could not be written as JPEG.
    #[error("image cannot be encoded: {0}")]
    Encode(String),
    /// Neither JPEG, PNG nor PDF.
    #[error("not a JPEG, PNG or PDF file")]
    Format,
    /// PDF pages cannot be rendered on this system.
    #[error("PDF pages cannot be read on this system")]
    PdfUnsupported,
    /// The PDF could not be read (broken, or protected with a password).
    #[error("PDF unreadable: {0}")]
    Pdf(String),
    /// The PDF has more pages than are taken at once.
    #[error("the PDF has {0} pages, more than can be added at once")]
    PdfTooLong(u32),
}

/// The user's frame on a scan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The scan is turned by this many degrees (clockwise on screen) around its middle, keeping
    /// its size…
    pub angle: f32,
    /// …and these are the frame's corners in the turned scan, in pixels: top left, top right,
    /// bottom right, bottom left.
    pub quad: [[f32; 2]; 4],
}

impl Frame {
    /// The whole scan, unturned: the page as scanned.
    pub fn whole(width: u32, height: u32) -> Frame {
        let (w, h) = (width as f32, height as f32);
        Frame {
            angle: 0.0,
            quad: [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]],
        }
    }

    /// The size of the page cut out: the longer of each pair of opposite sides.
    pub fn size(&self) -> (u32, u32) {
        let [a, b, c, d] = self.quad;
        let w = dist(a, b).max(dist(d, c));
        let h = dist(a, d).max(dist(b, c));
        (w.round().max(1.0) as u32, h.round().max(1.0) as u32)
    }

    /// Whether the frame can be cut from a scan of `width` x `height`: a turn within
    /// [`MAX_ANGLE`], corners not too far outside, a convex quadrilateral in clockwise order
    /// whose sides are at least [`MIN_SIDE`] long.
    pub fn check(&self, width: u32, height: u32) -> Result<(), EditError> {
        let (w, h) = (width as f32, height as f32);
        if !self.angle.is_finite() || self.angle.abs() > MAX_ANGLE {
            return Err(EditError::Frame);
        }
        let inside = |p: [f32; 2]| {
            p.iter().all(|v| v.is_finite())
                && (-MAX_OUTSIDE * w..=(1.0 + MAX_OUTSIDE) * w).contains(&p[0])
                && (-MAX_OUTSIDE * h..=(1.0 + MAX_OUTSIDE) * h).contains(&p[1])
        };
        if !self.quad.iter().all(|p| inside(*p)) {
            return Err(EditError::Frame);
        }
        for i in 0..4 {
            let (p, q, r) = (self.quad[i], self.quad[(i + 1) % 4], self.quad[(i + 2) % 4]);
            if dist(p, q) < MIN_SIDE {
                return Err(EditError::Frame);
            }
            // clockwise on screen (y grows downwards): every turn goes the same way
            let cross = (q[0] - p[0]) * (r[1] - q[1]) - (q[1] - p[1]) * (r[0] - q[0]);
            if cross <= 0.0 {
                return Err(EditError::Frame);
            }
        }
        Ok(())
    }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The frame the automatic cut takes (see [`crate::crop::paper_cut`]): the paper with its margin,
/// turned straight; the whole scan when no paper is found.
pub fn auto_frame(rgb: &RgbImage) -> Frame {
    frame_of(rgb, crate::crop::paper_cut(rgb))
}

/// [`auto_frame`] for a photo (see [`crate::crop::photo_cut`]): without the margin.
pub fn auto_photo_frame(rgb: &RgbImage) -> Frame {
    frame_of(rgb, crate::crop::photo_cut(rgb))
}

fn frame_of(rgb: &RgbImage, cut: Option<crate::crop::Paper>) -> Frame {
    let (w, h) = (rgb.width() as f32, rgb.height() as f32);
    let Some(p) = cut else {
        return Frame::whole(rgb.width(), rgb.height());
    };
    // the paper lies turned by its angle: turning the scan back makes it straight
    let angle = -p.angle;
    let (s, c) = angle.to_radians().sin_cos();
    let (dx, dy) = (p.cx - w / 2.0, p.cy - h / 2.0);
    let (cx, cy) = (w / 2.0 + dx * c - dy * s, h / 2.0 + dx * s + dy * c);
    let (hw, hh) = (p.width / 2.0, p.height / 2.0);
    Frame {
        angle,
        quad: [
            [cx - hw, cy - hh],
            [cx + hw, cy - hh],
            [cx + hw, cy + hh],
            [cx - hw, cy + hh],
        ],
    }
}

/// The projective map of the unit square onto a quadrilateral (corners for (0,0), (1,0), (1,1),
/// (0,1)), after Heckbert's "Fundamentals of Texture Mapping".
struct Square {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
    g: f32,
    h: f32,
}

impl Square {
    fn onto(q: [[f32; 2]; 4]) -> Square {
        let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = q;
        let (sx, sy) = (x0 - x1 + x2 - x3, y0 - y1 + y2 - y3);
        if sx.abs() < 1e-3 && sy.abs() < 1e-3 {
            // a parallelogram: no perspective
            return Square {
                a: x1 - x0,
                b: x3 - x0,
                c: x0,
                d: y1 - y0,
                e: y3 - y0,
                f: y0,
                g: 0.0,
                h: 0.0,
            };
        }
        let (dx1, dx2, dy1, dy2) = (x1 - x2, x3 - x2, y1 - y2, y3 - y2);
        let den = dx1 * dy2 - dx2 * dy1;
        let g = (sx * dy2 - dx2 * sy) / den;
        let h = (dx1 * sy - sx * dy1) / den;
        Square {
            a: x1 - x0 + g * x1,
            b: x3 - x0 + h * x3,
            c: x0,
            d: y1 - y0 + g * y1,
            e: y3 - y0 + h * y3,
            f: y0,
            g,
            h,
        }
    }

    fn at(&self, u: f32, v: f32) -> (f32, f32) {
        let w = self.g * u + self.h * v + 1.0;
        (
            (self.a * u + self.b * v + self.c) / w,
            (self.d * u + self.e * v + self.f) / w,
        )
    }
}

/// The pixel of `src` at (`x`, `y`) (pixel centres at whole numbers), bilinear; `fill` outside.
fn sample(src: &RgbImage, x: f32, y: f32, fill: Rgb<u8>) -> Rgb<u8> {
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    if x < -0.5 || y < -0.5 || x > sw - 0.5 || y > sh - 0.5 {
        return fill;
    }
    let (x, y) = (x.clamp(0.0, sw - 1.0), y.clamp(0.0, sh - 1.0));
    let (x0, y0) = (x.floor() as u32, y.floor() as u32);
    let (x1, y1) = (
        (x0 + 1).min(src.width() - 1),
        (y0 + 1).min(src.height() - 1),
    );
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let px = |a: u32, b: u32| src.get_pixel(a, b).0;
    let (p00, p10, p01, p11) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
    let mut out = [0u8; 3];
    for k in 0..3 {
        let top = f32::from(p00[k]) * (1.0 - fx) + f32::from(p10[k]) * fx;
        let bot = f32::from(p01[k]) * (1.0 - fx) + f32::from(p11[k]) * fx;
        out[k] = (top * (1.0 - fy) + bot * fy).round() as u8;
    }
    Rgb(out)
}

/// The frame `f` cut out of `src` as a straight rectangle of [`Frame::size`]; what lies outside
/// the scan is white.
pub fn warp(src: &RgbImage, f: &Frame) -> Result<RgbImage, EditError> {
    f.check(src.width(), src.height())?;
    let (ow, oh) = f.size();
    let map = Square::onto(f.quad);
    let (w, h) = (src.width() as f32, src.height() as f32);
    // from the turned scan back into the scan: turned the other way around the middle
    let (s, c) = (-f.angle).to_radians().sin_cos();
    let white = Rgb([255, 255, 255]);
    Ok(RgbImage::from_fn(ow, oh, |i, j| {
        let (x, y) = map.at((i as f32 + 0.5) / ow as f32, (j as f32 + 0.5) / oh as f32);
        let (dx, dy) = (x - w / 2.0, y - h / 2.0);
        let (rx, ry) = (w / 2.0 + dx * c - dy * s, h / 2.0 + dx * s + dy * c);
        sample(src, rx - 0.5, ry - 0.5, white)
    }))
}

/// `img` turned clockwise by `turn` degrees (0, 90, 180, 270).
pub fn turned(img: RgbImage, turn: u16) -> RgbImage {
    match turn % 360 {
        90 => imageops::rotate90(&img),
        180 => imageops::rotate180(&img),
        270 => imageops::rotate270(&img),
        _ => img,
    }
}

/// `img` scanned at `from` dpi as if scanned at `to` dpi.
pub fn rescaled(img: RgbImage, from: u16, to: u16) -> RgbImage {
    if from == to || from == 0 || to == 0 {
        return img;
    }
    let f = f64::from(to) / f64::from(from);
    let w = ((f64::from(img.width()) * f).round() as u32).max(1);
    let h = ((f64::from(img.height()) * f).round() as u32).max(1);
    imageops::resize(&img, w, h, imageops::FilterType::Triangle)
}

/// Two pages as one: `first` left of `second` (`side_by_side`) or above it, each centred across
/// the other direction, on white.
pub fn join(first: &RgbImage, second: &RgbImage, side_by_side: bool) -> RgbImage {
    let (aw, ah) = first.dimensions();
    let (bw, bh) = second.dimensions();
    let (w, h) = if side_by_side {
        (aw + bw, ah.max(bh))
    } else {
        (aw.max(bw), ah + bh)
    };
    let mut out = RgbImage::from_pixel(w, h, Rgb([255, 255, 255]));
    if side_by_side {
        imageops::replace(&mut out, first, 0, i64::from((h - ah) / 2));
        imageops::replace(&mut out, second, i64::from(aw), i64::from((h - bh) / 2));
    } else {
        imageops::replace(&mut out, first, i64::from((w - aw) / 2), 0);
        imageops::replace(&mut out, second, i64::from((w - bw) / 2), i64::from(ah));
    }
    out
}

/// A picture read from an image file, upright as its camera said.
#[derive(Debug, Clone)]
pub struct Picture {
    pub image: RgbImage,
    /// The resolution the file names, when it names a sensible one.
    pub dpi: Option<u16>,
}

/// Whether `bytes` are a PDF file.
pub fn is_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
}

/// A JPEG or PNG file as a picture: turned as its Exif orientation says, transparency on white.
pub fn read_picture(bytes: &[u8]) -> Result<Picture, EditError> {
    let format = if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        ImageFormat::Jpeg
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageFormat::Png
    } else {
        return Err(EditError::Format);
    };
    let decode = |e: image::ImageError| EditError::Decode(e.to_string());
    let mut decoder = ImageReader::with_format(Cursor::new(bytes), format)
        .into_decoder()
        .map_err(decode)?;
    let orientation = decoder.orientation().map_err(decode)?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(decode)?;
    img.apply_orientation(orientation);
    let image = if img.color().has_alpha() {
        let rgba = img.to_rgba8();
        RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
            let [r, g, b, a] = rgba.get_pixel(x, y).0;
            let over =
                |v: u8| ((u32::from(v) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
            Rgb([over(r), over(g), over(b)])
        })
    } else {
        img.to_rgb8()
    };
    let dpi = match format {
        ImageFormat::Jpeg => jfif_dpi(bytes),
        _ => png_dpi(bytes),
    }
    .filter(|d| DPI_RANGE.contains(d));
    Ok(Picture { image, dpi })
}

/// The resolution a JPEG's JFIF header names (dots per inch or per centimetre).
fn jfif_dpi(jpeg: &[u8]) -> Option<u16> {
    let at = jpeg.windows(5).take(64).position(|w| w == b"JFIF\0")?;
    let d = jpeg.get(at + 5..at + 12)?;
    let (units, x) = (d[2], u16::from_be_bytes([d[3], d[4]]));
    match units {
        1 => Some(x),
        2 => Some((f32::from(x) * 2.54).round() as u16),
        _ => None,
    }
}

/// The resolution a PNG's `pHYs` chunk names (pixels per metre).
fn png_dpi(png: &[u8]) -> Option<u16> {
    let mut i = 8;
    while i + 8 <= png.len() {
        let len = u32::from_be_bytes(png[i..i + 4].try_into().ok()?) as usize;
        let kind = &png[i + 4..i + 8];
        if kind == b"pHYs" {
            let d = png.get(i + 8..i + 17)?;
            let x = u32::from_be_bytes(d[0..4].try_into().ok()?);
            return (d[8] == 1).then(|| (f64::from(x) * 0.0254).round() as u16);
        }
        if kind == b"IDAT" || kind == b"IEND" {
            return None;
        }
        i = i.checked_add(12 + len)?;
    }
    None
}

/// The resolution of a picture that names none: its long side taken as an A4 page's (297 mm),
/// within 72 and 600 dpi.
pub fn guess_dpi(width: u32, height: u32) -> u16 {
    let long = f64::from(width.max(height));
    (long / (297.0 / 25.4)).round().clamp(72.0, 600.0) as u16
}

/// `img` as a colour JPEG of [`PICTURE_QUALITY`].
pub fn encode_jpeg(img: &RgbImage) -> Result<Vec<u8>, EditError> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, PICTURE_QUALITY)
        .encode_image(img)
        .map_err(|e| EditError::Encode(e.to_string()))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;

    /// White paper 400 x 300 with a black square at (100..140, 50..90).
    fn page() -> RgbImage {
        RgbImage::from_fn(400, 300, |x, y| {
            if (100..140).contains(&x) && (50..90).contains(&y) {
                Rgb([0, 0, 0])
            } else {
                Rgb([250, 250, 250])
            }
        })
    }

    #[test]
    fn the_whole_frame_gives_the_scan_back() {
        let src = page();
        let out = warp(&src, &Frame::whole(400, 300)).unwrap();
        assert_eq!(out.dimensions(), (400, 300));
        assert_eq!(out.get_pixel(120, 70).0, [0, 0, 0]);
        assert_eq!(out.get_pixel(10, 10).0, [250, 250, 250]);
    }

    #[test]
    fn a_rectangle_cuts_exactly_that_part() {
        let f = Frame {
            angle: 0.0,
            quad: [[90.0, 40.0], [190.0, 40.0], [190.0, 140.0], [90.0, 140.0]],
        };
        let out = warp(&page(), &f).unwrap();
        assert_eq!(out.dimensions(), (100, 100));
        // the square now starts at (10, 10)
        assert_eq!(out.get_pixel(12, 12).0, [0, 0, 0]);
        assert_eq!(out.get_pixel(8, 8).0, [250, 250, 250]);
        assert_eq!(out.get_pixel(52, 52).0, [250, 250, 250]);
    }

    #[test]
    fn a_turned_frame_turns_the_scan_back() {
        // the scan turned by 30 degrees clockwise around its middle (200, 150), same size: the
        // square's middle (120, 70) lies 80 px left of and above it and turns to (170.7, 40.7)
        let f = Frame {
            angle: 30.0,
            ..Frame::whole(400, 300)
        };
        let out = warp(&page(), &f).unwrap();
        let p = out.get_pixel(170, 41).0;
        assert!(p[0] < 30, "{p:?}");
        assert!(out.get_pixel(120, 70).0[0] > 200);
        // the corners that turned in from outside are white
        assert_eq!(out.get_pixel(0, 299).0, [255, 255, 255]);
    }

    #[test]
    fn a_skewed_quadrilateral_is_set_straight() {
        // a trapezoid narrower at the top: its top corners map onto the output's top corners
        let f = Frame {
            angle: 0.0,
            quad: [[120.0, 20.0], [280.0, 20.0], [380.0, 280.0], [20.0, 280.0]],
        };
        assert_eq!(f.size(), (360, 279));
        let src = RgbImage::from_fn(400, 300, |x, y| {
            if (115..125).contains(&x) && (15..25).contains(&y) {
                Rgb([0, 0, 0])
            } else {
                Rgb([255, 255, 255])
            }
        });
        let out = warp(&src, &f).unwrap();
        assert!(out.get_pixel(1, 1).0[0] < 100);
        assert!(out.get_pixel(180, 130).0[0] > 200);
    }

    #[test]
    fn unusable_frames_are_refused() {
        let ok = Frame {
            angle: 0.0,
            quad: [[10.0, 10.0], [200.0, 10.0], [200.0, 200.0], [10.0, 200.0]],
        };
        assert!(ok.check(400, 300).is_ok());
        let crossed = Frame {
            quad: [[10.0, 10.0], [200.0, 200.0], [200.0, 10.0], [10.0, 200.0]],
            ..ok
        };
        let tiny = Frame {
            quad: [[10.0, 10.0], [15.0, 10.0], [15.0, 15.0], [10.0, 15.0]],
            ..ok
        };
        let far = Frame {
            quad: [[10.0, 10.0], [2000.0, 10.0], [2000.0, 200.0], [10.0, 200.0]],
            ..ok
        };
        let turned = Frame { angle: 60.0, ..ok };
        let nan = Frame {
            angle: f32::NAN,
            ..ok
        };
        for f in [crossed, tiny, far, turned, nan] {
            assert_eq!(warp(&page(), &f).unwrap_err(), EditError::Frame, "{f:?}");
        }
    }

    /// A card 500 x 320 px turned by `deg` on the light grey feeder 1304 x 600, with a dark
    /// edge line and a bar of print.
    fn card_scan(deg: f32) -> RgbImage {
        let (cx, cy) = (650.0, 300.0);
        let (s, c) = deg.to_radians().sin_cos();
        RgbImage::from_fn(1304, 600, |x, y| {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
            let inside = u.abs() <= 250.0 && v.abs() <= 160.0;
            let edge = inside && (250.0 - u.abs() < 2.5 || 160.0 - v.abs() < 2.5);
            let print = inside && (-150.0..150.0).contains(&u) && (-20.0..0.0).contains(&v);
            let g = if edge {
                185
            } else if print {
                40
            } else if inside {
                250
            } else {
                238
            };
            Rgb([g, g, g])
        })
    }

    #[test]
    fn the_automatic_frame_is_what_the_automatic_cut_takes() {
        for deg in [0.0f32, 3.0] {
            let scan = card_scan(deg);
            let cut = crate::crop::crop_image(&scan).expect("a card");
            let f = auto_frame(&scan);
            // the frame turns the card straight
            assert!((f.angle + deg).abs() < 0.3, "{deg}: {f:?}");
            let (w, h) = f.size();
            assert!(
                w.abs_diff(cut.width()) <= 1 && h.abs_diff(cut.height()) <= 1,
                "{deg}: {f:?}"
            );
            let mine = warp(&scan, &f).unwrap();
            // the print sits in the same place in both
            let (mx, my) = (mine.width() / 2, mine.height() / 2 - 10);
            assert!(mine.get_pixel(mx, my).0[0] < 80, "{deg}");
            assert!(cut.get_pixel(cut.width() / 2, cut.height() / 2 - 10).0[0] < 80);
        }
        // no paper: the whole scan
        let plain = RgbImage::from_pixel(300, 200, Rgb([250, 250, 250]));
        assert_eq!(auto_frame(&plain), Frame::whole(300, 200));
    }

    #[test]
    fn two_pages_join_both_ways() {
        let a = RgbImage::from_pixel(100, 200, Rgb([0, 0, 0]));
        let b = RgbImage::from_pixel(50, 100, Rgb([200, 0, 0]));
        let side = join(&a, &b, true);
        assert_eq!(side.dimensions(), (150, 200));
        assert_eq!(side.get_pixel(10, 10).0, [0, 0, 0]);
        // the smaller page is centred: white above and below it
        assert_eq!(side.get_pixel(120, 10).0, [255, 255, 255]);
        assert_eq!(side.get_pixel(120, 100).0, [200, 0, 0]);
        let stacked = join(&a, &b, false);
        assert_eq!(stacked.dimensions(), (100, 300));
        assert_eq!(stacked.get_pixel(50, 250).0, [200, 0, 0]);
        assert_eq!(stacked.get_pixel(5, 250).0, [255, 255, 255]);
    }

    #[test]
    fn pictures_keep_their_resolution_or_get_one() {
        let img = page();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(&img)
            .unwrap();
        let p = read_picture(&jpeg).unwrap();
        assert_eq!(p.image.dimensions(), (400, 300));
        // the encoder writes JFIF without a density in dots per inch
        assert!(p.dpi.is_none() || p.dpi == Some(72), "{:?}", p.dpi);
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(img.as_raw(), 400, 300, image::ExtendedColorType::Rgb8)
            .unwrap();
        let p = read_picture(&png).unwrap();
        assert_eq!(p.image.get_pixel(120, 70).0, [0, 0, 0]);
        assert_eq!(guess_dpi(2480, 3508), 300);
        assert_eq!(guess_dpi(100, 50), 72);
    }

    #[test]
    fn a_png_names_its_resolution_and_transparency_turns_white() {
        // a 2 x 1 RGBA PNG: one opaque black pixel, one fully transparent one, 300 dpi
        let rgba = [0u8, 0, 0, 255, 0, 0, 0, 0];
        let mut png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png, 2, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_pixel_dims(Some(png::PixelDimensions {
                xppu: 11811,
                yppu: 11811,
                unit: png::Unit::Meter,
            }));
            enc.write_header().unwrap().write_image_data(&rgba).unwrap();
        }
        let p = read_picture(&png).unwrap();
        assert_eq!(p.dpi, Some(300));
        assert_eq!(p.image.get_pixel(0, 0).0, [0, 0, 0]);
        assert_eq!(p.image.get_pixel(1, 0).0, [255, 255, 255]);
    }

    #[test]
    fn other_files_are_refused() {
        assert_eq!(read_picture(b"GIF89a....").unwrap_err(), EditError::Format);
        assert!(matches!(
            read_picture(&[0xff, 0xd8, 0xff, 0xe0, 0, 2]),
            Err(EditError::Decode(_))
        ));
        assert!(is_pdf(b"%PDF-1.7\n"));
    }
}
