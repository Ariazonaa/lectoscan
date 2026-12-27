//! Separator sheets of other programs (see `lectoscan_doc::patch`): PATCHT barcodes and Patch T
//! bars in every direction, resolution and look a scanner gives them, and above all pages that
//! must never be taken for one, as they would be thrown away. Everything is made up.

use image::{GrayImage, Luma, Rgb, RgbImage, imageops};
use lectoscan_doc::page::to_gray;
use lectoscan_doc::patch::is_separator;

/// The text drawing of the test page generator (bundled Go fonts), shared rather than copied.
#[allow(dead_code)]
#[path = "../../../tools/lectoscan-cli/examples/test-pages/draw.rs"]
mod draw;
#[allow(dead_code)]
#[path = "common/letter.rs"]
mod letter;

use draw::{Anchor, Canvas, Face, Fonts};

/// A4 in millimetres.
const A4: (f32, f32) = (210.0, 297.0);
const INK: [u8; 3] = [28, 28, 32];

/// The bars and spaces of PATCHT in Code 128 (start B), in modules, as another program's encoder
/// gives them.
const CODE_128: &str = "2112143131211113232133111313212311132133111131412331112";
/// `*PATCHT*` in Code 39, also from there; upper case: wide.
const CODE_39: &str =
    "bSbsBsBsbsbsBsBsbSbsBsbsbSbsBsbsbsBsBSbsBsBsbSbsbsBsbsbSBsbsbsbsBsBSbsbSbsBsBsb";
/// Patch codes in millimetres: narrow 2.03, wide 5.08, spaces narrow.
const PATCH_T: &str = "nwnw";

/// A page being drawn, in millimetres.
struct Sheet {
    dpi: f32,
    c: Canvas,
}

impl Sheet {
    fn new(dpi: u16, paper: [u8; 3]) -> Sheet {
        Sheet::sized(dpi, A4, paper)
    }

    fn sized(dpi: u16, size: (f32, f32), paper: [u8; 3]) -> Sheet {
        let px = |v: f32| (v * f32::from(dpi) / 25.4).round() as u32;
        Sheet {
            dpi: f32::from(dpi),
            c: Canvas::new(px(size.0), px(size.1), paper),
        }
    }

    fn px(&self, mm: f32) -> f32 {
        mm * self.dpi / 25.4
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let r = [x, y, x + w, y + h].map(|v| self.px(v));
        self.c.rect(r[0], r[1], r[2], r[3], INK);
    }

    /// Bars and spaces in turn from (`x`, `y`) on, `long` in length; `down`: one below the other.
    fn bars(&mut self, x: f32, y: f32, widths: &[f32], long: f32, down: bool) -> f32 {
        let mut at = 0.0;
        for (i, w) in widths.iter().enumerate() {
            if i % 2 == 0 && down {
                self.rect(x, y + at, long, *w);
            } else if i % 2 == 0 {
                self.rect(x + at, y, *w, long);
            }
            at += w;
        }
        at
    }

    fn text(&mut self, x: f32, y: f32, points: f32, text: &str) {
        let fonts = Fonts::load();
        let face = Face::new(&fonts.regular, points * self.dpi / 72.0);
        let (x, y) = (self.px(x), self.px(y));
        self.c.text(x, y, text, face, INK, Anchor::LeftTop);
    }

    fn code_128(&mut self, x: f32, y: f32, module: f32) {
        self.bars(x, y, &widths_128(CODE_128, module), 14.0, false);
    }

    fn page(self) -> RgbImage {
        self.c.img
    }
}

fn widths_128(code: &str, module: f32) -> Vec<f32> {
    let digits = code.chars().filter_map(|c| c.to_digit(10));
    digits.map(|d| d as f32 * module).collect()
}

fn widths_39(module: f32, ratio: f32) -> Vec<f32> {
    let wide = |c: char| if c.is_uppercase() { ratio } else { 1.0 };
    CODE_39.chars().map(|c| wide(c) * module).collect()
}

fn patch(kinds: &str) -> Vec<f32> {
    let mut out = Vec::new();
    for k in kinds.chars() {
        if !out.is_empty() {
            out.push(2.03);
        }
        out.push(if k == 'w' { 5.08 } else { 2.03 });
    }
    out
}

/// A page as a scanner gives it: turned (`quarter` times 90 degrees and `askew` degrees), a little
/// blurred, noisy, as a JPEG.
fn scanned(page: &RgbImage, quarter: u32, askew: f32) -> GrayImage {
    let mut img = page.clone();
    for _ in 0..quarter {
        img = imageops::rotate90(&img);
    }
    if askew != 0.0 {
        let paper = *page.get_pixel(2, 2);
        img = lectoscan_doc::deskew::rotate(&img, askew, paper);
    }
    let mut gray = to_gray(&imageops::blur(&img, 0.7));
    let mut seed = 7u32;
    for p in gray.pixels_mut() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (seed >> 24) as i32 % 13 - 6;
        *p = Luma([(i32::from(p.0[0]) + noise).clamp(0, 255) as u8]);
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 75)
        .encode_image(&gray)
        .unwrap();
    image::load_from_memory(&jpeg).unwrap().to_luma8()
}

