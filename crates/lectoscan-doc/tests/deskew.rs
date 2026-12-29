//! Straightening by the lines of text on made-up pages with real print (the test page
//! generator's fonts): a letter with a logo and a table, turned by -4 to +4 degrees, with and
//! without paper edges and with the print askew on straight paper. A dark red rule under the
//! table's header measures what is left of the turn, independently of the text. Run with
//! `--nocapture` for the measurements.

use std::time::Instant;

use image::{Rgb, RgbImage};
use lectoscan_doc::deskew::{find_skew, straighten};
use lectoscan_doc::page::{Options, decode, prepare};
use lectoscan_doc::tone::Mode;

/// The text drawing of the test page generator (bundled Go fonts), shared rather than copied.
#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;

const DPI: u16 = 300;
const PAPER: [u8; 3] = [250, 250, 247];
const RULE: [u8; 3] = [190, 20, 20];
/// Residual turn allowed after straightening, in degrees.
const RESIDUAL: f32 = 0.15;

fn mm(v: f32) -> f32 {
    (v * f32::from(DPI) / 25.4).round()
}

const BODY: [&str; 9] = [
    "vielen Dank für Ihren Auftrag. Wie besprochen berechnen wir Ihnen die folgenden",
    "Leistungen für die Wartung der Heizungsanlage im Dezember 2026. Die Arbeiten",
    "wurden am 14. Dezember zwischen acht und elf Uhr ausgeführt; der Brenner wurde",
    "gereinigt, die Dichtungen ersetzt und die Abgaswerte neu eingestellt.",
    "Bitte überweisen Sie den Betrag innerhalb von vierzehn Tagen ohne Abzug auf",
    "das unten genannte Konto. Bei Fragen erreichen Sie uns werktags von neun bis",
    "siebzehn Uhr unter der bekannten Rufnummer oder per Post an unsere Anschrift.",
    "Wir danken Ihnen für Ihr Vertrauen und freuen uns auf die weitere Zusammenarbeit.",
    "Mit freundlichen Grüßen",
];

