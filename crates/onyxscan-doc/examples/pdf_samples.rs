//! Writes made-up sample PDFs for checking the writer with outside tools (veraPDF, qpdf):
//! `cargo run -p onyxscan-doc --example pdf_samples -- <folder> [password]`
//!
//! Without a password: PDF/A-2b files in colour and grey, with and without text layer, turned
//! pages and a title with umlauts. With a password: the same pages encrypted, as `locked-*.pdf`.

use std::path::Path;

use onyxscan_doc::{
    PdfDate, PdfMeta, PdfPage, Protection, TextLine, TextWord, page::gray_jpeg, write_pdf_with,
};

/// A page-sized JPEG with a few dark bars, like lines of text on paper.
fn jpeg(width: u32, height: u32, tint: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_fn(width, height, |x, y| {
        let line = (y / 40) % 3 == 1 && x > width / 10 && x < width * 9 / 10;
        if line {
            image::Rgb([30, 30, 30])
        } else {
            image::Rgb(tint)
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(&img)
        .expect("jpeg");
    out
}

fn words(list: &[(&str, f32, f32, f32, f32)]) -> Vec<TextLine> {
    vec![TextLine {
        words: list
            .iter()
            .map(|(text, left, top, width, height)| TextWord {
                text: (*text).into(),
                left: *left,
                top: *top,
                width: *width,
                height: *height,
            })
            .collect(),
    }]
}

fn sample_page<'a>(
    jpeg: &'a [u8],
    rotate: u16,
    text: &'a [TextLine],
    width: u32,
    height: u32,
) -> PdfPage<'a> {
    PdfPage {
        jpeg,
        width,
        height,
        dpi: 150,
        rotate,
        text,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = Path::new(args.first().expect("folder"));
    std::fs::create_dir_all(dir).expect("folder");
    let password = args.get(1).map(String::as_str);

    // 150 dpi keeps the files small: an A4-like page of 1240 x 1754 pixels
    let (w, h) = (1240, 1754);
    let colour = jpeg(w, h, [250, 246, 235]);
    let grey = gray_jpeg(&jpeg(w, h, [240, 240, 240])).expect("grey");
    let text = words(&[
        ("Rechnung", 124.0, 120.0, 300.0, 40.0),
        ("Nr.", 440.0, 120.0, 70.0, 40.0),
        ("4711", 525.0, 120.0, 110.0, 40.0),
    ]);
    // turned by 90 or 270 the page as shown is h wide and w high
    let sideways = words(&[
        ("Größe", 200.0, 100.0, 220.0, 50.0),
        ("Straße", 440.0, 100.0, 260.0, 50.0),
        ("gjpqy", 720.0, 100.0, 230.0, 50.0),
    ]);
    let page = |jpeg, rotate, text| sample_page(jpeg, rotate, text, w, h);
    let none: &[TextLine] = &[];
    let samples: Vec<(&str, &str, Vec<PdfPage>)> = vec![
        ("colour", "", vec![page(&colour, 0, none)]),
        ("grey", "Graustufen", vec![page(&grey, 0, none)]),
        (
            "colour-text",
            "Rechnung März",
            vec![page(&colour, 0, &text)],
        ),
        (
            "grey-text",
            "Brief (Kopie) & Co",
            vec![page(&grey, 0, &text)],
        ),
        (
            "rotated-mixed",
            "Gedrehte Seiten",
            vec![
                page(&colour, 90, &sideways),
                page(&grey, 180, &text),
                page(&colour, 270, &sideways),
                page(&grey, 0, none),
            ],
        ),
    ];
    let meta = |title: &str| PdfMeta {
        title: title.into(),
        created: PdfDate {
            year: 2026,
            month: 12,
            day: 14,
            hour: 9,
            minute: 30,
            second: 0,
            offset_minutes: 60,
        },
        ..PdfMeta::default()
    };
    for (name, title, pages) in &samples {
        let (file, protection) = match password {
            None => (format!("{name}.pdf"), Protection::Archive),
            Some(pw) => (format!("locked-{name}.pdf"), Protection::Password(pw)),
        };
        let pdf = write_pdf_with(pages, &meta(title), protection).expect("pdf");
        std::fs::write(dir.join(&file), pdf).expect("write");
        println!("{file}");
    }
}
