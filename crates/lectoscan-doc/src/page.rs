//! Getting a scanned page ready: cut to the paper, tell whether it is blank, clean its
//! background, straighten it by its text lines, turn it grey or black and white.
//!
//! The iX1600 always sends colour (asking it for grey still gave colour), so grey pages are made
//! here: the colour JPEG becomes an 8-bit greyscale JPEG with one component. The page is decoded
//! once and encoded at most once, also when it is cut, cleaned and turned grey. A black and
//! white page (see [`crate::tone`]) gets its 1-bit image as CCITT Group 4 for the PDF, and a grey
//! JPEG for everything else (the window, text recognition, JPEG files).

use image::{GrayImage, RgbImage};

use crate::mrc::Quality;
use crate::tone::{Mode, Tone};

/// JPEG quality for grey pages. The iX1600's colour JPEGs use a brightness table close to
/// quality 75; 80 keeps the text at least as sharp. Measured on 300 dpi scans: a grey A4 page is
/// 2–16 % smaller than the scanner's colour JPEG, a card 28–34 %; a cut page 53–56 % smaller
/// than the cut colour page (re-encoded at quality 92).
pub const GRAY_QUALITY: u8 = 80;

/// Why a page could not be prepared.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PageError {
    /// The JPEG could not be read.
    #[error("image unreadable: {0}")]
    Decode(String),
    /// The result could not be written as JPEG.
    #[error("image cannot be encoded: {0}")]
    Encode(String),
    /// The user's frame cannot be cut (see [`crate::edit::Frame::check`]).
    #[error("{0}")]
    Frame(String),
}

/// What to do with a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Scan resolution in dpi.
    pub dpi: u16,
    /// Cut to the paper and straighten (see [`crate::crop`]).
    pub crop: bool,
    /// With `crop`: also straighten by the lines of text (see [`crate::deskew`]) where the
    /// paper's edges were not found or the print is askew on the paper. For documents, not for
    /// photos.
    pub straighten_text: bool,
    /// Colour, grey, black and white, or decided per page.
    pub mode: Mode,
    /// Whiten the paper and take away shine-through and shading (see [`crate::clean`]).
    pub clean: bool,
    /// Fill punch holes near the edges with the paper around them (see [`crate::holes`]). For
    /// documents, not for photos.
    pub holes: bool,
    /// Sharper, a little darker print (see [`crate::tone::sharpen_text`]).
    pub sharpen: bool,
    /// Gentle white balance and contrast for scanned photos (see [`crate::photo::enhance`]). For
    /// photos, not for documents.
    pub enhance_photo: bool,
    /// With `crop`: cut a photo at its edges, without the feeder a cut keeps around documents
    /// (see [`crate::crop::crop_photo`]).
    pub photo_cut: bool,
    /// Read a page that looks blank when it may have pale print (see [`crate::orient::pale_text`]):
    /// with words on it, it is not blank. For profiles that leave blank pages out.
    pub find_pale: bool,
    /// The JPEG quality of a page that is encoded again (see [`Quality::colour_quality`] and
    /// [`Quality::gray_quality`]).
    pub quality: Quality,
}

/// A prepared page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The new JPEG, or `None` when the scanner's JPEG stays as it is.
    pub jpeg: Option<Vec<u8>>,
    /// Size in pixels.
    pub width: u32,
    /// Size in pixels.
    pub height: u32,
    /// Nothing on the page but paper (see [`crate::blank`]).
    pub blank: bool,
    /// What the page became (with [`Mode::Auto`] decided for this page).
    pub tone: Tone,
    /// A black and white page as CCITT Group 4 data (see [`crate::tone::ccitt_g4`]), the same
    /// size as the JPEG; `None` for colour and grey pages.
    pub ccitt: Option<Vec<u8>>,
    /// How light the prepared page is (see [`crate::quality`]).
    pub brightness: crate::quality::Brightness,
    /// Its text lines may still stand askew: measured, but not clear enough to turn the page by
    /// them (see [`crate::quality::askew`]). Only looked at where pages are straightened by
    /// their text lines.
    pub askew: bool,
    /// At which ends paper runs out of the scan (see [`crate::quality::paper_at_end`]). Only
    /// looked at in a scan as it came ([`prepare`]).
    pub paper_at_end: crate::quality::PaperAtEnd,
    /// Punch holes filled (see [`crate::holes`]).
    pub holes: usize,
}

