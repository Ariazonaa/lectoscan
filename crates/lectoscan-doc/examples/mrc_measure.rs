//! Developer tool for the file sizes and high compression (see `lectoscan_doc::mrc`):
//!
//! - `cargo run -p lectoscan-doc --example mrc_measure -- letters <folder>` measures made-up
//!   letters at 300 dpi (logo, stamp, signature, table, 7 pt small print) and writes for each
//!   the page as prepared (`<name>-scan.ppm`) and a PDF per variant (`<name>-today.pdf`,
//!   `<name>-<level>.pdf`, `<name>-mrc-<level>.pdf`), for rendering them back with other tools.
//! - `… -- scans <a.jpg> …` measures scans as the scanner sends them (300 dpi, cut first):
//!   numbers only, nothing is written.
//! - `… -- compare <scan.ppm> <render.ppm> [left top right bottom]` compares a page rendered back
//!   (for example by `pdftoppm -r 300`) with its scan: PSNR, and the sharpness of the text edges
//!   in the given area (all of the page without one); exits with 1 when the render is far off.
//!
//! For each page and level: bytes, milliseconds to encode, and how the page as drawn from its
//! layers (written as `<name>-mrc-<level>-drawn.ppm` for the letters) compares with the scan:
//! PSNR, edge sharpness of the small print (render / scan) and, where text recognition is
//! available, how many of the scan's words it reads the same (page turned upright, read at 200
//! dpi as a viewer shows it).

use std::path::Path;
use std::time::Instant;

use image::{Rgb, RgbImage};
use lectoscan_doc::mrc::{Compression, Encoded, Mrc, Quality, encode};
use lectoscan_doc::{PdfPage, write_pdf};

#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;
#[allow(dead_code)]
#[path = "../tests/common/letter.rs"]
mod letter;

const LEVELS: [(Quality, &str); 5] = [
    (Quality::Smallest, "smallest"),
    (Quality::Small, "small"),
    (Quality::Normal, "normal"),
    (Quality::High, "high"),
    (Quality::Highest, "highest"),
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("letters") => letters(Path::new(args.get(1).expect("folder"))),
        Some("scans") => {
            for f in &args[1..] {
                let jpeg = std::fs::read(f).expect("read");
                let nr = args[1..].iter().position(|a| a == f).unwrap_or(0) + 1;
                measure(&format!("scan {nr}"), &jpeg, true, None, None);
            }
        }
        Some("compare") => {
            let a = read_ppm(Path::new(&args[1]));
            let b = read_ppm(Path::new(&args[2]));
            let area = (args.len() >= 7).then(|| {
                let n: Vec<u32> = args[3..7]
                    .iter()
                    .map(|v| v.parse().expect("number"))
                    .collect();
                (n[0], n[1], n[2], n[3])
            });
            let area = area.unwrap_or((0, 0, a.width(), a.height()));
            let (p, edge) = (psnr(&a, &b), edges(&b, area) / edges(&a, area));
            println!(
                "PSNR {p:.1} dB, text edges {:.0} % of the scan",
                edge * 100.0
            );
            if p < 20.0 || edge < 0.8 {
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!(
                "usage: mrc_measure letters <folder> | scans <a.jpg> … | compare <a.ppm> <b.ppm> [l t r b]"
            );
            std::process::exit(2);
        }
    }
}

fn letters(dir: &Path) {
    std::fs::create_dir_all(dir).expect("folder");
    for l in letter::letters() {
        let (x0, y0, x1, y1) = l.small_print;
        println!("{}: small print at {x0} {y0} {x1} {y1}", l.name);
        measure(l.name, &l.jpeg, false, Some(dir), Some(l.small_print));
    }
}

