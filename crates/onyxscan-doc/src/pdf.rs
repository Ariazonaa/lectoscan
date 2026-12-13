//! A minimal PDF writer: each page is one JPEG, embedded unchanged (DCTDecode), optionally with
//! the recognised text as an invisible layer on top (text render mode 3), so the PDF can be
//! searched and its text copied.
//!
//! The text uses the standard font Helvetica with WinAnsiEncoding (nothing embedded; covers
//! German). Each word is placed at its box and stretched horizontally to the box width, so a
//! selection covers the word on the image. The words are measured on the page as shown (turned
//! by `/Rotate`); a transformation in front of the text maps that view back onto the unturned
//! page, so the viewer turns image and text alike.

use crate::ocr::{TextLine, TextWord};

/// One page: a JPEG from the scanner with its size, resolution and the rotation chosen by the user.
#[derive(Debug, Clone, Copy)]
pub struct PdfPage<'a> {
    /// The JPEG data (embedded as is).
    pub jpeg: &'a [u8],
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Resolution in dpi (sets the page size).
    pub dpi: u16,
    /// Clockwise rotation for display: 0, 90, 180 or 270.
    pub rotate: u16,
    /// Recognised text for the invisible layer, in pixels of the page as shown (the JPEG turned
    /// by `rotate`), as [`crate::ocr::read_text`] returns it. Empty: no text layer.
    pub text: &'a [TextLine],
}

/// Why no PDF could be written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PdfError {
    /// Nothing to write.
    #[error("keine Seiten")]
    NoPages,
    /// Rotation other than 0, 90, 180, 270.
    #[error("ungültige Drehung {0}")]
    BadRotation(u16),
    /// Width, height or dpi is zero.
    #[error("ungültige Seitengröße")]
    BadSize,
}

/// A number with at most two decimals, no trailing zeros.
fn num(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_owned() }
}

/// Points (1/72 inch) for `px` pixels at `dpi`, two decimals, no trailing zeros.
fn points(px: u32, dpi: u16) -> String {
    num(f64::from(px) * 72.0 / f64::from(dpi))
}

/// Collects objects and remembers where each one starts.
struct Writer {
    out: Vec<u8>,
    offsets: Vec<usize>,
}

impl Writer {
    fn object(&mut self, body: &[u8]) {
        self.offsets.push(self.out.len());
        self.out
            .extend_from_slice(format!("{} 0 obj\n", self.offsets.len()).as_bytes());
        self.out.extend_from_slice(body);
        self.out.extend_from_slice(b"\nendobj\n");
    }
}