/// Decodes a JPEG (colour or grey) to RGB.
pub fn decode(jpeg: &[u8]) -> Result<RgbImage, PageError> {
    image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .map(|i| i.to_rgb8())
        .map_err(|e| PageError::Decode(e.to_string()))
}

/// The grey version of a colour image.
pub fn to_gray(img: &RgbImage) -> GrayImage {
    image::DynamicImage::ImageRgb8(img.clone()).to_luma8()
}

/// An 8-bit greyscale JPEG (one component) of `img`.
pub fn encode_gray(img: &RgbImage) -> Result<Vec<u8>, PageError> {
    encode_luma(&to_gray(img), GRAY_QUALITY)
}

/// A colour JPEG of `img`.
pub fn encode_rgb(img: &RgbImage, quality: u8) -> Result<Vec<u8>, PageError> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(img)
        .map_err(|e| PageError::Encode(e.to_string()))?;
    Ok(out)
}

/// An 8-bit greyscale JPEG of a grey image.
pub(crate) fn encode_luma(img: &GrayImage, quality: u8) -> Result<Vec<u8>, PageError> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(img)
        .map_err(|e| PageError::Encode(e.to_string()))?;
    Ok(out)
}

/// Quality for a page turned for JPEG output (kept high: photos are saved this way).
const TURNED_QUALITY: u8 = 92;

/// The page turned clockwise by `turn` degrees (0, 90, 180, 270), for saving as an image file.
/// Without a turn the scanner's JPEG is returned as it is (no second compression); a grey page
/// stays grey.
pub fn turned_jpeg(jpeg: &[u8], turn: u16) -> Result<Vec<u8>, PageError> {
    if turn.is_multiple_of(360) {
        return Ok(jpeg.to_vec());
    }
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .map_err(|e| PageError::Decode(e.to_string()))?;
    let turned = match turn % 360 {
        90 => img.rotate90(),
        180 => img.rotate180(),
        _ => img.rotate270(),
    };
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, TURNED_QUALITY);
    // the buffer type decides the components: a grey buffer gives a one-component JPEG
    if jpeg_components(jpeg) == Some(1) {
        enc.encode_image(&turned.to_luma8())
    } else {
        enc.encode_image(&turned.to_rgb8())
    }
    .map_err(|e| PageError::Encode(e.to_string()))?;
    Ok(out)
}

/// Writes the resolution into the JPEG's header, so that a program prints it at its real size:
/// a page that was cut or turned is encoded anew, without it. One that names it already (the
/// scanner's own) or has no such header stays as it is.
pub fn mark_dpi(jpeg: &mut [u8], dpi: u16) {
    // the JFIF segment right at the start: its unit (0: none, 1: dots per inch), across, down
    if dpi > 0
        && jpeg.len() >= 20
        && jpeg[..4] == [0xff, 0xd8, 0xff, 0xe0]
        && &jpeg[6..11] == b"JFIF\0"
        && jpeg[13] == 0
    {
        jpeg[13] = 1;
        jpeg[14..16].copy_from_slice(&dpi.to_be_bytes());
        jpeg[16..18].copy_from_slice(&dpi.to_be_bytes());
    }
}

/// A colour JPEG turned into an 8-bit greyscale JPEG.
pub fn gray_jpeg(jpeg: &[u8]) -> Result<Vec<u8>, PageError> {
    encode_gray(&decode(jpeg)?)
}