/// A made-up A4 invoice at 300 dpi: a filled logo, letterhead, address, body text and a table
/// with a shaded header, grey row rules and one dark red rule under the header.
fn letter() -> RgbImage {
    use draw::{Anchor, Canvas, Face, Fonts};
    let fonts = Fonts::load();
    let ink = [28, 28, 34];
    let (w, h) = (mm(210.0), mm(297.0));
    let mut c = Canvas::new(w as u32, h as u32, PAPER);
    let body = Face::new(&fonts.regular, 42.0);
    let small = Face::new(&fonts.regular, 34.0);
    let bold = Face::new(&fonts.bold, 56.0);
    // logo: a filled mark with the firm's name next to it
    c.rect(mm(20.0), mm(15.0), mm(42.0), mm(37.0), [24, 62, 112]);
    c.text(
        mm(48.0),
        mm(17.0),
        "Musterwerke GmbH",
        bold,
        [24, 62, 112],
        Anchor::LeftTop,
    );
    c.text(
        mm(48.0),
        mm(28.0),
        "Beispielweg 12 · 12345 Musterstadt",
        small,
        [96, 98, 106],
        Anchor::LeftTop,
    );
    for (i, line) in [
        "Erika Mustermann",
        "Am Beispielhang 7",
        "54321 Beispielhausen",
    ]
    .into_iter()
    .enumerate()
    {
        c.text(
            mm(20.0),
            mm(55.0) + i as f32 * 58.0,
            line,
            body,
            ink,
            Anchor::LeftTop,
        );
    }
    c.text(
        w - mm(20.0),
        mm(55.0),
        "14.12.2026",
        body,
        ink,
        Anchor::RightTop,
    );
    c.text(
        mm(20.0),
        mm(90.0),
        "Rechnung Nr. 2026-0815",
        Face::new(&fonts.bold, 46.0),
        ink,
        Anchor::LeftTop,
    );
    c.text(
        mm(20.0),
        mm(102.0),
        "Sehr geehrte Frau Mustermann,",
        body,
        ink,
        Anchor::LeftTop,
    );
    for (i, line) in BODY.into_iter().enumerate() {
        c.text(
            mm(20.0),
            mm(112.0) + i as f32 * 60.0,
            line,
            small,
            ink,
            Anchor::LeftTop,
        );
    }
    // the table
    let cols = [mm(20.0), mm(40.0), mm(140.0), w - mm(20.0)];
    let mut y = mm(165.0);
    c.rect(cols[0], y - 8.0, cols[3], y + 52.0, [226, 232, 242]);
    for (x, head, anchor) in [
        (cols[0], "Pos.", Anchor::LeftTop),
        (cols[1], "Leistung", Anchor::LeftTop),
        (cols[2], "Menge", Anchor::RightTop),
        (cols[3], "Betrag EUR", Anchor::RightTop),
    ] {
        c.text(x, y, head, small, ink, anchor);
    }
    c.rect(cols[0], y + 56.0, cols[3], y + 62.0, RULE);
    y += 80.0;
    let items = [
        "Wartung Brenner",
        "Dichtungssatz",
        "Abgasmessung",
        "Anfahrt",
        "Kleinmaterial",
        "Arbeitszeit Monteur",
        "Arbeitszeit Helfer",
        "Entsorgung Altteile",
    ];
    for (i, item) in items.into_iter().enumerate() {
        let n = i as i64 + 1;
        c.text(cols[0], y, &format!("{n}"), small, ink, Anchor::LeftTop);
        c.text(cols[1], y, item, small, ink, Anchor::LeftTop);
        c.text(
            cols[2],
            y,
            &format!("{}", n % 3 + 1),
            small,
            ink,
            Anchor::RightTop,
        );
        let cents = (n * 7919 + 1301) % 48_765 + 1_000;
        c.text(
            cols[3],
            y,
            &format!("{},{:02}", cents / 100, cents % 100),
            small,
            ink,
            Anchor::RightTop,
        );
        y += 58.0;
        c.rect(cols[0], y - 10.0, cols[3], y - 8.0, [200, 200, 206]);
    }
    c.text(
        cols[3],
        y + 20.0,
        "Summe 1.234,56",
        Face::new(&fonts.bold, 42.0),
        ink,
        Anchor::RightTop,
    );
    c.text(
        mm(20.0),
        h - mm(20.0),
        "Musterbank · IBAN DE00 0000 0000 0000 0000 00 · Steuernummer 00/000/00000",
        Face::new(&fonts.regular, 28.0),
        [96, 98, 106],
        Anchor::LeftTop,
    );
    c.img
}

/// Bilinear sample of `src` at `(x, y)`, `None` outside.
fn sample(src: &RgbImage, x: f32, y: f32) -> Option<Rgb<u8>> {
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    if x < 0.0 || y < 0.0 || x > sw - 1.0 || y > sh - 1.0 {
        return None;
    }
    let (x0, y0) = (x.floor() as u32, y.floor() as u32);
    let (x1, y1) = (
        (x0 + 1).min(src.width() - 1),
        (y0 + 1).min(src.height() - 1),
    );
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let p = |a, b| src.get_pixel(a, b).0.map(f32::from);
    let (p00, p10, p01, p11) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
    let mut out = [0u8; 3];
    for k in 0..3 {
        let top = p00[k] * (1.0 - fx) + p10[k] * fx;
        let bot = p01[k] * (1.0 - fx) + p11[k] * fx;
        out[k] = (top * (1.0 - fy) + bot * fy).round() as u8;
    }
    Some(Rgb(out))
}

