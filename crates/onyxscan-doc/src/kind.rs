//! What kind of paper a scanned document is: a business card, a till receipt, a photo or an
//! ordinary document. The automatic profile choice uses it to pick the profile a document is
//! saved with.
//!
//! The page is judged as cut to the paper (see [`crate::crop`], which leaves 1 to 3 mm of the
//! feeder on each side, so a cut page is up to [`CUT_MM`] larger than its paper):
//!
//! 1. Business card: about 85 x 55 mm (ISO ID-1 cards are 85.6 x 54) in either orientation.
//! 2. Till receipt: narrow and long, [`RECEIPT_MIN_MM`] to [`RECEIPT_MAX_MM`] wide and longer
//!    than [`RECEIPT_RATIO`] times its width; or any size with a till receipt's words (a total
//!    and at least two of VAT, receipt number, till, …; see `crate::fields`).
//! 3. Photo: mostly picture (see [`picture_share`]) and little text.
//! 4. Everything else is a document.
//!
//! Size comes first: it is certain, while words depend on text recognition.

use image::RgbImage;

/// What a document is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A letter, an invoice, a form: everything that is none of the others.
    Document,
    /// A till receipt.
    Receipt,
    /// A business card.
    Card,
    /// A photo.
    Photo,
}

impl Kind {
    /// A short English name for the log.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Document => "document",
            Kind::Receipt => "receipt",
            Kind::Card => "business card",
            Kind::Photo => "photo",
        }
    }
}

/// The long side of a business card (mm)…
pub const CARD_LONG_MM: f32 = 85.0;
/// …and its short side.
pub const CARD_SHORT_MM: f32 = 55.0;
/// A card may measure this much less than its size (a cut a little into the paper, a card
/// slightly smaller than the norm)…
pub const CARD_BELOW_MM: f32 = 5.0;
/// …and this much more: the feeder the cut leaves around it ([`CUT_MM`]) and a few mm.
pub const CARD_ABOVE_MM: f32 = CUT_MM + 3.0;
/// A cut page is at most this much larger than its paper, each way: 3 mm of feeder on each side
/// of a sheet that lay askew (see `crop::MARGIN`), 1 mm of a straight one.
pub const CUT_MM: f32 = 6.0;
/// A till receipt is at least this wide (mm; the narrowest common rolls are 57 mm)…
pub const RECEIPT_MIN_MM: f32 = 55.0;
/// …at most this wide (the widest common rolls are 80 mm; plus the cut's feeder)…
pub const RECEIPT_MAX_MM: f32 = 90.0 + CUT_MM;
/// …and longer than this many times its width.
pub const RECEIPT_RATIO: f32 = 1.5;
/// A page at least this share picture (see [`picture_share`]) may be a photo…
pub const PHOTO_SHARE: f32 = 0.5;
/// …when the text recognition found fewer words than this on it (a caption or a date print is
/// fine; a flyer full of text over a picture is a document).
pub const PHOTO_MAX_WORDS: usize = 40;

/// What is known about a document's first page.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Look {
    /// Width of the page as cut, in mm.
    pub width_mm: f32,
    /// Height of the page as cut, in mm.
    pub height_mm: f32,
    /// Share of the page that is picture (see [`picture_share`]), 0 to 1.
    pub picture: f32,
    /// The text recognition found a till receipt's words on it.
    pub receipt_words: bool,
    /// How many words the text recognition found; `None` when the page was not read.
    pub words: Option<usize>,
}

impl Look {
    /// The size of a page of `width` x `height` pixels scanned at `dpi` (0 counts as 300).
    pub fn sized(width: u32, height: u32, dpi: u16) -> Look {
        let px_mm = f32::from(if dpi == 0 { 300 } else { dpi }) / 25.4;
        Look {
            width_mm: width as f32 / px_mm,
            height_mm: height as f32 / px_mm,
            ..Look::default()
        }
    }
}

/// The kind of a document whose first page looks like `l` (see the module description).
pub fn classify(l: &Look) -> Kind {
    let (short, long) = if l.width_mm <= l.height_mm {
        (l.width_mm, l.height_mm)
    } else {
        (l.height_mm, l.width_mm)
    };
    let near = |have: f32, want: f32| (want - CARD_BELOW_MM..=want + CARD_ABOVE_MM).contains(&have);
    if near(long, CARD_LONG_MM) && near(short, CARD_SHORT_MM) {
        return Kind::Card;
    }
    if (RECEIPT_MIN_MM..=RECEIPT_MAX_MM).contains(&short) && long > RECEIPT_RATIO * short {
        return Kind::Receipt;
    }
    if l.receipt_words {
        return Kind::Receipt;
    }
    let few_words = l.words.is_none_or(|w| w < PHOTO_MAX_WORDS);
    if l.picture >= PHOTO_SHARE && few_words {
        return Kind::Photo;
    }
    Kind::Document
}