const WHITE: [u8; 3] = [250, 249, 246];
const RESOLUTIONS: [u16; 4] = [150, 200, 300, 600];

/// The usual sheet: Patch T along an edge, a title and a barcode with its text.
fn usual(dpi: u16, paper: [u8; 3]) -> RgbImage {
    let mut s = Sheet::new(dpi, paper);
    s.bars(40.0, 12.0, &patch(PATCH_T), 130.0, true);
    s.text(70.0, 80.0, 28.0, "Patch Code T");
    s.text(70.0, 90.0, 11.0, "Document separator sheet");
    s.code_128(75.0, 120.0, 0.5);
    s.text(95.0, 140.0, 11.0, "PATCHT");
    s.page()
}

#[test]
fn the_usual_sheets_are_found_in_every_direction_and_resolution() {
    for dpi in RESOLUTIONS {
        let sheet = usual(dpi, WHITE);
        for quarter in 0..4 {
            for askew in [0.0, -3.0, 4.0] {
                assert!(
                    is_separator(&scanned(&sheet, quarter, askew), dpi),
                    "{dpi} dpi, {quarter} quarters, {askew} degrees"
                );
            }
        }
    }
}

#[test]
fn each_mark_is_enough_alone() {
    type Draw = fn(&mut Sheet);
    let marks: [(&str, Draw); 5] = [
        ("Patch T", |s| {
            s.bars(80.0, 8.0, &patch(PATCH_T), 52.0, true);
        }),
        ("Code 128", |s| s.code_128(60.0, 130.0, 0.4)),
        ("a big Code 128", |s| s.code_128(30.0, 130.0, 1.2)),
        ("Code 39", |s| {
            s.bars(50.0, 100.0, &widths_39(0.5, 2.5), 12.0, false);
        }),
        ("Code 39, wide is twice", |s| {
            s.bars(50.0, 100.0, &widths_39(0.6, 2.0), 12.0, false);
        }),
    ];
    let mut missed = Vec::new();
    for (what, draw) in marks {
        for dpi in RESOLUTIONS {
            let mut s = Sheet::new(dpi, WHITE);
            draw(&mut s);
            let page = s.page();
            for quarter in 0..4 {
                for askew in [0.0, 2.5] {
                    // the big pages take long: each quarter once
                    if dpi == 600 && (quarter % 2 == 0) == (askew > 0.0) {
                        continue;
                    }
                    if !is_separator(&scanned(&page, quarter, askew), dpi) {
                        missed.push(format!(
                            "{what}: {dpi} dpi, {quarter} x 90, {askew} degrees"
                        ));
                    }
                }
            }
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

#[test]
fn bars_on_all_four_edges_and_coloured_paper_count_too() {
    let mut s = Sheet::new(300, WHITE);
    let t = patch(PATCH_T);
    s.bars(50.0, 8.0, &t, 110.0, true);
    s.bars(50.0, 268.0, &t, 110.0, true);
    s.bars(8.0, 80.0, &t, 130.0, false);
    s.bars(182.0, 80.0, &t, 130.0, false);
    assert!(is_separator(&scanned(&s.page(), 0, 1.0), 300));
    for paper in [[246, 205, 90], [150, 205, 160], [240, 170, 190]] {
        assert!(is_separator(&scanned(&usual(300, paper), 1, 0.0), 300));
    }
    // black and white, and a resolution nobody knows: the barcode
    let mut two = scanned(&usual(300, WHITE), 2, 0.0);
    for p in two.pixels_mut() {
        p.0[0] = if p.0[0] < 128 { 0 } else { 255 };
    }
    assert!(is_separator(&two, 300));
    let mut s = Sheet::new(300, WHITE);
    s.code_128(60.0, 130.0, 0.5);
    assert!(is_separator(&scanned(&s.page(), 0, 0.0), 0));
}

/// Never a separator, whichever way it was fed.
fn stays(what: &str, page: &RgbImage, dpi: u16) {
    for quarter in 0..4 {
        for askew in [0.0, 2.0] {
            assert!(
                !is_separator(&scanned(page, quarter, askew), dpi),
                "{what}: {quarter} quarters, {askew} degrees would be thrown away"
            );
        }
    }
}

#[test]
fn letters_receipts_and_tables_stay() {
    for l in letter::letters() {
        stays(l.name, &l.clean, letter::DPI);
    }
    // a receipt with its barcode
    let mut s = Sheet::sized(300, (80.0, 200.0), WHITE);
    for i in 0..22 {
        let y = 12.0 + 6.0 * i as f32;
        s.text(
            5.0,
            y,
            9.0,
            &format!("Made-up article {i}     {i},{}9 A", i % 9),
        );
    }
    s.bars(
        15.0,
        160.0,
        &widths_128(
            "211214231113222122141221231131112131231311331121213113233111",
            0.4,
        ),
        12.0,
        false,
    );
    stays("a receipt", &s.page(), 300);
    // tables: lines, filled rows, a form with thick rules
    let mut s = Sheet::new(200, WHITE);
    for i in 0..40 {
        s.rect(
            15.0,
            20.0 + 6.0 * i as f32,
            180.0,
            if i % 2 == 0 { 3.0 } else { 0.4 },
        );
    }
    stays("a table with filled rows", &s.page(), 200);
    let mut s = Sheet::new(300, WHITE);
    for i in 0..5 {
        let y = 20.0 + 50.0 * i as f32;
        s.rect(15.0, y, 180.0, 2.0);
        s.rect(15.0, y + 8.0, 180.0, 5.0);
    }
    stays("a form with thick rules", &s.page(), 300);
}

#[test]
fn a_page_with_the_mark_and_something_to_read_stays() {
    let lines = |s: &mut Sheet, from: f32, n: usize| {
        for i in 0..n {
            let y = from + 6.0 * i as f32;
            s.text(
                20.0,
                y,
                11.0,
                "This is a made-up line of a letter that somebody may still need to read.",
            );
        }
    };
    // a label stuck on the first page of a short letter, a page about separator sheets
    let mut s = Sheet::new(300, WHITE);
    lines(&mut s, 60.0, 8);
    s.code_128(130.0, 15.0, 0.4);
    stays("a short letter with a label", &s.page(), 300);
    let mut s = Sheet::new(300, WHITE);
    lines(&mut s, 120.0, 8);
    s.bars(50.0, 40.0, &patch(PATCH_T), 100.0, true);
    stays("a page about patch codes", &s.page(), 300);
    // a photo below it
    let mut s = Sheet::new(200, WHITE);
    s.code_128(60.0, 30.0, 0.5);
    s.rect(40.0, 100.0, 90.0, 70.0);
    stays("a picture", &s.page(), 200);
    // a pencil note, much lighter than the bars
    let mut page = usual(300, WHITE);
    for i in 0..14 {
        let y = 1900 + i * 90;
        for x in 300..2100 {
            for d in 0..9 {
                if (x / 40) % 3 != 0 {
                    page.put_pixel(x, y + d, Rgb([165, 165, 168]));
                }
            }
        }
    }
    stays("a note in pencil", &page, 300);
}

#[test]
fn other_codes_stay() {
    // other patch codes: they mean something else, or belong to a page that shows them all
    for other in ["wwnn", "wnnw", "nwwn", "nnww"] {
        let mut s = Sheet::new(300, WHITE);
        s.bars(50.0, 10.0, &patch(other), 110.0, true);
        stays(other, &s.page(), 300);
        s = Sheet::new(300, WHITE);
        s.bars(50.0, 10.0, &patch(PATCH_T), 110.0, true);
        s.bars(50.0, 60.0, &patch(other), 110.0, true);
        stays("Patch T beside another", &s.page(), 300);
    }
    let t = patch(PATCH_T);
    let mut tiny = Sheet::new(300, WHITE);
    tiny.bars(
        50.0,
        10.0,
        &t.iter().map(|w| w * 0.5).collect::<Vec<_>>(),
        110.0,
        true,
    );
    stays("bars of half the size", &tiny.page(), 300);
    let mut short = Sheet::new(300, WHITE);
    short.bars(50.0, 10.0, &t, 30.0, true);
    stays("short bars", &short.page(), 300);
    let mut more = Sheet::new(300, WHITE);
    let mut five = t.clone();
    five.extend([2.03, 2.03]);
    more.bars(50.0, 10.0, &five, 110.0, true);
    stays("a fifth bar", &more.page(), 300);

    // barcodes with other texts: one letter less, one more, one other (with their check symbols)
    for (what, code) in [
        ("PATCH", "2112143131211113232133111313212311132211332331112"),
        (
            "PATCHX",
            "2112143131211113232133111313212311133311211412212331112",
        ),
        (
            "PATCH1",
            "2112143131211113232133111313212311131232211122322331112",
        ),
        (
            "a wrong check symbol",
            "2112143131211113232133111313212311132133114113112331112",
        ),
        ("a number", "2112321212222222211131231313211132132331112"),
    ] {
        let mut s = Sheet::new(300, WHITE);
        s.bars(50.0, 100.0, &widths_128(code, 0.5), 14.0, false);
        stays(what, &s.page(), 300);
    }
    let mut s = Sheet::new(300, WHITE);
    let mut longer = widths_39(0.5, 2.5);
    let at = longer.len() - 10;
    let one_more: Vec<f32> = longer[at - 10..at].to_vec();
    longer.splice(at..at, one_more);
    s.bars(40.0, 100.0, &longer, 12.0, false);
    stays("Code 39 with a letter more", &s.page(), 300);
}

#[test]
fn empty_and_dark_pages_stay() {
    for shade in [0u8, 40, 128, 250] {
        let page = RgbImage::from_pixel(1240, 1754, Rgb([shade; 3]));
        assert!(!is_separator(&scanned(&page, 0, 0.0), 150));
    }
    for (w, h) in [(1, 1), (30, 2000), (2000, 5)] {
        assert!(!is_separator(&GrayImage::from_pixel(w, h, Luma([90])), 300));
    }
}
