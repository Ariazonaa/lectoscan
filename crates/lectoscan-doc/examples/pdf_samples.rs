//! Writes made-up sample PDFs for checking the writer with outside tools (veraPDF, qpdf):
//! `cargo run -p lectoscan-doc --example pdf_samples -- <folder> [password]`
//!
//! Without a password: PDF/A-2u files in colour, grey and black and white (CCITT Group 4), with
//! and without text layer, turned pages, a stack whose pages were each judged colour, grey or
//! black and white, a title with umlauts, text in several scripts (`unicode.pdf`: ł ő Ж Ω €), and
//! a letter with all its metadata (`metadata.pdf`: author, subject, keywords, document date),
//! and pages with high compression (`mrc.pdf`: background, foreground and CCITT mask as soft
//! mask, in colour and grey, with text layer and turned). The documents of grey and black and
//! white pages only (`grey*`, `bw*`, `mrc-grey.pdf`) carry the grey output intent, the others
//! sRGB.
//! With a password: the same pages encrypted, as `locked-*.pdf`.

use std::path::Path;

use lectoscan_doc::mrc::{Compression, Encoded, Mrc, Quality};
use lectoscan_doc::page::{Options, Prepared, gray_jpeg, prepare};
use lectoscan_doc::tone::{Mode, Tone};
use lectoscan_doc::{PdfDate, PdfMeta, PdfPage, Protection, TextLine, TextWord, write_pdf_with};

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

/// A page as the scanner sends it (white paper, dark bars like lines of text) with a coloured
/// square (`colour`) or a grey gradient (`picture`), prepared in `mode` at 150 dpi.
fn scanned(width: u32, height: u32, mode: Mode, colour: bool, picture: bool) -> Prepared {
    let img = image::RgbImage::from_fn(width, height, |x, y| {
        let line = (y / 40) % 3 == 1 && x > width / 10 && x < width * 9 / 10 && x % 37 > 4;
        let inside = (150..450).contains(&x) && (1200..1500).contains(&y);
        if colour && inside {
            image::Rgb([200, 40, 50])
        } else if picture && inside {
            let v = 80 + (x - 150) as u8 / 3;
            image::Rgb([v, v, v])
        } else if line {
            image::Rgb([30, 30, 30])
        } else {
            image::Rgb([247, 246, 242])
        }
    });
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80)
        .encode_image(&img)
        .expect("jpeg");
    let opt = Options {
        dpi: 150,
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
    };
    prepare(&jpeg, opt).expect("prepare")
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
        ccitt: None,
        mrc: None,
        width,
        height,
        dpi: 150,
        rotate,
        text,
    }
}

/// `p` with high compression: its layers (never kept as one JPEG: it is print on paper).
fn layers(p: &Prepared) -> Mrc {
    let c = Compression {
        quality: Quality::Normal,
        mrc: true,
    };
    match lectoscan_doc::mrc::encode(p.jpeg.as_deref().expect("encoded"), false, 150, c) {
        Ok(Encoded::Mrc(m)) => m,
        other => panic!("no layers: {other:?}"),
    }
}

