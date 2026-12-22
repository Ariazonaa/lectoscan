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
//! - Cut off: the scan ends before the paper does (see [`paper_at_end`]): judged on the scan as it came.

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

/// Scan rows compared at both ends for [`paper_at_end`].
const END_ROWS: u32 = 4;
/// The width of the blocks compared there, in millimetres.
const END_BLOCK_MM: f32 = 2.0;
/// Blocks that must differ (8 mm of paper or print), in brightness by at least [`END_STEP`]: the
/// plain feeder at the two ends of a scan differs by 2 or less.
const END_BLOCKS: usize = 4;
const END_STEP: f32 = 6.0;
/// …and at least one of them by this much: tinted paper that fills the scan varies by less.
const END_STRONG: f32 = 10.0;
/// The plain feeder: this bright (paper is white, 253 and more), neighbouring blocks alike.
const FEEDER: std::ops::RangeInclusive<f32> = 200.0..=252.0;
const FEEDER_STEP: f32 = 6.0;
/// The share of the other end that must be the plain feeder.
const MIN_FEEDER: f32 = 0.6;

/// The ends of a scan at which paper runs out of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PaperAtEnd {
    pub top: bool,
    pub bottom: bool,
}

/// At which ends of the scan `img` (as it came, not cut) paper or print runs out of it. At the
/// scan's end that means a part is missing: a narrow receipt that was pulled in askew leaves the
/// middle, and the scanner takes that for the paper's end. A complete scan has a strip of the
/// plain feeder after the paper; at its start the corner of a slanted card may lie in the first
/// rows, which is no loss (the caller knows which end is which). An end counts when it is not
/// the plain feeder and differs from the other end, where most of the width is feeder. Scans
/// without the feeder at either end say nothing.
pub fn paper_at_end(img: &RgbImage, dpi: u16) -> PaperAtEnd {
    let (w, h) = img.dimensions();
    let block = ((f32::from(dpi) * END_BLOCK_MM / 25.4) as u32).max(1);
    if h < 4 * END_ROWS || w < 10 * block {
        return PaperAtEnd::default();
    }
    let level = |from: u32| -> Vec<f32> {
        (0..w / block)
            .map(|b| {
                let mut sum = 0u64;
                for y in from..from + END_ROWS {
                    for x in b * block..(b + 1) * block {
                        let [r, g, b] = img.get_pixel(x, y).0;
                        sum += u64::from(r) * 299 + u64::from(g) * 587 + u64::from(b) * 114;
                    }
                }
                sum as f32 / 1000.0 / (block * END_ROWS) as f32
            })
            .collect()
    };
    let (top, bottom) = (level(0), level(h - END_ROWS));
    let plain = |v: &[f32], i: usize| {
        FEEDER.contains(&v[i]) && (i == 0 || (v[i] - v[i - 1]).abs() <= FEEDER_STEP)
    };
    let feeder = |v: &[f32]| (0..v.len()).filter(|i| plain(v, *i)).count();
    // rows the scanner never filled have one colour: a missing picture, not paper
    let empty = |v: &[f32]| v.iter().all(|l| (l - v[0]).abs() < 0.5);
    let steps = || top.iter().zip(&bottom).map(|(a, b)| (a - b).abs());
    let differ = steps().filter(|d| *d >= END_STEP).count() >= END_BLOCKS
        && steps().any(|d| d >= END_STRONG);
    let runs_out = |end: &[f32], other: &[f32]| {
        differ
            && feeder(end) < end.len()
            && !empty(end)
            && feeder(other) as f32 >= other.len() as f32 * MIN_FEEDER
    };
    PaperAtEnd {
        top: runs_out(&top, &bottom),
        bottom: runs_out(&bottom, &top),
    }
}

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

    /// A receipt 80 mm wide at 100 dpi, slanted, on the feeder of an iX1600 (darker at the
    /// sides), with lines of print; the paper begins 40 rows into the scan and ends at `paper_end`.
    fn receipt(rows: u32, paper_end: u32, paper: u8) -> RgbImage {
        RgbImage::from_fn(869, rows, |x, y| {
            let feeder = 246 - (x.abs_diff(434) / 26) as u8;
            let left = 300 + y / 8;
            let on = (40..paper_end).contains(&y) && (left..left + 315).contains(&x);
            let print = on && y % 14 < 7 && x % 9 < 4 && (left + 20..left + 290).contains(&x);
            Rgb([if print {
                70
            } else if on {
                paper
            } else {
                feeder
            }; 3])
        })
    }

    #[test]
    fn a_scan_that_ends_before_the_paper_is_told() {
        assert!(
            paper_at_end(&receipt(650, 2000, 255), 100).bottom,
            "print and paper"
        );
        // the page may have been turned upside down before
        let turned = image::imageops::rotate180(&receipt(650, 2000, 255));
        assert_eq!(
            paper_at_end(&turned, 100),
            PaperAtEnd {
                top: true,
                bottom: false
            }
        );
        // the scan ends between two lines of print: the paper alone tells
        let between = receipt(655, 2000, 255);
        assert!(between.rows().next_back().unwrap().all(|p| p.0[0] > 200));
        assert!(paper_at_end(&between, 100).bottom, "paper only");
    }

    #[test]
    fn a_complete_scan_is_not_cut_off() {
        assert!(
            !paper_at_end(&receipt(1050, 1000, 255), 100).bottom,
            "receipt"
        );
        assert!(
            !paper_at_end(&receipt(1050, 40, 255), 100).bottom,
            "nothing but the feeder"
        );
        // no feeder at either end: a page that fills the scan, also with print at one end
        assert!(
            !paper_at_end(&page(255, 20, 26), 50).bottom,
            "page without the feeder"
        );
        let mut full = page(240, 20, 20);
        for x in 0..413 {
            full.put_pixel(x, 0, Rgb([(x % 200) as u8; 3]));
            full.put_pixel(x, 584, Rgb([(x % 90) as u8; 3]));
        }
        assert!(!paper_at_end(&full, 50).bottom, "picture to both ends");
        // tinted, shaded paper that fills the scan
        let shaded = RgbImage::from_fn(1240, 1748, |x, y| {
            Rgb([240 + ((x / 40 + y / 60) % 9) as u8; 3])
        });
        assert!(!paper_at_end(&shaded, 300).bottom, "shaded paper");
        // rows the scanner left black
        let mut black = receipt(1050, 1000, 255);
        for y in 1030..1050 {
            for x in 0..869 {
                black.put_pixel(x, y, Rgb([0; 3]));
            }
        }
        assert!(!paper_at_end(&black, 100).bottom, "unfilled rows");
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
