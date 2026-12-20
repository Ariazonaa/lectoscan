//! Hints about a prepared page, for checking a scan before saving: very dark or very light, text
//! that may still stand askew, very little text, two sheets drawn in at once. Only hints: nothing
//! is changed or left out because of them.
//!
//! - Very dark: the page's mean brightness is below [`DARK_MEAN`] (paper is about 240; a black
//!   sheet, a dark photo or the lid of a scanner left open come out far below).
//! - Very light: even the darkest [`INK_SHARE`] of the page is lighter than [`LIGHT_INK`] (black
//!   print is below 100): faded print, or a scan that came out too light. Not for blank pages.
//! - Askew: the text lines lie at an angle of at least [`ASKEW_DEG`], but the page was not
//!   turned straight (too few lines, or too unclear, see [`crate::deskew::Skew::turns`]).
//! - Little text: fewer than [`LITTLE_TEXT_WORDS`] words were read on a page that is not blank,
//!   with a profile for documents.
//! - Two sheets: a sheet at least [`LONG_SHARE`] times as long as the others of its scan while
//!   about as wide (two sheets overlapping in the feeder). The length alone says it: the
//!   scanner's own double feed detection is not asked here.

use image::RgbImage;

use crate::deskew::{MIN_LINES, Skew};

/// A page darker than this on average (0..255) is very dark.
pub const DARK_MEAN: u8 = 90;
/// A page whose darkest [`INK_SHARE`] is lighter than this (0..255) is very light.
pub const LIGHT_INK: u8 = 150;
/// The share of the darkest pixels looked at for [`LIGHT_INK`]: about one line of print on an
/// A4 page.
pub const INK_SHARE: f64 = 0.0005;
/// Text lines at this angle (degrees) or more, not turned straight, count as askew.
pub const ASKEW_DEG: f32 = 1.0;
/// Fewer words than this on a page of a document are little text.
pub const LITTLE_TEXT_WORDS: usize = 10;
/// A sheet this many times as long as the others of its scan may be two sheets…
pub const LONG_SHARE: f32 = 1.4;
/// …when its width differs from theirs by at most this share (a receipt next to letters is
/// narrower).
pub const WIDTH_SHARE: f32 = 0.15;

/// How light a page is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Brightness {
    /// Mean brightness (0 black, 255 white).
    pub mean: u8,
    /// The brightness the darkest [`INK_SHARE`] of the page is darker than.
    pub ink: u8,
}

impl Brightness {
    /// The page is very dark.
    pub fn dark(&self) -> bool {
        self.mean < DARK_MEAN
    }

    /// The page is very light (only meaningful for a page that is not blank).
    pub fn light(&self) -> bool {
        self.ink > LIGHT_INK
    }
}

