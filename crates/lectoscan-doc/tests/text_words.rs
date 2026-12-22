//! The words of a page's text layer, read from made-up pages. Only on Windows, whose OCR is
//! always there and reads the bundled fonts the same everywhere; the rule for the boxes is
//! shared by all systems and tested in `ocr.rs`.
#![cfg(windows)]

use lectoscan_doc::read_text;

/// The text drawing of the test page generator (bundled Go fonts), shared rather than copied.
#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;

const DPI: u16 = 300;

const LINES: [&str; 5] = [
    "Musterweg 1, 12345 Musterstadt",
    "Punkt 1: Der Vertrag beginnt im Januar",
    "1) Erstens die Rechnung bezahlen",
    "2) Zweitens den Beleg aufheben",
    "Menge 11 Stück, Haus 7, Zimmer 3",
];

/// The lines at 11 pt, on a page of their own.
fn page() -> image::RgbImage {
    use draw::{Anchor, Canvas, Face, Fonts};
    let fonts = Fonts::load();
    let px = 11.0 * f32::from(DPI) / 72.0;
    let mut c = Canvas::new(1300, 600, [250, 250, 247]);
    let face = Face::new(&fonts.regular, px);
    for (i, line) in LINES.into_iter().enumerate() {
        let y = 70.0 + i as f32 * 1.6 * px;
        c.text(70.0, y, line, face, [30, 30, 36], Anchor::LeftTop);
    }
    c.img
}

fn jpeg(img: &image::RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(img)
        .unwrap();
    out
}

#[test]
fn house_numbers_and_list_numbers_are_in_the_text() {
    let page = page();
    // as scanned, and lying on its side with the turn known
    for (scan, rotate) in [
        (page.clone(), 0),
        (image::imageops::rotate270(&page), 90),
        (image::imageops::rotate180(&page), 180),
        (image::imageops::rotate90(&page), 270),
    ] {
        let read = read_text(&jpeg(&scan), rotate, DPI).unwrap().unwrap();
        let text: Vec<String> = read
            .iter()
            .map(|l| {
                let words: Vec<&str> = l.words.iter().map(|w| w.text.as_str()).collect();
                words.join(" ")
            })
            .collect();
        assert_eq!(text, LINES, "turned by {rotate}");
    }
}