/// A `cw` x `ch` scan with `page` turned clockwise by `deg` around the middle; `outside` gives
/// what lies around it, `edge` draws a thin shadow line along the page's border.
fn turned(
    page: &RgbImage,
    deg: f32,
    (cw, ch): (u32, u32),
    outside: impl Fn(u32, u32) -> Rgb<u8>,
    edge: bool,
) -> RgbImage {
    let (s, c) = deg.to_radians().sin_cos();
    let (pw, ph) = (page.width() as f32, page.height() as f32);
    let (cx, cy) = (cw as f32 / 2.0, ch as f32 / 2.0);
    RgbImage::from_fn(cw, ch, |x, y| {
        let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
        // into the page's own frame
        let u = dx * c + dy * s + pw / 2.0;
        let v = -dx * s + dy * c + ph / 2.0;
        if edge && (0.0..pw).contains(&u) && (0.0..ph).contains(&v) {
            let border = u.min(pw - u).min(v.min(ph - v));
            if border < 3.0 {
                return Rgb([185, 185, 185]);
            }
        }
        sample(page, u - 0.5, v - 0.5).unwrap_or_else(|| outside(x, y))
    })
}

/// The grey feeder around a sheet, shaded across.
fn feeder(cw: u32) -> impl Fn(u32, u32) -> Rgb<u8> {
    move |x, _| {
        let g = 236 + (x * 7 / cw) as u8;
        Rgb([g, g, g])
    }
}

fn jpeg(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(img)
        .unwrap();
    out
}

fn options(straighten_text: bool) -> Options {
    Options {
        dpi: DPI,
        crop: true,
        straighten_text,
        quality: Default::default(),
        mode: Mode::Color,
        clean: false,
        holes: false,
        sharpen: false,
        enhance_photo: false,
        photo_cut: false,
        find_pale: false,
    }
}

/// The page as prepared (the scan itself when it stays as it is).
fn prepared(scan: &[u8], straighten_text: bool) -> RgbImage {
    let p = prepare(scan, options(straighten_text)).unwrap();
    decode(p.jpeg.as_deref().unwrap_or(scan)).unwrap()
}

/// The turn of the red rule in degrees (clockwise positive), fitted through its pixels.
fn rule_angle(img: &RgbImage) -> f32 {
    let (mut n, mut sx, mut sy, mut sxx, mut sxy) = (0.0f64, 0.0, 0.0, 0.0, 0.0);
    for (x, y, p) in img.enumerate_pixels() {
        let [r, g, b] = p.0;
        if r > 130 && g < 90 && b < 90 {
            let (x, y) = (f64::from(x), f64::from(y));
            n += 1.0;
            sx += x;
            sy += y;
            sxx += x * x;
            sxy += x * y;
        }
    }
    assert!(n > 1000.0, "red rule not found ({n} px)");
    let slope = (n * sxy - sx * sy) / (n * sxx - sx * sx);
    slope.atan().to_degrees() as f32
}

#[test]
fn the_letter_itself_is_level() {
    assert!(rule_angle(&letter()).abs() < 0.01);
}

#[test]
fn a_sheet_as_wide_as_the_scan_is_straightened_by_its_text() {
    // no paper edges: the sheet fills the scan, around it is paper
    let page = letter();
    let size = (page.width(), page.height());
    for deg in [-4.0f32, -2.5, -1.0, -0.5, 0.5, 1.5, 3.0, 4.0] {
        let scan = jpeg(&turned(&page, deg, size, |_, _| Rgb(PAPER), false));
        let out = prepared(&scan, true);
        assert_eq!((out.width(), out.height()), size, "{deg}");
        let left = rule_angle(&out);
        println!("no edges {deg:+.1}°: left {left:+.3}°");
        assert!(left.abs() < RESIDUAL, "{deg}: left {left}");
    }
}

#[test]
fn a_sheet_with_edges_stays_straight_after_the_cut() {
    let page = letter();
    let size = (
        page.width() + mm(20.0) as u32,
        page.height() + mm(20.0) as u32,
    );
    for deg in [-2.0f32, -1.0, 1.5] {
        let scan = jpeg(&turned(&page, deg, size, feeder(size.0), true));
        let out = prepared(&scan, true);
        let left = rule_angle(&out);
        println!("edges {deg:+.1}°: left {left:+.3}°");
        assert!(left.abs() < RESIDUAL, "{deg}: left {left}");
    }
}

