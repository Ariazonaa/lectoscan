//! Made-up letters at 300 dpi for measuring high compression (see `lectoscan_doc::mrc`): a
//! letterhead with a coloured logo, an address, a table with a shaded head, body text, small
//! print at 7 pt, a red stamp set at an angle and a blue signature; the second one also has a
//! small photo and a highlighter stroke. Every name, address and number is invented. Drawn with
//! the test page generator's fonts (`tools/lectoscan-cli/examples/test-pages`), then made to
//! look scanned: a little blur, a little noise and the scanner's JPEG (quality 75).
//!
//! The crate root declares `mod draw` with the generator's `draw.rs`.

use image::{Rgb, RgbImage};

use crate::draw::{Anchor, Canvas, Color, Face, Fonts};

pub const DPI: u16 = 300;
const PAPER: Color = [250, 249, 245];
const INK: Color = [28, 29, 34];
const GREY: Color = [96, 98, 106];
const BRAND: Color = [24, 62, 140];
const ORANGE: Color = [232, 120, 30];
const STAMP: Color = [205, 40, 48];
const PEN: Color = [25, 45, 160];

pub fn mm(v: f32) -> f32 {
    (v * f32::from(DPI) / 25.4).round()
}

fn pt(v: f32) -> f32 {
    v * f32::from(DPI) / 72.0
}

/// A made-up letter as the scanner sends it.
pub struct Letter {
    pub name: &'static str,
    /// The page as drawn, before it was made to look scanned.
    pub clean: RgbImage,
    /// The scanner's JPEG.
    pub jpeg: Vec<u8>,
    /// Where the small print (7 pt) stands: left, top, right, bottom in pixels.
    pub small_print: (u32, u32, u32, u32),
}

/// Small seeded generator (SplitMix64), so the letters come out the same every time.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// The two letters: `brief` (letter with stamp and signature) and `foto` (the same with a
/// small photo and a highlighter stroke).
pub fn letters() -> Vec<Letter> {
    let fonts = Fonts::load();
    vec![
        scanned("brief", draw(&fonts, false)),
        scanned("foto", draw(&fonts, true)),
    ]
}

fn scanned(name: &'static str, (clean, small_print): (RgbImage, (u32, u32, u32, u32))) -> Letter {
    let (w, h) = clean.dimensions();
    let mut rng = Rng(0x5eed + name.len() as u64);
    // the scanner's optics: a light 3 x 3 blur, then sensor noise of a few steps
    let src = clean.clone();
    let blurred = RgbImage::from_fn(w, h, |x, y| {
        let mut sum = [0u32; 3];
        let mut n = 0;
        for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                let weight = if xx == x && yy == y { 4 } else { 1 };
                let p = src.get_pixel(xx, yy).0;
                for c in 0..3 {
                    sum[c] += u32::from(p[c]) * weight;
                }
                n += weight;
            }
        }
        Rgb(sum.map(|s| (s / n) as u8))
    });
    let noisy = RgbImage::from_fn(w, h, |x, y| {
        let r = rng.next();
        let p = blurred.get_pixel(x, y).0;
        Rgb(std::array::from_fn(|c| {
            let d = ((r >> (c * 8)) & 7) as i16 - 3;
            (i16::from(p[c]) + d).clamp(0, 255) as u8
        }))
    });
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode_image(&noisy)
        .expect("jpeg");
    Letter {
        name,
        clean,
        jpeg,
        small_print,
    }
}

