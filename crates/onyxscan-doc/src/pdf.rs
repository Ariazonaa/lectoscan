//! A minimal PDF writer: each page is one JPEG, embedded unchanged (DCTDecode), or a black and
//! white page as CCITT Group 4 (CCITTFaxDecode, see [`crate::tone`]), optionally with the
//! recognised text as an invisible layer on top (text render mode 3), so the PDF can be searched
//! and its text copied.
//!
//! The text uses the standard font Helvetica with WinAnsiEncoding (nothing embedded; covers
//! German). Each word is placed at its box and stretched horizontally to the box width, so a
//! selection covers the word on the image. The words are measured on the page as shown (turned
//! by `/Rotate`); a transformation in front of the text maps that view back onto the unturned
//! page, so the viewer turns image and text alike.
//!
//! Without a password the file is PDF/A-2b (ISO 19005-2, level B): a file ID in the trailer, an
//! sRGB output intent for the device colour spaces of the JPEGs, and XMP metadata matching the
//! document information dictionary. The font needs no embedding because it is only used
//! invisibly (rule 6.2.11.4.1). PDF/A forbids encryption, so a file with a password (see
//! [`Protection`]) is a plain PDF 1.7 with AES-256 instead.

use sha2::{Digest, Sha256};

use crate::ocr::{TextLine, TextWord};
use crate::pdf_crypt::{Crypt, Random, hex};

/// The output intent's profile: sRGB IEC61966-2.1 in 456 bytes, `sRGB-v2-micro.icc` from
/// Compact-ICC-Profiles by saucecontrol (CC0 1.0, public domain;
/// <https://github.com/saucecontrol/Compact-ICC-Profiles>; see `THIRD_PARTY_NOTICES.md`).
const SRGB_ICC: &[u8] = include_bytes!("../assets/sRGB-v2-micro.icc");

/// One page: a JPEG from the scanner with its size, resolution and the rotation chosen by the user.
#[derive(Debug, Clone, Copy)]
pub struct PdfPage<'a> {
    /// The JPEG data (embedded as is).
    pub jpeg: &'a [u8],
    /// The page in black and white: CCITT Group 4 data of `width` × `height` pixels (see
    /// [`crate::tone::ccitt_g4`]), embedded instead of the JPEG.
    pub ccitt: Option<&'a [u8]>,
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

/// How the file is protected. PDF/A forbids encryption, so it is one or the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection<'a> {
    /// PDF/A-2b for long-term archiving, readable by anyone.
    Archive,
    /// Encrypted with AES-256; opening needs this password. Every permission is granted.
    Password(&'a str),
}

/// A point in time for the metadata: local date and time and its offset from UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfDate {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    /// Minutes east of UTC (Germany: 60 in winter, 120 in summer).
    pub offset_minutes: i16,
}

impl PdfDate {
    /// Now, in UTC.
    pub fn now_utc() -> PdfDate {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        PdfDate::from_unix(secs)
    }

    /// `secs` seconds after 1970-01-01 00:00 UTC, in UTC.
    pub fn from_unix(secs: u64) -> PdfDate {
        let days = (secs / 86_400) as i64;
        let rest = secs % 86_400;
        // days to civil date (Howard Hinnant's algorithm)
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        PdfDate {
            year: year.clamp(0, 9999) as u16,
            month: month as u8,
            day: day as u8,
            hour: (rest / 3600) as u8,
            minute: (rest / 60 % 60) as u8,
            second: (rest % 60) as u8,
            offset_minutes: 0,
        }
    }

    /// Sign, hours and minutes of the offset.
    fn offset(&self) -> (char, u16, u16) {
        let sign = if self.offset_minutes < 0 { '-' } else { '+' };
        let m = self.offset_minutes.unsigned_abs();
        (sign, m / 60, m % 60)
    }

