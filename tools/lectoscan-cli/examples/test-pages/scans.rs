//! Made-up pages for the test scanner, looking like iX1600 scans (150 dpi), for the README
//! screenshots.
//!
//! Every company, person, address and number on them is invented ("Musterwerke GmbH", ".example"
//! domains, an IBAN with check digits 00, which no real account has). The output is reproducible
//! (fixed random seed).
//!
//! Gives p01.jpg .. p08.jpg in sheet order, front then back (as `LECTOSCAN_FAKE_IMAGES` delivers
//! them): a two-page invoice with blank backs, a till receipt with a blank back, a business card
//! with a printed back. Each page lies slightly askew on the light grey feeder, the way the
//! scanner delivers it before Lectoscan cuts and straightens it.

use crate::draw::{Anchor, Canvas, Color, Face, Fonts};
use image::{Rgb, RgbImage};

const DPI: f32 = 150.0;
/// The feeder's full width (about 221 mm) at 150 dpi.
pub const FEED_W: u32 = 1304;
const PAPER: Color = [249, 248, 244];
const INK: Color = [32, 33, 38];
const GREY: Color = [98, 100, 108];
const BRAND: Color = [24, 62, 112];

pub fn mm(v: f32) -> f32 {
    (v * DPI / 25.4).round()
}

fn pt(v: f32) -> f32 {
    (v * DPI / 72.0).round()
}

/// Small seeded generator (SplitMix64), so the pages come out the same every time.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn choice(&mut self, from: &[f32]) -> f32 {
        from[(self.next() % from.len() as u64) as usize]
    }
}

struct Doc<'a> {
    c: Canvas,
    fonts: &'a Fonts,
}

impl<'a> Doc<'a> {
    fn new(w: f32, h: f32, background: Color, fonts: &'a Fonts) -> Self {
        Doc {
            c: Canvas::new(w as u32, h as u32, background),
            fonts,
        }
    }

    fn sans(&self, size_pt: f32) -> Face<'a> {
        Face::new(&self.fonts.regular, pt(size_pt))
    }

    fn bold(&self, size_pt: f32) -> Face<'a> {
        Face::new(&self.fonts.bold, pt(size_pt))
    }

    fn mono(&self, size_pt: f32, bold: bool) -> Face<'a> {
        Face::new(
            if bold {
                &self.fonts.mono_bold
            } else {
                &self.fonts.mono
            },
            pt(size_pt),
        )
    }

    fn text(&mut self, x: f32, y: f32, text: &str, face: Face, color: Color) {
        self.c.text(x, y, text, face, color, Anchor::LeftTop);
    }

    fn text_at(&mut self, x: f32, y: f32, text: &str, face: Face, color: Color, anchor: Anchor) {
        self.c.text(x, y, text, face, color, anchor);
    }

    fn hline(&mut self, x0: f32, x1: f32, y: f32, color: Color, width: f32) {
        self.c.line(&[(x0, y), (x1, y)], width, color);
    }

    /// Wraps `text` to `width` and writes it from `(x, y)`; returns where the next paragraph starts.
    fn paragraph(&mut self, x: f32, mut y: f32, text: &str, face: Face, width: f32) -> f32 {
        let step = (face.px * 1.45).round();
        for line in wrap(text, face, width) {
            self.text(x, y, &line, face, INK);
            y += step;
        }
        y + (face.px * 0.6).round()
    }

    /// The made-up company mark: three stacked bars, the name and a line below it.
    fn logo(&mut self, x: f32, y: f32, s: f32) {
        for (i, w) in [40.0, 30.0, 20.0].into_iter().enumerate() {
            let i = i as f32;
            self.c.rounded_rect(
                x,
                y + i * 15.0 * s,
                x + w * s,
                y + (i * 15.0 + 9.0) * s,
                3.0 * s,
                BRAND,
            );
        }
        let name = self.bold(19.0 * s);
        self.text(x + 52.0 * s, y - 8.0 * s, "Musterwerke", name, BRAND);
        let sub = self.sans(7.5 * s);
        self.text(
            x + 53.0 * s,
            y + 42.0 * s,
            "Mess- und Regeltechnik GmbH",
            sub,
            GREY,
        );
    }

    fn footer(&mut self, page: u32, pages: u32) {
        let (w, h) = (self.c.width(), self.c.height());
        // Go Sans runs wider than the usual office fonts: a little smaller, so the columns fit
        let f = self.sans(6.5);
        let y = h - mm(24.0);
        self.hline(mm(25.0), w - mm(20.0), y - mm(3.0), [200, 200, 204], 1.0);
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
        let mut x = mm(25.0);
        for col in cols {
            for (i, line) in col.into_iter().enumerate() {
                self.text(x, y + i as f32 * pt(9.5), line, f, GREY);
            }
            x += mm(41.0);
        }
        let f = self.sans(8.0);
        let label = format!("Seite {page} von {pages}");
        self.text_at(
            w - mm(20.0),
            mm(287.0) - mm(36.0),
            &label,
            f,
            GREY,
            Anchor::RightBaseline,
        );
    }
}

