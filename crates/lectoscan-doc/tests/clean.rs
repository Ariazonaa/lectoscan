//! Cleaning the background on a made-up letter with real print: shine-through of the mirrored
//! back, fold shading and cream paper. Text recognition must read at least as many words
//! afterwards, and the JPEG must get smaller. Run with `--nocapture` for the measurements.

use std::time::Instant;

use image::{Rgb, RgbImage};
use lectoscan_doc::page::{Options, decode, prepare};
use lectoscan_doc::tone::Mode;

/// The text drawing of the test page generator (bundled Go fonts), shared rather than copied.
#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;

const DPI: u16 = 300;

fn mm(v: f32) -> f32 {
    (v * f32::from(DPI) / 25.4).round()
}

/// Text recognition can be run (always true on Windows and macOS, which have their own).
fn ocr_available() -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        return true;
    }
    let ok = std::process::Command::new("tesseract")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("tesseract not installed: test skipped");
    }
    ok
}

const FRONT: [&str; 12] = [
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
    "Mit freundlichen Grüßen",
];

const BACK: [&str; 8] = [
    "Allgemeine Geschäftsbedingungen",
    "1. Geltungsbereich und Vertragsschluss für alle Leistungen",
    "2. Preise verstehen sich zuzüglich der gesetzlichen Umsatzsteuer",
    "3. Zahlungen sind innerhalb von vierzehn Tagen ohne Abzug fällig",
    "4. Gewährleistung richtet sich nach den gesetzlichen Vorschriften",
    "5. Haftung für leichte Fahrlässigkeit ist ausgeschlossen",
    "6. Gerichtsstand ist der Sitz des Auftragnehmers",
    "7. Änderungen bedürfen der Schriftform",
];

/// One side of an A4 letter: the ink (0 paper .. 1 full) of each pixel.
fn side(lines: &[&str], top_mm: f32, bold_first: bool) -> Vec<f32> {
    use draw::{Anchor, Canvas, Face, Fonts};
    let fonts = Fonts::load();
    let (w, h) = (mm(210.0), mm(297.0));
    let mut c = Canvas::new(w as u32, h as u32, [255, 255, 255]);
    // 11 pt body text, 8 pt sender line
    let body = Face::new(&fonts.regular, 11.0 / 72.0 * f32::from(DPI));
    let small = Face::new(&fonts.regular, 8.0 / 72.0 * f32::from(DPI));
    let bold = Face::new(&fonts.bold, 13.0 / 72.0 * f32::from(DPI));
    let mut y = mm(top_mm);
    for (i, line) in lines.iter().enumerate() {
        let face = if i == 0 && bold_first {
            bold
        } else if i == 0 {
            small
        } else {
            body
        };
        c.text(mm(25.0), y, line, face, [0, 0, 0], Anchor::LeftTop);
        y += face.px * 1.6 + if i == 3 || i == 4 { mm(8.0) } else { 0.0 };
    }
    c.img
        .pixels()
        .map(|p| 1.0 - f32::from(p[0]) / 255.0)
        .collect()
}

/// A small deterministic noise source (scanner noise).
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

/// The letter as scanned: cream paper, a fold across the middle, the back shining through
/// mirrored (`shine` grey steps where the back has full ink), black-blue print.
fn scanned_letter(shine: f32) -> RgbImage {
    let (w, h) = (mm(210.0) as u32, mm(297.0) as u32);
    let front = side(&FRONT, 20.0, false);
    let back = side(&BACK, 30.0, true);
    let paper = [242.0f32, 235.0, 213.0];
    let ink = [25.0f32, 27.0, 38.0];
    let mut rnd = Noise(17);
    let fold = h as f32 / 3.0;
    RgbImage::from_fn(w, h, |x, y| {
        let f = front[(y * w + x) as usize];
        let b = back[(y * w + (w - 1 - x)) as usize];
        let shade = 1.0
            - 0.11 * (-((y as f32 - fold) / mm(7.0)).powi(2)).exp()
            - 0.05 * y as f32 / h as f32;
        let noise = rnd.next() * 6.0;
        Rgb(std::array::from_fn(|c| {
            let base = paper[c] * shade * (1.0 - b * shine / 240.0);
            (base * (1.0 - f) + ink[c] * f + noise)
                .round()
                .clamp(0.0, 255.0) as u8
        }))
    })
}

fn jpeg(img: &RgbImage, quality: u8) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(img)
        .unwrap();
    out
}

/// Words of `lines` as a set to compare with (lower case, without punctuation).
fn word_set(lines: &[&str]) -> std::collections::HashSet<String> {
    lines
        .iter()
        .flat_map(|l| l.split_whitespace())
        .map(norm)
        .filter(|w| !w.is_empty())
        .collect()
}