fn draw(fonts: &Fonts, extras: bool) -> (RgbImage, (u32, u32, u32, u32)) {
    let (w, h) = (mm(210.0), mm(297.0));
    let mut c = Canvas::new(w as u32, h as u32, PAPER);
    let sans = |size: f32| Face::new(&fonts.regular, pt(size));
    let bold = |size: f32| Face::new(&fonts.bold, pt(size));
    let left = mm(25.0);
    let right = w - mm(20.0);

    // letterhead: a coloured mark and the name
    for (i, bar) in [40.0, 30.0, 20.0].into_iter().enumerate() {
        let y = mm(16.0) + i as f32 * mm(2.6);
        c.rounded_rect(left, y, left + mm(bar / 4.0), y + mm(1.6), 6.0, BRAND);
    }
    c.polygon(&circle(left + mm(12.5), mm(17.0), mm(2.2)), ORANGE);
    c.text(
        left + mm(16.0),
        mm(14.0),
        "Musterwerke",
        bold(20.0),
        BRAND,
        Anchor::LeftTop,
    );
    c.text(
        left + mm(16.0),
        mm(23.0),
        "Mess- und Regeltechnik GmbH",
        sans(8.0),
        GREY,
        Anchor::LeftTop,
    );
    c.text(
        left,
        mm(47.0),
        "Musterwerke GmbH · Beispielstraße 12 · 12345 Musterstadt",
        sans(7.0),
        GREY,
        Anchor::LeftTop,
    );
    let body = sans(11.0);
    let mut y = mm(54.0);
    for line in [
        "Frau",
        "Erika Mustermann",
        "Am Beispielweg 7",
        "54321 Beispielhausen",
    ] {
        c.text(left, y, line, body, INK, Anchor::LeftTop);
        y += pt(15.0);
    }
    let mut y = mm(50.0);
    for (k, v) in [
        ("Rechnungsnummer", "RE-2026-0815"),
        ("Kundennummer", "10 4711"),
        ("Datum", "08.12.2026"),
    ] {
        c.text(mm(125.0), y, k, sans(9.0), GREY, Anchor::LeftTop);
        c.text(right, y, v, sans(9.0), INK, Anchor::RightTop);
        y += pt(14.0);
    }
    c.text(
        left,
        mm(98.0),
        "Rechnung Nr. RE-2026-0815",
        bold(13.0),
        INK,
        Anchor::LeftTop,
    );
    let mut y = mm(110.0);
    for line in [
        "Sehr geehrte Frau Mustermann,",
        "",
        "vielen Dank für Ihren Auftrag. Für die Wartung Ihrer Heizungsregelung und den",
        "Austausch des Außenfühlers berechnen wir Ihnen die folgenden Leistungen:",
    ] {
        c.text(left, y, line, body, INK, Anchor::LeftTop);
        y += pt(16.0);
    }
    // the table: a shaded head, thin rules between the rows
    y += mm(3.0);
    c.rect(left, y - mm(1.5), right, y + pt(15.0), [226, 231, 240]);
    let cols = [left + mm(2.0), left + mm(14.0), mm(150.0), right - mm(2.0)];
    let head = bold(9.5);
    c.text(cols[0], y, "Pos.", head, INK, Anchor::LeftTop);
    c.text(cols[1], y, "Leistung", head, INK, Anchor::LeftTop);
    c.text(cols[2], y, "Menge", head, INK, Anchor::RightTop);
    c.text(cols[3], y, "Betrag", head, INK, Anchor::RightTop);
    y += pt(22.0);
    let rows = [
        ("Wartung Heizungsregelung, Funktionsprüfung", "1", "89,00 €"),
        ("Außenfühler AF-200, inkl. Montage", "1", "64,50 €"),
        ("Fühlerleitung 2 x 0,75 mm², je Meter", "6", "14,40 €"),
        ("Arbeitszeit Servicetechniker, je Stunde", "1,5", "108,00 €"),
        ("Anfahrtspauschale Zone 2", "1", "35,00 €"),
    ];
    for (i, (what, qty, sum)) in rows.into_iter().enumerate() {
        let f = sans(10.0);
        c.text(cols[0], y, &(i + 1).to_string(), f, INK, Anchor::LeftTop);
        c.text(cols[1], y, what, f, INK, Anchor::LeftTop);
        c.text(cols[2], y, qty, f, INK, Anchor::RightTop);
        c.text(cols[3], y, sum, f, INK, Anchor::RightTop);
        y += pt(18.0);
        c.line(
            &[(left, y - pt(4.0)), (right, y - pt(4.0))],
            2.0,
            [190, 192, 198],
        );
    }
    y += pt(6.0);
    c.text(
        mm(120.0),
        y,
        "Rechnungsbetrag",
        bold(10.5),
        INK,
        Anchor::LeftTop,
    );
    c.text(cols[3], y, "369,97 €", bold(10.5), INK, Anchor::RightTop);
    if extras {
        // a highlighter stroke over the amount
        c.line(
            &[(mm(118.0), y + pt(7.0)), (right, y + pt(7.0))],
            pt(13.0),
            [250, 236, 80],
        );
        c.text(
            mm(120.0),
            y,
            "Rechnungsbetrag",
            bold(10.5),
            INK,
            Anchor::LeftTop,
        );
        c.text(cols[3], y, "369,97 €", bold(10.5), INK, Anchor::RightTop);
    }
    y += pt(28.0);
    for line in [
        "Bitte überweisen Sie den Betrag bis zum 22.12.2026 unter Angabe der",
        "Rechnungsnummer auf das unten genannte Konto.",
        "",
        "Mit freundlichen Grüßen",
    ] {
        c.text(left, y, line, body, INK, Anchor::LeftTop);
        y += pt(16.0);
    }
    // the signature in blue ink
    let sig: Vec<(f32, f32)> = (0..=120)
        .map(|i| {
            let t = i as f32 / 120.0;
            let x = left + mm(5.0) + t * mm(55.0);
            let y = y + mm(8.0) + (t * 19.0).sin() * mm(3.5) * (1.0 - t * 0.6) - t * mm(4.0);
            (x, y)
        })
        .collect();
    c.line(&sig, 5.0, PEN);
    c.text(
        left,
        y + mm(16.0),
        "Paul Beispiel",
        sans(10.0),
        INK,
        Anchor::LeftTop,
    );
    // the red stamp, set at an angle
    stamp(&mut c, fonts, mm(140.0), y + mm(8.0), -0.2);
    if extras {
        // a small photo: smooth colours with fine grain
        let (px, py) = (mm(150.0), mm(66.0));
        let mut rng = Rng(7);
        for yy in 0..mm(30.0) as u32 {
            for xx in 0..mm(38.0) as u32 {
                let r = (rng.next() % 24) as f32;
                let fx = xx as f32 / mm(38.0);
                let fy = yy as f32 / mm(30.0);
                let p = Rgb([
                    (60.0 + 150.0 * fx + r) as u8,
                    (110.0 + 80.0 * (fy * 6.0).sin() + r) as u8,
                    (170.0 - 120.0 * fy + r) as u8,
                ]);
                c.img.put_pixel(px as u32 + xx, py as u32 + yy, p);
            }
        }
    }
    // small print at 7 pt
    let small = sans(7.0);
    let top = h - mm(52.0);
    let lines = [
        "Hinweise: Reklamationen bitte innerhalb von 14 Tagen nach Erhalt der Rechnung schriftlich.",
        "Es gelten unsere Allgemeinen Geschäftsbedingungen in der Fassung vom 01.01.2026, die Sie",
        "unter www.musterwerke.example/agb einsehen können. Gerichtsstand ist Musterstadt.",
    ];
    let mut yy = top;
    for line in lines {
        c.text(left, yy, line, small, INK, Anchor::LeftTop);
        yy += pt(9.5);
    }
    let small_print = (
        left as u32,
        top as u32,
        (left + small.width(lines[0])).ceil() as u32,
        yy.ceil() as u32,
    );
    // the footer in grey 7 pt
    let fy = h - mm(28.0);
    c.line(
        &[(left, fy - mm(3.0)), (right, fy - mm(3.0))],
        2.0,
        [200, 200, 204],
    );
    let cols = [
        ["Musterwerke GmbH", "Beispielstraße 12", "12345 Musterstadt"],
        [
            "Telefon 0123 456789-0",
            "info@musterwerke.example",
            "www.musterwerke.example",
        ],
        [
            "Musterbank Musterstadt",
            "IBAN DE00 1234 5678 9012 3456 78",
            "BIC MUSTDEXXXXX",
        ],
        [
            "Amtsgericht Musterstadt HRB 0000",
            "Geschäftsführung: Paul Beispiel",
            "USt-IdNr. DE000000000",
        ],
    ];
    let mut x = left;
    for col in cols {
        for (i, line) in col.into_iter().enumerate() {
            c.text(
                x,
                fy + i as f32 * pt(9.5),
                line,
                small,
                GREY,
                Anchor::LeftTop,
            );
        }
        x += mm(42.0);
    }
    (c.img, small_print)
}

