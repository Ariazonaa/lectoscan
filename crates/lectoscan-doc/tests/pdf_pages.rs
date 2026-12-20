//! PDF pages drawn as pictures (Windows' own renderer; other systems refuse PDFs).

use image::{Rgb, RgbImage};
use lectoscan_doc::edit::EditError;
use lectoscan_doc::{PdfPage, pdf_pages, write_pdf};

/// A made-up page 600 x 800 px at 100 dpi: white with a black bar across the top quarter.
fn jpeg() -> Vec<u8> {
    let img = RgbImage::from_fn(600, 800, |_, y| {
        if (100..200).contains(&y) {
            Rgb([0, 0, 0])
        } else {
            Rgb([255, 255, 255])
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

fn pdf(pages: usize) -> Vec<u8> {
    let j = jpeg();
    let list: Vec<PdfPage> = (0..pages)
        .map(|_| PdfPage {
            jpeg: &j,
            ccitt: None,
            mrc: None,
            width: 600,
            height: 800,
            dpi: 100,
            rotate: 0,
            text: &[],
        })
        .collect();
    write_pdf(&list).unwrap()
}

#[test]
#[cfg(windows)]
fn each_page_is_drawn_at_the_resolution_asked_for() {
    let mut seen = Vec::new();
    let n = pdf_pages::render(&pdf(2), 200, |img| {
        seen.push(img);
        Ok(())
    })
    .unwrap();
    assert_eq!(n, 2);
    assert_eq!(seen.len(), 2);
    // 6 x 8 inches at 200 dpi
    let img = &seen[0];
    assert!(img.width().abs_diff(1200) <= 2, "{}", img.width());
    assert!(img.height().abs_diff(1600) <= 4, "{}", img.height());
    // the bar lies at an eighth of the height, the paper below it is white
    assert!(img.get_pixel(600, 300).0[0] < 60);
    assert!(img.get_pixel(600, 1000).0[0] > 230);
}

#[test]
#[cfg(windows)]
fn a_broken_pdf_is_refused_before_any_page() {
    let mut called = false;
    let mut broken = pdf(1);
    broken.truncate(broken.len() / 3);
    broken.extend_from_slice(b"garbage");
    let r = pdf_pages::render(&broken, 150, |_| {
        called = true;
        Ok(())
    });
    assert!(matches!(r, Err(EditError::Pdf(_))), "{r:?}");
    assert!(!called);
}

#[test]
#[cfg(not(windows))]
fn other_systems_say_pdfs_cannot_be_read() {
    assert!(!pdf_pages::supported());
    let r = pdf_pages::render(&pdf(1), 150, |_| Ok(()));
    assert_eq!(r, Err(EditError::PdfUnsupported));
}