/// Cuts (with `crop`), checks for a blank page, cleans the background (with `clean`; blank
/// pages are judged on the page as scanned), straightens a page that is not blank by its text
/// lines (with `crop` and `straighten_text`; after cleaning, so shine-through from the back does
/// not count as text) and converts as `mode` says (the automatic mode judges the cut and
/// cleaned page).
pub fn prepare(jpeg: &[u8], opt: Options) -> Result<Prepared, PageError> {
    let mut img = decode(jpeg)?;
    let paper_at_end = crate::quality::paper_at_end(&img, opt.dpi);
    let mut changed = false;
    let mut cut_by_edges = false;
    if opt.crop {
        let cropped = if opt.photo_cut {
            crate::crop::crop_photo(&img)
        } else {
            crate::crop::crop_or_clear(&img)
        };
        match cropped {
            crate::crop::Cropped::Cut(cut) => {
                img = cut;
                changed = true;
                cut_by_edges = true;
            }
            // not cut (the sheet runs off the scan's side): the shadow line under its end goes
            crate::crop::Cropped::Cleared(cleared) => {
                img = cleared;
                changed = true;
            }
            crate::crop::Cropped::Whole => {}
        }
    }
    Ok(Prepared {
        paper_at_end,
        ..finish(img, opt, changed, cut_by_edges)?
    })
}

/// The options a page cut by hand is prepared with: counted as cut (for telling blank pages), not
/// straightened by its text lines (the user's frame decides), as `opt` otherwise.
pub fn by_hand(opt: Options) -> Options {
    Options {
        crop: true,
        straighten_text: false,
        ..opt
    }
}

/// Like [`prepare`] with the user's frame instead of the automatic cut (see
/// [`crate::edit::warp`]): then checked for a blank page, cleaned and converted as `opt` says, never
/// straightened by its text lines. Always gives a new JPEG.
pub fn prepare_framed(
    jpeg: &[u8],
    frame: &crate::edit::Frame,
    opt: Options,
) -> Result<Prepared, PageError> {
    let img =
        crate::edit::warp(&decode(jpeg)?, frame).map_err(|e| PageError::Frame(e.to_string()))?;
    prepare_image(img, opt)
}

/// Like [`prepare`] for a page that needs no cut (two pages joined, a picture from a file): the
/// rest as with the user's frame (see [`prepare_framed`]).
pub fn prepare_image(img: RgbImage, opt: Options) -> Result<Prepared, PageError> {
    finish(img, by_hand(opt), true, false)
}

/// The steps of [`prepare`] after the cut: punch holes, blank page, cleaning, straightening by
/// the text lines (with `opt.crop` and `opt.straighten_text`), sharper text, tone and the JPEG (`None` when the page did not
/// change and stays in colour).
fn finish(
    mut img: RgbImage,
    opt: Options,
    mut changed: bool,
    cut_by_edges: bool,
) -> Result<Prepared, PageError> {
    let holes = if opt.holes {
        crate::holes::remove(&mut img, opt.dpi).len()
    } else {
        0
    };
    if holes > 0 {
        changed = true;
    }
    let (mut blank, mut pale) = (is_blank_page(&img, opt), false);
    if blank
        && opt.find_pale
        && crate::blank::ink(&img, opt.dpi).may_be_pale_text()
        && crate::orient::pale_text(to_gray(&img), opt.dpi).is_some()
    {
        (blank, pale) = (false, true);
    }
    // cleaning takes such print for the other side shining through
    if opt.clean && !pale && crate::clean::clean(&mut img, opt.dpi) {
        changed = true;
    }
    let mut askew = false;
    if opt.crop && opt.straighten_text && !blank {
        let skew = crate::deskew::find_skew(&img, opt.dpi);
        let turns = skew.as_ref().is_some_and(|s| s.turns(cut_by_edges));
        if let (true, Some(s)) = (turns, &skew) {
            img = crate::deskew::level(&img, s);
            changed = true;
        }
        askew = crate::quality::askew(skew.as_ref(), turns);
    }
    if opt.sharpen && !blank && crate::tone::sharpen_text(&mut img, opt.dpi) {
        changed = true;
    }
    if opt.enhance_photo
        && !blank
        && opt.mode != Mode::BlackWhite
        && crate::photo::enhance(&mut img)
    {
        changed = true;
    }
    let tone = opt.mode.tone(&img, opt.dpi);
    let brightness = crate::quality::brightness(&img);
    let mut ccitt = None;
    let jpeg = if tone != Tone::Color {
        let gray = to_gray(&img);
        if tone == Tone::BlackWhite {
            ccitt = Some(crate::tone::ccitt_g4(&crate::tone::binarize(
                &gray, opt.dpi,
            )));
        }
        Some(encode_luma(&gray, opt.quality.gray_quality())?)
    } else if changed {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, opt.quality.colour_quality())
            .encode_image(&img)
            .map_err(|e| PageError::Encode(e.to_string()))?;
        Some(out)
    } else {
        None
    };
    Ok(Prepared {
        jpeg,
        width: img.width(),
        height: img.height(),
        blank,
        tone,
        ccitt,
        brightness,
        askew,
        paper_at_end: Default::default(),
        holes,
    })
}

