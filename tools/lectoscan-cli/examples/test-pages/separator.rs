//! The printable separator sheet, `docs/separator-sheet.pdf`: A4 with the QR code
//! `LECTOSCAN-SPLIT` and a short explanation in German and English. Drawn at 300 dpi and kept as
//! black and white (CCITT Group 4) in a PDF/A, so the file stays small.
//!
//! ```text
//! cargo run -p lectoscan-cli --example test-pages -- separator docs/separator-sheet.pdf
//! ```

use crate::draw::{Anchor, Canvas, Face, Fonts};
use image::RgbImage;

pub const DPI: u16 = 300;
pub const WIDTH: u32 = 2480;
pub const HEIGHT: u32 = 3508;
/// The text of the code; the app's `lectoscan_app::split::SEPARATOR_CODE`.
pub const CODE: &str = "LECTOSCAN-SPLIT";

const INK: [u8; 3] = [0, 0, 0];
const MARGIN: f32 = 236.0;
/// Module size of the code: 3 mm, read well at any resolution the scanner has.
const MODULE: u32 = 36;

const GERMAN: [&str; 3] = [
    "Zwischen zwei Dokumente legen und den ganzen Stapel scannen: Lectoscan beginnt nach diesem \
     Blatt ein neues PDF und speichert das Blatt selbst nicht. Dafür in der Vorlage „In \
     Dokumente teilen: An Trennblättern“ wählen. Ein leeres Blatt geht genauso.",
    "Eigener Name für das nächste Dokument: ein QR-Code mit dem Text „LECTOSCAN-SPLIT:Name“, \
     etwa „LECTOSCAN-SPLIT:Steuer 2026“.",
    "Das Blatt lässt sich immer wieder verwenden.",
];
const ENGLISH: [&str; 3] = [
    "Put it between two documents and scan the whole stack: Lectoscan starts a new PDF after \
     this sheet and does not save the sheet itself. Choose \"Split into documents: At separator \
     sheets\" in the profile. A blank sheet works as well.",
    "Your own name for the next document: a QR code with the text \"LECTOSCAN-SPLIT:Name\", such \
     as \"LECTOSCAN-SPLIT:Taxes 2026\".",
    "The sheet can be used again and again.",
];

/// `text` broken into lines no wider than `width` with `face`.
fn wrap(text: &str, face: Face, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if face.width(&candidate) > width && !line.is_empty() {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Draws `paragraphs` from `y` down; returns where the next text may start.
fn paragraphs(c: &mut Canvas, mut y: f32, texts: &[&str], face: Face) -> f32 {
    let width = c.width() - 2.0 * MARGIN;
    for text in texts {
        for line in wrap(text, face, width) {
            c.text(MARGIN, y, &line, face, INK, Anchor::LeftTop);
            y += face.px * 1.35;
        }
        y += face.px * 0.6;
    }
    y
}

/// The sheet as drawn (black on white).
pub fn sheet(fonts: &Fonts) -> RgbImage {
    let mut c = Canvas::new(WIDTH, HEIGHT, [255, 255, 255]);
    let w = c.width();
    let title = Face::new(&fonts.bold, 150.0);
    let sub = Face::new(&fonts.regular, 90.0);
    c.text(w / 2.0, 260.0, "Trennblatt", title, INK, Anchor::CenterTop);
    c.text(
        w / 2.0,
        450.0,
        "Separator sheet",
        sub,
        INK,
        Anchor::CenterTop,
    );
    // the code in the middle, with a quiet zone of four modules around it (the white page)
    let code = qrcode::QrCode::new(CODE.as_bytes()).expect("short text fits a QR code");
    let n = code.width() as u32;
    let colors = code.to_colors();
    let side = n * MODULE;
    let (left, top) = ((WIDTH - side) / 2, 720);
    for (i, color) in colors.iter().enumerate() {
        if *color == qrcode::Color::Dark {
            let (x, y) = (
                left + (i as u32 % n) * MODULE,
                top + (i as u32 / n) * MODULE,
            );
            c.rect(
                x as f32,
                y as f32,
                (x + MODULE - 1) as f32,
                (y + MODULE - 1) as f32,
                INK,
            );
        }
    }
    let label = Face::new(&fonts.mono_bold, 64.0);
    let below = (top + side) as f32 + 70.0;
    c.text(w / 2.0, below, CODE, label, INK, Anchor::CenterTop);
    let text = Face::new(&fonts.regular, 58.0);
    let y = paragraphs(&mut c, below + 260.0, &GERMAN, text);
    c.rect(MARGIN, y + 40.0, w - MARGIN, y + 44.0, INK);
    paragraphs(&mut c, y + 140.0, &ENGLISH, text);
    c.img
}

/// The sheet as a one-page PDF/A: black and white, A4 at 300 dpi.
pub fn pdf(img: &RgbImage) -> Vec<u8> {
    let mut bw = lectoscan_doc::tone::Bilevel::new(img.width(), img.height());
    for (x, y, px) in img.enumerate_pixels() {
        let lum = (u32::from(px.0[0]) + u32::from(px.0[1]) + u32::from(px.0[2])) / 3;
        if lum < 128 {
            bw.set_black(x, y);
        }
    }
    let fax = lectoscan_doc::tone::ccitt_g4(&bw);
    // a grey JPEG is needed by the page type only; the PDF embeds the black and white image
    let gray = image::DynamicImage::ImageRgb8(img.clone()).to_luma8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 50)
        .encode_image(&gray)
        .expect("grey JPEG");
    let page = lectoscan_doc::PdfPage {
        jpeg: &jpeg,
        ccitt: Some(&fax),
        mrc: None,
        width: img.width(),
        height: img.height(),
        dpi: DPI,
        rotate: 0,
        text: &[],
    };
    // a fixed date: the file only changes when the sheet does
    let meta = lectoscan_doc::PdfMeta {
        title: "Lectoscan – Trennblatt / Separator sheet".to_owned(),
        created: lectoscan_doc::PdfDate {
            year: 2026,
            month: 12,
            day: 18,
            hour: 12,
            minute: 0,
            second: 0,
            offset_minutes: 60,
        },
        creator: "Lectoscan test-pages".to_owned(),
        producer: "Lectoscan".to_owned(),
        ..Default::default()
    };
    lectoscan_doc::write_pdf_with(&[page], &meta, lectoscan_doc::Protection::Archive)
        .expect("separator sheet PDF")
}
