//! Orientation by reading the text: Windows OCR, elsewhere Tesseract. Without Tesseract the
//! tests are skipped there.

use onyxscan_doc::orient::upright_rotation;

/// Tesseract can be run (always true on Windows, which has its own OCR).
fn ocr_available() -> bool {
    if cfg!(windows) {
        return true;
    }
    let ok = std::process::Command::new("tesseract")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("tesseract nicht installiert: Test übersprungen");
    }
    ok
}

/// The card was scanned at 300 dpi.
const CARD_DPI: u16 = 300;

fn card() -> image::RgbImage {
    image::load_from_memory(include_bytes!("fixtures/visitenkarte.jpg"))
        .unwrap()
        .to_rgb8()
}

fn jpeg(img: &image::RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(img)
        .unwrap();
    out
}

#[test]
fn upright_card_needs_no_turn() {
    if !ocr_available() {
        return;
    }
    assert_eq!(upright_rotation(&jpeg(&card()), CARD_DPI).unwrap(), Some(0));
}

#[test]
fn upside_down_card_is_turned_half_way() {
    if !ocr_available() {
        return;
    }
    let j = jpeg(&image::imageops::rotate180(&card()));
    assert_eq!(upright_rotation(&j, CARD_DPI).unwrap(), Some(180));
}

#[test]
fn sideways_cards_are_turned_back() {
    if !ocr_available() {
        return;
    }
    // turned 90 degrees clockwise on the scan: needs 270 to read; and the other way round
    let j = jpeg(&image::imageops::rotate90(&card()));
    assert_eq!(upright_rotation(&j, CARD_DPI).unwrap(), Some(270));
    let j = jpeg(&image::imageops::rotate270(&card()));
    assert_eq!(upright_rotation(&j, CARD_DPI).unwrap(), Some(90));
}

#[test]
fn a_page_without_text_gives_no_answer() {
    if !ocr_available() {
        return;
    }
    let blank = image::RgbImage::from_pixel(1004, 650, image::Rgb([250, 250, 250]));
    assert_eq!(upright_rotation(&jpeg(&blank), CARD_DPI).unwrap(), None);
}
