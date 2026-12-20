//! A minimal PDF writer: each page is one JPEG, embedded unchanged (DCTDecode), or a black and
//! white page as CCITT Group 4 (CCITTFaxDecode, see [`crate::tone`]), or a page with high
//! compression as three layers (a background JPEG, then a foreground JPEG with a CCITT Group 4
//! mask as its soft mask, see [`crate::mrc`]), optionally with the recognised text as an invisible
//! layer on top (text render mode 3), so the PDF can be searched and its text copied.
//!
//! The text uses a tiny embedded font without visible glyphs (see `glyphless.rs`), the way
//! Tesseract and OCRmyPDF write their text layers: a Type0 font with Identity-H, where each
//! distinct character of the document gets its own two-byte code, every code is drawn with the
//! same invisible glyph, and a ToUnicode map gives each code its character back. So any script
//! (ł, ő, Greek, Cyrillic, …) can be searched and copied. Each word is placed at its box and
//! stretched horizontally to the box width, so a selection covers the word on the image. The
//! words are measured on the page as shown (turned by `/Rotate`); a transformation in front of
//! the text maps that view back onto the unturned page, so the viewer turns image and text alike.
//!
//! Without a password the file is PDF/A-2u (ISO 19005-2, level U: level B, and every character
//! maps to Unicode): a file ID in the trailer, an output intent for the device colour spaces of
//! the images (sRGB, or a grey profile with the sRGB tone curve when every page is grey or black
//! and white, see [`output_intent`]), the font embedded with a ToUnicode map, and XMP metadata
//! matching the document
//! information dictionary. PDF/A forbids encryption, so a file with a password (see
//! [`Protection`]) is a plain PDF 1.7 with AES-256 instead.

use std::collections::HashMap;

use sha2::{Digest, Sha256};

use crate::glyphless;
use crate::mrc::{Filter, Layer, Mrc};
use crate::ocr::{TextLine, TextWord};
use crate::pdf_crypt::{Crypt, Random, hex};

/// The output intent's profile: sRGB IEC61966-2.1 in 456 bytes, `sRGB-v2-micro.icc` from
/// Compact-ICC-Profiles by saucecontrol (CC0 1.0, public domain;
/// <https://github.com/saucecontrol/Compact-ICC-Profiles>; see `THIRD_PARTY_NOTICES.md`).
const SRGB_ICC: &[u8] = include_bytes!("../assets/sRGB-v2-micro.icc");

/// The output intent's profile for a document of grey and black and white pages only: sGrey (the
/// sRGB tone curve and white point, for one channel) in 336 bytes, `sGrey-v2-micro.icc` from the
/// same Compact-ICC-Profiles (CC0 1.0; see `THIRD_PARTY_NOTICES.md`). The grey pages are made
/// from the scanner's sRGB JPEGs, so their values follow the sRGB curve.
const SGREY_ICC: &[u8] = include_bytes!("../assets/sGrey-v2-micro.icc");

/// Whether a page draws only grey: a grey JPEG, black and white (CCITT), or layers that are all
/// grey (the mask is black and white anyway).
fn page_is_grey(p: &PdfPage) -> bool {
    match (p.mrc, p.ccitt) {
        (Some(m), _) => m.background.grey && m.foreground.grey,
        (None, Some(_)) => true,
        (None, None) => color_space(p.jpeg) == "/DeviceGray",
    }
}

/// The PDF/A output intent for `pages`: its condition (identifier and info), its profile and the
/// profile's number of channels. Grey when every page is grey or black and white, sRGB as soon as
/// one page has colour (PDF/A allows `DeviceRGB` only with an RGB output intent, `DeviceGray`
/// with any).
fn output_intent(pages: &[PdfPage]) -> (&'static str, &'static [u8], u8) {
    if pages.iter().all(page_is_grey) {
        ("sGrey (sRGB tone curve)", SGREY_ICC, 1)
    } else {
        ("sRGB IEC61966-2.1", SRGB_ICC, 3)
    }
}

/// One page: a JPEG from the scanner with its size, resolution and the rotation chosen by the user.
#[derive(Debug, Clone, Copy)]
pub struct PdfPage<'a> {
    /// The JPEG data (embedded as is).
    pub jpeg: &'a [u8],
    /// The page in black and white: CCITT Group 4 data of `width` × `height` pixels (see
    /// [`crate::tone::ccitt_g4`]), embedded instead of the JPEG.
    pub ccitt: Option<&'a [u8]>,
    /// The page as three layers (see [`crate::mrc`]), embedded instead of the JPEG.
    pub mrc: Option<&'a Mrc>,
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
    /// PDF/A-2u for long-term archiving, readable by anyone.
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

/// What the file says about itself (document information and XMP metadata, always the same).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfMeta {
    /// Title (`/Title`, `dc:title`); empty: none.
    pub title: String,
    /// Author (`/Author`, `dc:creator`), such as the letter's sender; empty: none.
    pub author: String,
    /// Subject (`/Subject`, `dc:description`), such as the subject line; empty: none.
    pub subject: String,
    /// Keywords (`/Keywords` and `pdf:Keywords` joined by commas, each in `dc:subject`); empty
    /// ones are left out.
    pub keywords: Vec<String>,
    /// When the document was made (the scan time).
    pub created: PdfDate,
    /// When the file was written (`/ModDate`, `xmp:ModifyDate`); `None`: as `created`.
    pub modified: Option<PdfDate>,
    /// The date the document itself bears (year, month, day), in the XMP as
    /// `lectoscan:docdate` (see [`XMP_NAMESPACE`]).
    pub doc_date: Option<(i32, u8, u8)>,
    /// The program that made the document (`/Creator`, `xmp:CreatorTool`).
    pub creator: String,
    /// The program that wrote the PDF (`/Producer`, `pdf:Producer`).
    pub producer: String,
}

/// The namespace of Lectoscan's own XMP properties (prefix `lectoscan`), described in the file
/// by a PDF/A extension schema.
pub const XMP_NAMESPACE: &str = "https://github.com/Ariazonaa/lectoscan/ns/xmp/1.0/";

impl Default for PdfMeta {
    fn default() -> Self {
        let name = format!("Lectoscan {}", env!("CARGO_PKG_VERSION"));
        PdfMeta {
            title: String::new(),
            author: String::new(),
            subject: String::new(),
            keywords: Vec::new(),
            created: PdfDate::now_utc(),
            modified: None,
            doc_date: None,
            creator: name.clone(),
            producer: name,
        }
    }
}

/// The fields of a [`PdfMeta`] as written: without control characters, trimmed; empty
/// keywords left out; a document date that is no calendar date dropped.
struct CleanMeta {
    title: String,
    author: String,
    subject: String,
    keywords: Vec<String>,
    doc_date: Option<String>,
}

