//! Where a photo begins in its cut-out: a cut keeps a few millimetres of the feeder around the
//! paper (see [`crate::crop`]), which is right for a letter and shows as a grey frame around a
//! photo.
//!
//! From each side the lines along the edge are looked at one by one. The feeder and the shadow
//! on it are plain and neutral all along the line; the picture, or the lighter paper around it,
//! is not. A side whose margin holds anything else keeps its margin: the paper was then found
//! inside the picture, and what lies there must not be lost.

use image::RgbImage;

/// A line is plain when nine tenths of it lie within this many grey steps.
const SPREAD: f32 = 26.0;
/// A plain line with more colour than this is part of a picture (a blue sky).
const CHROMA: f32 = 14.0;
/// Paper is lighter than the feeder by more than this.
const LIGHTER: f32 = 5.0;
/// Past the edge found, a line darker than the feeder by more than this is no shadow.
const SHADOW: f32 = 50.0;
/// In millimetres: how far inside the edge found the picture may begin.
const REACH_MM: f32 = 1.0;
/// In millimetres: how much of the margin at the edge found may hold the picture already.
const NEAR_MM: f32 = 0.5;
/// In millimetres: taken off past the line where the picture begins.
const SOFT_MM: f32 = 0.3;
/// How much of the margin must be plain.
const PLAIN_SHARE: f32 = 0.9;

/// One line along an edge.
struct Line {
    median: f32,
    plain: bool,
}

fn line(img: &RgbImage, side: usize, at: u32) -> Line {
    let (w, h) = img.dimensions();
    let along = if side < 2 { h } else { w };
    // the corners may be round, and the margins of the sides next to this one lie there
    let (from, to) = (along / 10, along - along / 10);
    let mut grey = Vec::new();
    let mut chroma = Vec::new();
    for i in (from..to).step_by(((to - from) / 300).max(1) as usize) {
        let (x, y) = match side {
            0 => (at, i),
            1 => (w - 1 - at, i),
            2 => (i, at),
            _ => (i, h - 1 - at),
        };
        let [r, g, b] = img.get_pixel(x, y).0.map(f32::from);
        grey.push(0.299 * r + 0.587 * g + 0.114 * b);
        chroma.push(r.max(g).max(b) - r.min(g).min(b));
    }
    grey.sort_by(f32::total_cmp);
    chroma.sort_by(f32::total_cmp);
    let n = grey.len();
    Line {
        median: grey[n / 2],
        plain: grey[n - 1 - n / 20] - grey[n / 20] <= SPREAD && chroma[n / 2] <= CHROMA,
    }
}

