//! PDF pages drawn as pictures (on Linux only with Poppler installed).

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
    turned(pages, 0)
}

fn turned(pages: usize, rotate: u16) -> Vec<u8> {
    let j = jpeg();
    let list: Vec<PdfPage> = (0..pages)
        .map(|_| PdfPage {
            jpeg: &j,
            ccitt: None,
            mrc: None,
            width: 600,
            height: 800,
            dpi: 100,
            rotate,
            text: &[],
        })
        .collect();
    write_pdf(&list).unwrap()
}

#[test]
fn each_page_is_drawn_at_the_resolution_asked_for() {
    if !pdf_pages::supported() {
        return;
    }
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
fn a_broken_pdf_is_refused_before_any_page() {
    if !pdf_pages::supported() {
        return;
    }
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
fn a_turned_page_is_drawn_as_it_is_shown() {
    if !pdf_pages::supported() {
        return;
    }
    let mut seen = Vec::new();
    let draw = pdf_pages::render(&turned(1, 90), 100, |img| {
        seen.push(img);
        Ok(())
    });
    assert_eq!(draw, Ok(1));
    let img = &seen[0];
    assert!(img.width().abs_diff(800) <= 2 && img.height().abs_diff(600) <= 2);
    // turned clockwise, the bar near the top stands near the right side
    assert!(img.get_pixel(650, 300).0[0] < 60);
    assert!(img.get_pixel(150, 300).0[0] > 230);
}

#[test]
fn too_many_pages_are_refused_before_any_page() {
    if !pdf_pages::supported() {
        return;
    }
    let r = pdf_pages::render(&pdf(201), 50, |_| panic!("drawn"));
    assert_eq!(r, Err(EditError::PdfTooLong(201)));
}

/// Without Poppler the PDF is refused with a hint (Windows and macOS always can).
#[test]
#[cfg(not(any(windows, target_os = "macos")))]
fn a_missing_poppler_is_told() {
    if !pdf_pages::supported() {
        let r = pdf_pages::render(&pdf(1), 150, |_| Ok(()));
        assert_eq!(r, Err(EditError::PdfUnsupported));
    }
}