/// Writes a PDF with one page per JPEG. Object numbers: 1 catalog, 2 page tree, 3 the font if any
/// page has text, then per page three objects (page, content stream, image).
pub fn write_pdf(pages: &[PdfPage]) -> Result<Vec<u8>, PdfError> {
    if pages.is_empty() {
        return Err(PdfError::NoPages);
    }
    for p in pages {
        if !matches!(p.rotate, 0 | 90 | 180 | 270) {
            return Err(PdfError::BadRotation(p.rotate));
        }
        if p.width == 0 || p.height == 0 || p.dpi == 0 {
            return Err(PdfError::BadSize);
        }
    }
    let mut w = Writer {
        // the binary comment line marks the file as binary for transfer tools
        out: b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec(),
        offsets: Vec::new(),
    };
    let layers: Vec<String> = pages.iter().map(text_layer).collect();
    let font = layers.iter().any(|l| !l.is_empty());
    let first = if font { 4 } else { 3 };
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", first + 3 * i))
        .collect();
    w.object(b"<< /Type /Catalog /Pages 2 0 R >>");
    w.object(
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )
        .as_bytes(),
    );
    if font {
        w.object(
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        );
    }
    for (i, (p, layer)) in pages.iter().zip(&layers).enumerate() {
        let (page_no, content_no, image_no) = (first + 3 * i, first + 1 + 3 * i, first + 2 + 3 * i);
        let (pw, ph) = (points(p.width, p.dpi), points(p.height, p.dpi));
        let fonts = if layer.is_empty() {
            String::new()
        } else {
            " /Font << /F1 3 0 R >>".into()
        };
        w.object(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Rotate {} \
                 /Resources << /XObject << /Im{page_no} {image_no} 0 R >>{fonts} >> \
                 /Contents {content_no} 0 R >>",
                p.rotate
            )
            .as_bytes(),
        );
        let mut draw = format!("q {pw} 0 0 {ph} 0 0 cm /Im{page_no} Do Q");
        if !layer.is_empty() {
            draw.push('\n');
            draw.push_str(layer);
        }
        w.object(format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()).as_bytes());
        let mut img = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {} \
             /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            p.width,
            p.height,
            color_space(p.jpeg),
            p.jpeg.len()
        )
        .into_bytes();
        img.extend_from_slice(p.jpeg);
        img.extend_from_slice(b"\nendstream");
        w.object(&img);
    }
    let xref = w.out.len();
    let count = w.offsets.len() + 1;
    w.out
        .extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
    for off in &w.offsets {
        w.out
            .extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    w.out.extend_from_slice(
        format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    Ok(w.out)
}

/// Helvetica's ascender and descender (AFM, in 1/1000 of the font size).
const ASCENT: f64 = 718.0;
const DESCENT: f64 = 207.0;
/// Characters that reach below the baseline: a line with one of them has its box bottom at the
/// descender, otherwise at the baseline.
const BELOW_BASELINE: &str = "gjpqyQ,;()[]{}|@$§µçÇ";

/// The content stream part with the invisible text of `p`; empty without text.
fn text_layer(p: &PdfPage) -> String {
    let s = 72.0 / f64::from(p.dpi);
    let (pw, ph) = (f64::from(p.width) * s, f64::from(p.height) * s);
    // Maps the page as shown (points, origin bottom left) onto the unturned page, the inverse
    // of the viewer's clockwise turn by /Rotate; `shown_h` is the height of the page as shown.
    let (matrix, shown_h) = match p.rotate {
        90 => (format!("0 1 -1 0 {} 0", num(pw)), pw),
        180 => (format!("-1 0 0 -1 {} {}", num(pw), num(ph)), ph),
        270 => (format!("0 -1 1 0 0 {}", num(ph)), pw),
        _ => (String::new(), ph),
    };
    let mut out = String::new();
    for line in p.text {
        let words: Vec<(&TextWord, Vec<u8>)> = line
            .words
            .iter()
            .filter(|w| {
                [w.left, w.top, w.width, w.height]
                    .iter()
                    .all(|v| v.is_finite())
                    && w.width > 0.0
                    && w.height > 0.0
            })
            .map(|w| (w, winansi(&w.text)))
            .filter(|(_, bytes)| !bytes.is_empty())
            .collect();
        if words.is_empty() {
            continue;
        }
        // One size and baseline per line, from the box around all its words.
        let top = words
            .iter()
            .map(|(w, _)| f64::from(w.top))
            .fold(f64::MAX, f64::min);
        let bottom = words
            .iter()
            .map(|(w, _)| f64::from(w.top + w.height))
            .fold(f64::MIN, f64::max);
        let below = words
            .iter()
            .any(|(w, _)| w.text.chars().any(|c| BELOW_BASELINE.contains(c)));
        let height = (bottom - top) * s;
        let (size, baseline) = if below {
            let size = height * 1000.0 / (ASCENT + DESCENT);
            (size, shown_h - bottom * s + size * DESCENT / 1000.0)
        } else {
            (height * 1000.0 / ASCENT, shown_h - bottom * s)
        };
        if !(size > 0.0 && size.is_finite()) {
            continue;
        }
        out.push_str(&format!("/F1 {} Tf\n", num(size)));
        let last = words.len() - 1;
        for (k, (w, bytes)) in words.iter().enumerate() {
            let natural = width_of(bytes) * size / 1000.0;
            if natural <= 0.0 {
                continue;
            }
            let scale = 100.0 * f64::from(w.width) * s / natural;
            let mut hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
            // A space after each word but the last: viewers that copy by characters keep the
            // words apart. It stands in the gap and is not counted in the stretch.
            if k < last {
                hex.push_str("20");
            }
            out.push_str(&format!(
                "{} Tz 1 0 0 1 {} {} Tm <{hex}> Tj\n",
                num(scale),
                num(f64::from(w.left) * s),
                num(baseline)
            ));
        }
    }
    if out.is_empty() {
        return out;
    }
    let cm = if matrix.is_empty() {
        String::new()
    } else {
        format!("{matrix} cm ")
    };
    format!("q {cm}BT 3 Tr\n{out}ET Q")
}

/// Width of WinAnsi-encoded text in Helvetica, in 1/1000 of the font size.
fn width_of(bytes: &[u8]) -> f64 {
    bytes
        .iter()
        .map(|b| f64::from(HELVETICA_WIDTHS[usize::from(b.saturating_sub(32))]))
        .sum()
}

/// Helvetica's glyph widths (Adobe AFM) for WinAnsiEncoding codes 32 to 255; unused codes as
/// bullet (350), they are never written.
const HELVETICA_WIDTHS: [u16; 224] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // 0x20
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, // 0x30
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, // 0x40
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, // 0x50
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, // 0x60
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, 350, // 0x70
    556, 350, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 350, 611, 350, // 0x80
    350, 222, 222, 333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 350, 500, 667, // 0x90
    278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 333, // 0xA0
    400, 584, 333, 333, 333, 556, 537, 278, 333, 333, 365, 556, 834, 834, 834, 611, // 0xB0
    667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278, // 0xC0
    722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611, // 0xD0
    556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278, // 0xE0
    556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500, // 0xF0
];

