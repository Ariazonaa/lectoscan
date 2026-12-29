//! Colour, grey or black and white per page, on made-up A4 pages with real print as a scanner
//! would send them: cream paper, noise, colour fringes (the red line one pixel off) and JPEG.
//! Run with `--nocapture` for the decisions and the sizes.

use image::{Rgb, RgbImage};
use lectoscan_doc::page::{Options, Prepared, prepare};
use lectoscan_doc::tone::{Mode, Tone, decode_g4};
use lectoscan_doc::{PdfPage, write_pdf};

/// The text drawing of the test page generator (bundled Go fonts), shared rather than copied.
#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;

use draw::{Anchor, Canvas, Face, Fonts};

const DPI: u16 = 300;

fn mm(v: f32) -> f32 {
    (v * f32::from(DPI) / 25.4).round()
}

const LETTER: [&str; 14] = [
    "Musterwerke GmbH, Beispielweg 12, 12345 Musterstadt",
    "Erika Mustermann",
    "Am Beispielhang 7",
    "54321 Beispielhausen",
    "Ihre Anfrage vom 3. Dezember 2026",
    "Sehr geehrte Frau Mustermann,",
    "vielen Dank für Ihre Nachricht. Gerne bestätigen wir Ihnen den Termin",
    "für die Wartung der Heizungsanlage am Dienstag, dem 12. Januar 2027,",
    "zwischen acht und zehn Uhr. Bitte sorgen Sie dafür, dass der Keller",
    "zugänglich ist. Die Kosten richten sich nach dem gültigen Wartungsvertrag.",
    "Bei Fragen erreichen Sie uns werktags von neun bis siebzehn Uhr.",
    "Rechnungsbetrag 148,50 EUR, zahlbar bis 20. Januar 2027.",
    "Mit freundlichen Grüßen",
    "Max Beispiel, Kundendienst",
];

/// A white A4 page with the letter printed in black.
fn letter() -> Canvas {
    let fonts = Fonts::load();
    let (w, h) = (mm(210.0), mm(297.0));
    let mut c = Canvas::new(w as u32, h as u32, [255, 255, 255]);
    let body = Face::new(&fonts.regular, 11.0 / 72.0 * f32::from(DPI));
    let small = Face::new(&fonts.regular, 8.0 / 72.0 * f32::from(DPI));
    let mut y = mm(20.0);
    for (i, line) in LETTER.iter().enumerate() {
        let face = if i == 0 { small } else { body };
        c.text(mm(25.0), y, line, face, [0, 0, 0], Anchor::LeftTop);
        y += face.px * 1.6 + if i == 3 || i == 4 { mm(8.0) } else { 0.0 };
    }
    c
}

/// A deterministic noise source (scanner noise).
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
    }
}