/// The brightness of `img`, from every second pixel in both directions.
pub fn brightness(img: &RgbImage) -> Brightness {
    let mut hist = [0u64; 256];
    let mut sum = 0u64;
    let mut n = 0u64;
    for y in (0..img.height()).step_by(2) {
        for x in (0..img.width()).step_by(2) {
            let [r, g, b] = img.get_pixel(x, y).0;
            // Rec. 601 luma, as the grey pages are made
            let l = (u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000;
            hist[l as usize] += 1;
            sum += u64::from(l);
            n += 1;
        }
    }
    if n == 0 {
        return Brightness::default();
    }
    let wanted = ((n as f64 * INK_SHARE).ceil() as u64).max(1);
    let mut seen = 0u64;
    let mut ink = 255u8;
    for (v, count) in hist.iter().enumerate() {
        seen += count;
        if seen >= wanted {
            ink = v as u8;
            break;
        }
    }
    Brightness {
        mean: (sum / n) as u8,
        ink,
    }
}

/// Whether the text lines of a page measured as `skew` stand askew although the page was not
/// turned (`turned`: it was turned straight by them).
pub fn askew(skew: Option<&Skew>, turned: bool) -> bool {
    !turned && skew.is_some_and(|s| s.lines >= MIN_LINES && s.angle.abs() >= ASKEW_DEG)
}

/// Whether `words` read on a page that is not blank are little text.
pub fn little_text(words: usize) -> bool {
    words < LITTLE_TEXT_WORDS
}

/// For each sheet of a scan, given as its paper's (width, length) in millimetres, whether it may
/// be two sheets drawn in at once: much longer than the median of the other sheets and about as
/// wide. A scan of one sheet says nothing.
pub fn long_sheets(sheets: &[(f32, f32)]) -> Vec<bool> {
    let median = |mut v: Vec<f32>| -> Option<f32> {
        if v.is_empty() {
            return None;
        }
        v.sort_by(f32::total_cmp);
        Some(v[v.len() / 2])
    };
    sheets
        .iter()
        .enumerate()
        .map(|(i, &(w, l))| {
            let others = |pick: fn(&(f32, f32)) -> f32| {
                median(
                    sheets
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| *j != i)
                        .map(|(_, s)| pick(s))
                        .collect(),
                )
            };
            match (others(|s| s.0), others(|s| s.1)) {
                (Some(ow), Some(ol)) if ow > 0.0 && ol > 0.0 => {
                    l >= ol * LONG_SHARE && (w - ow).abs() <= ow * WIDTH_SHARE
                }
                _ => false,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn page(paper: u8, ink: u8, lines: u32) -> RgbImage {
        // A4 at 50 dpi with `lines` bars of print
        let mut img = RgbImage::from_pixel(413, 585, Rgb([paper; 3]));
        for l in 0..lines {
            for y in 60 + l * 20..60 + l * 20 + 6 {
                for x in 40..370 {
                    img.put_pixel(x, y, Rgb([ink; 3]));
                }
            }
        }
        img
    }

    #[test]
    fn dark_and_light_pages_are_told() {
        let normal = brightness(&page(240, 20, 20));
        assert!(!normal.dark() && !normal.light(), "{normal:?}");
        let dark = brightness(&page(60, 20, 20));
        assert!(dark.dark(), "{dark:?}");
        let faded = brightness(&page(245, 190, 20));
        assert!(faded.light() && !faded.dark(), "{faded:?}");
        // one line of black print is enough not to be light
        let one = brightness(&page(240, 20, 1));
        assert!(!one.light(), "{one:?}");
        assert_eq!(brightness(&RgbImage::new(0, 0)), Brightness::default());
    }

    #[test]
    fn askew_needs_text_an_angle_and_no_turn() {
        let skew = |angle: f32, lines: usize| Skew {
            angle,
            lines,
            confidence: 3.0,
            width_mm: 150.0,
        };
        assert!(askew(Some(&skew(2.0, 12)), false));
        assert!(askew(Some(&skew(-1.5, 12)), false));
        assert!(!askew(Some(&skew(2.0, 12)), true), "turned straight");
        assert!(!askew(Some(&skew(0.4, 12)), false), "straight enough");
        assert!(!askew(Some(&skew(3.0, 2)), false), "too few lines to say");
        assert!(!askew(None, false));
    }

    #[test]
    fn little_text_is_a_few_words() {
        assert!(little_text(0));
        assert!(little_text(9));
        assert!(!little_text(10));
    }

    #[test]
    fn a_much_longer_sheet_of_the_same_width_may_be_two() {
        let a4 = (210.0, 297.0);
        let marks = long_sheets(&[a4, a4, (210.0, 520.0), a4]);
        assert_eq!(marks, vec![false, false, true, false]);
        // a receipt is long but narrow; a single sheet says nothing
        assert_eq!(long_sheets(&[a4, (80.0, 600.0)]), vec![false, false]);
        assert_eq!(long_sheets(&[(210.0, 600.0)]), vec![false]);
        // two sheets: the longer one is compared with the other
        assert_eq!(long_sheets(&[a4, (212.0, 450.0)]), vec![false, true]);
        assert!(long_sheets(&[]).is_empty());
    }
}