/// Characters of WinAnsiEncoding (Windows-1252) at codes 0x80 to 0x9F; `None` where unused.
const WINANSI_80: [Option<char>; 32] = [
    Some('€'),
    None,
    Some('‚'),
    Some('ƒ'),
    Some('„'),
    Some('…'),
    Some('†'),
    Some('‡'),
    Some('ˆ'),
    Some('‰'),
    Some('Š'),
    Some('‹'),
    Some('Œ'),
    None,
    Some('Ž'),
    None,
    None,
    Some('‘'),
    Some('’'),
    Some('“'),
    Some('”'),
    Some('•'),
    Some('–'),
    Some('—'),
    Some('˜'),
    Some('™'),
    Some('š'),
    Some('›'),
    Some('œ'),
    None,
    Some('ž'),
    Some('Ÿ'),
];

/// Base letters for U+0100 to U+017F (Latin Extended-A: Polish, Czech, Turkish, …).
const LATIN_EXT_A: &str = "AaAaAaCcCcCcCcDdDdEeEeEeEeEeGgGgGgGgHhHhIiIiIiIiIiIiJjKkkLlLlLlL\
                           lLlNnNnNnnNnOoOoOoOoRrRrRrSsSsSsSsTtTtTtUuUuUuUuUuUuWwYyYZzZzZzs";

/// `text` in WinAnsiEncoding. Letters outside it lose their accent (ł → l), ligatures are split
/// (ﬁ → fi), dashes and quotes take their nearest form, anything else becomes `?`.
fn winansi(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        let code = u32::from(c);
        match c {
            ' '..='~' => out.push(code as u8),
            '\u{a0}' => out.push(b' '),
            '\u{ad}' => out.push(b'-'),
            '\u{a1}'..='\u{ff}' => out.push(code as u8),
            '\u{100}'..='\u{17f}' if !WINANSI_80.contains(&Some(c)) => {
                let base = LATIN_EXT_A.as_bytes()[(code - 0x100) as usize];
                out.push(base);
            }
            'ﬀ' => out.extend_from_slice(b"ff"),
            'ﬁ' => out.extend_from_slice(b"fi"),
            'ﬂ' => out.extend_from_slice(b"fl"),
            'ﬃ' => out.extend_from_slice(b"ffi"),
            'ﬄ' => out.extend_from_slice(b"ffl"),
            'ﬅ' | 'ﬆ' => out.extend_from_slice(b"st"),
            '‐' | '‑' | '‒' | '−' => out.push(b'-'),
            '′' => out.push(b'\''),
            '″' => out.push(b'"'),
            '‛' => out.push(0x91),
            '‟' => out.push(0x93),
            _ => match WINANSI_80.iter().position(|w| *w == Some(c)) {
                Some(i) => out.push(0x80 + i as u8),
                None if c.is_whitespace() || c.is_control() => {}
                None => out.push(b'?'),
            },
        }
    }
    out
}