/// `page` (what is printed on white paper) as the scanner sends it: on cream paper, with noise,
/// the red channel one pixel to the right (colour fringes at every edge) and as a JPEG.
fn scan(page: &RgbImage) -> Vec<u8> {
    let paper = [242.0f32, 236.0, 218.0];
    let mut rnd = Noise(5);
    let (w, h) = page.dimensions();
    let img = RgbImage::from_fn(w, h, |x, y| {
        let noise = rnd.next() * 6.0;
        Rgb(std::array::from_fn(|c| {
            let sx = if c == 0 { x.saturating_sub(1) } else { x };
            let ink = f32::from(page.get_pixel(sx, y)[c]) / 255.0;
            (paper[c] * ink + noise).round().clamp(0.0, 255.0) as u8
        }))
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(&img)
        .unwrap();
    out
}

fn prepared(jpeg: &[u8], mode: Mode) -> Prepared {
    prepare(
        jpeg,
        Options {
            dpi: DPI,
            crop: false,
            straighten_text: false,
            quality: Default::default(),
            mode,
            clean: true,
            holes: false,
            sharpen: false,
            enhance_photo: false,
            photo_cut: false,
            find_pale: false,
        },
    )
    .unwrap()
}

/// A round red stamp of 30 mm with a line of text across.
fn stamp(c: &mut Canvas, cx: f32, cy: f32) {
    let red = [190, 40, 50];
    let r = mm(15.0);
    let ring: Vec<(f32, f32)> = (0..=72)
        .map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 72.0;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect();
    c.line(&ring, mm(0.8), red);
    let fonts = Fonts::load();
    let face = Face::new(&fonts.bold, 10.0 / 72.0 * f32::from(DPI));
    c.text(cx, cy, "BEZAHLT", face, red, Anchor::Center);
}

/// A made-up photo: soft colour gradients with a sun and a hill, `w` x `h` mm at (x, y) mm.
fn photo(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, grey: bool) {
    let (x0, y0, pw, ph) = (mm(x) as u32, mm(y) as u32, mm(w) as u32, mm(h) as u32);
    let mut rnd = Noise(11);
    for py in 0..ph {
        for px in 0..pw {
            let (u, v) = (px as f32 / pw as f32, py as f32 / ph as f32);
            let hill = v > 0.6 + 0.15 * (u * 6.0).sin();
            let sun = (u - 0.75).hypot(v - 0.25) < 0.1;
            let mut p = if sun {
                [250.0, 210.0, 60.0]
            } else if hill {
                [60.0 + 60.0 * u, 120.0 + 40.0 * v, 50.0]
            } else {
                [90.0 + 80.0 * v, 140.0 + 60.0 * v, 220.0 - 30.0 * u]
            };
            let n = rnd.next() * 20.0;
            if grey {
                let l = 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
                p = [l; 3];
            }
            c.img.put_pixel(
                x0 + px,
                y0 + py,
                Rgb(p.map(|v| (v + n).clamp(0.0, 255.0) as u8)),
            );
        }
    }
}

/// Handwriting-like pencil strokes in `grey` under the letter, 0.35 mm wide; returns where they
/// are (their middle lines).
fn pencil(c: &mut Canvas, top: f32, grey: u8) -> Vec<(f32, f32)> {
    let mut middle = Vec::new();
    for row in 0..3 {
        let y = mm(top) + row as f32 * mm(9.0);
        let pts: Vec<(f32, f32)> = (0..400)
            .map(|i| {
                let x = mm(25.0) + i as f32 * mm(0.35);
                let t = i as f32 * 0.21;
                (x, y + mm(2.0) * t.sin() * (t * 0.37).cos())
            })
            .collect();
        c.line(&pts, mm(0.35), [grey; 3]);
        middle.extend(pts);
    }
    middle
}

/// Share of the `points` that are black in the black and white page of `p`.
fn black_share(p: &Prepared, points: &[(f32, f32)]) -> f32 {
    let fax = p.ccitt.as_ref().expect("a black and white page");
    let b = decode_g4(fax, p.width, p.height).expect("readable");
    let hit = points
        .iter()
        .filter(|(x, y)| b.black(x.round() as u32, y.round() as u32))
        .count();
    hit as f32 / points.len() as f32
}

#[test]
fn each_page_gets_its_tone() {
    let plain = letter().img;
    let mut stamped = letter();
    stamp(&mut stamped, mm(150.0), mm(240.0));
    let mut marked = letter();
    // a yellow highlighter over one line (multiplied, as ink on ink)
    for y in mm(102.0) as u32..mm(108.0) as u32 {
        for x in mm(24.0) as u32..mm(150.0) as u32 {
            let p = marked.img.get_pixel_mut(x, y);
            p.0 = [
                p[0],
                (f32::from(p[1]) * 0.95) as u8,
                (f32::from(p[2]) * 0.45) as u8,
            ];
        }
    }
    let mut colour_photo = letter();
    photo(&mut colour_photo, 25.0, 170.0, 120.0, 80.0, false);
    let mut grey_photo = letter();
    photo(&mut grey_photo, 25.0, 170.0, 120.0, 80.0, true);
    let mut signed = letter();
    let blue: Vec<(f32, f32)> = (0..260)
        .map(|i| {
            let t = i as f32 * 0.12;
            (
                mm(30.0) + i as f32 * mm(0.18),
                mm(200.0) + mm(3.0) * t.sin() * (t * 0.5).sin(),
            )
        })
        .collect();
    signed.line(&blue, mm(0.4), [40, 60, 150]);

    let cases = [
        ("plain letter", &plain, Tone::BlackWhite),
        ("letter with a red stamp", &stamped.img, Tone::Color),
        ("letter with highlighter", &marked.img, Tone::Color),
        ("letter with a colour photo", &colour_photo.img, Tone::Color),
        ("letter with a grey photo", &grey_photo.img, Tone::Gray),
        ("letter signed in blue", &signed.img, Tone::Color),
    ];
    for (name, page, want) in cases {
        let p = prepared(&scan(page), Mode::Auto);
        eprintln!("{name}: {}", p.tone.name());
        assert_eq!(p.tone, want, "{name}");
        assert_eq!(p.ccitt.is_some(), want == Tone::BlackWhite, "{name}");
    }
}

#[test]
fn pencil_survives_black_and_white() {
    let mut page = letter();
    let dark = pencil(&mut page, 200.0, 150);
    let light = pencil(&mut page, 235.0, 195);
    let p = prepared(&scan(&page.img), Mode::Auto);
    assert_eq!(p.tone, Tone::BlackWhite);
    let (d, l) = (black_share(&p, &dark), black_share(&p, &light));
    eprintln!(
        "pencil page: {}, pencil black {:.0} %, light pencil {:.0} %",
        p.tone.name(),
        d * 100.0,
        l * 100.0
    );
    assert!(d > 0.95, "pencil {d}");
    assert!(l > 0.8, "light pencil {l}");
    // and the paper stays white: a strip of paper between the letter's lines and the pencil
    let fax = p.ccitt.as_ref().unwrap();
    let b = decode_g4(fax, p.width, p.height).unwrap();
    let specks = (mm(180.0) as u32..mm(195.0) as u32)
        .flat_map(|y| (0..p.width).map(move |x| (x, y)))
        .filter(|&(x, y)| b.black(x, y))
        .count();
    assert_eq!(specks, 0);
}

#[test]
fn black_and_white_is_much_smaller() {
    let page = scan(&letter().img);
    let colour = prepared(&page, Mode::Color);
    let grey = prepared(&page, Mode::Gray);
    let bw = prepared(&page, Mode::BlackWhite);
    let (c, g) = (
        colour.jpeg.as_ref().unwrap().len(),
        grey.jpeg.as_ref().unwrap().len(),
    );
    let b = bw.ccitt.as_ref().unwrap().len();
    eprintln!(
        "letter at 300 dpi: colour JPEG {} KB, grey JPEG {} KB, black and white (CCITT G4) {} KB",
        c / 1000,
        g / 1000,
        b / 1000
    );
    assert!(b * 4 < g, "{b} vs {g}");

    // a stack of three: the letter, a page with a stamp, a page with a colour photo
    let mut stamped = letter();
    stamp(&mut stamped, mm(150.0), mm(240.0));
    let mut pictured = letter();
    photo(&mut pictured, 25.0, 170.0, 120.0, 80.0, false);
    let stack = [page, scan(&stamped.img), scan(&pictured.img)];
    let size = |mode: Mode| {
        let pages: Vec<Prepared> = stack.iter().map(|j| prepared(j, mode)).collect();
        let tones: Vec<&str> = pages.iter().map(|p| p.tone.name()).collect();
        let list: Vec<PdfPage> = pages
            .iter()
            .map(|p| PdfPage {
                jpeg: p.jpeg.as_deref().unwrap(),
                ccitt: p.ccitt.as_deref(),
                mrc: None,
                width: p.width,
                height: p.height,
                dpi: DPI,
                rotate: 0,
                text: &[],
            })
            .collect();
        (write_pdf(&list).unwrap().len(), tones.join(", "))
    };
    let (all_colour, _) = size(Mode::Color);
    let (auto, tones) = size(Mode::Auto);
    eprintln!(
        "stack of three as PDF: colour {} KB, automatic {} KB ({tones})",
        all_colour / 1000,
        auto / 1000
    );
    assert_eq!(tones, "BW, colour, colour");
    assert!(auto < all_colour);
}