fn circle(cx: f32, cy: f32, r: f32) -> Vec<(f32, f32)> {
    (0..48)
        .map(|i| {
            let a = i as f32 / 48.0 * std::f32::consts::TAU;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// A stamp frame with two lines of text in red, turned by `angle` (radians) about its centre.
fn stamp(c: &mut Canvas, fonts: &Fonts, cx: f32, cy: f32, angle: f32) {
    let (sw, sh) = (mm(48.0), mm(18.0));
    let mut s = Canvas::new(sw as u32, sh as u32, [255, 255, 255]);
    let black = [0, 0, 0];
    for (a, b) in [
        ((3.0, 3.0), (sw - 4.0, 3.0)),
        ((sw - 4.0, 3.0), (sw - 4.0, sh - 4.0)),
        ((sw - 4.0, sh - 4.0), (3.0, sh - 4.0)),
        ((3.0, sh - 4.0), (3.0, 3.0)),
    ] {
        s.line(&[a, b], 6.0, black);
    }
    s.text(
        sw / 2.0,
        mm(3.0),
        "BEZAHLT",
        Face::new(&fonts.bold, pt(16.0)),
        black,
        Anchor::CenterTop,
    );
    s.text(
        sw / 2.0,
        mm(11.0),
        "12.12.2026",
        Face::new(&fonts.bold, pt(9.0)),
        black,
        Anchor::CenterTop,
    );
    // turned onto the page: coverage from the stamp's darkness, ink a little uneven
    let (sin, cos) = angle.sin_cos();
    let reach = (sw.hypot(sh) / 2.0).ceil() as i64;
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let (fx, fy) = (dx as f32, dy as f32);
            let u = cos * fx + sin * fy + sw / 2.0;
            let v = -sin * fx + cos * fy + sh / 2.0;
            if u < 0.0 || v < 0.0 || u >= sw - 1.0 || v >= sh - 1.0 {
                continue;
            }
            let cover = 1.0 - f32::from(s.img.get_pixel(u as u32, v as u32).0[0]) / 255.0;
            if cover <= 0.0 {
                continue;
            }
            let (x, y) = (cx as i64 + dx, cy as i64 + dy);
            let p = c.img.get_pixel_mut(x as u32, y as u32);
            let a = cover * (0.75 + 0.2 * ((u * 0.13).sin() * (v * 0.11).cos()));
            for (d, s) in p.0.iter_mut().zip(STAMP) {
                // ink multiplies with the paper
                let ink = f32::from(*d) * f32::from(s) / 255.0;
                *d = (f32::from(*d) * (1.0 - a) + ink * a).round() as u8;
            }
        }
    }
}