/// The PDF colour space for a JPEG: grey pages have one component; anything unclear is RGB.
fn color_space(jpeg: &[u8]) -> &'static str {
    match crate::page::jpeg_components(jpeg) {
        Some(1) => "/DeviceGray",
        _ => "/DeviceRGB",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_jpeg(fill: u8) -> Vec<u8> {
        let mut j = vec![0xff, 0xd8, 0xff, 0xe0];
        j.extend_from_slice(&[fill; 40]);
        j.extend_from_slice(&[0xff, 0xd9]);
        j
    }

    fn page(jpeg: &[u8], rotate: u16) -> PdfPage<'_> {
        PdfPage {
            jpeg,
            width: 2608,
            height: 832,
            dpi: 300,
            rotate,
            text: &[],
        }
    }

    fn word(text: &str, left: f32, top: f32, width: f32, height: f32) -> TextWord {
        TextWord {
            text: text.into(),
            left,
            top,
            width,
            height,
        }
    }

    /// The text layer's lines `s Tz 1 0 0 1 x y Tm <hex> Tj` as (stretch, x, y, text).
    fn placed(t: &str) -> Vec<(f64, f64, f64, String)> {
        t.lines()
            .filter(|l| l.ends_with("> Tj"))
            .map(|l| {
                let f: Vec<&str> = l.split(' ').collect();
                let hex = f[9].trim_matches(|c| c == '<' || c == '>');
                let bytes: Vec<u8> = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect();
                (
                    f[0].parse().unwrap(),
                    f[6].parse().unwrap(),
                    f[7].parse().unwrap(),
                    // Latin-1 is WinAnsi for letters like ß
                    bytes.iter().map(|b| char::from(*b)).collect(),
                )
            })
            .collect()
    }

    fn text(b: &[u8]) -> String {
        String::from_utf8_lossy(b).into_owned()
    }

    #[test]
    fn header_and_trailer() {
        let a = fake_jpeg(1);
        let pdf = write_pdf(&[page(&a, 0)]).unwrap();
        assert!(pdf.starts_with(b"%PDF-1."));
        assert!(text(&pdf).trim_end().ends_with("%%EOF"));
    }

    #[test]
    fn xref_offsets_point_at_objects() {
        // work on bytes: the JPEG data is binary, so text offsets would be wrong
        let (a, b) = (fake_jpeg(1), fake_jpeg(2));
        let pdf = write_pdf(&[page(&a, 0), page(&b, 90)]).unwrap();
        let find = |needle: &[u8]| {
            pdf.windows(needle.len())
                .rposition(|w| w == needle)
                .unwrap()
        };
        let xref = find(
            b"
xref
",
        ) + 1;
        let tail = text(
            &pdf[find(
                b"startxref
",
            ) + 10..],
        );
        let start: usize = tail.lines().next().unwrap().trim().parse().unwrap();
        assert_eq!(start, xref);
        let table = text(&pdf[xref..]);
        let lines: Vec<&str> = table.lines().collect();
        let count: usize = lines[1].split(' ').nth(1).unwrap().parse().unwrap();
        assert_eq!(count, 1 + 2 + 3 * 2);
        for (n, line) in lines[3..2 + count].iter().enumerate() {
            let off: usize = line[..10].parse().unwrap();
            let want = format!("{} 0 obj", n + 1);
            assert!(pdf[off..].starts_with(want.as_bytes()), "object {}", n + 1);
        }
    }

    #[test]
    fn page_size_from_pixels_and_dpi() {
        let a = fake_jpeg(1);
        let t = text(&write_pdf(&[page(&a, 0)]).unwrap());
        assert!(t.contains("/MediaBox [0 0 625.92 199.68]"), "{t}");
    }

    #[test]
    fn rotation_and_page_count() {
        let (a, b) = (fake_jpeg(1), fake_jpeg(2));
        let t = text(&write_pdf(&[page(&a, 0), page(&b, 90)]).unwrap());
        assert!(t.contains("/Count 2"));
        assert!(t.contains("/Rotate 90"));
        assert!(t.contains("/Rotate 0"));
    }

    #[test]
    fn jpegs_are_embedded_unchanged() {
        let (a, b) = (fake_jpeg(7), fake_jpeg(9));
        let pdf = write_pdf(&[page(&a, 0), page(&b, 180)]).unwrap();
        for j in [&a, &b] {
            assert!(pdf.windows(j.len()).any(|w| w == j.as_slice()));
        }
        assert!(text(&pdf).contains("/Filter /DCTDecode"));
    }

    #[test]
    fn errors() {
        assert_eq!(write_pdf(&[]), Err(PdfError::NoPages));
        let a = fake_jpeg(1);
        assert_eq!(write_pdf(&[page(&a, 45)]), Err(PdfError::BadRotation(45)));
        let z = PdfPage {
            dpi: 0,
            ..page(&a, 0)
        };
        assert_eq!(write_pdf(&[z]), Err(PdfError::BadSize));
    }

    #[test]
    fn without_text_there_is_no_font_and_no_text_object() {
        let a = fake_jpeg(1);
        let t = text(&write_pdf(&[page(&a, 0)]).unwrap());
        assert!(!t.contains("/Font"), "{t}");
        assert!(!t.contains("BT 3 Tr"), "{t}");
        // a page whose words are all unusable gets no layer either
        let lines = [TextLine {
            words: vec![
                word("", 10.0, 10.0, 50.0, 20.0),
                word("x", 1.0, 1.0, 0.0, 9.0),
            ],
        }];
        let p = PdfPage {
            text: &lines,
            ..page(&a, 0)
        };
        let t = text(&write_pdf(&[p]).unwrap());
        assert!(!t.contains("/Font"), "{t}");
    }

    #[test]
    fn words_become_invisible_text_scaled_from_pixels_to_points() {
        let a = fake_jpeg(1);
        // 300 dpi: 300 px are 72 pt; page 2608 x 832 px is 625.92 x 199.68 pt
        let lines = [TextLine {
            words: vec![
                word("Muster", 300.0, 100.0, 600.0, 50.0),
                word("Straße", 1000.0, 100.0, 650.0, 50.0),
            ],
        }];
        let p = PdfPage {
            text: &lines,
            ..page(&a, 0)
        };
        let pdf = write_pdf(&[p]).unwrap();
        let t = text(&pdf);
        assert!(
            t.contains("3 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"),
            "{t}"
        );
        assert!(t.contains("/Font << /F1 3 0 R >>"), "{t}");
        assert!(t.contains("BT 3 Tr"), "{t}");
        // no descender in the line: the box bottom (150 px = 36 pt) is the baseline, the box
        // height (12 pt) the ascender
        assert!(
            t.contains(&format!("/F1 {} Tf", num(12.0 * 1000.0 / 718.0))),
            "{t}"
        );
        let words = placed(&t);
        assert_eq!(words.len(), 2, "{t}");
        let (tz, x, y, s) = &words[0];
        assert_eq!((*x, *y, s.as_str()), (72.0, 199.68 - 36.0, "Muster "));
        // stretched to the box width: 600 px = 144 pt
        let size = 12.0 * 1000.0 / 718.0;
        let natural = width_of(b"Muster") * size / 1000.0;
        assert!((tz / 100.0 * natural - 144.0).abs() < 0.1, "{tz}");
        let (_, x, _, s) = &words[1];
        assert_eq!((*x, s.as_str()), (240.0, "Straße"));
        // not shown: the image draw is unchanged
        assert!(t.contains("q 625.92 0 0 199.68 0 0 cm /Im4 Do Q"), "{t}");
    }

    #[test]
    fn descenders_lower_the_baseline() {
        let a = fake_jpeg(1);
        let lines = [TextLine {
            words: vec![word("Gruppe", 0.0, 100.0, 300.0, 50.0)],
        }];
        let t = text(
            &write_pdf(&[PdfPage {
                text: &lines,
                ..page(&a, 0)
            }])
            .unwrap(),
        );
        let size = 12.0 * 1000.0 / (718.0 + 207.0);
        assert!(t.contains(&format!("/F1 {} Tf", num(size))), "{t}");
        let y = placed(&t)[0].2;
        assert!((y - (199.68 - 36.0 + size * 0.207)).abs() < 0.01, "{y}");
    }

    #[test]
    fn turned_pages_map_the_shown_view_back_onto_the_page() {
        let a = fake_jpeg(1);
        let lines = [TextLine {
            words: vec![word("Wort", 300.0, 300.0, 300.0, 60.0)],
        }];
        let with = |rotate| {
            text(
                &write_pdf(&[PdfPage {
                    text: &lines,
                    ..page(&a, rotate)
                }])
                .unwrap(),
            )
        };
        // page 625.92 x 199.68 pt; shown turned by 90 or 270 it is 199.68 x 625.92
        assert!(with(0).contains("q BT 3 Tr"));
        let t = with(90);
        assert!(t.contains("q 0 1 -1 0 625.92 0 cm BT 3 Tr"), "{t}");
        assert_eq!(placed(&t)[0].2, 625.92 - 86.4);
        let t = with(180);
        assert!(t.contains("q -1 0 0 -1 625.92 199.68 cm BT 3 Tr"), "{t}");
        assert_eq!(placed(&t)[0].2, 199.68 - 86.4);
        let t = with(270);
        assert!(t.contains("q 0 -1 1 0 0 199.68 cm BT 3 Tr"), "{t}");
        // through the matrix the word's left end at the baseline (72 pt from the left and 86.4 pt
        // from the top of the shown page) lands on the unturned page at (y, 199.68 - x): turned
        // by 270 the shown page's left edge is the page's top, its top the page's right edge
        let (_, x, y, _) = placed(&t)[0].clone();
        let (px, py) = (y, 199.68 - x);
        assert!((px - (625.92 - 86.4)).abs() < 0.01, "{px}");
        assert!((py - (199.68 - 72.0)).abs() < 0.01, "{py}");
    }

    #[test]
    fn xref_stays_right_with_text() {
        let (a, b) = (fake_jpeg(1), fake_jpeg(2));
        let lines = [TextLine {
            words: vec![word("Prüfung", 10.0, 10.0, 200.0, 40.0)],
        }];
        let pdf = write_pdf(&[
            PdfPage {
                text: &lines,
                ..page(&a, 90)
            },
            page(&b, 0),
        ])
        .unwrap();
        let t = text(&pdf);
        assert!(t.contains("/Kids [4 0 R 7 0 R] /Count 2"), "{t}");
        let xref = pdf.windows(6).rposition(|w| w == b"\nxref\n").unwrap() + 1;
        let table = text(&pdf[xref..]);
        let lines: Vec<&str> = table.lines().collect();
        let count: usize = lines[1].split(' ').nth(1).unwrap().parse().unwrap();
        assert_eq!(count, 1 + 3 + 3 * 2);
        for (n, line) in lines[3..2 + count].iter().enumerate() {
            let off: usize = line[..10].parse().unwrap();
            assert!(pdf[off..].starts_with(format!("{} 0 obj", n + 1).as_bytes()));
        }
        // the second page has no text, so no font in its resources
        assert_eq!(t.matches("/F1 3 0 R").count(), 1);
        // stream lengths are right
        for part in t.split("<< /Length ").skip(1) {
            let (len, rest) = part.split_once(" >>\nstream\n").unwrap();
            if let Ok(len) = len.parse::<usize>() {
                assert!(rest.as_bytes()[len..].starts_with(b"\nendstream"));
            }
        }
    }

    #[test]
    fn text_is_encoded_in_winansi() {
        assert_eq!(winansi("Größe"), b"Gr\xf6\xdfe");
        assert_eq!(winansi("ÄÖÜäöü"), b"\xc4\xd6\xdc\xe4\xf6\xfc");
        assert_eq!(winansi("„Zitat“ – 5 €"), b"\x84Zitat\x93 \x96 5 \x80");
        assert_eq!(winansi("Łódź Škoda œ"), b"L\xf3dz \x8akoda \x9c");
        assert_eq!(winansi("ﬁnden"), b"finden");
        assert_eq!(winansi("a\u{2212}b"), b"a-b");
        assert_eq!(winansi("日本"), b"??");
        assert_eq!(LATIN_EXT_A.len(), 0x80);
        assert_eq!(winansi("ĞğİıŞş"), b"GgIiSs");
        assert_eq!(winansi("Ůů Űű ſ"), b"Uu Uu s");
    }

    #[test]
    fn colour_space_follows_the_jpeg() {
        let img = image::RgbImage::from_pixel(16, 8, image::Rgb([200, 20, 20]));
        let mut colour = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut colour, 90)
            .encode_image(&img)
            .unwrap();
        let gray = crate::page::gray_jpeg(&colour).unwrap();
        let t = text(&write_pdf(&[page(&gray, 0), page(&colour, 0)]).unwrap());
        assert_eq!(t.matches("/ColorSpace /DeviceGray").count(), 1, "{t}");
        assert_eq!(t.matches("/ColorSpace /DeviceRGB").count(), 1, "{t}");
        // stub data without a frame header stays RGB
        let t = text(&write_pdf(&[page(&fake_jpeg(1), 0)]).unwrap());
        assert!(t.contains("/ColorSpace /DeviceRGB"));
    }
}
