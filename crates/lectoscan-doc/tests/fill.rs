//! An iX1500 fills the rest of a scan behind a short sheet with a flat grey. The sheet is cut out
//! all the same, and what cannot be told for certain is not cut. Made-up scans after an owner's
//! description (scansnack pull request 39).

use image::{Rgb, RgbImage, imageops};
use lectoscan_doc::crop::{Cropped, crop_or_clear, crop_photo, paper_cut, photo_cut};
use lectoscan_doc::page::{Options, decode, encode_rgb, prepare};
use lectoscan_doc::tone::Mode;

const DPI: u16 = 200;
const MM: f32 = DPI as f32 / 25.4;
const FEEDER: f32 = 235.0;

struct Scan {
    /// Width and height of the sheet in millimetres.
    sheet: (f32, f32),
    paper: f32,
    /// How much darker the shadow along the sheet's edges is.
    shadow: f32,
    print: bool,
    /// The grey at the end: `None` without, else how much noise it has.
    fill: Option<f32>,
}

fn scan(s: &Scan) -> RgbImage {
    let mut seed = 5u64;
    let mut noise = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5
    };
    let (left, top) = (108.0 - s.sheet.0 / 2.0, 4.0);
    RgbImage::from_fn((216.0 * MM) as u32, (297.0 * MM) as u32, |x, y| {
        let (x, y) = (x as f32 / MM, y as f32 / MM);
        if let Some(n) = s.fill
            && y > top + s.sheet.1 + 12.0
        {
            return Rgb([(128.0 + noise() * n).round() as u8; 3]);
        }
        let dx = (x - left).min(left + s.sheet.0 - x);
        let dy = (y - top).min(top + s.sheet.1 - y);
        let v = if dx >= 0.0 && dy >= 0.0 {
            let line = dx > 8.0 && dy > 8.0 && ((y * 0.7) as u32).is_multiple_of(3);
            if s.print && line && !((x * 3.0) as u32).is_multiple_of(4) {
                40.0
            } else {
                s.paper
            }
        } else {
            let out = if dx >= 0.0 {
                -dy
            } else if dy >= 0.0 {
                -dx
            } else {
                9.0
            };
            FEEDER - s.shadow * (1.0 - out / 1.2).max(0.0)
        };
        Rgb([(v + noise() * 5.0).clamp(0.0, 255.0) as u8; 3])
    })
}

/// As the scanner delivers it, and the same turned round.
fn both(s: &Scan) -> [RgbImage; 2] {
    let img = decode(&encode_rgb(&scan(s), 85).unwrap()).unwrap();
    [imageops::rotate180(&img), img]
}

fn size(img: &RgbImage) -> (f32, f32) {
    (img.width() as f32 / MM, img.height() as f32 / MM)
}

#[test]
fn a_short_sheet_in_front_of_the_grey_is_cut_out() {
    for sheet in [(63.0, 88.0), (105.0, 148.0), (148.0, 210.0)] {
        for (paper, shadow) in [(250.0, 0.0), (235.0, 25.0)] {
            let s = Scan {
                sheet,
                paper,
                shadow,
                print: true,
                fill: Some(0.0),
            };
            for img in both(&s) {
                let Cropped::Cut(cut) = crop_or_clear(&img) else {
                    panic!("{sheet:?} {paper}: not cut");
                };
                let (w, h) = size(&cut);
                assert!((w - sheet.0).abs() < 6.0, "{sheet:?} {paper}: {w} x {h}");
                assert!((h - sheet.1).abs() < 6.0, "{sheet:?} {paper}: {w} x {h}");
                assert!(matches!(crop_photo(&img), Cropped::Cut(_)));
                // the frame to change by hand lies where the sheet is in the whole scan
                let near_top = img.get_pixel(5, 5)[0] > 200;
                let y = 4.0 + sheet.1 / 2.0;
                let y = if near_top { y } else { size(&img).1 - y };
                for p in [paper_cut(&img).unwrap(), photo_cut(&img).unwrap()] {
                    assert!((p.cy / MM - y).abs() < 3.0, "{sheet:?}: {} {y}", p.cy / MM);
                }
            }
        }
    }
}

#[test]
fn a_sheet_that_does_not_show_loses_the_grey_and_nothing_else() {
    let s = Scan {
        sheet: (63.0, 88.0),
        paper: FEEDER,
        shadow: 0.0,
        print: true,
        fill: Some(0.0),
    };
    for img in both(&s) {
        for done in [crop_or_clear(&img), crop_photo(&img)] {
            let Cropped::Cleared(out) = done else {
                panic!("cut along the print, or left with the grey");
            };
            let (w, h) = size(&out);
            assert!(
                (w - 216.0).abs() < 0.5 && (h - 104.0).abs() < 2.0,
                "{w} x {h}"
            );
        }
        assert_eq!(paper_cut(&img), None);
    }
}

#[test]
fn grey_that_was_scanned_is_no_fill() {
    // a grey printed area to the end of the scan has noise
    let s = Scan {
        sheet: (105.0, 148.0),
        paper: 250.0,
        shadow: 0.0,
        print: true,
        fill: Some(12.0),
    };
    for img in both(&s) {
        match crop_or_clear(&img) {
            Cropped::Whole => {}
            Cropped::Cut(c) | Cropped::Cleared(c) => {
                assert!(size(&c).1 > 290.0, "{:?}", size(&c));
            }
        }
    }
}

#[test]
fn the_blank_back_of_a_short_sheet_is_blank() {
    for print in [false, true] {
        let s = Scan {
            sheet: (105.0, 148.0),
            paper: 250.0,
            shadow: 10.0,
            print,
            fill: Some(0.0),
        };
        for crop in [false, true] {
            let opt = Options {
                dpi: DPI,
                crop,
                straighten_text: false,
                mode: Mode::Color,
                clean: false,
                holes: false,
                sharpen: false,
                enhance_photo: false,
                photo_cut: false,
                find_pale: false,
                quality: Default::default(),
            };
            let page = prepare(&encode_rgb(&scan(&s), 90).unwrap(), opt).unwrap();
            assert_eq!(page.blank, !print, "print {print}, cut {crop}");
        }
    }
}