/// A square of the page is judged as a whole: this size (mm).
const CELL_MM: f32 = 1.0;
/// Within it every this many pixels each way are looked at.
const STEP: u32 = 2;
/// A pixel this close (0..255) to the paper's luminance or lighter is paper.
const PAPER_NEAR: u8 = 30;
/// A square with less than this share of paper pixels is picture: print leaves paper between
/// its strokes (a square over body text is mostly paper), a photo leaves none.
const MAX_PAPER_IN_PICTURE: f32 = 0.15;
/// The paper's luminance is the luminance this share of the pixels reaches (the lightest
/// ones)…
const PAPER_TOP: f32 = 0.02;
/// …but at least this: on a page without paper (a photo all over) the lightest pixels are the
/// photo's.
const MIN_PAPER: u8 = 128;

/// Luminance (0..255) of an RGB pixel.
fn luma([r, g, b]: [u8; 3]) -> u8 {
    ((u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000) as u8
}

/// The share of the page `img` (scanned at `dpi`) that is picture: squares of [`CELL_MM`]
/// with (almost) no paper in them. Print on paper leaves paper between its strokes, a photo, a
/// filled area or a large dark box does not. 0 for an empty image.
pub fn picture_share(img: &RgbImage, dpi: u16) -> f32 {
    let cells = picture_cells(img, dpi);
    if cells.picture.is_empty() {
        return 0.0;
    }
    cells.picture.iter().filter(|&&p| p).count() as f32 / cells.picture.len() as f32
}

/// The squares of [`CELL_MM`] a page is judged in, row by row, and which of them are picture.
pub(crate) struct Cells {
    /// Side of a square in pixels.
    pub cell: u32,
    /// Squares per row.
    pub columns: usize,
    pub picture: Vec<bool>,
}

/// Which squares of the page `img` (scanned at `dpi`) are picture (see [`picture_share`]).
pub(crate) fn picture_cells(img: &RgbImage, dpi: u16) -> Cells {
    let (w, h) = (img.width(), img.height());
    let px_mm = f32::from(if dpi == 0 { 300 } else { dpi }) / 25.4;
    let cell = ((CELL_MM * px_mm).round() as u32).max(STEP);
    if w == 0 || h == 0 {
        return Cells {
            cell,
            columns: 0,
            picture: Vec::new(),
        };
    }
    // the paper: the luminance the lightest pixels reach
    let mut counts = [0usize; 256];
    let mut seen = 0usize;
    for y in (0..h).step_by(4) {
        for x in (0..w).step_by(4) {
            counts[usize::from(luma(img.get_pixel(x, y).0))] += 1;
            seen += 1;
        }
    }
    let top = ((seen as f32 * PAPER_TOP).ceil() as usize).max(1);
    let mut lightest = 0usize;
    let mut paper = 255u8;
    for (l, n) in counts.iter().enumerate().rev() {
        lightest += n;
        if lightest >= top {
            paper = l as u8;
            break;
        }
    }
    let light = paper.max(MIN_PAPER).saturating_sub(PAPER_NEAR);
    let mut picture = Vec::new();
    for cy in (0..h).step_by(cell as usize) {
        for cx in (0..w).step_by(cell as usize) {
            let (mut n, mut papery) = (0usize, 0usize);
            for y in (cy..(cy + cell).min(h)).step_by(STEP as usize) {
                for x in (cx..(cx + cell).min(w)).step_by(STEP as usize) {
                    n += 1;
                    if luma(img.get_pixel(x, y).0) >= light {
                        papery += 1;
                    }
                }
            }
            picture.push((papery as f32) < MAX_PAPER_IN_PICTURE * n as f32);
        }
    }
    Cells {
        cell,
        columns: w.div_ceil(cell) as usize,
        picture,
    }
}

/// [`picture_share`] of a JPEG.
pub fn picture_share_jpeg(jpeg: &[u8], dpi: u16) -> Result<f32, crate::page::PageError> {
    Ok(picture_share(&crate::page::decode(jpeg)?, dpi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    const DPI: u16 = 300;

    fn px(mm: f32) -> u32 {
        (mm * f32::from(DPI) / 25.4).round() as u32
    }

    fn look(w: f32, h: f32) -> Look {
        Look {
            width_mm: w,
            height_mm: h,
            ..Look::default()
        }
    }

    #[test]
    fn business_cards_are_found_by_size_either_way_round() {
        for (w, h) in [
            (85.0, 55.0),
            (55.0, 85.0),
            (85.6, 54.0),
            // as cut: 3 mm of feeder on each side
            (91.0, 61.0),
            (61.0, 91.0),
            (82.0, 52.0),
        ] {
            assert_eq!(classify(&look(w, h)), Kind::Card, "{w} x {h}");
        }
        // a postcard, an A7 sheet, a sticky note are no cards
        for (w, h) in [(148.0, 105.0), (105.0, 74.0), (76.0, 76.0), (70.0, 50.0)] {
            assert_ne!(classify(&look(w, h)), Kind::Card, "{w} x {h}");
        }
    }

    #[test]
    fn receipts_are_narrow_and_long_or_have_their_words() {
        for (w, h) in [(80.0, 200.0), (57.0, 120.0), (86.0, 400.0), (300.0, 62.0)] {
            assert_eq!(classify(&look(w, h)), Kind::Receipt, "{w} x {h}");
        }
        // too wide, too narrow, too short
        for (w, h) in [(105.0, 300.0), (40.0, 200.0), (80.0, 110.0), (210.0, 297.0)] {
            assert_eq!(classify(&look(w, h)), Kind::Document, "{w} x {h}");
        }
        // an A4 page with a till receipt's words: a receipt
        let a4 = Look {
            receipt_words: true,
            ..look(210.0, 297.0)
        };
        assert_eq!(classify(&a4), Kind::Receipt);
        // the size of a card wins over the words
        let card = Look {
            receipt_words: true,
            ..look(85.0, 55.0)
        };
        assert_eq!(classify(&card), Kind::Card);
    }

    #[test]
    fn photos_are_mostly_picture_with_little_text() {
        let photo = Look {
            picture: 0.8,
            words: Some(3),
            ..look(150.0, 100.0)
        };
        assert_eq!(classify(&photo), Kind::Photo);
        // not read at all: the picture decides
        assert_eq!(
            classify(&Look {
                words: None,
                ..photo
            }),
            Kind::Photo
        );
        // a flyer full of text over a picture, a page with a picture in a corner
        assert_eq!(
            classify(&Look {
                words: Some(200),
                ..photo
            }),
            Kind::Document
        );
        assert_eq!(
            classify(&Look {
                picture: 0.3,
                ..photo
            }),
            Kind::Document
        );
    }

    #[test]
    fn a_look_has_the_page_size_in_mm() {
        let l = Look::sized(2480, 3508, 300);
        assert!((l.width_mm - 210.0).abs() < 0.2 && (l.height_mm - 297.0).abs() < 0.2);
        let l = Look::sized(1240, 1754, 0);
        assert!((l.width_mm - 105.0).abs() < 0.2, "{l:?}");
        assert_eq!(classify(&Look::sized(px(85.0), px(55.0), DPI)), Kind::Card);
    }

    /// White paper with lines of dark print across it.
    fn letter(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            let print =
                x > 100 && x < w - 100 && y > 150 && (y / 6) % 9 < 3 && !(x / 5).is_multiple_of(4);
            let v = if print { 30 } else { 246 };
            Rgb([v, v, v])
        })
    }

    /// A photo print: a smooth coloured gradient with texture, a thin white border.
    fn photo(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            if x < 20 || y < 20 || x >= w - 20 || y >= h - 20 {
                return Rgb([248, 248, 248]);
            }
            let t = (x + y) as f32 / (w + h) as f32;
            let noise = ((x * 7 + y * 13) % 23) as f32;
            Rgb([
                (60.0 + 120.0 * t + noise) as u8,
                (90.0 + 80.0 * (1.0 - t) + noise) as u8,
                (140.0 - 60.0 * t + noise) as u8,
            ])
        })
    }

    #[test]
    fn print_is_no_picture_and_a_photo_is() {
        let text = picture_share(&letter(px(210.0), px(150.0)), DPI);
        assert!(text < 0.1, "print on paper: {text}");
        let p = picture_share(&photo(px(150.0), px(100.0)), DPI);
        assert!(p > 0.8, "a photo: {p}");
        // a page with a photo in its upper half
        let mut half = letter(px(210.0), px(297.0));
        let pic = photo(px(210.0), px(140.0));
        image::imageops::replace(&mut half, &pic, 0, 0);
        let s = picture_share(&half, DPI);
        assert!((0.3..0.6).contains(&s), "half picture: {s}");
        // dark all over without any paper: picture
        let dark = RgbImage::from_pixel(px(100.0), px(100.0), Rgb([40, 40, 40]));
        assert!(picture_share(&dark, DPI) > 0.9);
        assert_eq!(picture_share(&RgbImage::new(0, 0), DPI), 0.0);
        let blank = RgbImage::from_pixel(px(80.0), px(80.0), Rgb([250, 250, 250]));
        assert_eq!(picture_share(&blank, DPI), 0.0);
    }
}