impl CleanMeta {
    fn of(meta: &PdfMeta) -> CleanMeta {
        CleanMeta {
            title: clean_title(&meta.title),
            author: clean_title(&meta.author),
            subject: clean_title(&meta.subject),
            keywords: meta
                .keywords
                .iter()
                .map(|k| clean_title(k))
                .filter(|k| !k.is_empty())
                .collect(),
            doc_date: meta.doc_date.and_then(|(y, m, d)| {
                ((1..=9999).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d))
                    .then(|| format!("{y:04}-{m:02}-{d:02}"))
            }),
        }
    }

    /// The keywords as one text for `/Keywords` and `pdf:Keywords`.
    fn keywords(&self) -> String {
        self.keywords.join(", ")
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

/// Writes a PDF/A-2u with one page per JPEG and default metadata (no title, made now). See
/// [`write_pdf_with`].
pub fn write_pdf(pages: &[PdfPage]) -> Result<Vec<u8>, PdfError> {
    write_pdf_with(pages, &PdfMeta::default(), Protection::Archive)
}

/// Writes a PDF with one page per JPEG, as PDF/A-2u or with a password. Object numbers: 1
/// catalog, 2 page tree, 3 the font if any page has text, then per page three objects (page,
/// content stream, image) or five with layers (page, content stream, background, foreground,
/// mask), then the rest of the font if any (see `FONT_PARTS`), then the document information,
/// and the XMP metadata and the output intent's profile (PDF/A) or the encryption dictionary and
/// the (encrypted) XMP metadata (password).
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
    let mut codes = Codes::default();
    let layers: Vec<String> = pages.iter().map(|p| text_layer(p, &mut codes)).collect();
    let font = layers.iter().any(|l| !l.is_empty());
    let first = if font { 4 } else { 3 };
    // the first object of each page, and the first after the pages
    let mut starts = Vec::with_capacity(pages.len());
    let mut after_pages = first;
    for p in pages {
        starts.push(after_pages);
        after_pages += if p.mrc.is_some() { 5 } else { 3 };
    }
    let font_parts = if font { FONT_PARTS } else { 0 };
    let info_no = after_pages + font_parts;
    let extra_no = info_no + 1;
    let kids: Vec<String> = starts.iter().map(|s| format!("{s} 0 R")).collect();
    let catalog = if encrypt_dict.is_some() {
        // AES-256 with revision 6 is Adobe's extension level 8 to PDF 1.7; the XMP follows the
        // encryption dictionary (and is encrypted like every stream)
        format!(
            "<< /Type /Catalog /Pages 2 0 R /Metadata {} 0 R \
             /Extensions << /ADBE << /BaseVersion /1.7 /ExtensionLevel 8 >> >> >>",
            extra_no + 1
        )
    } else {
        // sRGB is in the ICC's registry of conditions; the grey profile is not, so it names none
        let (condition, _, channels) = output_intent(pages);
        let registry = if channels == 3 {
            " /RegistryName (http://www.color.org)"
        } else {
            ""
        };
        format!(
            "<< /Type /Catalog /Pages 2 0 R /Metadata {extra_no} 0 R \
             /OutputIntents [<< /Type /OutputIntent /S /GTS_PDFA1 \
             /OutputConditionIdentifier ({condition}) /Info ({condition}){registry} \
             /DestOutputProfile {} 0 R >>] >>",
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
            format!(
                "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H \
                 /DescendantFonts [{after_pages} 0 R] /ToUnicode {} 0 R >>",
                after_pages + 4,
                name = glyphless::NAME
            )
            .as_bytes(),
        );
    }
    for ((p, layer), &page_no) in pages.iter().zip(&layers).zip(&starts) {
        let (content_no, image_no) = (page_no + 1, page_no + 2);
        let (pw, ph) = (points(p.width, p.dpi), points(p.height, p.dpi));
        let fonts = if layer.is_empty() {
            String::new()
        } else {
            " /Font << /F1 3 0 R >>".into()
        };
        // with layers the foreground is drawn over the background, in the same place
        let (fg_entry, fg_draw) = if p.mrc.is_some() {
            (
                format!(" /Fg{page_no} {} 0 R", image_no + 1),
                format!(" /Fg{page_no} Do"),
            )
        } else {
            (String::new(), String::new())
        };
        w.object(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Rotate {} \
                 /Resources << /XObject << /Im{page_no} {image_no} 0 R{fg_entry} >>{fonts} >> \
                 /Contents {content_no} 0 R >>",
                p.rotate
            )
            .as_bytes(),
        );
        let mut draw = format!("q {pw} 0 0 {ph} 0 0 cm /Im{page_no} Do{fg_draw} Q");
        if !layer.is_empty() {
            draw.push('\n');
            draw.push_str(layer);
        }
        w.stream("", draw.as_bytes());
        if let Some(m) = p.mrc {
            write_layers(&mut w, p, m, image_no);
            continue;
        }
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
    if font {
        write_font(&mut w, after_pages, &codes);
    }
    // the document information; the XMP below says the same (PDF/A rule 6.6.3)
    let clean = CleanMeta::of(meta);
    let mut info = String::from("<<");
    for (key, value) in [
        ("Title", &clean.title),
        ("Author", &clean.author),
        ("Subject", &clean.subject),
        ("Keywords", &clean.keywords()),
    ] {
        if !value.is_empty() {
            info.push_str(&format!(" /{key} {}", w.text(value)));
        }
    }
    info.push_str(&format!(
        " /Creator {} /Producer {} /CreationDate {} /ModDate {} >>",
        w.text(&meta.creator),
        w.text(&meta.producer),
        w.text(&meta.created.pdf()),
        w.text(&meta.modified.unwrap_or(meta.created).pdf())
    ));
    w.object(info.as_bytes());
    match &encrypt_dict {
        Some(dict) => {
            // the encryption dictionary itself is never encrypted; the XMP is (EncryptMetadata),
            // and it claims no PDF/A
            w.object(dict.as_bytes());
            let xmp = xmp(&clean, meta, false);
            w.stream("/Type /Metadata /Subtype /XML ", xmp.as_bytes());
        }
        None => {
            // XMP and profile are not encrypted here anyway (there is no password)
            let xmp = xmp(&clean, meta, true);
            w.stream("/Type /Metadata /Subtype /XML ", xmp.as_bytes());
            let (_, profile, channels) = output_intent(pages);
            w.stream(&format!("/N {channels} "), profile);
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

/// The three image objects of a page with layers (see [`crate::mrc`]), from object `first` on:
/// the background, the foreground with the mask as its soft mask, and the mask. The mask is
/// CCITT Group 4 with the text as black runs, which decode to 0; `/Decode [1 0]` turns the text
/// into 1, opaque, and the paper into 0, where the background shows through.
fn write_layers(w: &mut Writer, p: &PdfPage, m: &Mrc, first: usize) {
    let image = |l: &Layer, extra: &str| {
        format!(
            "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {} \
             /BitsPerComponent 8 /Filter {} {extra}",
            l.width,
            l.height,
            if l.grey { "/DeviceGray" } else { "/DeviceRGB" },
            match l.filter {
                Filter::Jpeg => "/DCTDecode",
                Filter::Flate => "/FlateDecode",
            }
        )
    };
    w.stream(&image(&m.background, ""), &m.background.data);
    let smask = format!("/SMask {} 0 R ", first + 2);
    w.stream(&image(&m.foreground, &smask), &m.foreground.data);
    w.stream(
        &format!(
            "/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray \
             /BitsPerComponent 1 /Decode [1 0] /Filter /CCITTFaxDecode \
             /DecodeParms << /K -1 /Columns {w} /Rows {h} >> ",
            w = p.width,
            h = p.height,
        ),
        &m.mask,
    );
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

/// The PDF/A extension schema that describes `lectoscan:docdate` (PDF/A-2 rule 6.6.2.3.2: every
/// property outside the predefined schemas is described in the file).
const XMP_EXTENSION: &str = "  <rdf:Description rdf:about=\"\"\n    \
     xmlns:pdfaExtension=\"http://www.aiim.org/pdfa/ns/extension/\"\n    \
     xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\"\n    \
     xmlns:pdfaProperty=\"http://www.aiim.org/pdfa/ns/property#\">\n   \
     <pdfaExtension:schemas><rdf:Bag><rdf:li rdf:parseType=\"Resource\">\n    \
     <pdfaSchema:schema>Lectoscan document</pdfaSchema:schema>\n    \
     <pdfaSchema:namespaceURI>{ns}</pdfaSchema:namespaceURI>\n    \
     <pdfaSchema:prefix>lectoscan</pdfaSchema:prefix>\n    \
     <pdfaSchema:property><rdf:Seq><rdf:li rdf:parseType=\"Resource\">\n     \
     <pdfaProperty:name>docdate</pdfaProperty:name>\n     \
     <pdfaProperty:valueType>Date</pdfaProperty:valueType>\n     \
     <pdfaProperty:category>external</pdfaProperty:category>\n     \
     <pdfaProperty:description>The date the document itself bears</pdfaProperty:description>\n    \
     </rdf:li></rdf:Seq></pdfaSchema:property>\n   \
     </rdf:li></rdf:Bag></pdfaExtension:schemas>\n  \
     </rdf:Description>\n";

/// The XMP metadata packet: the same title, author, subject, keywords, dates and programs as
/// the document information dictionary (PDF/A rule 6.6.3), the document date, and with `pdfa`
/// the PDF/A identification.
fn xmp(clean: &CleanMeta, meta: &PdfMeta, pdfa: bool) -> String {
    let created = meta.created.xmp();
    let modified = meta.modified.unwrap_or(meta.created).xmp();
    let mut out = String::from(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n \
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
         <rdf:Description rdf:about=\"\"\n",
    );
    if pdfa {
        out.push_str("    xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"\n");
    }
    out.push_str(
        "    xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n    \
         xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n    \
         xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"",
    );
    if clean.doc_date.is_some() {
        out.push_str(&format!("\n    xmlns:lectoscan=\"{XMP_NAMESPACE}\""));
    }
    out.push_str(">\n");
    if pdfa {
        out.push_str(
            "   <pdfaid:part>2</pdfaid:part>\n   \
             <pdfaid:conformance>U</pdfaid:conformance>\n",
        );
    }
    out.push_str("   <dc:format>application/pdf</dc:format>\n");
    let alt = |name: &str, value: &str| {
        format!(
            "   <dc:{name}><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:{name}>\n",
            xml(value)
        )
    };
    if !clean.title.is_empty() {
        out.push_str(&alt("title", &clean.title));
    }
    if !clean.author.is_empty() {
        out.push_str(&format!(
            "   <dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>\n",
            xml(&clean.author)
        ));
    }
    if !clean.subject.is_empty() {
        out.push_str(&alt("description", &clean.subject));
    }
    if !clean.keywords.is_empty() {
        let items: String = clean
            .keywords
            .iter()
            .map(|k| format!("<rdf:li>{}</rdf:li>", xml(k)))
            .collect();
        out.push_str(&format!(
            "   <dc:subject><rdf:Bag>{items}</rdf:Bag></dc:subject>\n   \
             <pdf:Keywords>{}</pdf:Keywords>\n",
            xml(&clean.keywords())
        ));
    }
    out.push_str(&format!(
        "   <xmp:CreateDate>{created}</xmp:CreateDate>\n   \
         <xmp:ModifyDate>{modified}</xmp:ModifyDate>\n   \
         <xmp:CreatorTool>{}</xmp:CreatorTool>\n   \
         <pdf:Producer>{}</pdf:Producer>\n",
        xml(&meta.creator),
        xml(&meta.producer)
    ));
    if let Some(date) = &clean.doc_date {
        out.push_str(&format!(
            "   <lectoscan:docdate>{date}</lectoscan:docdate>\n"
        ));
    }
    out.push_str("  </rdf:Description>\n");
    if pdfa && clean.doc_date.is_some() {
        out.push_str(&XMP_EXTENSION.replace("{ns}", XMP_NAMESPACE));
    }
    out.push_str(
        " </rdf:RDF>\n\
         </x:xmpmeta>\n\
         <?xpacket end=\"w\"?>",
    );
    out
}

/// The font's ascender and descender (Helvetica's, in 1/1000 of the font size).
const ASCENT: f64 = glyphless::ASCENT as f64;
const DESCENT: f64 = glyphless::DESCENT as f64;
/// Characters that reach below the baseline: a line with one of them has its box bottom at the
/// descender, otherwise at the baseline.
const BELOW_BASELINE: &str = "gjpqyQ,;()[]{}|@$§µçÇ";

/// How many objects the font has after the Type0 font dictionary: the CIDFont, its descriptor,
/// the font program, the CIDToGIDMap and the ToUnicode map, in this order.
const FONT_PARTS: usize = 5;

/// The codes of the text layer: each distinct character of the document gets its own two-byte
/// code (CID), 1, 2, 3, … in the order of first use. The font draws every code with the same
/// invisible glyph; the ToUnicode map gives each code its character back.
#[derive(Debug, Default)]
struct Codes {
    /// The character of code `i + 1`.
    chars: Vec<char>,
    index: HashMap<char, u16>,
}

impl Codes {
    /// The code of `c`, a new one on its first use; `None` once all 65535 codes are taken.
    fn code(&mut self, c: char) -> Option<u16> {
        if let Some(&code) = self.index.get(&c) {
            return Some(code);
        }
        let code = u16::try_from(self.chars.len() + 1).ok()?;
        self.chars.push(c);
        self.index.insert(c, code);
        Some(code)
    }

    /// The codes for a word's text. A no-break space counts as a space; other white space, control
    /// characters and the byte order marks (which must not appear in a ToUnicode map) are left
    /// out.
    fn word(&mut self, text: &str) -> Vec<u16> {
        text.chars()
            .filter_map(|c| match c {
                ' ' | '\u{a0}' => Some(' '),
                '\u{feff}' | '\u{fffe}' => None,
                c if c.is_whitespace() || c.is_control() => None,
                c => Some(c),
            })
            .filter_map(|c| self.code(c))
            .collect()
    }

    /// The CIDToGIDMap: code 0 to glyph 0, every used code to glyph 1, two bytes per code.
    fn cid_to_gid(&self) -> Vec<u8> {
        let mut map = vec![0, 0];
        for _ in &self.chars {
            map.extend_from_slice(&[0, 1]);
        }
        map
    }

    /// The ToUnicode CMap: two-byte codes, each to its character in UTF-16BE. Ligatures give
    /// their letters (ﬁ → fi), so a search for "finden" finds "ﬁnden".
    fn to_unicode(&self) -> String {
        let mut out = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        let entries: Vec<(usize, &char)> = self.chars.iter().enumerate().collect();
        // at most 100 entries per block
        for block in entries.chunks(100) {
            out.push_str(&format!("{} beginbfchar\n", block.len()));
            for (i, c) in block {
                let utf16: String = unicode_of(**c)
                    .encode_utf16()
                    .map(|u| format!("{u:04X}"))
                    .collect();
                out.push_str(&format!("<{:04X}> <{utf16}>\n", i + 1));
            }
            out.push_str("endbfchar\n");
        }
        out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        out
    }
}

/// The text a character stands for in the ToUnicode map: ligatures as their letters, anything
/// else as itself.
fn unicode_of(c: char) -> String {
    match c {
        'ﬀ' => "ff".into(),
        'ﬁ' => "fi".into(),
        'ﬂ' => "fl".into(),
        'ﬃ' => "ffi".into(),
        'ﬄ' => "ffl".into(),
        'ﬅ' | 'ﬆ' => "st".into(),
        c => c.to_string(),
    }
}

/// The font's objects after the Type0 font dictionary, from object `first` on (see
/// [`FONT_PARTS`]).
fn write_font(w: &mut Writer, first: usize, codes: &Codes) {
    // the font program, CIDToGIDMap and ToUnicode map follow at first + 2, + 3 and + 4
    let (descriptor, program, map) = (first + 1, first + 2, first + 3);
    let (registry, ordering) = (w.text("Adobe"), w.text("Identity"));
    // all glyphs are ADVANCE wide, in the font program as here (PDF/A rule 6.2.11.5)
    w.object(
        format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} \
             /CIDSystemInfo << /Registry {registry} /Ordering {ordering} /Supplement 0 >> \
             /FontDescriptor {descriptor} 0 R /DW {advance} /CIDToGIDMap {map} 0 R >>",
            name = glyphless::NAME,
            advance = glyphless::ADVANCE,
        )
        .as_bytes(),
    );
    // flags: fixed pitch (1) and symbolic (4)
    w.object(
        format!(
            "<< /Type /FontDescriptor /FontName /{name} /Flags 5 \
             /FontBBox [0 -{descent} {advance} {ascent}] /ItalicAngle 0 /Ascent {ascent} \
             /Descent -{descent} /CapHeight {ascent} /StemV 80 /FontFile2 {program} 0 R >>",
            name = glyphless::NAME,
            advance = glyphless::ADVANCE,
            ascent = glyphless::ASCENT,
            descent = glyphless::DESCENT,
        )
        .as_bytes(),
    );
    let font = glyphless::font();
    w.stream(&format!("/Length1 {} ", font.len()), &font);
    w.stream("", &codes.cid_to_gid());
    w.stream("", codes.to_unicode().as_bytes());
}

/// The content stream part with the invisible text of `p`; empty without text. The characters
/// get their codes from `codes`.
fn text_layer(p: &PdfPage, codes: &mut Codes) -> String {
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
        let words: Vec<(&TextWord, Vec<u16>)> = line
            .words
            .iter()
            .filter(|w| {
                [w.left, w.top, w.width, w.height]
                    .iter()
                    .all(|v| v.is_finite())
                    && w.width > 0.0
                    && w.height > 0.0
            })
            .map(|w| (w, codes.word(&w.text)))
            .filter(|(_, word)| !word.is_empty())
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
        for (k, (w, word)) in words.iter().enumerate() {
            let natural = width_of(word.len()) * size / 1000.0;
            let scale = 100.0 * f64::from(w.width) * s / natural;
            let mut hex: String = word.iter().map(|c| format!("{c:04X}")).collect();
            // A space after each word but the last: viewers that copy by characters keep the
            // words apart. It stands in the gap and is not counted in the stretch.
            if k < last
                && let Some(space) = codes.code(' ')
            {
                hex.push_str(&format!("{space:04X}"));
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

/// Width of `chars` characters in the glyphless font, in 1/1000 of the font size.
fn width_of(chars: usize) -> f64 {
    chars as f64 * f64::from(glyphless::ADVANCE)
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
            mrc: None,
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

    /// Hex digits as numbers of four digits each (two-byte codes, UTF-16 units).
    fn units(hex: &str) -> Vec<u16> {
        (0..hex.len())
            .step_by(4)
            .map(|i| u16::from_str_radix(&hex[i..i + 4], 16).unwrap())
            .collect()
    }

    /// The ToUnicode map in `t` (a CMap's text, or a whole PDF without password): code to text.
    fn to_unicode_map(t: &str) -> HashMap<u16, String> {
        let mut map = HashMap::new();
        let mut inside = false;
        for l in t.lines() {
            if l.ends_with("beginbfchar") {
                inside = true;
            } else if l == "endbfchar" {
                inside = false;
            } else if inside {
                let (code, text) = l.split_once(' ').unwrap();
                let code = units(code.trim_matches(|c| c == '<' || c == '>'))[0];
                let text = String::from_utf16(&units(text.trim_matches(|c| c == '<' || c == '>')));
                assert!(
                    map.insert(code, text.unwrap()).is_none(),
                    "code {code} twice"
                );
            }
        }
        map
    }

    /// The text of `<hex>` codes through the ToUnicode `map`, as a viewer copies it.
    fn decode(map: &HashMap<u16, String>, hex: &str) -> String {
        units(hex).iter().map(|c| map[c].as_str()).collect()
    }

    /// The text layer's lines `s Tz 1 0 0 1 x y Tm <hex> Tj` as (stretch, x, y, text), the
    /// text through the ToUnicode map of the same file.
    fn placed(t: &str) -> Vec<(f64, f64, f64, String)> {
        let map = to_unicode_map(t);
        t.lines()
            .filter(|l| l.ends_with("> Tj"))
            .map(|l| {
                let f: Vec<&str> = l.split(' ').collect();
                let hex = f[9].trim_matches(|c| c == '<' || c == '>');
                (
                    f[0].parse().unwrap(),
                    f[6].parse().unwrap(),
                    f[7].parse().unwrap(),
                    decode(&map, hex),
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
        // objects 4 to 6 are the page; the font's other parts follow from 7 on
        assert!(
            t.contains(
                "3 0 obj\n<< /Type /Font /Subtype /Type0 /BaseFont /GlyphLessFont \
                 /Encoding /Identity-H /DescendantFonts [7 0 R] /ToUnicode 11 0 R >>"
            ),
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
        let natural = 6.0 * 500.0 * size / 1000.0;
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
        // catalog, page tree, font, three objects per page, the font's five parts, information,
        // XMP and profile
        assert_eq!(count, 1 + 3 + 3 * 2 + 5 + 3);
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
    fn each_character_gets_its_own_code() {
        let mut c = Codes::default();
        assert_eq!(c.word("Anna"), [1, 2, 2, 3]);
        // known characters keep their code; tabs, controls and byte order marks drop out, a
        // no-break space is a space
        assert_eq!(c.word("n\ta\u{feff}\u{7}"), [2, 3]);
        assert_eq!(c.word("A\u{a0}A b"), [1, 4, 1, 4, 5]);
        assert_eq!(c.chars, ['A', 'n', 'a', ' ', 'b']);
        assert_eq!(c.cid_to_gid(), [0, 0, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1]);
        let map = to_unicode_map(&c.to_unicode());
        assert_eq!(map.len(), 5);
        assert_eq!((map[&2].as_str(), map[&4].as_str()), ("n", " "));
        // characters outside the BMP as a surrogate pair, ligatures as their letters
        let mut c = Codes::default();
        let codes = c.word("\u{1d6c0}ﬁ");
        let cmap = c.to_unicode();
        assert!(
            cmap.contains("<0001> <D835DEC0>\n<0002> <00660069>\n"),
            "{cmap}"
        );
        let hex: String = codes.iter().map(|c| format!("{c:04X}")).collect();
        assert_eq!(decode(&to_unicode_map(&cmap), &hex), "\u{1d6c0}fi");
        // more than 100 characters: several blocks of at most 100
        let mut c = Codes::default();
        let many: String = ('\u{400}'..'\u{4ff}').collect();
        assert_eq!(c.word(&many).len(), 255);
        let cmap = c.to_unicode();
        assert_eq!(
            cmap.matches(" beginbfchar\n").count(),
            3,
            "100 + 100 + 55: {cmap}"
        );
        assert!(cmap.contains("55 beginbfchar\n"));
        assert_eq!(to_unicode_map(&cmap).len(), 255);
        // all codes taken: nothing more
        let mut c = Codes::default();
        let all: Vec<char> = (0..0x20000u32)
            .filter_map(char::from_u32)
            .take(65535)
            .collect();
        for ch in &all {
            assert!(c.code(*ch).is_some());
        }
        assert_eq!(c.code(all[7]), Some(8));
        assert_eq!(c.code('\u{1f600}'), None);
    }

    #[test]
    fn mixed_scripts_come_back_unchanged() {
        let a = fake_jpeg(1);
        let first = [
            TextLine {
                words: vec![
                    word("Łódź", 100.0, 100.0, 300.0, 50.0),
                    word("Győr", 450.0, 100.0, 300.0, 50.0),
                    word("Ještě", 800.0, 100.0, 300.0, 50.0),
                ],
            },
            TextLine {
                words: vec![
                    word("Жёлтый", 100.0, 200.0, 400.0, 50.0),
                    word("Ωμέγα", 550.0, 200.0, 350.0, 50.0),
                    word("12,50 €", 950.0, 200.0, 300.0, 50.0),
                ],
            },
        ];
        let second = [TextLine {
            words: vec![
                word("日本語", 100.0, 100.0, 300.0, 60.0),
                word("ﬁnden", 450.0, 100.0, 300.0, 60.0),
                word("Straße", 800.0, 100.0, 300.0, 60.0),
                word("\u{1d6c0}", 1150.0, 100.0, 60.0, 60.0),
            ],
        }];
        let pdf = write_pdf(&[
            PdfPage {
                text: &first,
                ..page(&a, 0)
            },
            PdfPage {
                text: &second,
                ..page(&a, 90)
            },
        ])
        .unwrap();
        let t = text(&pdf);
        let words: Vec<String> = placed(&t).into_iter().map(|w| w.3).collect();
        assert_eq!(
            words,
            [
                "Łódź ",
                "Győr ",
                "Ještě",
                "Жёлтый ",
                "Ωμέγα ",
                "12,50 €",
                "日本語 ",
                "finden ",
                "Straße ",
                "\u{1d6c0}",
            ]
        );
        // the font: Type0 at 3, pages at 4 to 9, then CIDFont, descriptor, program, CIDToGIDMap
        // and ToUnicode
        let objs = objects(&pdf);
        assert!(
            objs[2].0.contains("/DescendantFonts [10 0 R]"),
            "{}",
            objs[2].0
        );
        let cid = &objs[9].0;
        for want in [
            "/Subtype /CIDFontType2",
            "/BaseFont /GlyphLessFont",
            "/CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >>",
            "/DW 500",
        ] {
            assert!(cid.contains(want), "{want}: {cid}");
        }
        let descriptor = &objs[reference(cid, "/FontDescriptor") - 1].0;
        assert!(
            descriptor.contains("/Ascent 718 /Descent -207"),
            "{descriptor}"
        );
        let (dict, program) = &objs[reference(descriptor, "/FontFile2") - 1];
        let program = program.as_ref().unwrap();
        assert_eq!(program, &glyphless::font());
        assert!(dict.starts_with(&format!("<< /Length1 {} ", program.len())));
        // every code used goes to glyph 1
        let map = objs[reference(cid, "/CIDToGIDMap") - 1].1.clone().unwrap();
        let codes = to_unicode_map(&text(objs[13].1.as_ref().unwrap()));
        assert_eq!(map.len(), 2 * (codes.len() + 1));
        assert!(map[2..].chunks(2).all(|g| g == [0, 1]));
        assert_eq!(reference(&objs[2].0, "/ToUnicode"), 14);
        // the document information follows the font
        assert_eq!(reference(&trailer(&pdf), "/Info"), 15);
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

    /// A real colour JPEG and its grey version.
    fn colour_and_grey() -> (Vec<u8>, Vec<u8>) {
        let img = image::RgbImage::from_pixel(16, 8, image::Rgb([200, 20, 20]));
        let mut colour = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut colour, 90)
            .encode_image(&img)
            .unwrap();
        let grey = crate::page::gray_jpeg(&colour).unwrap();
        (colour, grey)
    }

    /// The output intent of `pdf`: the catalog's text and the profile stream (dictionary, data).
    fn intent(pdf: &[u8]) -> (String, String, Vec<u8>) {
        let objs = objects(pdf);
        let catalog = objs[0].0.clone();
        let (dict, data) = objs[reference(&catalog, "/DestOutputProfile") - 1].clone();
        (catalog, dict, data.unwrap())
    }

    #[test]
    fn a_grey_document_gets_a_grey_output_intent() {
        let (_, grey) = colour_and_grey();
        let b = bilevel_page();
        let fax = crate::tone::ccitt_g4(&b);
        let bw = PdfPage {
            ccitt: Some(&fax),
            width: b.width,
            height: b.height,
            ..page(&grey, 0)
        };
        // grey pages, black and white pages, and both together
        for pages in [vec![page(&grey, 0)], vec![bw], vec![page(&grey, 90), bw]] {
            let (catalog, dict, data) = intent(&write_pdf(&pages).unwrap());
            assert!(
                catalog.contains("/OutputConditionIdentifier (sGrey (sRGB tone curve))"),
                "{catalog}"
            );
            assert!(!catalog.contains("/RegistryName"), "{catalog}");
            assert!(dict.starts_with("<< /N 1 /Length 336 >>"), "{dict}");
            assert_eq!(data, SGREY_ICC);
        }
        assert_eq!(&SGREY_ICC[36..40], b"acsp", "an ICC profile");
        assert_eq!(&SGREY_ICC[16..20], b"GRAY", "for grey");
        assert_eq!(&SGREY_ICC[12..16], b"mntr", "a display profile, as sRGB");
    }

    #[test]
    fn one_colour_page_keeps_the_document_srgb() {
        let (colour, grey) = colour_and_grey();
        for pages in [
            vec![page(&grey, 0), page(&colour, 0)],
            vec![page(&colour, 0), page(&grey, 0)],
            // stub data that is not clearly grey counts as colour
            vec![page(&grey, 0), page(&fake_jpeg(1), 0)],
        ] {
            let (catalog, dict, data) = intent(&write_pdf(&pages).unwrap());
            assert!(
                catalog.contains(
                    "/OutputConditionIdentifier (sRGB IEC61966-2.1) /Info (sRGB IEC61966-2.1) \
                     /RegistryName (http://www.color.org)"
                ),
                "{catalog}"
            );
            assert!(dict.starts_with("<< /N 3 /Length 456 >>"), "{dict}");
            assert_eq!(data, SRGB_ICC);
        }
    }

    #[test]
    fn layers_are_grey_only_when_both_are() {
        fn layered<'a>(a: &'a [u8], m: &'a Mrc) -> PdfPage<'a> {
            PdfPage {
                mrc: Some(m),
                width: 301,
                height: 157,
                ..page(a, 0)
            }
        }
        let a = fake_jpeg(1);
        let mut m = layers();
        // a colour foreground
        assert!(!page_is_grey(&layered(&a, &m)));
        m.foreground.grey = true;
        assert!(page_is_grey(&layered(&a, &m)));
        let (catalog, _, data) = intent(&write_pdf(&[layered(&a, &m)]).unwrap());
        assert!(catalog.contains("(sGrey (sRGB tone curve))"), "{catalog}");
        assert_eq!(data, SGREY_ICC);
        m.background.grey = false;
        assert!(!page_is_grey(&layered(&a, &m)));
    }

    #[test]
    fn a_password_file_has_no_output_intent_also_when_grey() {
        let (_, grey) = colour_and_grey();
        let pdf = write_pdf_with(&[page(&grey, 0)], &meta(), Protection::Password("x")).unwrap();
        assert!(!text(&pdf).contains("/OutputIntents"));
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
            author: "Beispiel & Söhne GmbH".into(),
            subject: "Ihre Bestellung <4711>".into(),
            keywords: vec![
                "Rechnung".into(),
                " ".into(),
                "Büro".into(),
                "2026-12-01".into(),
            ],
            created: PdfDate {
                year: 2026,
                month: 12,
                day: 14,
                hour: 9,
                minute: 30,
                second: 5,
                offset_minutes: 60,
            },
            modified: Some(PdfDate {
                year: 2026,
                month: 12,
                day: 14,
                hour: 9,
                minute: 41,
                second: 0,
                offset_minutes: 60,
            }),
            doc_date: Some((2026, 12, 1)),
            creator: "Lectoscan 9.9 (test)".into(),
            producer: "Lectoscan 9.9".into(),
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
            "<pdfaid:conformance>U</pdfaid:conformance>",
            "<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Rechnung März</rdf:li></rdf:Alt></dc:title>",
            "<dc:creator><rdf:Seq><rdf:li>Beispiel &amp; Söhne GmbH</rdf:li></rdf:Seq></dc:creator>",
            "<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">Ihre Bestellung &lt;4711&gt;</rdf:li></rdf:Alt></dc:description>",
            "<dc:subject><rdf:Bag><rdf:li>Rechnung</rdf:li><rdf:li>Büro</rdf:li><rdf:li>2026-12-01</rdf:li></rdf:Bag></dc:subject>",
            "<pdf:Keywords>Rechnung, Büro, 2026-12-01</pdf:Keywords>",
            "<xmp:CreateDate>2026-12-14T09:30:05+01:00</xmp:CreateDate>",
            "<xmp:ModifyDate>2026-12-14T09:41:00+01:00</xmp:ModifyDate>",
            "<xmp:CreatorTool>Lectoscan 9.9 (test)</xmp:CreatorTool>",
            "<pdf:Producer>Lectoscan 9.9</pdf:Producer>",
            "<lectoscan:docdate>2026-12-01</lectoscan:docdate>",
            "xmlns:lectoscan=\"https://github.com/Ariazonaa/lectoscan/ns/xmp/1.0/\"",
            // the own property is described for PDF/A
            "<pdfaSchema:namespaceURI>https://github.com/Ariazonaa/lectoscan/ns/xmp/1.0/</pdfaSchema:namespaceURI>",
            "<pdfaSchema:prefix>lectoscan</pdfaSchema:prefix>",
            "<pdfaProperty:name>docdate</pdfaProperty:name>",
            "<pdfaProperty:valueType>Date</pdfaProperty:valueType>",
        ] {
            assert!(xmp.contains(want), "{want} in {xmp}");
        }
        // the document information says the same
        let info = &objs[reference(&tr, "/Info") - 1].0;
        assert_eq!(decode_text(&hex_value(info, "Title")), "Rechnung März");
        assert_eq!(
            decode_text(&hex_value(info, "Author")),
            "Beispiel & Söhne GmbH"
        );
        assert!(info.contains("/Subject (Ihre Bestellung <4711>)"), "{info}");
        assert_eq!(
            decode_text(&hex_value(info, "Keywords")),
            "Rechnung, Büro, 2026-12-01"
        );
        assert!(
            info.contains("/Creator (Lectoscan 9.9 \\(test\\))"),
            "{info}"
        );
        assert!(info.contains("/Producer (Lectoscan 9.9)"), "{info}");
        assert!(
            info.contains("/CreationDate (D:20261214093005+01'00')"),
            "{info}"
        );
        assert!(
            info.contains("/ModDate (D:20261214094100+01'00')"),
            "{info}"
        );
        // the text is invisible, its font embedded and every code maps to Unicode (level U)
        let t = text(&pdf);
        assert!(t.contains("BT 3 Tr"));
        assert_eq!(t.matches(" Tr").count(), 1, "no other render mode");
        assert!(t.contains("/FontFile2 "), "{t}");
        assert!(t.contains("/ToUnicode "), "{t}");
        assert_eq!(placed(&t)[0].3, "Prüfung");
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
    fn without_document_fields_only_title_dates_and_programs_are_written() {
        let a = fake_jpeg(1);
        let m = PdfMeta {
            author: String::new(),
            subject: "\u{1}".into(),
            keywords: vec![String::new()],
            modified: None,
            doc_date: None,
            ..meta()
        };
        let pdf = write_pdf_with(&[page(&a, 0)], &m, Protection::Archive).unwrap();
        let t = text(&pdf);
        for absent in [
            "/Author",
            "/Subject",
            "/Keywords",
            "dc:creator",
            "dc:description",
            "dc:subject",
            "pdf:Keywords",
            "lectoscan",
            "pdfaExtension",
        ] {
            assert!(!t.contains(absent), "{absent} in {t}");
        }
        // without a time of writing both dates are the creation time
        assert!(t.contains("/ModDate (D:20261214093005+01'00')"), "{t}");
        assert!(
            t.contains("<xmp:ModifyDate>2026-12-14T09:30:05+01:00</xmp:ModifyDate>"),
            "{t}"
        );
        // a document date that is no date is left out
        let m = PdfMeta {
            doc_date: Some((2026, 13, 1)),
            ..meta()
        };
        let t = text(&write_pdf_with(&[page(&a, 0)], &m, Protection::Archive).unwrap());
        assert!(!t.contains("lectoscan:docdate"), "{t}");
    }

    /// The values of the document information and the XMP for each field: they must say the
    /// same (PDF/A rule 6.6.3), also with characters that need escaping in either.
    #[test]
    fn document_information_and_xmp_say_the_same() {
        let a = fake_jpeg(1);
        let m = PdfMeta {
            title: "Brief (Kopie) \\ 1".into(),
            author: "Łódź & Co".into(),
            subject: "Betreff: <neu>".into(),
            keywords: vec!["Vertrag".into(), "Privat".into()],
            ..meta()
        };
        let pdf = write_pdf_with(&[page(&a, 0)], &m, Protection::Archive).unwrap();
        let objs = objects(&pdf);
        let tr = trailer(&pdf);
        let info = &objs[reference(&tr, "/Info") - 1].0;
        let catalog = &objs[0].0;
        let xmp = text(
            objs[reference(catalog, "/Metadata") - 1]
                .1
                .as_ref()
                .unwrap(),
        );
        // the info value: a literal string (unescaped) or UTF-16 hex
        let info_value = |key: &str| -> String {
            if info.contains(&format!("/{key} <")) {
                return decode_text(&hex_value(info, key));
            }
            let at = info.find(&format!("/{key} (")).unwrap() + key.len() + 3;
            let mut out = String::new();
            let mut chars = info[at..].chars();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => out.push(chars.next().unwrap()),
                    ')' => break,
                    c => out.push(c),
                }
            }
            out
        };
        let xmp_value = |open: &str, close: &str| -> String {
            let at = xmp.find(open).unwrap() + open.len();
            let end = at + xmp[at..].find(close).unwrap();
            xmp[at..end]
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&")
        };
        let li = "<rdf:li xml:lang=\"x-default\">";
        assert_eq!(info_value("Title"), "Brief (Kopie) \\ 1");
        assert_eq!(
            info_value("Title"),
            xmp_value(&format!("<dc:title><rdf:Alt>{li}"), "</rdf:li>")
        );
        assert_eq!(info_value("Author"), "Łódź & Co");
        assert_eq!(
            info_value("Author"),
            xmp_value("<dc:creator><rdf:Seq><rdf:li>", "</rdf:li>")
        );
        assert_eq!(info_value("Subject"), "Betreff: <neu>");
        assert_eq!(
            info_value("Subject"),
            xmp_value(&format!("<dc:description><rdf:Alt>{li}"), "</rdf:li>")
        );
        assert_eq!(info_value("Keywords"), "Vertrag, Privat");
        assert_eq!(
            info_value("Keywords"),
            xmp_value("<pdf:Keywords>", "</pdf:Keywords>")
        );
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
            "/OutputIntents",
            "pdfaid",
            "GTS_PDFA1",
            "Kontoauszug",
            // no metadata in clear
            "Rechnung",
            "Beispiel",
            "Bestellung",
            "2026-12-01",
            "x:xmpmeta",
            "Lectoscan",
        ] {
            assert!(!t.contains(absent), "{absent}");
        }
        // nor as UTF-16
        let utf16: Vec<u8> = "Söhne".encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert!(!pdf.windows(utf16.len()).any(|w| w == utf16.as_slice()));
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
        // the codes of "Kontoauszug" (each new character the next code) and their ToUnicode
        // map, encrypted like every stream
        let mut codes = Codes::default();
        let hex: String = codes
            .word("Kontoauszug")
            .iter()
            .map(|c| format!("{c:04X}"))
            .collect();
        assert!(content.contains(&format!("<{hex}> Tj")), "{content}");
        let font = &objs[2].0;
        assert!(font.contains("/Subtype /Type0"), "{font}");
        let cmap = open(objs[reference(font, "/ToUnicode") - 1].1.as_ref().unwrap());
        assert_eq!(decode(&to_unicode_map(&text(&cmap)), &hex), "Kontoauszug");
        assert!(font.contains("/DescendantFonts [7 0 R]"), "{font}");
        let cid = &objs[6].0;
        assert!(cid.contains("/CIDSystemInfo << /Registry <"), "{cid}");
        assert!(!cid.contains("(Adobe)"), "strings encrypted: {cid}");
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
            "Lectoscan 9.9"
        );
        assert_eq!(
            decode_text(&open(&hex_value(info, "Author"))),
            "Beispiel & Söhne GmbH"
        );
        assert_eq!(
            decode_text(&open(&hex_value(info, "Keywords"))),
            "Rechnung, Büro, 2026-12-01"
        );
        // the XMP is there, encrypted, and says the same without claiming PDF/A
        let catalog = &objs[0].0;
        let (dict, data) = &objs[reference(catalog, "/Metadata") - 1];
        assert!(
            dict.starts_with("<< /Type /Metadata /Subtype /XML "),
            "{dict}"
        );
        let xmp = text(&open(data.as_ref().unwrap()));
        assert!(xmp.starts_with("<?xpacket begin="), "{xmp}");
        for want in [
            "<rdf:li>Beispiel &amp; Söhne GmbH</rdf:li>",
            "<pdf:Keywords>Rechnung, Büro, 2026-12-01</pdf:Keywords>",
            "<lectoscan:docdate>2026-12-01</lectoscan:docdate>",
        ] {
            assert!(xmp.contains(want), "{want} in {xmp}");
        }
        assert!(
            !xmp.contains("pdfaid") && !xmp.contains("pdfaExtension"),
            "{xmp}"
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

    /// Made-up layers for the black and white page of [`bilevel_page`]: its mask, a colour
    /// foreground as a fake JPEG and a grey background as Flate data, each of its own size.
    fn layers() -> Mrc {
        Mrc {
            mask: crate::tone::ccitt_g4(&bilevel_page()),
            foreground: Layer {
                data: fake_jpeg(3),
                width: 76,
                height: 40,
                grey: false,
                filter: Filter::Jpeg,
            },
            background: Layer {
                data: vec![0x78, 0x9c, 1, 2, 3],
                width: 101,
                height: 53,
                grey: true,
                filter: Filter::Flate,
            },
        }
    }

    #[test]
    fn a_page_with_layers_draws_the_background_then_the_masked_foreground() {
        let m = layers();
        let (a, b) = (fake_jpeg(1), fake_jpeg(2));
        let layered = PdfPage {
            mrc: Some(&m),
            width: 301,
            height: 157,
            ..page(&a, 90)
        };
        let lines = [TextLine {
            words: vec![word("Wort", 30.0, 20.0, 80.0, 20.0)],
        }];
        let pages = [
            PdfPage {
                text: &lines,
                ..layered
            },
            page(&b, 0),
        ];
        let pdf = write_pdf(&pages).unwrap();
        let objs = objects(&pdf);
        // 1 catalog, 2 pages, 3 font, 4-8 the page with layers, 9-11 the plain page, then the
        // rest of the font from 12 on
        assert!(objs[1].0.contains("/Kids [4 0 R 9 0 R]"), "{}", objs[1].0);
        assert!(
            objs[2].0.contains("/DescendantFonts [12 0 R]"),
            "{}",
            objs[2].0
        );
        let page_dict = &objs[3].0;
        assert!(
            page_dict.contains("/XObject << /Im4 6 0 R /Fg4 7 0 R >>"),
            "{page_dict}"
        );
        assert!(page_dict.contains("/Rotate 90"), "{page_dict}");
        let content = text(objs[4].1.as_ref().unwrap());
        assert!(
            content.starts_with("q 72.24 0 0 37.68 0 0 cm /Im4 Do /Fg4 Do Q\n"),
            "{content}"
        );
        assert!(content.contains("BT 3 Tr"), "{content}");
        // the background and the foreground at their own sizes, the foreground soft-masked
        let (bg, fg, mask) = (&objs[5], &objs[6], &objs[7]);
        for want in [
            "/Width 101 /Height 53 /ColorSpace /DeviceGray /BitsPerComponent 8",
            "/Filter /FlateDecode",
        ] {
            assert!(bg.0.contains(want), "{want}: {}", bg.0);
        }
        assert!(!bg.0.contains("/SMask"), "{}", bg.0);
        assert_eq!(bg.1.as_deref(), Some(m.background.data.as_slice()));
        for want in [
            "/Width 76 /Height 40 /ColorSpace /DeviceRGB /BitsPerComponent 8",
            "/Filter /DCTDecode",
            "/SMask 8 0 R",
        ] {
            assert!(fg.0.contains(want), "{want}: {}", fg.0);
        }
        assert_eq!(fg.1.as_deref(), Some(m.foreground.data.as_slice()));
        // the mask at the page's size, text (black runs) opaque
        for want in [
            "/Width 301 /Height 157",
            "/ColorSpace /DeviceGray /BitsPerComponent 1 /Decode [1 0]",
            "/Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 301 /Rows 157 >>",
        ] {
            assert!(mask.0.contains(want), "{want}: {}", mask.0);
        }
        assert_eq!(
            crate::tone::decode_g4(mask.1.as_ref().unwrap(), 301, 157),
            Some(bilevel_page())
        );
        // the plain page as before
        assert!(objs[10].0.contains("/Filter /DCTDecode"), "{}", objs[10].0);
        assert_eq!(objs[10].1.as_deref(), Some(b.as_slice()));
        // still PDF/A
        assert!(text(&pdf).contains("/GTS_PDFA1"));
        assert!(trailer(&pdf).contains(&format!("/Size {}", objs.len() + 1)));
    }

    #[test]
    fn layers_are_encrypted_with_a_password() {
        let m = layers();
        let a = fake_jpeg(1);
        let p = PdfPage {
            mrc: Some(&m),
            width: 301,
            height: 157,
            ..page(&a, 0)
        };
        let pdf = write_pdf_with(&[p], &meta(), Protection::Password("Probe 4711")).unwrap();
        for layer in [&m.mask, &m.foreground.data, &m.background.data] {
            assert!(!pdf.windows(layer.len()).any(|w| w == layer.as_slice()));
        }
        let objs = objects(&pdf);
        let enc = &objs[reference(&trailer(&pdf), "/Encrypt") - 1].0;
        let key = crate::pdf_crypt::tests::file_key(enc, "Probe 4711").unwrap();
        // 3 page, 4 content, 5 background, 6 foreground, 7 mask
        let open = |i: usize| crate::pdf_crypt::tests::decrypt(&key, objs[i].1.as_ref().unwrap());
        assert_eq!(open(4), m.background.data);
        assert_eq!(open(5), m.foreground.data);
        assert_eq!(
            crate::tone::decode_g4(&open(6), 301, 157),
            Some(bilevel_page())
        );
        assert!(objs[5].0.contains("/SMask 7 0 R"), "{}", objs[5].0);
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