    /// As a PDF date string's content: `D:20261214093000+01'00'`.
    fn pdf(&self) -> String {
        let (sign, oh, om) = self.offset();
        format!(
            "D:{:04}{:02}{:02}{:02}{:02}{:02}{sign}{oh:02}'{om:02}'",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// As XMP writes dates: `2026-12-14T09:30:00+01:00`.
    fn xmp(&self) -> String {
        let (sign, oh, om) = self.offset();
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{oh:02}:{om:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

/// What the file says about itself (document information and XMP metadata).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfMeta {
    /// Title; empty: none.
    pub title: String,
    /// When the document was made (the scan or save time).
    pub created: PdfDate,
    /// The program that made the document (`/Creator`, `xmp:CreatorTool`).
    pub creator: String,
    /// The program that wrote the PDF (`/Producer`, `pdf:Producer`).
    pub producer: String,
}

impl Default for PdfMeta {
    fn default() -> Self {
        let name = format!("Onyxscan {}", env!("CARGO_PKG_VERSION"));
        PdfMeta {
            title: String::new(),
            created: PdfDate::now_utc(),
            creator: name.clone(),
            producer: name,
        }
    }
}

/// Why no PDF could be written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PdfError {
    /// Nothing to write.
    #[error("no pages")]
    NoPages,
    /// Rotation other than 0, 90, 180, 270.
    #[error("invalid rotation {0}")]
    BadRotation(u16),
    /// Width, height or dpi is zero.
    #[error("invalid page size")]
    BadSize,
    /// A password was asked for but is empty.
    #[error("empty password")]
    EmptyPassword,
    /// The system gave no random numbers for the encryption.
    #[error("no random numbers from the system")]
    NoRandom,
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

/// Collects objects and remembers where each one starts; encrypts streams and strings when the
/// file has a password.
struct Writer {
    out: Vec<u8>,
    offsets: Vec<usize>,
    crypt: Option<Crypt>,
}

impl Writer {
    fn object(&mut self, body: &[u8]) {
        self.offsets.push(self.out.len());
        self.out
            .extend_from_slice(format!("{} 0 obj\n", self.offsets.len()).as_bytes());
        self.out.extend_from_slice(body);
        self.out.extend_from_slice(b"\nendobj\n");
    }

    /// A stream object `<< {keys}/Length n >>` with `data` (encrypted with a password).
    fn stream(&mut self, keys: &str, data: &[u8]) {
        let data = match &mut self.crypt {
            Some(c) => c.encrypt(data),
            None => data.to_vec(),
        };
        let mut body = format!("<< {keys}/Length {} >>\nstream\n", data.len()).into_bytes();
        body.extend_from_slice(&data);
        body.extend_from_slice(b"\nendstream");
        self.object(&body);
    }

    /// `text` as a PDF text string: printable ASCII as a literal string, anything else in
    /// UTF-16BE with byte order mark; hex and encrypted with a password.
    fn text(&mut self, text: &str) -> String {
        let ascii = text.bytes().all(|b| (0x20..0x7f).contains(&b));
        let bytes: Vec<u8> = if ascii {
            text.as_bytes().to_vec()
        } else {
            let mut b = vec![0xfe, 0xff];
            b.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
            b
        };
        match &mut self.crypt {
            Some(c) => format!("<{}>", hex(&c.encrypt(&bytes))),
            None if ascii => {
                let mut s = String::from("(");
                for c in text.chars() {
                    if matches!(c, '(' | ')' | '\\') {
                        s.push('\\');
                    }
                    s.push(c);
                }
                s.push(')');
                s
            }
            None => format!("<{}>", hex(&bytes)),
        }
    }
}

/// Writes a PDF/A-2b with one page per JPEG and default metadata (no title, made now). See
/// [`write_pdf_with`].
pub fn write_pdf(pages: &[PdfPage]) -> Result<Vec<u8>, PdfError> {
    write_pdf_with(pages, &PdfMeta::default(), Protection::Archive)
}

/// Writes a PDF with one page per JPEG, as PDF/A-2b or with a password. Object numbers: 1
/// catalog, 2 page tree, 3 the font if any page has text, then per page three objects (page,
/// content stream, image), then the document information, and the XMP metadata and the output
/// intent's profile (PDF/A) or the encryption dictionary (password).
pub fn write_pdf_with(
    pages: &[PdfPage],
    meta: &PdfMeta,
    protection: Protection,
) -> Result<Vec<u8>, PdfError> {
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
    let (crypt, encrypt_dict) = match protection {
        Protection::Archive => (None, None),
        Protection::Password("") => return Err(PdfError::EmptyPassword),
        Protection::Password(pw) => {
            let random = Random::from_system().ok_or(PdfError::NoRandom)?;
            let (c, dict) = Crypt::new(pw, &random);
            (Some(c), Some(dict))
        }
    };
    let mut w = Writer {
        // PDF 1.7 (PDF/A-2 is based on it); the binary comment line marks the file as binary
        // for transfer tools and is required by PDF/A
        out: b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec(),
        offsets: Vec::new(),
        crypt,
    };
    let layers: Vec<String> = pages.iter().map(text_layer).collect();
    let font = layers.iter().any(|l| !l.is_empty());
    let first = if font { 4 } else { 3 };
    let after_pages = first + 3 * pages.len();
    let (info_no, extra_no) = (after_pages, after_pages + 1);
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", first + 3 * i))
        .collect();
    let catalog = if encrypt_dict.is_some() {
        // AES-256 with revision 6 is Adobe's extension level 8 to PDF 1.7
        "<< /Type /Catalog /Pages 2 0 R \
         /Extensions << /ADBE << /BaseVersion /1.7 /ExtensionLevel 8 >> >> >>"
            .to_owned()
    } else {
        format!(
            "<< /Type /Catalog /Pages 2 0 R /Metadata {extra_no} 0 R \
             /OutputIntents [<< /Type /OutputIntent /S /GTS_PDFA1 \
             /OutputConditionIdentifier (sRGB IEC61966-2.1) /Info (sRGB IEC61966-2.1) \
             /RegistryName (http://www.color.org) /DestOutputProfile {} 0 R >>] >>",
            extra_no + 1
        )
    };
    w.object(catalog.as_bytes());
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
        w.stream("", draw.as_bytes());
        match p.ccitt {
            // 1 bit per pixel; CCITT black runs decode to 0, which /DeviceGray shows black (the
            // default /BlackIs1 false)
            Some(fax) => w.stream(
                &format!(
                    "/Type /XObject /Subtype /Image /Width {w} /Height {h} \
                     /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /CCITTFaxDecode \
                     /DecodeParms << /K -1 /Columns {w} /Rows {h} >> ",
                    w = p.width,
                    h = p.height,
                ),
                fax,
            ),
            None => w.stream(
                &format!(
                    "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {} \
                     /BitsPerComponent 8 /Filter /DCTDecode ",
                    p.width,
                    p.height,
                    color_space(p.jpeg)
                ),
                p.jpeg,
            ),
        }
    }
    // the document information; with PDF/A the XMP below says the same
    let title = clean_title(&meta.title);
    let mut info = String::from("<<");
    if !title.is_empty() {
        info.push_str(&format!(" /Title {}", w.text(&title)));
    }
    let date = meta.created.pdf();
    info.push_str(&format!(
        " /Creator {} /Producer {} /CreationDate {} /ModDate {} >>",
        w.text(&meta.creator),
        w.text(&meta.producer),
        w.text(&date),
        w.text(&date)
    ));
    w.object(info.as_bytes());
    match &encrypt_dict {
        Some(dict) => {
            // the encryption dictionary itself is never encrypted
            w.object(dict.as_bytes());
        }
        None => {
            // XMP and profile are not encrypted here anyway (there is no password)
            let xmp = xmp(&title, meta);
            w.stream("/Type /Metadata /Subtype /XML ", xmp.as_bytes());
            w.stream("/N 3 ", SRGB_ICC);
        }
    }
    let xref = w.out.len();
    let count = w.offsets.len() + 1;
    w.out
        .extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
    for off in &w.offsets {
        w.out
            .extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    let id = hex(&file_id(&w.out));
    let encrypt = if encrypt_dict.is_some() {
        format!(" /Encrypt {extra_no} 0 R")
    } else {
        String::new()
    };
    w.out.extend_from_slice(
        format!(
            "trailer\n<< /Size {count} /Root 1 0 R /Info {info_no} 0 R{encrypt} \
             /ID [<{id}> <{id}>] >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .as_bytes(),
    );
    Ok(w.out)
}

/// 16 bytes that identify the file: a hash of its content and the time it was written.
fn file_id(content: &[u8]) -> [u8; 16] {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let hash = Sha256::new()
        .chain_update(content)
        .chain_update(nanos.to_be_bytes())
        .finalize();
    let mut id = [0u8; 16];
    id.copy_from_slice(&hash[..16]);
    id
}

/// The title without control characters (they have no place in a title and XML 1.0 forbids
/// most of them), trimmed.
fn clean_title(title: &str) -> String {
    title
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

/// `text` for XML content.
fn xml(text: &str) -> String {
    let mut s = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            c if c.is_control() => {}
            c => s.push(c),
        }
    }
    s
}

/// The XMP metadata packet for PDF/A-2b: the same title, dates and programs as the document
/// information dictionary (PDF/A rule 6.6.3), plus the PDF/A identification.
fn xmp(title: &str, meta: &PdfMeta) -> String {
    let date = meta.created.xmp();
    let title = if title.is_empty() {
        String::new()
    } else {
        format!(
            "   <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>\n",
            xml(title)
        )
    };
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n \
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
         <rdf:Description rdf:about=\"\"\n    \
         xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"\n    \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n    \
         xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n    \
         xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\">\n   \
         <pdfaid:part>2</pdfaid:part>\n   \
         <pdfaid:conformance>B</pdfaid:conformance>\n   \
         <dc:format>application/pdf</dc:format>\n\
         {title}   \
         <xmp:CreateDate>{date}</xmp:CreateDate>\n   \
         <xmp:ModifyDate>{date}</xmp:ModifyDate>\n   \
         <xmp:CreatorTool>{}</xmp:CreatorTool>\n   \
         <pdf:Producer>{}</pdf:Producer>\n  \
         </rdf:Description>\n \
         </rdf:RDF>\n\
         </x:xmpmeta>\n\
         <?xpacket end=\"w\"?>",
        xml(&meta.creator),
        xml(&meta.producer)
    )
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
            ccitt: None,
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
        // catalog and page tree, three objects per page, information, XMP and profile
        assert_eq!(count, 1 + 2 + 3 * 2 + 3);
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
        assert_eq!(count, 1 + 3 + 3 * 2 + 3);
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

    /// The objects of `pdf` by number (index 0 is object 1), found through the cross-reference
    /// table: the text before `stream` (or the whole body) and the stream data, if any. Also
    /// checks that every offset points at its object and every stream length is right.
    fn objects(pdf: &[u8]) -> Vec<(String, Option<Vec<u8>>)> {
        let at = pdf.windows(10).rposition(|w| w == b"startxref\n").unwrap() + 10;
        let xref: usize = text(&pdf[at..]).lines().next().unwrap().parse().unwrap();
        assert!(pdf[xref..].starts_with(b"xref\n"));
        let table = text(&pdf[xref..]);
        let lines: Vec<&str> = table.lines().collect();
        let count: usize = lines[1].split(' ').nth(1).unwrap().parse().unwrap();
        lines[3..2 + count]
            .iter()
            .enumerate()
            .map(|(n, line)| {
                let off: usize = line[..10].parse().unwrap();
                let head = format!("{} 0 obj\n", n + 1);
                assert!(pdf[off..].starts_with(head.as_bytes()), "object {}", n + 1);
                let body = &pdf[off + head.len()..];
                let end = body.windows(7).position(|w| w == b"\nendobj").unwrap();
                let body = &body[..end];
                match body.windows(8).position(|w| w == b"\nstream\n") {
                    None => (text(body), None),
                    Some(i) => {
                        let dict = text(&body[..i]);
                        let len: usize = dict
                            .rsplit("/Length ")
                            .next()
                            .unwrap()
                            .split(' ')
                            .next()
                            .unwrap()
                            .parse()
                            .unwrap();
                        let data = &body[i + 8..];
                        assert_eq!(&data[len..], b"\nendstream", "length of object {}", n + 1);
                        (dict, Some(data[..len].to_vec()))
                    }
                }
            })
            .collect()
    }

    /// The trailer dictionary's text.
    fn trailer(pdf: &[u8]) -> String {
        let at = pdf.windows(8).rposition(|w| w == b"trailer\n").unwrap();
        text(&pdf[at..])
    }

    /// The object number after `key` in `dict` (`/Key 12 0 R`).
    fn reference(dict: &str, key: &str) -> usize {
        let at = dict.find(&format!("{key} ")).unwrap() + key.len() + 1;
        dict[at..].split(' ').next().unwrap().parse().unwrap()
    }

    /// The `/ID` array's two hex strings.
    fn ids(trailer: &str) -> (String, String) {
        let at = trailer.find("/ID [<").unwrap() + 6;
        let rest = &trailer[at..];
        let (a, rest) = rest.split_once("> <").unwrap();
        let (b, _) = rest.split_once(">]").unwrap();
        (a.to_owned(), b.to_owned())
    }

    fn meta() -> PdfMeta {
        PdfMeta {
            title: "Rechnung März".into(),
            created: PdfDate {
                year: 2026,
                month: 12,
                day: 14,
                hour: 9,
                minute: 30,
                second: 5,
                offset_minutes: 60,
            },
            creator: "Onyxscan 9.9 (test)".into(),
            producer: "Onyxscan 9.9".into(),
        }
    }

    /// A text string of the document information as text (literal ASCII or UTF-16BE hex).
    fn decode_text(bytes: &[u8]) -> String {
        if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
            let units: Vec<u16> = rest
                .chunks(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16(&units).unwrap()
        } else {
            text(bytes)
        }
    }

    /// The value of `/Key <hex>` in `dict`, as bytes.
    fn hex_value(dict: &str, key: &str) -> Vec<u8> {
        let at = dict.find(&format!("/{key} <")).unwrap() + key.len() + 3;
        let end = at + dict[at..].find('>').unwrap();
        crate::pdf_crypt::tests::unhex(&dict[at..end])
    }

    #[test]
    fn without_a_password_the_file_is_pdf_a_2b() {
        let a = fake_jpeg(1);
        let lines = [TextLine {
            words: vec![word("Prüfung", 10.0, 10.0, 200.0, 40.0)],
        }];
        let p = PdfPage {
            text: &lines,
            ..page(&a, 90)
        };
        let pdf = write_pdf_with(&[p], &meta(), Protection::Archive).unwrap();
        // header: version and a comment line with four bytes above 127
        assert!(pdf.starts_with(b"%PDF-1.7\n%"));
        assert!(pdf[10..14].iter().all(|b| *b > 127));
        assert!(pdf[14] == b'\n');
        let objs = objects(&pdf);
        let tr = trailer(&pdf);
        assert!(!tr.contains("/Encrypt"), "{tr}");
        // two IDs of 16 bytes, the same in a new file
        let (id1, id2) = ids(&tr);
        assert_eq!(id1.len(), 32);
        assert_eq!(id1, id2);
        assert_eq!(reference(&tr, "/Root"), 1);
        let catalog = &objs[0].0;
        // the output intent with its sRGB profile
        assert!(
            catalog.contains("/OutputIntents [<< /Type /OutputIntent /S /GTS_PDFA1 "),
            "{catalog}"
        );
        assert!(
            catalog.contains("/OutputConditionIdentifier (sRGB IEC61966-2.1)"),
            "{catalog}"
        );
        let (dict, data) = &objs[reference(catalog, "/DestOutputProfile") - 1];
        assert!(dict.starts_with("<< /N 3 /Length 456 >>"), "{dict}");
        assert_eq!(data.as_deref(), Some(SRGB_ICC));
        assert_eq!(&SRGB_ICC[36..40], b"acsp", "an ICC profile");
        assert_eq!(&SRGB_ICC[16..20], b"RGB ", "for RGB");
        // the XMP metadata, not compressed
        let (dict, data) = &objs[reference(catalog, "/Metadata") - 1];
        assert!(
            dict.starts_with("<< /Type /Metadata /Subtype /XML /Length "),
            "{dict}"
        );
        assert!(!dict.contains("/Filter"), "{dict}");
        let xmp = String::from_utf8(data.clone().unwrap()).unwrap();
        assert!(xmp.starts_with("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>"));
        assert!(xmp.ends_with("<?xpacket end=\"w\"?>"));
        for want in [
            "<pdfaid:part>2</pdfaid:part>",
            "<pdfaid:conformance>B</pdfaid:conformance>",
            "<rdf:li xml:lang=\"x-default\">Rechnung März</rdf:li>",
            "<xmp:CreateDate>2026-12-14T09:30:05+01:00</xmp:CreateDate>",
            "<xmp:ModifyDate>2026-12-14T09:30:05+01:00</xmp:ModifyDate>",
            "<xmp:CreatorTool>Onyxscan 9.9 (test)</xmp:CreatorTool>",
            "<pdf:Producer>Onyxscan 9.9</pdf:Producer>",
        ] {
            assert!(xmp.contains(want), "{want} in {xmp}");
        }
        // the document information says the same
        let info = &objs[reference(&tr, "/Info") - 1].0;
        assert_eq!(decode_text(&hex_value(info, "Title")), "Rechnung März");
        assert!(
            info.contains("/Creator (Onyxscan 9.9 \\(test\\))"),
            "{info}"
        );
        assert!(info.contains("/Producer (Onyxscan 9.9)"), "{info}");
        assert!(
            info.contains("/CreationDate (D:20261214093005+01'00')"),
            "{info}"
        );
        assert!(
            info.contains("/ModDate (D:20261214093005+01'00')"),
            "{info}"
        );
        // the font is only used invisibly (allowed without embedding)
        let t = text(&pdf);
        assert!(t.contains("BT 3 Tr"));
        assert_eq!(t.matches(" Tr").count(), 1, "no other render mode");
    }

    #[test]
    fn no_title_means_no_title_entries() {
        let a = fake_jpeg(1);
        let m = PdfMeta {
            title: " \u{7} ".into(),
            ..meta()
        };
        let t = text(&write_pdf_with(&[page(&a, 0)], &m, Protection::Archive).unwrap());
        assert!(!t.contains("/Title"), "{t}");
        assert!(!t.contains("dc:title"), "{t}");
    }

    #[test]
    fn titles_are_escaped_for_pdf_and_xml() {
        let a = fake_jpeg(1);
        let m = PdfMeta {
            title: "Brief (Kopie) a\\b <1> & 2".into(),
            ..meta()
        };
        let t = text(&write_pdf_with(&[page(&a, 0)], &m, Protection::Archive).unwrap());
        assert!(
            t.contains("/Title (Brief \\(Kopie\\) a\\\\b <1> & 2)"),
            "{t}"
        );
        assert!(
            t.contains(">Brief (Kopie) a\\b &lt;1&gt; &amp; 2</rdf:li>"),
            "{t}"
        );
    }

    #[test]
    fn different_files_get_different_ids() {
        let (a, b) = (fake_jpeg(1), fake_jpeg(2));
        let one = ids(&trailer(&write_pdf(&[page(&a, 0)]).unwrap())).0;
        let two = ids(&trailer(&write_pdf(&[page(&b, 0)]).unwrap())).0;
        assert_ne!(one, two);
    }

    #[test]
    fn with_a_password_everything_is_encrypted_and_nothing_claims_pdf_a() {
        let img = image::RgbImage::from_pixel(16, 8, image::Rgb([200, 20, 20]));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(&img)
            .unwrap();
        let lines = [TextLine {
            words: vec![word("Kontoauszug", 10.0, 10.0, 200.0, 40.0)],
        }];
        let p = PdfPage {
            text: &lines,
            ..page(&jpeg, 0)
        };
        let pdf = write_pdf_with(&[p], &meta(), Protection::Password("Geheim 123")).unwrap();
        let t = text(&pdf);
        for absent in [
            "/Metadata",
            "/OutputIntents",
            "pdfaid",
            "GTS_PDFA1",
            "Kontoauszug",
        ] {
            assert!(!t.contains(absent), "{absent}");
        }
        assert!(
            !pdf.windows(jpeg.len()).any(|w| w == jpeg.as_slice()),
            "image in clear"
        );
        let objs = objects(&pdf);
        let tr = trailer(&pdf);
        let (id1, id2) = ids(&tr);
        assert_eq!((id1.len(), id1 == id2), (32, true));
        let enc = &objs[reference(&tr, "/Encrypt") - 1].0;
        assert!(enc.contains("/Filter /Standard /V 5 /R 6"), "{enc}");
        assert!(objs[0].0.contains("/ExtensionLevel 8"), "{}", objs[0].0);
        // the password opens it, another does not
        assert!(crate::pdf_crypt::tests::file_key(enc, "falsch").is_none());
        let key = crate::pdf_crypt::tests::file_key(enc, "Geheim 123").unwrap();
        let open = |data: &[u8]| crate::pdf_crypt::tests::decrypt(&key, data);
        // object 4 is the page, 5 its content, 6 its image
        let content = open(objs[4].1.as_ref().unwrap());
        let content = text(&content);
        assert!(
            content.starts_with("q 625.92 0 0 199.68 0 0 cm /Im4 Do Q\nq BT 3 Tr"),
            "{content}"
        );
        let hex: String = b"Kontoauszug".iter().map(|b| format!("{b:02X}")).collect();
        assert!(content.contains(&hex), "{content}");
        assert!(objs[5].0.contains("/Filter /DCTDecode"), "{}", objs[5].0);
        assert_eq!(open(objs[5].1.as_ref().unwrap()), jpeg);
        // the strings of the document information too
        let info = &objs[reference(&tr, "/Info") - 1].0;
        assert_eq!(
            decode_text(&open(&hex_value(info, "Title"))),
            "Rechnung März"
        );
        assert_eq!(
            decode_text(&open(&hex_value(info, "CreationDate"))),
            "D:20261214093005+01'00'"
        );
        assert_eq!(
            decode_text(&open(&hex_value(info, "Producer"))),
            "Onyxscan 9.9"
        );
    }

    /// A made-up black and white page: a frame and a few bars of "text".
    fn bilevel_page() -> crate::tone::Bilevel {
        let (w, h) = (301, 157);
        let mut b = crate::tone::Bilevel::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let frame = x < 3 || y < 3 || x >= w - 3 || y >= h - 3;
                let bar = (y / 9) % 3 == 1 && (20..280).contains(&x) && x % 13 != 0;
                if frame || bar {
                    b.set_black(x, y);
                }
            }
        }
        b
    }

    #[test]
    fn a_black_and_white_page_is_embedded_as_ccitt_group_4() {
        let b = bilevel_page();
        let fax = crate::tone::ccitt_g4(&b);
        let a = fake_jpeg(1);
        let colour = page(&a, 0);
        let bw = PdfPage {
            ccitt: Some(&fax),
            width: b.width,
            height: b.height,
            ..page(&a, 90)
        };
        let pdf = write_pdf(&[colour, bw]).unwrap();
        let objs = objects(&pdf);
        // objects: 1 catalog, 2 pages, 3-5 the colour page, 6-8 the black and white one
        assert!(objs[4].0.contains("/Filter /DCTDecode"), "{}", objs[4].0);
        let dict = &objs[7].0;
        for want in [
            "/Width 301 /Height 157",
            "/ColorSpace /DeviceGray /BitsPerComponent 1",
            "/Filter /CCITTFaxDecode",
            "/DecodeParms << /K -1 /Columns 301 /Rows 157 >>",
        ] {
            assert!(dict.contains(want), "{want}: {dict}");
        }
        // black is the default: 0 bits black, no inverted decode
        assert!(
            !dict.contains("/BlackIs1") && !dict.contains("/Decode "),
            "{dict}"
        );
        assert!(objs[5].0.contains("/Rotate 90"), "{}", objs[5].0);
        let data = objs[7].1.as_ref().unwrap();
        assert_eq!(data, &fax);
        assert_eq!(crate::tone::decode_g4(data, 301, 157), Some(b));
        // PDF/A all the same: the grey image needs no colour space of its own
        assert!(text(&pdf).contains("/GTS_PDFA1"));
    }

    #[test]
    fn a_black_and_white_page_is_encrypted_with_a_password() {
        let b = bilevel_page();
        let fax = crate::tone::ccitt_g4(&b);
        let a = fake_jpeg(1);
        let p = PdfPage {
            ccitt: Some(&fax),
            width: b.width,
            height: b.height,
            ..page(&a, 0)
        };
        let pdf = write_pdf_with(&[p], &meta(), Protection::Password("Probe 4711")).unwrap();
        assert!(!pdf.windows(fax.len()).any(|w| w == fax.as_slice()));
        let objs = objects(&pdf);
        let enc = &objs[reference(&trailer(&pdf), "/Encrypt") - 1].0;
        let key = crate::pdf_crypt::tests::file_key(enc, "Probe 4711").unwrap();
        // object 3 is the page, 4 its content, 5 its image
        assert!(
            objs[4].0.contains("/Filter /CCITTFaxDecode"),
            "{}",
            objs[4].0
        );
        let open = crate::pdf_crypt::tests::decrypt(&key, objs[4].1.as_ref().unwrap());
        assert_eq!(crate::tone::decode_g4(&open, 301, 157), Some(b));
    }

    #[test]
    fn an_empty_password_is_refused() {
        let a = fake_jpeg(1);
        assert_eq!(
            write_pdf_with(&[page(&a, 0)], &meta(), Protection::Password("")),
            Err(PdfError::EmptyPassword)
        );
    }

    #[test]
    fn dates_in_both_forms() {
        let d = meta().created;
        assert_eq!(d.pdf(), "D:20261214093005+01'00'");
        assert_eq!(d.xmp(), "2026-12-14T09:30:05+01:00");
        let west = PdfDate {
            offset_minutes: -210,
            ..d
        };
        assert_eq!(west.pdf(), "D:20261214093005-03'30'");
        assert_eq!(west.xmp(), "2026-12-14T09:30:05-03:30");
        let utc = |secs| {
            let d = PdfDate::from_unix(secs);
            (
                d.year,
                d.month,
                d.day,
                d.hour,
                d.minute,
                d.second,
                d.offset_minutes,
            )
        };
        assert_eq!(utc(0), (1970, 1, 1, 0, 0, 0, 0));
        assert_eq!(utc(1_797_240_605), (2026, 12, 14, 9, 30, 5, 0));
        assert_eq!(utc(1_709_251_199), (2024, 2, 29, 23, 59, 59, 0));
        assert_eq!(utc(951_868_800), (2000, 3, 1, 0, 0, 0, 0));
        assert!(PdfDate::now_utc().year >= 2026);
    }
}
