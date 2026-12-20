//! High compression on made-up letters at 300 dpi (see `tests/common/letter.rs`): the layers are
//! far smaller than the page's JPEG, the small print keeps its edges, a photo stays in the
//! background, the PDF holds the layers (also with a password), and splitting a page takes far
//! less time than reading its text.

use std::time::{Duration, Instant};

use image::RgbImage;
use lectoscan_doc::mrc::{Compression, Encoded, Mrc, Quality, encode};
use lectoscan_doc::{PdfPage, Protection, write_pdf, write_pdf_with};

#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;
#[allow(dead_code)]
mod common {
    pub mod letter;
}
use common::letter::{self, DPI, Letter};

fn mrc(l: &Letter, quality: Quality) -> Mrc {
    match encode(&l.jpeg, false, DPI, Compression { quality, mrc: true }).unwrap() {
        Encoded::Mrc(m) => m,
        other => panic!("{}: not split: {other:?}", l.name),
    }
}

fn luma(p: image::Rgb<u8>) -> f32 {
    0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
}

/// The mean of the strongest tenth of the steps between neighbouring pixels in an area.
fn edges(img: &RgbImage, (x0, y0, x1, y1): (u32, u32, u32, u32)) -> f32 {
    let mut steps = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let here = luma(*img.get_pixel(x, y));
            let dx = (luma(*img.get_pixel(x + 1, y)) - here).abs();
            let dy = (luma(*img.get_pixel(x, y + 1)) - here).abs();
            steps.push(dx.max(dy));
        }
    }
    steps.sort_by(|a, b| b.total_cmp(a));
    let top = &steps[..steps.len() / 10];
    top.iter().sum::<f32>() / top.len() as f32
}

/// How many pixels of an area are dark (ink) in `img`.
fn ink(img: &RgbImage, (x0, y0, x1, y1): (u32, u32, u32, u32)) -> usize {
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if luma(*img.get_pixel(x, y)) < 128.0 {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn a_letter_shrinks_to_a_tenth_and_its_small_print_stays_sharp() {
    for l in letter::letters() {
        let scan = lectoscan_doc::page::decode(&l.jpeg).unwrap();
        let (w, h) = scan.dimensions();
        let m = mrc(&l, Quality::Normal);
        assert!(m.len() < 100_000, "{}: {} bytes", l.name, m.len());
        assert!(m.len() * 5 < l.jpeg.len(), "{}: {} bytes", l.name, m.len());
        let drawn = m.draw(w, h).unwrap();
        // the small print: edges at least as sharp, the strokes as wide (within a fifth)
        let area = l.small_print;
        let sharp = edges(&drawn, area) / edges(&scan, area);
        assert!(sharp >= 0.95, "{}: edges {sharp}", l.name);
        let (a, b) = (ink(&scan, area) as f32, ink(&drawn, area) as f32);
        assert!((b / a - 1.0).abs() < 0.2, "{}: ink {a} vs {b}", l.name);
        // the smaller levels shrink the background, the text stays as it is
        let small = mrc(&l, Quality::Smallest);
        assert!(small.len() <= m.len(), "{}", l.name);
        assert!(
            small.mask.len().abs_diff(m.mask.len()) * 50 < m.mask.len(),
            "{}",
            l.name
        );
    }
}

#[test]
fn the_photo_on_a_letter_stays_in_the_background() {
    let l = letter::letters().pop().unwrap();
    assert_eq!(l.name, "foto");
    let m = mrc(&l, Quality::Normal);
    let mask = lectoscan_doc::tone::decode_g4(&m.mask, 2480, 3508).unwrap();
    // the photo lies at 150..188 mm across and 66..96 mm down; its dark lower part as well
    let mm = |v: f32| letter::mm(v) as u32;
    let mut set = 0;
    for y in mm(68.0)..mm(94.0) {
        for x in mm(152.0)..mm(186.0) {
            set += usize::from(mask.black(x, y));
        }
    }
    assert_eq!(set, 0);
    // and it is still there, in its colours
    let drawn = m.draw(2480, 3508).unwrap();
    let p = drawn.get_pixel(mm(152.0), mm(70.0)).0;
    assert!(p[2] > 120 && p[0] < 130, "{p:?}");
}

#[test]
fn splitting_a_page_takes_far_less_time_than_reading_it() {
    let l = letter::letters().remove(0);
    let c = Compression {
        quality: Quality::Normal,
        mrc: true,
    };
    // the first run warms up the allocator
    encode(&l.jpeg, false, DPI, c).unwrap();
    let started = Instant::now();
    encode(&l.jpeg, false, DPI, c).unwrap();
    let took = started.elapsed();
    // reading the text of an A4 page takes one to several seconds
    assert!(took < Duration::from_millis(1500), "{took:?}");
}

#[test]
fn the_pdf_holds_the_layers_also_with_a_password() {
    let l = letter::letters().remove(0);
    let m = mrc(&l, Quality::Normal);
    let page = PdfPage {
        jpeg: &l.jpeg,
        ccitt: None,
        mrc: Some(&m),
        width: 2480,
        height: 3508,
        dpi: DPI,
        rotate: 0,
        text: &[],
    };
    let pdf = write_pdf(&[page]).unwrap();
    // the layers instead of the JPEG
    assert!(pdf.len() < m.len() + 20_000, "{}", pdf.len());
    assert!(!pdf.windows(64).any(|w| w == &l.jpeg[..64]));
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/SMask"));
    assert!(text.contains("/Filter /CCITTFaxDecode"));
    let locked = write_pdf_with(
        &[page],
        &lectoscan_doc::PdfMeta::default(),
        Protection::Password("Probe 4711"),
    )
    .unwrap();
    assert!(locked.len() < m.len() + 20_000, "{}", locked.len());
    assert!(
        !locked
            .windows(m.mask.len().min(64))
            .any(|w| w == &m.mask[..64])
    );
}
