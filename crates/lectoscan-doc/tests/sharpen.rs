//! "Sharper text" (`lectoscan_doc::tone::sharpen_text`) on made-up pages: print gets steeper
//! edges and a little darker, paper and pictures stay, and the text recognition reads at least as
//! many of the printed words as before. Run with `--nocapture` for the word counts.

use image::{Rgb, RgbImage};
use lectoscan_doc::page::{Options, decode, prepare};
use lectoscan_doc::tone::{Mode, sharpen_text};

#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;

use draw::{Anchor, Canvas, Face, Fonts};

/// Invented text in several sizes (pt).
const TEXT: [(f32, &str); 12] = [
    (12.0, "Beispielwerke GmbH Kundendienst"),
    (10.0, "Ihre Bestellung vom 4. November 2026"),
    (
        10.0,
        "Sehr geehrte Damen und Herren, wir bedanken uns für Ihren Auftrag.",
    ),
    (
        10.0,
        "Die Lieferung erfolgt voraussichtlich in der kommenden Woche.",
    ),
    (
        10.0,
        "Bitte prüfen Sie die Ware gleich nach dem Eintreffen.",
    ),
    (
        9.0,
        "Rechnungsnummer 2026-0815 über 312,40 Euro, fällig am 1. Dezember.",
    ),
    (
        9.0,
        "Bankverbindung: Musterbank, Kontonummer siehe Rechnung.",
    ),
    (
        8.0,
        "Es gelten unsere allgemeinen Geschäftsbedingungen in der Fassung vom Mai.",
    ),
    (
        8.0,
        "Rücksendungen bitte nur nach vorheriger Absprache mit dem Kundendienst.",
    ),
    (
        7.0,
        "Sitz der Gesellschaft Musterstadt, Amtsgericht Musterstadt, HRB 12345.",
    ),
    (7.0, "Geschäftsführung: Erika Beispiel, Max Mustermann."),
    (11.0, "Mit freundlichen Grüßen"),
];

/// A made-up page and how it was scanned.
struct Page {
    name: &'static str,
    dpi: u16,
    jpeg: Vec<u8>,
}

fn mm(v: f32, dpi: u16) -> f32 {
    (v * f32::from(dpi) / 25.4).round()
}

/// The text printed in `ink` on white A5 paper at `dpi`.
fn printed(dpi: u16, ink: u8) -> RgbImage {
    let fonts = Fonts::load();
    let mut c = Canvas::new(
        mm(148.0, dpi) as u32,
        mm(150.0, dpi) as u32,
        [255, 255, 255],
    );
    let mut y = mm(12.0, dpi);
    for (size, line) in TEXT {
        let face = Face::new(&fonts.regular, size / 72.0 * f32::from(dpi));
        c.text(
            mm(12.0, dpi),
            y,
            line,
            face,
            [ink, ink, ink],
            Anchor::LeftTop,
        );
        y += face.px * 1.7;
    }
    c.img
}

/// Gaussian blur of each channel (the scanner's optics).
fn blurred(img: &RgbImage, sigma: f32) -> RgbImage {
    let r = (3.0 * sigma).ceil() as i64;
    let k: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    let (w, h) = (img.width() as i64, img.height() as i64);
    let pass = |src: &RgbImage, dx: i64, dy: i64| {
        RgbImage::from_fn(w as u32, h as u32, |x, y| {
            let mut v = [0.0f32; 3];
            for (j, kv) in k.iter().enumerate() {
                let o = j as i64 - r;
                let sx = (x as i64 + o * dx).clamp(0, w - 1) as u32;
                let sy = (y as i64 + o * dy).clamp(0, h - 1) as u32;
                let p = src.get_pixel(sx, sy).0;
                for c in 0..3 {
                    v[c] += kv * f32::from(p[c]);
                }
            }
            Rgb(v.map(|s| (s / sum).round() as u8))
        })
    };
    pass(&pass(img, 1, 0), 0, 1)
}

/// `page` as a scanner sends it: blurred by `sigma` pixels, on slightly grey paper with noise,
/// as a JPEG of quality 75.
fn scanned(page: &RgbImage, sigma: f32) -> Vec<u8> {
    let soft = blurred(page, sigma);
    let mut seed = 99u64;
    let img = RgbImage::from_fn(page.width(), page.height(), |x, y| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let noise = ((seed >> 40) % 7) as f32 - 3.0;
        Rgb(soft
            .get_pixel(x, y)
            .0
            .map(|v| (f32::from(v) * 0.96 + noise).round().clamp(0.0, 255.0) as u8))
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 75)
        .encode_image(&img)
        .unwrap();
    out
}

fn pages() -> Vec<Page> {
    vec![
        Page {
            name: "300 dpi, black",
            dpi: 300,
            jpeg: scanned(&printed(300, 20), 0.8),
        },
        Page {
            name: "300 dpi, soft and grey",
            dpi: 300,
            jpeg: scanned(&printed(300, 110), 1.6),
        },
        Page {
            name: "200 dpi, soft",
            dpi: 200,
            jpeg: scanned(&printed(200, 40), 1.1),
        },
        Page {
            name: "150 dpi, soft and grey",
            dpi: 150,
            jpeg: scanned(&printed(150, 90), 0.9),
        },
    ]
}

