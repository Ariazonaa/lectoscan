//! QR codes on a page, for separator sheets between documents (see `lectoscan_app::split`).
//!
//! The page is read in grey at about 150 dpi: a separator sheet's code has modules of a
//! millimetre or more, several pixels each at that size, and a smaller picture is read much
//! quicker than a 300 or 600 dpi page. The reader is `rqrr` (pure Rust, no system library).

use image::GrayImage;

use crate::page::PageError;

/// Resolution the page is read at (at most).
const READ_DPI: u16 = 150;
/// Longest side to read at when the resolution is not known.
const MAX_SIDE: u32 = 2000;

/// The text of every QR code that could be read on the page (in no particular order); empty when
/// there is none. `dpi` is the page's resolution (0: unknown).
pub fn read_codes(jpeg: &[u8], dpi: u16) -> Result<Vec<String>, PageError> {
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .map_err(|e| PageError::Decode(e.to_string()))?
        .to_luma8();
    Ok(codes_in(&img, dpi))
}

/// What a page says as a separator sheet: the texts of its QR codes (see [`read_codes`]), and
/// whether it is a separator sheet of another program (see [`crate::patch`]).
pub fn read_separator(jpeg: &[u8], dpi: u16) -> Result<(Vec<String>, bool), PageError> {
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .map_err(|e| PageError::Decode(e.to_string()))?
        .to_luma8();
    Ok((codes_in(&img, dpi), crate::patch::is_separator(&img, dpi)))
}

/// Like [`read_codes`] on a grey image.
pub fn codes_in(img: &GrayImage, dpi: u16) -> Vec<String> {
    let factor = shrink_factor(img.width(), img.height(), dpi);
    let small = shrink(img, factor);
    let (w, h) = (small.width() as usize, small.height() as usize);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mut prepared =
        rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| small.as_raw()[y * w + x]);
    prepared
        .detect_grids()
        .into_iter()
        .filter_map(|grid| grid.decode().ok())
        .map(|(_, text)| text)
        .collect()
}

/// By how much the page is made smaller before reading: to about [`READ_DPI`], or to
/// [`MAX_SIDE`] when the resolution is not known; never larger.
fn shrink_factor(width: u32, height: u32, dpi: u16) -> u32 {
    if dpi > 0 {
        u32::from(dpi / READ_DPI).max(1)
    } else {
        width.max(height).div_ceil(MAX_SIDE).max(1)
    }
}

/// `img` with each `factor` x `factor` block averaged into one pixel (the edge blocks that do
/// not fill a whole block are left out).
pub(crate) fn shrink(img: &GrayImage, factor: u32) -> GrayImage {
    if factor <= 1 {
        return img.clone();
    }
    let (w, h) = (img.width() / factor, img.height() / factor);
    let area = factor * factor;
    GrayImage::from_fn(w, h, |x, y| {
        let mut sum = 0u32;
        for dy in 0..factor {
            for dx in 0..factor {
                sum += u32::from(img.get_pixel(x * factor + dx, y * factor + dy).0[0]);
            }
        }
        image::Luma([u8::try_from(sum / area).unwrap_or(u8::MAX)])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white page of `width` x `height` with the QR code of `text` drawn at (`x`, `y`), each
    /// module `module` pixels wide, as a JPEG.
    fn page_with_code(width: u32, height: u32, text: &str, at: (u32, u32), module: u32) -> Vec<u8> {
        let code = qrcode::QrCode::new(text.as_bytes()).unwrap();
        let n = code.width() as u32;
        let colors = code.to_colors();
        let img = GrayImage::from_fn(width, height, |x, y| {
            let inside = x >= at.0 && y >= at.1 && x < at.0 + n * module && y < at.1 + n * module;
            if inside {
                let (cx, cy) = ((x - at.0) / module, (y - at.1) / module);
                if colors[(cy * n + cx) as usize] == qrcode::Color::Dark {
                    return image::Luma([20]);
                }
            }
            image::Luma([245])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
            .encode_image(&img)
            .unwrap();
        out
    }

    #[test]
    fn a_code_on_an_a5_page_at_300_dpi_is_read() {
        // modules of 1 mm (12 pixels at 300 dpi), in the lower right quarter
        let jpeg = page_with_code(1748, 2480, "LECTOSCAN-SPLIT", (900, 1400), 12);
        assert_eq!(read_codes(&jpeg, 300).unwrap(), ["LECTOSCAN-SPLIT"]);
    }

    #[test]
    fn a_small_code_at_600_dpi_and_unknown_resolution_is_read() {
        // modules of 0.6 mm at 600 dpi: 14 pixels, 3.5 once shrunk to 150 dpi
        let jpeg = page_with_code(2000, 2600, "LECTOSCAN-SPLIT:Steuer 2026", (300, 300), 14);
        assert_eq!(
            read_codes(&jpeg, 600).unwrap(),
            ["LECTOSCAN-SPLIT:Steuer 2026"]
        );
        assert_eq!(
            read_codes(&jpeg, 0).unwrap(),
            ["LECTOSCAN-SPLIT:Steuer 2026"]
        );
    }

    #[test]
    fn a_page_without_a_code_has_none() {
        let img = GrayImage::from_fn(1240, 1748, |x, y| {
            let print = (200..1000).contains(&x) && y > 300 && y < 900 && (y / 18) % 3 == 0;
            image::Luma([if print { 30 } else { 240 }])
        });
        assert!(codes_in(&img, 300).is_empty());
        assert!(read_codes(b"no jpeg", 300).is_err());
    }

    #[test]
    fn pages_are_read_at_about_150_dpi() {
        assert_eq!(shrink_factor(2480, 3508, 300), 2);
        assert_eq!(shrink_factor(4960, 7016, 600), 4);
        assert_eq!(shrink_factor(1240, 1754, 150), 1);
        assert_eq!(shrink_factor(1654, 2339, 200), 1);
        assert_eq!(shrink_factor(4960, 7016, 0), 4);
        assert_eq!(shrink_factor(100, 100, 0), 1);
        let img = GrayImage::from_fn(5, 3, |x, _| image::Luma([if x < 2 { 0 } else { 200 }]));
        let small = shrink(&img, 2);
        assert_eq!((small.width(), small.height()), (2, 1));
        assert_eq!(small.get_pixel(0, 0).0[0], 0);
        assert_eq!(small.get_pixel(1, 0).0[0], 200);
    }
}