fn wrap(text: &str, face: Face, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let trial = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if face.width(&trial) <= width {
            line = trial;
        } else {
            lines.push(std::mem::replace(&mut line, word.to_string()));
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn invoice_page1(fonts: &Fonts) -> RgbImage {
    let (w, h) = (mm(210.0), mm(297.0));
    let mut d = Doc::new(w, h, PAPER, fonts);
    d.logo(mm(25.0), mm(16.0), 1.0);
    let body = d.sans(10.0);
    let small = d.sans(7.0);
    d.text(
        mm(25.0),
        mm(47.0),
        "Musterwerke GmbH · Beispielstraße 12 · 12345 Musterstadt",
        small,
        GREY,
    );
    d.hline(mm(25.0), mm(105.0), mm(50.5), [170, 170, 176], 1.0);
    let mut y = mm(54.0);
    for line in [
        "Frau",
        "Erika Mustermann",
        "Am Beispielweg 7",
        "54321 Beispielhausen",
    ] {
        d.text(mm(25.0), y, line, body, INK);
        y += pt(14.0);
    }
    let info = [
        ("Rechnungsnummer", "RE-2026-0417"),
        ("Kundennummer", "10 4711"),
        ("Auftrag vom", "18.11.2026"),
        ("Datum", "08.12.2026"),
    ];
    let f = d.sans(8.5);
    let mut y = mm(50.0);
    for (k, v) in info {
        d.text(mm(125.0), y, k, f, GREY);
        d.text_at(w - mm(20.0), y, v, f, INK, Anchor::RightTop);
        y += pt(13.0);
    }
    let title = d.bold(13.0);
    d.text(mm(25.0), mm(100.0), "Rechnung Nr. RE-2026-0417", title, INK);
    let mut y = mm(112.0);
    d.text(mm(25.0), y, "Sehr geehrte Frau Mustermann,", body, INK);
    y += pt(22.0);
    y = d.paragraph(
        mm(25.0),
        y,
        "vielen Dank für Ihren Auftrag. Für die Wartung Ihrer Heizungsregelung und den Austausch \
         des Außenfühlers berechnen wir Ihnen die folgenden Leistungen:",
        body,
        w - mm(45.0),
    );
    // positions
    y += mm(2.0);
    let cols = [mm(25.0), mm(37.0), mm(121.0), mm(145.0), w - mm(20.0)];
    let head = d.bold(8.5);
    d.c.rect(
        mm(25.0),
        y - mm(1.5),
        w - mm(20.0),
        y + pt(14.0),
        [232, 236, 243],
    );
    d.text(cols[0] + mm(1.5), y, "Pos.", head, INK);
    d.text(cols[1], y, "Leistung", head, INK);
    d.text_at(cols[2] + mm(14.0), y, "Menge", head, INK, Anchor::RightTop);
    d.text_at(
        cols[3] + mm(18.0),
        y,
        "Einzelpreis",
        head,
        INK,
        Anchor::RightTop,
    );
    d.text_at(cols[4] - mm(1.5), y, "Gesamt", head, INK, Anchor::RightTop);
    y += pt(22.0);
    let rows = [
        (
            "Wartung Heizungsregelung, Funktionsprüfung",
            "1",
            "89,00",
            "89,00",
        ),
        ("Außenfühler AF-200, inkl. Montage", "1", "64,50", "64,50"),
        ("Fühlerleitung 2 x 0,75 mm², je Meter", "6", "2,40", "14,40"),
        (
            "Arbeitszeit Servicetechniker, je Stunde",
            "1,5",
            "72,00",
            "108,00",
        ),
        ("Anfahrtspauschale Zone 2", "1", "35,00", "35,00"),
    ];
    let rf = d.sans(9.0);
    for (i, (txt, qty, unit, total)) in rows.into_iter().enumerate() {
        d.text(cols[0] + mm(1.5), y, &(i + 1).to_string(), rf, INK);
        d.text(cols[1], y, txt, rf, INK);
        d.text_at(cols[2] + mm(14.0), y, qty, rf, INK, Anchor::RightTop);
        d.text_at(
            cols[3] + mm(18.0),
            y,
            &format!("{unit} €"),
            rf,
            INK,
            Anchor::RightTop,
        );
        d.text_at(
            cols[4] - mm(1.5),
            y,
            &format!("{total} €"),
            rf,
            INK,
            Anchor::RightTop,
        );
        y += pt(17.0);
        d.hline(mm(25.0), w - mm(20.0), y - pt(4.0), [220, 220, 224], 1.0);
    }
    y += pt(6.0);
    for (label, value, bold) in [
        ("Summe netto", "310,90 €", false),
        ("Umsatzsteuer 19 %", "59,07 €", false),
        ("Rechnungsbetrag", "369,97 €", true),
    ] {
        let f = if bold { d.bold(9.5) } else { d.sans(9.5) };
        d.text(mm(128.0), y, label, f, INK);
        d.text_at(cols[4] - mm(1.5), y, value, f, INK, Anchor::RightTop);
        y += pt(16.0);
    }
    d.hline(mm(128.0), w - mm(20.0), y - pt(3.0), INK, 2.0);
    y += pt(14.0);
    y = d.paragraph(
        mm(25.0),
        y,
        "Bitte überweisen Sie den Rechnungsbetrag bis zum 22.12.2026 unter Angabe der \
         Rechnungsnummer auf das unten genannte Konto. Die Leistung wurde am 03.12.2026 erbracht.",
        body,
        w - mm(45.0),
    );
    d.paragraph(
        mm(25.0),
        y,
        "Die Zahlungsbedingungen und Hinweise zur Gewährleistung finden Sie auf der folgenden Seite.",
        body,
        w - mm(45.0),
    );
    d.footer(1, 2);
    d.c.img
}

fn invoice_page2(fonts: &Fonts) -> RgbImage {
    let (w, h) = (mm(210.0), mm(297.0));
    let mut d = Doc::new(w, h, PAPER, fonts);
    d.logo(mm(25.0), mm(16.0), 0.7);
    let f = d.sans(8.5);
    d.text_at(
        w - mm(20.0),
        mm(18.0),
        "Rechnung RE-2026-0417 · 08.12.2026",
        f,
        GREY,
        Anchor::RightTop,
    );
    let body = d.sans(10.0);
    let head = d.bold(10.5);
    let mut y = mm(40.0);
    let sections = [
        (
            "Zahlungsbedingungen",
            "Der Rechnungsbetrag ist innerhalb von 14 Tagen ohne Abzug fällig. Bei Zahlung innerhalb \
             von 7 Tagen gewähren wir 2 % Skonto auf den Nettobetrag der Materialpositionen. Bitte \
             geben Sie bei der Überweisung immer die Rechnungsnummer an, damit wir Ihre Zahlung \
             schnell zuordnen können.",
        ),
        (
            "Gewährleistung",
            "Auf den eingebauten Außenfühler AF-200 gewähren wir 24 Monate Gewährleistung ab dem \
             Einbaudatum. Bewahren Sie diese Rechnung bitte als Nachweis auf. Verschleißteile und \
             Schäden durch unsachgemäße Bedienung sind ausgenommen.",
        ),
        (
            "Nächste Wartung",
            "Damit Ihre Anlage zuverlässig und sparsam arbeitet, empfehlen wir eine jährliche \
             Wartung. Wir melden uns rechtzeitig im kommenden Herbst bei Ihnen, um einen Termin zu \
             vereinbaren. Gerne können Sie auch direkt einen Wunschtermin nennen.",
        ),
        (
            "Fragen zur Rechnung",
            "Bei Fragen erreichen Sie unsere Buchhaltung montags bis freitags von 8 bis 16 Uhr unter \
             0123 456789-30 oder per E-Mail an buchhaltung@musterwerke.example.",
        ),
    ];
    for (title, text) in sections {
        d.text(mm(25.0), y, title, head, INK);
        y += pt(17.0);
        y = d.paragraph(mm(25.0), y, text, body, w - mm(45.0)) + mm(3.0);
    }
    y += mm(4.0);
    d.text(mm(25.0), y, "Mit freundlichen Grüßen", body, INK);
    y += pt(18.0);
    // a hand-drawn looking signature in blue ink: a loopy line and a stroke under it
    let ink = [28, 48, 140];
    let pts: Vec<(f32, f32)> = (0..400)
        .map(|i| {
            let t = i as f32 / 399.0;
            let a = t * 2.0 * std::f32::consts::PI * 3.5;
            let amp = 1.25 - 0.8 * t + 0.25 * (t * 11.0).sin();
            (
                mm(28.0) + t * mm(46.0) - mm(3.2) * a.sin() * amp,
                y + mm(6.0) - mm(4.0) * a.cos() * amp - mm(2.5) * t,
            )
        })
        .collect();
    d.c.line(&pts, 3.0, ink);
    d.c.line(
        &[
            (mm(30.0), y + mm(11.0)),
            (mm(52.0), y + mm(10.0)),
            (mm(74.0), y + mm(8.0)),
        ],
        2.0,
        ink,
    );
    y += mm(16.0);
    d.text(mm(25.0), y, "Jana Beispiel", body, INK);
    let f = d.sans(9.0);
    d.text(mm(25.0), y + pt(14.0), "Buchhaltung", f, GREY);
    d.footer(2, 2);
    d.c.img
}

fn receipt(fonts: &Fonts) -> RgbImage {
    let (w, h) = (mm(80.0), mm(178.0));
    let mut d = Doc::new(w, h, [245, 245, 242], fonts);
    let ink = [58, 58, 64];
    let (f, fb) = (d.mono(8.5, false), d.mono(8.5, true));
    let big = d.bold(12.0);
    let cx = (w / 2.0).floor();
    let mut y = mm(8.0);
    d.text_at(cx, y, "Bäckerei Musterkorn", big, ink, Anchor::CenterTop);
    y += pt(18.0);
    for line in ["Beispielstraße 40", "12345 Musterstadt", "Tel. 0123 98765"] {
        d.text_at(cx, y, line, f, ink, Anchor::CenterTop);
        y += pt(11.0);
    }
    y += pt(8.0);
    let (left, right) = (mm(5.0), w - mm(5.0));
    let step = pt(11.5);
    let row = |d: &mut Doc, y: &mut f32, a: &str, b: &str, face: Face| {
        d.text(left, *y, a, face, ink);
        d.text_at(right, *y, b, face, ink, Anchor::RightTop);
        *y += step;
    };
    let rule = |d: &mut Doc, y: &mut f32| {
        d.text_at(cx, *y, &"-".repeat(38), f, ink, Anchor::CenterTop);
        *y += step;
    };
    row(&mut d, &mut y, "Bon 0815", "12.12.2026 08:42", f);
    row(&mut d, &mut y, "Kasse 2", "Bed. Anna", f);
    rule(&mut d, &mut y);
    for (name, price) in [
        ("2 x Laugenbrezel", "2,40 A"),
        ("1 x Dinkelvollkornbrot", "4,90 A"),
        ("4 x Weizenbrötchen", "2,00 A"),
        ("1 x Apfelstrudel", "3,20 A"),
        ("1 x Cappuccino", "3,40 B"),
        ("1 x Orangensaft 0,2 l", "2,60 B"),
    ] {
        row(&mut d, &mut y, name, price, f);
    }
    rule(&mut d, &mut y);
    row(&mut d, &mut y, "SUMME EUR", "18,50", fb);
    y += pt(4.0);
    row(&mut d, &mut y, "Karte (girocard)", "18,50", f);
    rule(&mut d, &mut y);
    row(&mut d, &mut y, "A 7 %   Netto 11,68", "MwSt 0,82", f);
    row(&mut d, &mut y, "B 19 %  Netto 5,04", "MwSt 0,96", f);
    y += pt(10.0);
    for line in [
        "Vielen Dank für Ihren Einkauf!",
        "Montag bis Samstag ab 6 Uhr",
    ] {
        d.text_at(cx, y, line, f, ink, Anchor::CenterTop);
        y += step;
    }
    y += pt(8.0);
    // a barcode-like strip as on many receipts
    let mut rr = Rng(7);
    let mut x = mm(14.0);
    while x < w - mm(14.0) {
        let bw = rr.choice(&[1.0, 1.0, 2.0, 3.0]);
        d.c.rect(x, y, x + bw, y + mm(9.0), ink);
        x += bw + rr.choice(&[1.0, 2.0, 2.0, 3.0]);
    }
    d.c.img
}

fn card_front(fonts: &Fonts) -> RgbImage {
    let (w, h) = (mm(85.0), mm(55.0));
    let mut d = Doc::new(w, h, [252, 252, 250], fonts);
    d.logo(mm(5.0), mm(5.0), 0.55);
    d.c.rect(0.0, h - mm(3.0), w, h, BRAND);
    let name = d.bold(11.0);
    d.text(mm(5.0), mm(22.0), "Lena Beispiel", name, INK);
    let role = d.sans(7.5);
    d.text(
        mm(5.0),
        mm(27.5),
        "Projektleitung Gebäudetechnik",
        role,
        GREY,
    );
    let f = d.sans(6.5);
    let mut y = mm(35.0);
    for line in [
        "Telefon 0123 456789-21",
        "lena.beispiel@musterwerke.example",
        "Beispielstraße 12 · 12345 Musterstadt",
    ] {
        d.text(mm(5.0), y, line, f, INK);
        y += pt(9.0);
    }
    d.c.img
}

fn card_back(fonts: &Fonts) -> RgbImage {
    let (w, h) = (mm(85.0), mm(55.0));
    let mut d = Doc::new(w, h, [252, 252, 250], fonts);
    d.c.rect(0.0, 0.0, w, mm(3.0), BRAND);
    d.logo(mm(20.0), mm(22.0), 0.75);
    d.c.img
}

fn blank(w: f32, h: f32) -> RgbImage {
    RgbImage::from_pixel(w as u32, h as u32, Rgb(PAPER))
}

/// The light grey feeder background, a little darker towards one side.
fn feeder(length: u32) -> RgbImage {
    RgbImage::from_fn(FEED_W, length, |x, _| {
        let v = (236 + x * 7 / FEED_W) as u8;
        Rgb([v, v, v])
    })
}

/// How a sheet lies on the feeder.
struct Lay {
    deg: f32,
    length: u32,
    dx: i32,
    dy: i32,
    /// A blank back: only the paper's side edges show, before and after it the background is as
    /// light as the paper.
    sides_only: bool,
}

const EDGE: Color = [186, 186, 190];

/// Lays `paper` turned by `lay.deg` (counter-clockwise) onto the feeder: a scan of
/// `lay.length` pixels.
fn place(paper: &RgbImage, lay: &Lay, rng: &mut Rng) -> RgbImage {
    let (w, h) = paper.dimensions();
    let mut bg = feeder(lay.length);
    if lay.sides_only {
        let x0 = (FEED_W - w) as i32 / 2 + lay.dx;
        for y in 0..lay.length {
            for x in 0..w {
                let color = if x <= 2 || x + 3 >= w { EDGE } else { PAPER };
                let fx = x as i32 + x0;
                if (0..FEED_W as i32).contains(&fx) {
                    bg.put_pixel(fx as u32, y, Rgb(color));
                }
            }
        }
        return finish(bg, rng);
    }
    // the paper's edge shows as a thin soft shadow line in a scan
    let mut sheet = Canvas { img: paper.clone() };
    let (fw, fh) = (w as f32, h as f32);
    sheet.rect(0.0, 0.0, 2.0, fh, EDGE);
    sheet.rect(fw - 3.0, 0.0, fw, fh, EDGE);
    sheet.rect(0.0, 0.0, fw, 2.0, EDGE);
    sheet.rect(0.0, fh - 3.0, fw, fh, EDGE);
    let sheet = sheet.img;

    let (sin, cos) = lay.deg.to_radians().sin_cos();
    let cx = FEED_W as f32 / 2.0 + lay.dx as f32;
    let cy = lay.length as f32 / 2.0 + lay.dy as f32;
    // the turned sheet's bounding box on the feeder
    let half_w = (fw * cos.abs() + fh * sin.abs()) / 2.0 + 2.0;
    let half_h = (fw * sin.abs() + fh * cos.abs()) / 2.0 + 2.0;
    let x_range = ((cx - half_w).max(0.0) as u32)..((cx + half_w).min(FEED_W as f32) as u32);
    let y_range = ((cy - half_h).max(0.0) as u32)..((cy + half_h).min(lay.length as f32) as u32);
    for py in y_range {
        for px in x_range.clone() {
            // back from the feeder into the sheet (pixel centres), then a bilinear sample
            let (ox, oy) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
            let u = ox * cos - oy * sin + fw / 2.0 - 0.5;
            let v = ox * sin + oy * cos + fh / 2.0 - 0.5;
            let (x0, y0) = (u.floor(), v.floor());
            let (tx, ty) = (u - x0, v - y0);
            let mut acc = [0f32; 3];
            let mut alpha = 0f32;
            for (sx, sy, wt) in [
                (x0, y0, (1.0 - tx) * (1.0 - ty)),
                (x0 + 1.0, y0, tx * (1.0 - ty)),
                (x0, y0 + 1.0, (1.0 - tx) * ty),
                (x0 + 1.0, y0 + 1.0, tx * ty),
            ] {
                if sx < 0.0 || sy < 0.0 || sx >= fw || sy >= fh {
                    continue;
                }
                let s = sheet.get_pixel(sx as u32, sy as u32).0;
                for (a, c) in acc.iter_mut().zip(s) {
                    *a += wt * f32::from(c);
                }
                alpha += wt;
            }
            if alpha <= 0.0 {
                continue;
            }
            let dst = bg.get_pixel_mut(px, py);
            for (d, a) in dst.0.iter_mut().zip(acc) {
                *d = (f32::from(*d) * (1.0 - alpha) + a)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
    finish(bg, rng)
}

/// Scanner look: a touch of blur and fine sensor noise (seeded, so the files stay the same).
fn finish(im: RgbImage, rng: &mut Rng) -> RgbImage {
    let mut im = image::imageops::blur(&im, 0.45);
    for px in im.pixels_mut() {
        let n = (rng.next() % 7) as i16 - 3;
        for c in px.0.iter_mut() {
            *c = (i16::from(*c) + n).clamp(0, 255) as u8;
        }
    }
    im
}

pub fn pages(fonts: &Fonts) -> Vec<(String, RgbImage)> {
    let mut rng = Rng(1600);
    let lay = |deg, length, dx, dy, sides_only| Lay {
        deg,
        length,
        dx,
        dy,
        sides_only,
    };
    let a4 = blank(mm(210.0), mm(297.0));
    let receipt_len = (mm(178.0) + mm(16.0)) as u32;
    let card_len = mm(73.0) as u32;
    let sheets = [
        (invoice_page1(fonts), lay(0.7, 1868, -3, 4, false)),
        (a4.clone(), lay(0.0, 1868, -3, 0, true)),
        (invoice_page2(fonts), lay(-0.5, 1868, 4, -2, false)),
        (a4, lay(0.0, 1868, 4, 0, true)),
        (receipt(fonts), lay(1.6, receipt_len, -60, 0, false)),
        (
            blank(mm(80.0), mm(178.0)),
            lay(0.0, receipt_len, -60, 0, true),
        ),
        (card_front(fonts), lay(-2.2, card_len, 25, 0, false)),
        (card_back(fonts), lay(2.2, card_len, -25, 0, false)),
    ];
    sheets
        .iter()
        .enumerate()
        .map(|(i, (paper, lay))| (format!("p{:02}.jpg", i + 1), place(paper, lay, &mut rng)))
        .collect()
}