/// How many pixels to take off the left, right, top and bottom of `img`, a photo cut out with
/// `margin` pixels of feeder on each side (0: that side has none), whose grey is `feeder`. `mm`
/// are the pixels of a millimetre.
pub(crate) fn trims(img: &RgbImage, margin: [f32; 4], feeder: f32, mm: f32) -> [u32; 4] {
    std::array::from_fn(|k| {
        let across = if k < 2 { img.width() } else { img.height() };
        let edge = margin[k].round().max(0.0) as u32;
        let reach = edge + (REACH_MM * mm).round() as u32;
        // a cut this small has no room for it
        if edge == 0 || reach * 4 > across {
            return 0;
        }
        let near = edge.saturating_sub((NEAR_MM * mm).round() as u32);
        // however light: before the leading edge lies the scanner's white glow
        let sure = (0..near).filter(|&i| line(img, k, i).plain);
        if (sure.count() as f32) < PLAIN_SHARE * near as f32 {
            return 0;
        }
        // the feeder ends here
        let mut at = near;
        while at < reach {
            let l = line(img, k, at);
            let shadow = at < edge || l.median >= feeder - SHADOW;
            if !(l.plain && shadow && l.median <= feeder + LIGHTER) {
                break;
            }
            at += 1;
        }
        // the shadow right at the edge is uneven where the photo is a little askew
        at = at.max(edge);
        // the light rim of the paper between it and the picture, if that begins soon
        let rim = (at..reach).find(|&i| {
            let l = line(img, k, i);
            !l.plain || l.median < feeder - SHADOW
        });
        // the edge itself is soft, and never quite straight
        rim.unwrap_or(at) + (SOFT_MM * mm).ceil() as u32
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crop::{Cropped, crop_photo, photo_cut};
    use image::Rgb;

    /// Pixels of a millimetre in these scans.
    const MM: f32 = 2608.0 / 221.0;

    /// What the photo shows `u`, `v` pixels from its left top corner.
    type Picture = fn(f32, f32) -> [u8; 3];

    /// Colours and shapes up to the edge.
    fn landscape(u: f32, v: f32) -> [u8; 3] {
        let wave = ((u / 37.0).sin() * (v / 29.0).cos() * 50.0) as i32;
        [90, 120, 60].map(|c| (c + wave) as u8)
    }

    /// A white studio background, a dark figure down to the bottom, where the paper shows as a
    /// light rim (as in a real one).
    fn portrait(u: f32, v: f32) -> [u8; 3] {
        if (1000.0..1192.0).contains(&v) || ((u - 425.0).hypot(v - 420.0) < 220.0) {
            [40, 38, 42]
        } else {
            [253, 253, 253]
        }
    }

    /// A dark, even evening scene.
    fn night(_: f32, _: f32) -> [u8; 3] {
        [30, 32, 36]
    }

    /// A photo of 850 x 1200 pixels (72 x 102 mm) on the feeder, turned by `deg`, with the
    /// shadow the scanner shows along its left.
    fn scan(picture: Picture, deg: f32) -> RgbImage {
        let (s, c) = deg.to_radians().sin_cos();
        RgbImage::from_fn(2608, 1500, |x, y| {
            let (dx, dy) = (x as f32 - 1300.0, y as f32 - 750.0);
            let (u, v) = (dx * c + dy * s + 425.0, -dx * s + dy * c + 600.0);
            if (0.0..850.0).contains(&u) && (0.0..1200.0).contains(&v) {
                return Rgb(picture(u, v));
            }
            // the thin line the paper's edge throws all around
            if (-3.0..853.0).contains(&u) && (-3.0..1203.0).contains(&v) {
                return Rgb([170; 3]);
            }
            let beside = (0.0..1200.0).contains(&v) && (-30.0..0.0).contains(&u);
            let shade = if beside { 35.0 * (1.0 + u / 30.0) } else { 0.0 };
            Rgb([(242.0 - shade) as u8; 3])
        })
    }

    #[test]
    fn a_photo_is_cut_at_its_edges() {
        for (name, picture) in [
            ("landscape", landscape as Picture),
            ("portrait", portrait),
            ("night", night),
        ] {
            for deg in [0.0, 1.5, -3.0] {
                let img = scan(picture, deg);
                let Cropped::Cut(out) = crop_photo(&img) else {
                    panic!("{name} {deg}: not found");
                };
                // not the feeder's frame, and at most a millimetre of the photo on each side
                for (is, was) in [(out.width(), 850.0), (out.height(), 1200.0)] {
                    let off = is as f32 - was;
                    assert!(
                        (-2.0 * MM..=0.0).contains(&off),
                        "{name} {deg}: {} x {}",
                        out.width(),
                        out.height()
                    );
                }
                let p = photo_cut(&img).unwrap();
                assert_eq!(
                    (p.width.round() as u32, p.height.round() as u32),
                    out.dimensions()
                );
                assert!((p.cx - 1300.0).abs() < MM && (p.cy - 750.0).abs() < MM);
                let with_margin = crate::crop::crop_image(&img).unwrap();
                assert!(with_margin.width() > out.width(), "documents keep theirs");
            }
        }
    }

    #[test]
    fn the_scanners_glow_before_the_photo_goes_too() {
        // as on an iX1600: white, not the feeder's grey, up to a photo that is dark there
        let img = RgbImage::from_fn(600, 800, |x, y| {
            Rgb(match ((12..588).contains(&x), y) {
                (true, 18..788) => night(0.0, 0.0),
                (true, 0..18) => [254; 3],
                _ => [242; 3],
            })
        });
        let [l, r, t, b] = trims(&img, [12.0; 4], 242.0, MM);
        assert!((18..=24).contains(&t), "{t}");
        for side in [l, r, b] {
            assert!((12..=18).contains(&side), "{l} {r} {t} {b}");
        }
    }

    #[test]
    fn a_side_with_something_in_its_margin_keeps_it() {
        let feeder = RgbImage::from_fn(600, 800, |x, y| {
            let photo = (40..560).contains(&x) && (40..760).contains(&y);
            // the paper was found inside the picture on the right: it goes on in the margin
            let more = x >= 560 && (40..760).contains(&y);
            Rgb(match photo || more {
                true => landscape(x as f32, y as f32),
                false => [242; 3],
            })
        });
        let [l, r, t, b] = trims(&feeder, [40.0; 4], 242.0, MM);
        assert_eq!(r, 0);
        for side in [l, t, b] {
            assert!((40..=46).contains(&side), "{l} {r} {t} {b}");
        }
        // no margin, nothing to take off
        assert_eq!(trims(&feeder, [0.0; 4], 242.0, MM), [0; 4]);
    }
}