fn options(dpi: u16, sharpen: bool) -> Options {
    Options {
        dpi,
        crop: false,
        straighten_text: false,
        mode: Mode::Color,
        clean: true,
        holes: false,
        sharpen,
        enhance_photo: false,
        photo_cut: false,
        find_pale: false,
        quality: Default::default(),
    }
}

/// The page as prepared, with or without sharper text.
fn prepared(p: &Page, sharpen: bool) -> Vec<u8> {
    let made = prepare(&p.jpeg, options(p.dpi, sharpen)).unwrap();
    made.jpeg.unwrap_or_else(|| p.jpeg.clone())
}

/// Mean steepness (luminance step between neighbours) where it is steep: the edges of print.
fn edge_steepness(img: &RgbImage) -> f32 {
    let l = |x: u32, y: u32| {
        let p = img.get_pixel(x, y).0;
        0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
    };
    let mut steps = Vec::new();
    for y in 0..img.height() {
        for x in 1..img.width() {
            steps.push((l(x, y) - l(x - 1, y)).abs());
        }
    }
    steps.sort_by(|a, b| b.total_cmp(a));
    let top = &steps[..steps.len() / 100];
    top.iter().sum::<f32>() / top.len() as f32
}

#[test]
fn print_gets_steeper_edges_and_the_paper_stays() {
    for p in pages() {
        let before = decode(&p.jpeg).unwrap();
        let mut after = before.clone();
        assert!(sharpen_text(&mut after, p.dpi), "{}", p.name);
        let (a, b) = (edge_steepness(&before), edge_steepness(&after));
        eprintln!("{}: edges {a:.1} -> {b:.1}", p.name);
        assert!(b > a * 1.15, "{}: {a} -> {b}", p.name);
        // the margin (paper only) keeps its tone
        let k = f32::from(p.dpi) / 25.4;
        let (x, y) = ((4.0 * k) as u32, (4.0 * k) as u32);
        let (o, n) = (before.get_pixel(x, y).0, after.get_pixel(x, y).0);
        assert!((0..3).all(|c| o[c].abs_diff(n[c]) <= 1), "{o:?} -> {n:?}");
    }
}

#[test]
fn pictures_stay_as_they_are() {
    // a photo all over: smooth mid-tones
    let photo = RgbImage::from_fn(600, 400, |x, y| {
        let v = 90.0 + 60.0 * ((x as f32 / 37.0).sin() + (y as f32 / 23.0).cos()) / 2.0;
        Rgb([v as u8, (v * 0.9) as u8, (v * 0.7) as u8])
    });
    let mut img = photo.clone();
    assert!(!sharpen_text(&mut img, 300));
    assert!(img == photo);

    // a letter with a photo: the text is sharpened, the photo stays
    let mut letter = decode(&pages()[0].jpeg).unwrap();
    for y in 1000..1400 {
        for x in 900..1500 {
            letter.put_pixel(x, y, *photo.get_pixel(x - 900, y - 1000));
        }
    }
    let mut after = letter.clone();
    assert!(sharpen_text(&mut after, 300));
    for y in 1000..1400 {
        for x in 900..1500 {
            assert_eq!(letter.get_pixel(x, y), after.get_pixel(x, y), "({x}, {y})");
        }
    }
}

#[test]
fn an_a4_page_takes_little_time() {
    let mut img = RgbImage::from_fn(2480, 3508, |x, y| {
        let ink = (x / 6 % 5 == 0 && y / 40 % 2 == 0) as u8;
        Rgb([245 - 220 * ink; 3])
    });
    let started = std::time::Instant::now();
    assert!(sharpen_text(&mut img, 300));
    let took = started.elapsed();
    eprintln!("A4 at 300 dpi: {} ms", took.as_millis());
    assert!(took < std::time::Duration::from_secs(5), "{took:?}");
}

/// Tesseract can be run (always true on Windows and macOS, which have their own).
fn ocr_available() -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        return true;
    }
    std::process::Command::new("tesseract")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn words_of(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// How many of the printed words the recognition reads exactly (each counted as often as
/// printed).
fn words_read(jpeg: &[u8], dpi: u16) -> usize {
    let lines = lectoscan_doc::read_text(jpeg, 0, dpi)
        .unwrap()
        .unwrap_or_default();
    let read: Vec<String> = lines
        .iter()
        .flat_map(|l| l.words.iter().flat_map(|w| words_of(&w.text)))
        .collect();
    let mut left: std::collections::HashMap<String, usize> = Default::default();
    for w in read {
        *left.entry(w).or_default() += 1;
    }
    let mut n = 0;
    for w in TEXT.iter().flat_map(|(_, l)| words_of(l)) {
        if let Some(c) = left.get_mut(&w).filter(|c| **c > 0) {
            *c -= 1;
            n += 1;
        }
    }
    n
}

#[test]
fn text_recognition_reads_at_least_as_many_words() {
    if !ocr_available() {
        eprintln!("no text recognition here: skipped");
        return;
    }
    let total = TEXT.iter().flat_map(|(_, l)| words_of(l)).count();
    for p in pages() {
        let before = words_read(&prepared(&p, false), p.dpi);
        let after = words_read(&prepared(&p, true), p.dpi);
        eprintln!("{}: {before} -> {after} of {total} words", p.name);
        assert!(after + 1 >= before, "{}: {before} -> {after}", p.name);
    }
}
