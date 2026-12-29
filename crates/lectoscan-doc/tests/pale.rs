//! A back with pale grey print only (terms and conditions) is no blank page, print of the front
//! that shines through as faintly is one. Made-up text, read with the system's text recognition.

use image::{Rgb, RgbImage};
use lectoscan_doc::page::{Options, Prepared, encode_rgb, prepare};
use lectoscan_doc::tone::Mode;

#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;

const DPI: u16 = 200;
const LINES: [&str; 6] = [
    "Allgemeine Lieferbedingungen",
    "Preise verstehen sich ohne die gesetzliche Umsatzsteuer",
    "Zahlungen sind innerhalb von vierzehn Tagen ohne Abzug fällig",
    "Die Haftung für leichte Fahrlässigkeit ist ausgeschlossen",
    "Gerichtsstand ist der Sitz des Auftragnehmers",
    "Änderungen bedürfen der Schriftform",
];

/// An A4 page with the lines in 10 pt print of the grey value `ink`, or the same mirrored.
fn page(ink: f32, mirrored: bool) -> RgbImage {
    use draw::{Anchor, Canvas, Face, Fonts};
    let fonts = Fonts::load();
    let face = Face::new(&fonts.regular, 10.0 / 72.0 * f32::from(DPI));
    let (w, h) = (1654, 2339);
    let mut c = Canvas::new(w, h, [255; 3]);
    for (i, line) in LINES.iter().enumerate() {
        let y = 200.0 + i as f32 * face.px * 1.6;
        c.text(200.0, y, line, face, [0; 3], Anchor::LeftTop);
    }
    RgbImage::from_fn(w, h, |x, y| {
        let x = if mirrored { w - 1 - x } else { x };
        let k = 1.0 - f32::from(c.img.get_pixel(x, y)[0]) / 255.0;
        Rgb([(246.0 * (1.0 - k) + ink * k).round() as u8; 3])
    })
}

fn done(img: &RgbImage, find_pale: bool) -> Prepared {
    let opt = Options {
        dpi: DPI,
        crop: false,
        straighten_text: false,
        mode: Mode::Color,
        clean: true,
        holes: false,
        sharpen: false,
        enhance_photo: false,
        photo_cut: false,
        find_pale,
        quality: Default::default(),
    };
    prepare(&encode_rgb(img, 90).unwrap(), opt).unwrap()
}

#[test]
fn a_back_with_pale_print_is_kept_with_its_print() {
    if !lectoscan_doc::ocr::available() {
        eprintln!("no text recognition: test skipped");
        return;
    }
    for ink in [190.0, 205.0] {
        let img = page(ink, false);
        assert!(done(&img, false).blank, "what it is about: {ink}");
        let p = done(&img, true);
        assert!(!p.blank, "{ink}");
        // cleaning would have taken it for shine-through
        assert_eq!(p.jpeg, None, "{ink}: as scanned");
    }
}

#[test]
fn print_shining_through_stays_blank() {
    for ink in [190.0, 205.0, 220.0] {
        let img = page(ink, true);
        let gray = lectoscan_doc::page::to_gray(&img);
        assert!(
            done(&img, true).blank,
            "{ink}: {:?}",
            lectoscan_doc::orient::pale_text(gray, DPI)
        );
    }
}
