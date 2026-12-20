//! Orientation by reading the text: Windows OCR, elsewhere Tesseract. Without Tesseract the
//! tests are skipped there.

use lectoscan_doc::orient::upright_rotation;

/// Tesseract can be run (always true on Windows and macOS, which have their own).
fn ocr_available() -> bool {
    if cfg!(any(windows, target_os = "macos")) {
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

/// The text drawing of the test page generator (bundled Go fonts), shared rather than copied.
#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;

/// Cents as a German amount: `-1.234,56`.
fn euro(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let (e, c) = (cents.abs() / 100, cents.abs() % 100);
    if e >= 1000 {
        format!("{sign}{}.{:03},{c:02}", e / 1000, e % 1000)
    } else {
        format!("{sign}{e},{c:02}")
    }
}

/// A made-up bank statement at 150 dpi: a letterhead, a few words and a long table of dates,
/// amounts and percentages.
fn statement() -> image::RgbImage {
    use draw::{Anchor, Canvas, Face, Fonts};
    let fonts = Fonts::load();
    let mm = |v: f32| (v * 150.0 / 25.4).round();
    let ink = [30, 30, 36];
    let grey = [96, 98, 106];
    let (w, h) = (mm(210.0), mm(297.0));
    let mut c = Canvas::new(w as u32, h as u32, [250, 250, 247]);
    let body = Face::new(&fonts.regular, 21.0);
    let small = Face::new(&fonts.regular, 17.0);
    let bold = Face::new(&fonts.bold, 25.0);
    // letterhead: a mark, the bank's name and address
    c.rect(mm(20.0), mm(14.0), mm(32.0), mm(26.0), [24, 62, 112]);
    c.text(
        mm(36.0),
        mm(14.0),
        "Musterbank",
        bold,
        [24, 62, 112],
        Anchor::LeftTop,
    );
    c.text(
        mm(36.0),
        mm(21.0),
        "Beispielplatz 1 · 12345 Musterstadt",
        small,
        grey,
        Anchor::LeftTop,
    );
    for (i, line) in [
        "Erika Mustermann",
        "Am Beispielweg 7",
        "54321 Beispielhausen",
    ]
    .into_iter()
    .enumerate()
    {
        let y = mm(45.0) + i as f32 * 30.0;
        c.text(mm(20.0), y, line, body, ink, Anchor::LeftTop);
    }
    let info = [
        ("Kontoauszug", "12/2026"),
        ("Datum", "14.12.2026"),
        ("Konto", "0012 3456 78"),
        ("Zinssatz", "1,25 %"),
    ];
    for (i, (k, v)) in info.into_iter().enumerate() {
        let y = mm(45.0) + i as f32 * 28.0;
        c.text(mm(120.0), y, k, small, grey, Anchor::LeftTop);
        c.text(w - mm(20.0), y, v, small, ink, Anchor::RightTop);
    }
    // the table: date, value date, a short text, amount and balance
    let cols = [mm(20.0), mm(45.0), mm(70.0), mm(150.0), w - mm(20.0)];
    let mut y = mm(82.0);
    c.rect(cols[0], y - 4.0, cols[4], y + 30.0, [232, 236, 243]);
    for (x, head, anchor) in [
        (cols[0], "Datum", Anchor::LeftTop),
        (cols[1], "Wert", Anchor::LeftTop),
        (cols[2], "Vorgang", Anchor::LeftTop),
        (cols[3], "Betrag EUR", Anchor::RightTop),
        (cols[4], "Saldo EUR", Anchor::RightTop),
    ] {
        c.text(x, y, head, small, ink, anchor);
    }
    y += 44.0;
    let texts = [
        "Miete", "Gehalt", "Strom", "Karte", "Zinsen", "Abo", "Bargeld", "Beitrag",
    ];
    let mut balance: i64 = 241_837;
    for i in 0..30_i64 {
        let cents = (i * 7919 + 1301) % 98_765 - 40_000;
        balance += cents;
        let text = texts[i as usize % texts.len()];
        c.text(
            cols[0],
            y,
            &format!("{:02}.11.2026", i % 28 + 1),
            small,
            ink,
            Anchor::LeftTop,
        );
        c.text(
            cols[1],
            y,
            &format!("{:02}.11.2026", (i + 2) % 28 + 1),
            small,
            ink,
            Anchor::LeftTop,
        );
        c.text(cols[2], y, text, small, ink, Anchor::LeftTop);
        c.text(cols[3], y, &euro(cents), small, ink, Anchor::RightTop);
        c.text(cols[4], y, &euro(balance), small, ink, Anchor::RightTop);
        y += 31.0;
        c.rect(cols[0], y - 6.0, cols[4], y - 5.0, [218, 218, 222]);
    }
    y += 20.0;
    for (k, v) in [
        ("Zinsen 1,25 %", "12,48"),
        ("Gebühren", "-4,90"),
        ("Neuer Saldo", "3.107,52"),
    ] {
        c.text(mm(110.0), y, k, body, ink, Anchor::LeftTop);
        c.text(cols[4], y, v, body, ink, Anchor::RightTop);
        y += 32.0;
    }
    c.img
}

#[test]
fn statement_full_of_numbers_is_turned() {
    if !ocr_available() {
        return;
    }
    let page = statement();
    assert_eq!(upright_rotation(&jpeg(&page), 150).unwrap(), Some(0));
    let j = jpeg(&image::imageops::rotate180(&page));
    assert_eq!(upright_rotation(&j, 150).unwrap(), Some(180));
}

#[test]
fn a_page_without_text_gives_no_answer() {
    if !ocr_available() {
        return;
    }
    let blank = image::RgbImage::from_pixel(1004, 650, image::Rgb([250, 250, 250]));
    assert_eq!(upright_rotation(&jpeg(&blank), CARD_DPI).unwrap(), None);
}

/// An A4 page at 150 dpi whose only text is one short code line running up along its right
/// edge, as printed on the back of a form: a reference number and a page number.
fn back_with_a_code_line() -> image::RgbImage {
    use draw::{Anchor, Canvas, Face, Fonts};
    let fonts = Fonts::load();
    let mm = |v: f32| (v * 150.0 / 25.4).round();
    // drawn across a landscape page, then turned to stand along the edge
    let mut c = Canvas::new(mm(297.0) as u32, mm(210.0) as u32, [250, 250, 247]);
    let small = Face::new(&fonts.regular, 17.0);
    c.text(
        mm(150.0),
        mm(200.0),
        "20260417-0031 2",
        small,
        [30, 30, 36],
        Anchor::LeftTop,
    );
    image::imageops::rotate270(&c.img)
}

#[test]
fn a_single_number_line_gives_no_answer() {
    if !ocr_available() {
        return;
    }
    let page = back_with_a_code_line();
    for turned in [
        page.clone(),
        image::imageops::rotate90(&page),
        image::imageops::rotate180(&page),
        image::imageops::rotate270(&page),
    ] {
        assert_eq!(upright_rotation(&jpeg(&turned), 150).unwrap(), None);
    }
}

/// A short note at 150 dpi: three lines of a few words each.
fn short_note() -> image::RgbImage {
    use draw::{Anchor, Canvas, Face, Fonts};
    let fonts = Fonts::load();
    let mm = |v: f32| (v * 150.0 / 25.4).round();
    let mut c = Canvas::new(mm(210.0) as u32, mm(148.0) as u32, [250, 250, 247]);
    let body = Face::new(&fonts.regular, 21.0);
    for (i, line) in [
        "Musterstadt, 14.12.2026",
        "Bitte bis Freitag zurück senden.",
        "Danke und viele Grüße",
    ]
    .into_iter()
    .enumerate()
    {
        let y = mm(30.0) + i as f32 * 34.0;
        c.text(mm(20.0), y, line, body, [30, 30, 36], Anchor::LeftTop);
    }
    c.img
}

#[test]
fn a_short_note_of_a_few_lines_is_still_turned() {
    if !ocr_available() {
        return;
    }
    let note = short_note();
    assert_eq!(upright_rotation(&jpeg(&note), 150).unwrap(), Some(0));
    let j = jpeg(&image::imageops::rotate180(&note));
    assert_eq!(upright_rotation(&j, 150).unwrap(), Some(180));
    let j = jpeg(&image::imageops::rotate90(&note));
    assert_eq!(upright_rotation(&j, 150).unwrap(), Some(270));
}