#[test]
fn print_askew_on_straight_paper_is_straightened() {
    // a crooked copy: the paper lies straight on the feeder, its print is turned
    let page = letter();
    let size = (
        page.width() + mm(20.0) as u32,
        page.height() + mm(20.0) as u32,
    );
    for deg in [-3.0f32, -1.2, 2.0] {
        let print = turned(
            &page,
            deg,
            (page.width(), page.height()),
            |_, _| Rgb(PAPER),
            false,
        );
        let scan = jpeg(&turned(&print, 0.0, size, feeder(size.0), true));
        // the edges alone leave the print askew
        let cut_only = rule_angle(&prepared(&scan, false));
        assert!((cut_only - deg).abs() < 0.3, "{deg}: {cut_only}");
        let left = rule_angle(&prepared(&scan, true));
        println!("askew print {deg:+.1}°: left {left:+.3}°");
        assert!(left.abs() < RESIDUAL, "{deg}: left {left}");
    }
}

#[test]
fn a_page_with_a_few_words_stays_as_it_is() {
    use draw::{Anchor, Canvas, Face, Fonts};
    let fonts = Fonts::load();
    let mut c = Canvas::new(mm(210.0) as u32, mm(297.0) as u32, PAPER);
    let face = Face::new(&fonts.regular, 42.0);
    c.text(
        mm(20.0),
        mm(20.0),
        "Seite 2 von 2",
        face,
        [28, 28, 34],
        Anchor::LeftTop,
    );
    c.text(
        mm(20.0),
        mm(30.0),
        "14.12.2026",
        face,
        [28, 28, 34],
        Anchor::LeftTop,
    );
    let size = (c.img.width(), c.img.height());
    let scan = jpeg(&turned(&c.img, 3.0, size, |_, _| Rgb(PAPER), false));
    let p = prepare(&scan, options(true)).unwrap();
    assert!(p.jpeg.is_none(), "a page with a few words was changed");
}

/// A photo filling the page: smooth colour gradients with fine texture, a few dark shapes.
fn photo() -> RgbImage {
    let (w, h) = (mm(150.0) as u32, mm(100.0) as u32);
    RgbImage::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let texture = ((x * 7919 + y * 104_729) % 23) as f32 - 11.0;
        let hill = if (fx - 0.6).powi(2) + (fy - 0.7).powi(2) < 0.05 {
            -90.0
        } else {
            0.0
        };
        let r = 90.0 + 120.0 * fy + texture + hill;
        let g = 120.0 + 80.0 * fx + texture + hill;
        let b = 200.0 - 100.0 * fy + texture + hill;
        Rgb([r, g, b].map(|v| v.clamp(0.0, 255.0) as u8))
    })
}

#[test]
fn a_photo_stays_as_it_is() {
    let img = photo();
    let size = (img.width(), img.height());
    let scan = turned(&img, 2.0, size, |_, _| Rgb(PAPER), false);
    assert!(straighten(&scan, DPI, false).is_none());
    let p = prepare(&jpeg(&scan), options(true)).unwrap();
    assert!(p.jpeg.is_none(), "a photo was changed");
}

#[test]
fn without_the_switch_text_lines_are_not_looked_at() {
    // photo profiles: the page stays askew as scanned
    let page = letter();
    let size = (page.width(), page.height());
    let scan = jpeg(&turned(&page, 2.0, size, |_, _| Rgb(PAPER), false));
    let p = prepare(&scan, options(false)).unwrap();
    assert!(p.jpeg.is_none());
}

#[test]
fn straightening_an_a4_page_is_quick() {
    let page = letter();
    let size = (page.width(), page.height());
    let scan = turned(&page, 2.0, size, |_, _| Rgb(PAPER), false);
    let start = Instant::now();
    let skew = find_skew(&scan, DPI).expect("text found");
    let found = start.elapsed();
    let out = straighten(&scan, DPI, false).expect("straightened");
    let all = start.elapsed();
    println!(
        "A4 at 300 dpi: angle {:.3}° ({} lines, confidence {:.1}) in {} ms, straightened in {} ms",
        skew.angle,
        skew.lines,
        skew.confidence,
        found.as_millis(),
        (all - found).as_millis()
    );
    assert_eq!((out.width(), out.height()), size);
    // text recognition of such a page takes seconds
    assert!(all.as_millis() < 3000, "{all:?}");
}