/// Whether a page is blank (see [`crate::blank`]). A page that is not cut keeps the feeder
/// around the paper, and coloured paper on it (a sticky note) is a large area darker than white
/// paper, which always counts. With such an area on a scan with colour the paper is looked for
/// as for cutting: if it is found, the page is blank when the paper alone is (as when it is
/// cut; dust on the feeder beside it does not count either). Where the cut finds no sheet, the
/// area still counts: a plain coloured area is then no different from one printed on a page.
fn is_blank_page(img: &RgbImage, opt: Options) -> bool {
    // the grey some scanners put behind a short sheet is nothing on it
    let part = crate::crop::without_fill(img);
    let img = part.as_ref().map_or(img, |(part, _)| part);
    let ink = crate::blank::ink(img, opt.dpi);
    if ink.is_blank() {
        return true;
    }
    if opt.crop || ink.dark < crate::blank::MAX_INK_MM2 || !crate::crop::has_colour(img) {
        return false;
    }
    crate::crop::crop_image(img).is_some_and(|paper| crate::blank::is_blank(&paper, opt.dpi))
}

/// Number of colour components in a JPEG's frame header (1 grey, 3 colour, 4 CMYK); `None` if
/// there is no frame header.
pub fn jpeg_components(jpeg: &[u8]) -> Option<u8> {
    let mut i = 2;
    while i + 4 <= jpeg.len() {
        if jpeg[i] != 0xff {
            return None;
        }
        let marker = jpeg[i + 1];
        if marker == 0xff {
            i += 1;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
        // SOF0..SOF15 except DHT (C4), JPG (C8) and DAC (CC)
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            return jpeg.get(i + 9).copied();
        }
        if marker == 0xda {
            return None;
        }
        i += 2 + len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn a_jpeg_claiming_a_huge_size_is_refused_before_decoding() {
        // the scanner's JPEG comes from the network: 60000 x 60000 px would need about 10 GB;
        // the image crate's default limit (512 MiB per image) refuses it without allocating
        let mut j = jpeg(&colour_page());
        let sof = j.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        j[sof + 5..sof + 9].copy_from_slice(&[0xea, 0x60, 0xea, 0x60]);
        let started = std::time::Instant::now();
        assert!(decode(&j).is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn the_resolution_is_written_once_and_the_picture_stays() {
        let plain = turned_jpeg(&jpeg(&colour_page()), 90).unwrap();
        let mut j = plain.clone();
        mark_dpi(&mut j, 600);
        assert_eq!(j[13..18], [1, 0x02, 0x58, 0x02, 0x58]);
        assert_eq!(decode(&j).unwrap(), decode(&plain).unwrap());
        // the scanner's own mark is kept
        let marked = j.clone();
        mark_dpi(&mut j, 300);
        assert_eq!(j, marked);
        // not a JPEG with that header: untouched
        let mut other = vec![0xff, 0xd8, 0xff, 0xdb, 0, 4, 0, 0];
        mark_dpi(&mut other, 300);
        assert_eq!(other, [0xff, 0xd8, 0xff, 0xdb, 0, 4, 0, 0]);
    }

    #[test]
    fn an_unturned_page_stays_byte_for_byte() {
        let j = jpeg(&colour_page());
        assert_eq!(turned_jpeg(&j, 0).unwrap(), j);
    }

    #[test]
    fn a_turned_page_swaps_its_sides_and_keeps_its_ink() {
        let j = jpeg(&colour_page());
        let out = turned_jpeg(&j, 90).unwrap();
        let img = decode(&out).unwrap();
        assert_eq!((img.width(), img.height()), (300, 400));
        // the blue line (rows 100..140) is now a column near the right edge: 300 - 120 = 180
        let p = img.get_pixel(180, 200);
        assert!(p[2] > 150 && p[0] < 100, "{p:?}");
        let flipped = decode(&turned_jpeg(&j, 180).unwrap()).unwrap();
        assert_eq!((flipped.width(), flipped.height()), (400, 300));
    }

    #[test]
    fn a_grey_page_stays_grey_when_turned() {
        let g = gray_jpeg(&jpeg(&colour_page())).unwrap();
        assert_eq!(jpeg_components(&g), Some(1));
        let out = turned_jpeg(&g, 270).unwrap();
        assert_eq!(jpeg_components(&out), Some(1));
    }

    fn colour_page() -> RgbImage {
        // blue and red ink on white paper
        RgbImage::from_fn(400, 300, |x, y| {
            if (100..140).contains(&y) && (50..350).contains(&x) {
                Rgb([30, 50, 200])
            } else if (200..220).contains(&y) && (50..350).contains(&x) {
                Rgb([200, 30, 30])
            } else {
                Rgb([250, 250, 248])
            }
        })
    }

    fn jpeg(img: &RgbImage) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92)
            .encode_image(img)
            .unwrap();
        out
    }

    #[test]
    fn grey_jpeg_has_one_component_same_size_and_luma() {
        let src = colour_page();
        let c = jpeg(&src);
        assert_eq!(jpeg_components(&c), Some(3));
        let g = gray_jpeg(&c).unwrap();
        assert_eq!(jpeg_components(&g), Some(1));
        let back = image::load_from_memory(&g).unwrap();
        assert_eq!(back.color(), image::ColorType::L8);
        let back = back.to_luma8();
        assert_eq!(back.dimensions(), (400, 300));
        let want = to_gray(&src);
        for (x, y) in [(10, 10), (200, 120), (200, 210)] {
            let (a, b) = (back.get_pixel(x, y).0[0], want.get_pixel(x, y).0[0]);
            assert!(a.abs_diff(b) <= 6, "({x},{y}): {a} vs {b}");
        }
        // ink stays dark, paper stays light
        assert!(back.get_pixel(200, 120).0[0] < 100);
        assert!(back.get_pixel(10, 10).0[0] > 240);
    }

    #[test]
    fn prepare_keeps_the_jpeg_unless_cut_or_grey() {
        let c = jpeg(&colour_page());
        let opt = Options {
            dpi: 150,
            crop: false,
            straighten_text: false,
            quality: Default::default(),
            mode: Mode::Color,
            clean: false,
            holes: false,
            sharpen: false,
            enhance_photo: false,
            photo_cut: false,
            find_pale: false,
        };
        let p = prepare(&c, opt).unwrap();
        assert_eq!(
            (p.jpeg, p.width, p.height, p.blank, p.tone, p.ccitt),
            (None, 400, 300, false, Tone::Color, None)
        );
        let p = prepare(
            &c,
            Options {
                mode: Mode::Gray,
                ..opt
            },
        )
        .unwrap();
        assert_eq!(jpeg_components(p.jpeg.as_deref().unwrap()), Some(1));
        assert_eq!((p.width, p.height), (400, 300));
    }

    #[test]
    fn a_cleaned_colour_page_is_encoded_again_with_white_paper() {
        // cream paper with a line of print: the scanner's JPEG cannot stay
        let img = RgbImage::from_fn(600, 400, |x, y| {
            if (100..112).contains(&y) && (50..550).contains(&x) && x % 9 < 3 {
                Rgb([30, 30, 40])
            } else {
                Rgb([240, 232, 210])
            }
        });
        let opt = Options {
            dpi: 150,
            crop: false,
            straighten_text: false,
            quality: Default::default(),
            mode: Mode::Color,
            clean: true,
            holes: false,
            sharpen: false,
            enhance_photo: false,
            photo_cut: false,
            find_pale: false,
        };
        let p = prepare(&jpeg(&img), opt).unwrap();
        let out = p.jpeg.expect("a new JPEG");
        assert_eq!(jpeg_components(&out), Some(3));
        let back = decode(&out).unwrap();
        assert!(back.get_pixel(300, 300).0.iter().all(|&v| v >= 250));
        assert!(back.get_pixel(55, 105).0[0] < 80);
        assert!(!p.blank);
    }

    #[test]
    fn prepare_flags_a_blank_page() {
        let white = jpeg(&RgbImage::from_pixel(600, 800, Rgb([247, 247, 245])));
        let p = prepare(
            &white,
            Options {
                dpi: 150,
                crop: true,
                straighten_text: true,
                quality: Default::default(),
                mode: Mode::Gray,
                clean: false,
                holes: false,
                sharpen: false,
                enhance_photo: false,
                photo_cut: false,
                find_pale: false,
            },
        )
        .unwrap();
        assert!(p.blank);
    }

    #[test]
    fn cut_and_grey_in_one_step() {
        // a white card on the grey feeder with print: gets cut and turned grey
        let img = RgbImage::from_fn(1304, 420, |x, y| {
            let inside = (300..800).contains(&x) && (50..370).contains(&y);
            let edge = inside && (!(302..=797).contains(&x) || !(52..=367).contains(&y));
            let print = inside && (400..700).contains(&x) && (150..170).contains(&y);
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
        });
        let p = prepare(
            &jpeg(&img),
            Options {
                dpi: 150,
                crop: true,
                straighten_text: true,
                quality: Default::default(),
                mode: Mode::Gray,
                clean: false,
                holes: false,
                sharpen: false,
                enhance_photo: false,
                photo_cut: false,
                find_pale: false,
            },
        )
        .unwrap();
        // the card (500 x 320) plus the feeder margin of a straight card (2 x 6 px at this scan
        // width)
        assert!(
            p.width.abs_diff(512) < 15 && p.height.abs_diff(332) < 15,
            "{p:?}"
        );
        assert_eq!(jpeg_components(p.jpeg.as_deref().unwrap()), Some(1));
        assert!(!p.blank);
    }

    #[test]
    fn punch_holes_are_filled_and_text_sharpened_only_when_asked() {
        // a blank A5 back at 150 dpi with two holes 80 mm apart near its left edge
        let k = 150.0 / 25.4;
        let hole = |x: u32, y: u32| {
            let (u, v) = (x as f32 / k, y as f32 / k);
            [60.0, 140.0]
                .iter()
                .any(|cy| (u - 12.0).powi(2) + (v - cy).powi(2) <= 2.75f32.powi(2))
        };
        let img = RgbImage::from_fn((148.0 * k) as u32, (210.0 * k) as u32, |x, y| {
            if hole(x, y) {
                Rgb([20, 20, 22])
            } else {
                Rgb([246, 246, 244])
            }
        });
        let opt = Options {
            dpi: 150,
            crop: false,
            straighten_text: false,
            quality: Default::default(),
            mode: Mode::Color,
            clean: false,
            holes: false,
            sharpen: false,
            enhance_photo: false,
            photo_cut: false,
            find_pale: false,
        };
        let kept = prepare(&jpeg(&img), opt).unwrap();
        assert_eq!(kept.jpeg, None);
        let p = prepare(&jpeg(&img), Options { holes: true, ..opt }).unwrap();
        let out = decode(&p.jpeg.expect("a new JPEG")).unwrap();
        let (x, y) = ((12.0 * k) as u32, (60.0 * k) as u32);
        assert!(out.get_pixel(x, y).0.iter().all(|&v| v > 235));
        assert!(p.blank);
        // a page with thin print: sharper text gives a new JPEG
        let print = RgbImage::from_fn(400, 300, |x, y| {
            let ink = x % 9 < 3 && (100..120).contains(&y);
            Rgb(if ink { [60, 60, 70] } else { [246, 246, 244] })
        });
        let p = prepare(
            &jpeg(&print),
            Options {
                sharpen: true,
                ..opt
            },
        )
        .unwrap();
        assert!(p.jpeg.is_some());
    }

    #[test]
    fn faded_photo_is_enhanced_only_when_asked_and_white_page_stays() {
        let faded = RgbImage::from_fn(240, 180, |x, y| {
            let (fx, fy) = (x as f32 / 240.0, y as f32 / 180.0);
            let orig: [f32; 3] = if y < 70 {
                if (fx - 0.5).hypot((fy - 0.18) * 1.5) < 0.14 {
                    [242.0, 242.0, 244.0]
                } else {
                    [90.0, 155.0, 225.0]
                }
            } else if y < 115 && x < 90 {
                [200.0, 72.0, 60.0]
            } else if y < 115 && x < 160 {
                [132.0, 132.0, 132.0]
            } else if y < 115 {
                [14.0, 16.0, 15.0]
            } else {
                [70.0, 142.0, 56.0]
            };
            Rgb([
                (48.0 + 0.68 * orig[0]).round() as u8,
                (44.0 + 0.65 * orig[1]).round() as u8,
                (28.0 + 0.50 * orig[2]).round() as u8,
            ])
        });
        let scan = jpeg(&faded);
        let opt = Options {
            dpi: 300,
            crop: false,
            straighten_text: false,
            quality: Default::default(),
            mode: Mode::Color,
            clean: false,
            holes: false,
            sharpen: false,
            enhance_photo: false,
            photo_cut: false,
            find_pale: false,
        };
        assert_eq!(prepare(&scan, opt).unwrap().jpeg, None);
        let enhanced = prepare(
            &scan,
            Options {
                enhance_photo: true,
                photo_cut: false,
                find_pale: false,
                ..opt
            },
        )
        .unwrap();
        let out = decode(&enhanced.jpeg.expect("a new JPEG")).unwrap();
        let before = faded.get_pixel(125, 92).0;
        let after = out.get_pixel(125, 92).0;
        assert!(
            after[0].abs_diff(after[2]) < before[0].abs_diff(before[2]),
            "grey cast did not shrink: {before:?} -> {after:?}"
        );
        // a white page is left as scanned even when photo enhancement is on
        let white = jpeg(&RgbImage::from_pixel(240, 180, Rgb([248, 248, 246])));
        let kept = prepare(
            &white,
            Options {
                enhance_photo: true,
                photo_cut: false,
                find_pale: false,
                ..opt
            },
        )
        .unwrap();
        assert_eq!(kept.jpeg, None);
    }

    #[test]
    fn components_of_odd_data() {
        assert_eq!(jpeg_components(&[0xff, 0xd8, 0xff, 0xe0]), None);
        assert_eq!(jpeg_components(&[]), None);
        assert_eq!(jpeg_components(&[0xff, 0xd8, 0x00, 0x00, 0x00, 0x00]), None);
        assert!(gray_jpeg(&[0xff, 0xd8, 1]).is_err());
    }
}