/// Measures one 300 dpi page as the scanner sent it (`raw`), prepared as a document profile
/// does (cut with `crop`, the paper whitened, colour kept); with `dir` writes the prepared page
/// and its PDFs there.
fn measure(
    name: &str,
    raw: &[u8],
    crop: bool,
    dir: Option<&Path>,
    small_print: Option<(u32, u32, u32, u32)>,
) {
    let opt = lectoscan_doc::page::Options {
        dpi: 300,
        crop,
        straighten_text: crop,
        mode: lectoscan_doc::tone::Mode::Color,
        clean: true,
        holes: false,
        sharpen: false,
        enhance_photo: false,
        photo_cut: false,
        find_pale: false,
        quality: Quality::Normal,
    };
    let prepared = lectoscan_doc::page::prepare(raw, opt).expect("prepare");
    let jpeg: &[u8] = prepared.jpeg.as_deref().unwrap_or(raw);
    let scan = lectoscan_doc::page::decode(jpeg).expect("decode");
    if let Some(dir) = dir {
        write_ppm(&dir.join(format!("{name}-scan.ppm")), &scan);
    }
    let (w, h) = scan.dimensions();
    let area = small_print.unwrap_or((0, 0, w, h));
    let turn = lectoscan_doc::orient::upright_rotation(jpeg, 300)
        .ok()
        .flatten()
        .unwrap_or(0);
    let started = Instant::now();
    let text = read(&scan, turn);
    let ocr_ms = started.elapsed().as_millis();
    println!(
        "{name}: {w} x {h} px, today {} kB (from the scanner {} kB){}",
        jpeg.len() / 1000,
        raw.len() / 1000,
        text.as_ref().map_or(String::new(), |t| format!(
            ", {} words read in {ocr_ms} ms",
            t.split(' ').count()
        ))
    );
    if let Some(dir) = dir {
        write(dir, &format!("{name}-today"), jpeg, None, w, h);
    }
    for (q, level) in LEVELS {
        for mrc in [false, true] {
            let started = Instant::now();
            let out = encode(jpeg, false, 300, Compression { quality: q, mrc }).expect("encode");
            let ms = started.elapsed().as_millis();
            let label = if mrc {
                format!("mrc-{level}")
            } else {
                level.to_owned()
            };
            let (bytes, drawn) = match &out {
                Encoded::Keep => (jpeg.len(), scan.clone()),
                Encoded::Jpeg(j) => (j.len(), lectoscan_doc::page::decode(j).expect("decode")),
                Encoded::Mrc(m) => (m.len(), m.draw(w, h).expect("layers")),
            };
            let kind = match &out {
                Encoded::Keep => "as scanned".to_owned(),
                Encoded::Jpeg(_) => "JPEG".to_owned(),
                Encoded::Mrc(m) => format!(
                    "layers {}+{}+{}",
                    m.mask.len() / 1000,
                    m.foreground.data.len() / 1000,
                    m.background.data.len() / 1000
                ),
            };
            let same = match (&text, read(&drawn, turn)) {
                (Some(a), Some(b)) => format!(
                    ", text {:.1} % the same ({} words)",
                    similarity(a, &b) * 100.0,
                    b.split(' ').count()
                ),
                _ => String::new(),
            };
            println!(
                "  {label:<13} {kind:<18} {:>5} kB {:>5} ms, PSNR {:.1} dB, edges {:.0} %{same}",
                bytes / 1000,
                ms,
                psnr(&scan, &drawn),
                edges(&drawn, area) / edges(&scan, area) * 100.0
            );
            if let Some(dir) = dir {
                match &out {
                    Encoded::Keep => {}
                    Encoded::Jpeg(j) => write(dir, &format!("{name}-{label}"), j, None, w, h),
                    Encoded::Mrc(m) => {
                        write(dir, &format!("{name}-{label}"), jpeg, Some(m), w, h);
                        write_ppm(&dir.join(format!("{name}-{label}-drawn.ppm")), &drawn);
                    }
                }
            }
        }
    }
}

fn write(dir: &Path, name: &str, jpeg: &[u8], mrc: Option<&Mrc>, width: u32, height: u32) {
    let page = PdfPage {
        jpeg,
        ccitt: None,
        mrc,
        width,
        height,
        dpi: 300,
        rotate: 0,
        text: &[],
    };
    std::fs::write(
        dir.join(format!("{name}.pdf")),
        write_pdf(&[page]).expect("pdf"),
    )
    .expect("write");
}