fn norm(w: &str) -> String {
    w.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// (words read, of them words of the front, of them words of the back).
fn read(jpeg: &[u8]) -> (usize, usize, usize) {
    let lines = lectoscan_doc::read_text(jpeg, 0, DPI)
        .unwrap()
        .unwrap_or_default();
    let (front, back) = (word_set(&FRONT), word_set(&BACK));
    let words: Vec<String> = lines
        .iter()
        .flat_map(|l| l.words.iter().map(|w| norm(&w.text)))
        .filter(|w| !w.is_empty())
        .collect();
    let f = words.iter().filter(|w| front.contains(*w)).count();
    let b = words
        .iter()
        .filter(|w| back.contains(*w) && !front.contains(*w))
        .count();
    (words.len(), f, b)
}

/// Mean luminance of the paper: pixels at least 1 mm from any print of the front.
fn paper_level(img: &RgbImage) -> f32 {
    let front = side(&FRONT, 20.0, false);
    let (w, h) = (img.width(), img.height());
    let r = mm(1.0) as u32;
    let mut ink_rows = vec![false; h as usize];
    for y in 0..h {
        ink_rows[y as usize] = (0..w).any(|x| front[(y * w + x) as usize] > 0.0);
    }
    let (mut sum, mut n) = (0.0f64, 0u64);
    for y in (0..h).step_by(3) {
        let lo = y.saturating_sub(r) as usize;
        let hi = (y + r).min(h - 1) as usize;
        if ink_rows[lo..=hi].iter().any(|&b| b) {
            continue;
        }
        for x in (0..w).step_by(3) {
            let p = img.get_pixel(x, y);
            sum += 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
            n += 1;
        }
    }
    (sum / n as f64) as f32
}

#[test]
fn a_cleaned_letter_reads_as_well_and_gets_smaller() {
    let scan = jpeg(&scanned_letter(42.0), 80);
    let opt = |gray: bool, clean| Options {
        dpi: DPI,
        crop: false,
        straighten_text: false,
        quality: Default::default(),
        mode: if gray { Mode::Gray } else { Mode::Color },
        clean,
        holes: false,
        sharpen: false,
        enhance_photo: false,
        photo_cut: false,
        find_pale: false,
    };
    let mut sizes = Vec::new();
    for gray in [false, true] {
        let start = Instant::now();
        let plain = prepare(&scan, opt(gray, false)).unwrap();
        let plain_took = start.elapsed();
        let start = Instant::now();
        let cleaned = prepare(&scan, opt(gray, true)).unwrap();
        let took = start.elapsed();
        // a colour page that is not cleaned keeps the scanner's JPEG; compare at the same
        // quality the cleaned page is written with
        let plain = match plain.jpeg {
            Some(j) => j,
            None => jpeg(&decode(&scan).unwrap(), 85),
        };
        let cleaned = cleaned.jpeg.expect("cleaned page is encoded");
        let before = paper_level(&decode(&plain).unwrap());
        let after = paper_level(&decode(&cleaned).unwrap());
        eprintln!(
            "{}: paper {before:.1} -> {after:.1}, {} KB -> {} KB ({:.0} %), prepare {} ms, with cleaning {} ms",
            if gray { "grey" } else { "colour" },
            plain.len() / 1000,
            cleaned.len() / 1000,
            cleaned.len() as f64 * 100.0 / plain.len() as f64,
            plain_took.as_millis(),
            took.as_millis(),
        );
        assert!(after >= 250.0, "paper {after}");
        assert!(
            cleaned.len() * 100 <= plain.len() * 80,
            "{} -> {}",
            plain.len(),
            cleaned.len()
        );
        sizes.push((plain, cleaned));
    }
    if !ocr_available() {
        return;
    }
    let (plain, cleaned) = &sizes[1];
    let start = Instant::now();
    let (n0, f0, b0) = read(plain);
    let ocr_ms = start.elapsed().as_millis();
    let (n1, f1, b1) = read(cleaned);
    let expected = FRONT
        .iter()
        .map(|l| l.split_whitespace().count())
        .sum::<usize>();
    eprintln!(
        "OCR (grey, {expected} words on the front): before {n0} words read, {f0} of the front, \
         {b0} of the back; after {n1} words read, {f1} of the front, {b1} of the back; \
         reading took {ocr_ms} ms"
    );
    assert!(f1 >= f0, "front words {f0} -> {f1}");
    assert!(b1 <= b0, "back words {b0} -> {b1}");
}