/// A prepared page for the PDF: its JPEG, and its CCITT data when it is black and white.
fn prepared<'a>(p: &'a Prepared, rotate: u16, text: &'a [TextLine]) -> PdfPage<'a> {
    PdfPage {
        ccitt: p.ccitt.as_deref(),
        ..sample_page(
            p.jpeg.as_deref().expect("encoded"),
            rotate,
            text,
            p.width,
            p.height,
        )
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
    // characters outside Windows-1252 (Polish, Hungarian, Czech, Cyrillic, Greek) and the euro
    let mut scripts = words(&[
        ("Łódź", 124.0, 120.0, 160.0, 40.0),
        ("Győr", 300.0, 120.0, 150.0, 40.0),
        ("Ještě", 470.0, 120.0, 170.0, 40.0),
    ]);
    scripts.extend(words(&[
        ("Жёлтый", 124.0, 200.0, 250.0, 40.0),
        ("Ωμέγα", 390.0, 200.0, 200.0, 40.0),
        ("12,50", 610.0, 200.0, 150.0, 40.0),
        ("€", 775.0, 200.0, 40.0, 40.0),
    ]));
    let page = |jpeg, rotate, text| sample_page(jpeg, rotate, text, w, h);
    // black and white pages and a stack decided page by page, made as a scan would be
    let bw = scanned(w, h, Mode::BlackWhite, false, false);
    let auto = [
        scanned(w, h, Mode::Auto, false, false),
        scanned(w, h, Mode::Auto, true, false),
        scanned(w, h, Mode::Auto, false, true),
    ];
    // high compression: a colour page with a red square, a grey one
    let colour_page = scanned(w, h, Mode::Color, true, false);
    let grey_page = scanned(w, h, Mode::Gray, false, false);
    let (colour_layers, grey_layers) = (layers(&colour_page), layers(&grey_page));
    let tones: Vec<Tone> = auto.iter().map(|p| p.tone).collect();
    assert_eq!(tones, [Tone::BlackWhite, Tone::Color, Tone::Gray]);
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
        (
            "unicode",
            "Łódź, Győr, Жёлтый, Ωμέγα, 12,50 €",
            vec![
                page(&colour, 0, &scripts),
                prepared(&bw, 90, &scripts),
                page(&grey, 0, &text),
            ],
        ),
        ("bw", "Schwarzweiß", vec![prepared(&bw, 0, none)]),
        (
            "bw-text",
            "Schwarzweiß mit Text",
            vec![prepared(&bw, 0, &text), prepared(&bw, 90, &sideways)],
        ),
        (
            "auto-mixed",
            "Farbe, Grau und Schwarzweiß",
            vec![
                prepared(&auto[0], 0, &text),
                prepared(&auto[1], 0, &text),
                prepared(&auto[2], 180, &text),
            ],
        ),
        // grey and black and white only: the grey output intent (sGrey)
        (
            "grey-bw",
            "Grau und Schwarzweiß",
            vec![
                page(&grey, 0, &text),
                prepared(&bw, 90, &sideways),
                prepared(&auto[2], 0, none),
                prepared(&auto[0], 180, &text),
            ],
        ),
        (
            "mrc-grey",
            "Hohe Kompression, grau",
            vec![PdfPage {
                mrc: Some(&grey_layers),
                ..prepared(&grey_page, 0, &text)
            }],
        ),
        (
            "mrc",
            "Hohe Kompression",
            vec![
                PdfPage {
                    mrc: Some(&colour_layers),
                    ..prepared(&colour_page, 0, &text)
                },
                PdfPage {
                    mrc: Some(&grey_layers),
                    ..prepared(&grey_page, 90, &sideways)
                },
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
    // what a letter says about itself: title, author, subject, keywords, its own date
    let full = PdfMeta {
        author: "Beispiel & Söhne GmbH".into(),
        subject: "Ihre Bestellung 4711 vom 28.11.2026".into(),
        keywords: vec!["Rechnung".into(), "Büro".into(), "2026-12-01".into()],
        modified: Some(PdfDate {
            minute: 41,
            ..meta("").created
        }),
        doc_date: Some((2026, 12, 1)),
        ..meta("Rechnung Beispiel & Söhne GmbH")
    };
    let with_meta = [("metadata", full, vec![page(&colour, 0, &text)])];
    let all = samples
        .iter()
        .map(|(name, title, pages)| (*name, meta(title), pages))
        .chain(
            with_meta
                .iter()
                .map(|(name, m, pages)| (*name, m.clone(), pages)),
        );
    for (name, meta, pages) in all {
        let (file, protection) = match password {
            None => (format!("{name}.pdf"), Protection::Archive),
            Some(pw) => (format!("locked-{name}.pdf"), Protection::Password(pw)),
        };
        let pdf = write_pdf_with(pages, &meta, protection).expect("pdf");
        std::fs::write(dir.join(&file), pdf).expect("write");
        println!("{file}");
    }
}