fn luma(p: Rgb<u8>) -> f32 {
    0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
}

/// Peak signal to noise ratio of `b` against `a` (luminance), in dB.
fn psnr(a: &RgbImage, b: &RgbImage) -> f64 {
    let mut sum = 0f64;
    for (p, q) in a.pixels().zip(b.pixels()) {
        let d = f64::from(luma(*p) - luma(*q));
        sum += d * d;
    }
    let mse = sum / f64::from(a.width() * a.height());
    10.0 * (255.0f64 * 255.0 / mse.max(1e-9)).log10()
}

/// How sharp the edges in `area` are: the mean of the strongest tenth of the luminance steps
/// between neighbouring pixels.
fn edges(img: &RgbImage, (x0, y0, x1, y1): (u32, u32, u32, u32)) -> f64 {
    let mut steps = Vec::new();
    for y in y0..y1.min(img.height() - 1) {
        for x in x0..x1.min(img.width() - 1) {
            let here = luma(*img.get_pixel(x, y));
            let dx = (luma(*img.get_pixel(x + 1, y)) - here).abs();
            let dy = (luma(*img.get_pixel(x, y + 1)) - here).abs();
            steps.push(dx.max(dy));
        }
    }
    steps.sort_by(|a, b| b.total_cmp(a));
    let top = &steps[..(steps.len() / 10).max(1)];
    top.iter().map(|&v| f64::from(v)).sum::<f64>() / top.len() as f64
}

/// The page's words as read by the text recognition, `None` without one.
fn read(img: &RgbImage, turn: u16) -> Option<String> {
    // read at 200 dpi, smoothed, as a viewer shows the page: at 300 dpi the text recognition
    // trips over the hard edges of the mask (umlaut dots), which no viewer shows that way
    let small = image::imageops::resize(
        img,
        img.width() * 2 / 3,
        img.height() * 2 / 3,
        image::imageops::FilterType::Triangle,
    );
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
        .encode_image(&small)
        .ok()?;
    let lines = lectoscan_doc::read_text(&jpeg, turn, 200).ok()??;
    let words: Vec<String> = lines
        .iter()
        .flat_map(|l| l.words.iter().map(|w| w.text.clone()))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// How many of the words of `a` and `b` are the same (each word counted as often as both have
/// it), over the larger count: the order of the lines does not matter, as the text recognition
/// may read columns in another order.
fn similarity(a: &str, b: &str) -> f64 {
    let mut counts: std::collections::HashMap<&str, (usize, usize)> = Default::default();
    for w in a.split(' ') {
        counts.entry(w).or_default().0 += 1;
    }
    for w in b.split(' ') {
        counts.entry(w).or_default().1 += 1;
    }
    let same: usize = counts.values().map(|(x, y)| x.min(y)).sum();
    let (na, nb) = (a.split(' ').count(), b.split(' ').count());
    same as f64 / na.max(nb).max(1) as f64
}

fn write_ppm(path: &Path, img: &RgbImage) {
    let mut out = format!("P6\n{} {}\n255\n", img.width(), img.height()).into_bytes();
    out.extend_from_slice(img.as_raw());
    std::fs::write(path, out).expect("write");
}

/// A binary PPM (P6, 8 bit) as `pdftoppm` writes it.
fn read_ppm(path: &Path) -> RgbImage {
    let data = std::fs::read(path).expect("read");
    let mut fields = Vec::new();
    let mut i = 0;
    while fields.len() < 4 {
        while data[i].is_ascii_whitespace() {
            i += 1;
        }
        if data[i] == b'#' {
            while data[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let start = i;
        while !data[i].is_ascii_whitespace() {
            i += 1;
        }
        fields.push(String::from_utf8_lossy(&data[start..i]).into_owned());
    }
    assert_eq!(fields[0], "P6", "binary PPM only");
    let (w, h): (u32, u32) = (fields[1].parse().unwrap(), fields[2].parse().unwrap());
    RgbImage::from_raw(w, h, data[i + 1..i + 1 + (w * h * 3) as usize].to_vec()).expect("size")
}
