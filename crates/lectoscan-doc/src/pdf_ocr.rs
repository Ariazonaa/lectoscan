//! Makes a scanned PDF from any program searchable: reads the text on its pictures and adds it as
//! an invisible layer, like the one in our own files (see [`crate::pdf`]).
//!
//! The file itself stays as it is, byte for byte; what is new follows behind it (an incremental
//! update). So no picture is encoded again and nothing on a page is lost. A page that has text
//! already is left alone, as is one whose picture is packed in a way this module does not know
//! (JBIG2, JPEG 2000, LZW). Lines and shapes are not drawn: the recognition sees the pictures only.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use image::{GrayImage, Luma, imageops};

use crate::ocr::{OcrError, TextLine};
use crate::pdf::{self, PdfPage};
use crate::pdf_file::{Dict, File, MAX_CONTENT_PARTS, MAX_UNPACKED, Obj, Reader, get, set};

/// The most pages a file may have.
const MAX_PAGES: usize = 5000;
/// Nodes of the page tree waiting to be looked at, at most.
const MAX_NODES: usize = 100_000;
/// What the text may add to a file at most.
const MAX_ADDED: usize = 256 << 20;
/// The most pixels a picture may have.
const MAX_PIXELS: usize = 250_000_000;
/// Pages are put together at this resolution at most, and at least at the lower one.
const DPI: (f64, f64) = (100.0, 400.0);
/// The longest side of a page put together, in pixels.
const MAX_SIDE: f64 = 12_000.0;
/// Pictures on one page, and operators in its content, at most.
const MAX_PICTURES: usize = 3000;
const MAX_OPERATORS: usize = 3_000_000;
/// The font's name on the pages (none a scanner program would use).
const FONT: &str = "LectoscanText";

/// Why a file cannot be made searchable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PdfOcrError {
    #[error("not a PDF file")]
    NoPdf,
    #[error("the PDF has a password or is protected")]
    Protected,
    #[error("the PDF is damaged")]
    Damaged,
    #[error("the PDF has too many pages")]
    TooLong,
    #[error("the PDF takes too much work to read")]
    TooMuch,
    #[error("stopped")]
    Stopped,
    #[error("no text recognition on this system")]
    NoTextRecognition,
}

/// A file with its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Searchable {
    /// The file; the same as before if no page got text.
    pub pdf: Vec<u8>,
    /// All its pages.
    pub pages: usize,
    /// Pages read now.
    pub read: usize,
    /// Pages left alone because they have text already.
    pub had_text: usize,
    /// Pages that got text.
    pub added: usize,
}

/// A page's picture read: the clockwise turn it was read in and its lines; `None` without text
/// recognition.
type Read = Result<Option<(u16, Vec<TextLine>)>, OcrError>;

/// Adds the text on its pictures to `file`, a few pages side by side. `languages` as
/// [`crate::ocr::with_languages`] takes them. Once `stop` is set it ends after the pages at hand.
pub fn make_searchable(
    file: &[u8],
    languages: Option<&[String]>,
    stop: &AtomicBool,
) -> Result<Searchable, PdfOcrError> {
    searchable(file, stop, &|img, dpi, turn| {
        crate::ocr::with_languages(languages, || {
            let jpeg =
                crate::page::encode_luma(img, 90).map_err(|e| OcrError::Decode(e.to_string()))?;
            // as the page is shown, unless its text says otherwise
            let turn = match crate::orient::upright_rotation(&jpeg, dpi) {
                Ok(Some(t)) => t,
                _ => turn,
            };
            let lines = crate::ocr::read_text(&jpeg, turn, dpi)?;
            Ok(lines.map(|l| (turn, l)))
        })
    })
}

/// A page to be written again: its number, and what is new on it.
struct Page {
    no: u32,
    version: u16,
    /// What it says itself, and what it has from the nodes above.
    own: Dict,
    inherited: Rc<Dict>,
    /// Its lower left corner and its size, in points.
    area: [f64; 4],
    turn: u16,
}

impl Page {
    /// With what it inherits. Not kept: pages may share a big list of resources.
    fn dict(&self) -> Dict {
        let mut d = self.own.clone();
        for (k, v) in self.inherited.iter() {
            if !d.iter().any(|(key, _)| key == k) {
                d.push((k.clone(), v.clone()));
            }
        }
        d
    }
}

/// A page's layer of text, and how many states its content leaves saved.
struct Layer<'a> {
    page: &'a Page,
    text: String,
    open: usize,
}

fn searchable(
    bytes: &[u8],
    stop: &AtomicBool,
    read: &(dyn Fn(&GrayImage, u16, u16) -> Read + Sync),
) -> Result<Searchable, PdfOcrError> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(PdfOcrError::NoPdf);
    }
    let file = File::open(bytes, stop).ok_or(PdfOcrError::Damaged)?;
    // why nothing more comes from the file
    let over = || {
        if stop.load(Ordering::Relaxed) {
            Err(PdfOcrError::Stopped)
        } else if file.spent() {
            Err(PdfOcrError::TooMuch)
        } else {
            Ok(())
        }
    };
    if get(&file.trailer, "Encrypt").is_some() {
        return Err(PdfOcrError::Protected);
    }
    let pages = pages(&file).map_err(|e| over().err().unwrap_or(e))?;
    file.allow_pages(pages.len());
    let mut done = Searchable {
        pdf: Vec::new(),
        pages: pages.len(),
        read: 0,
        had_text: 0,
        added: 0,
    };
    let mut codes = pdf::Codes::default();
    let mut layers: Vec<Layer> = Vec::new();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    for batch in pages.chunks(threads.clamp(1, 4)) {
        let mut drawn = Vec::new();
        for p in batch {
            file.next_page();
            let now = draw(&file, p);
            over()?;
            match now {
                Drawn::Text => done.had_text += 1,
                Drawn::Nothing => {}
                Drawn::Picture(img, dpi, open) => drawn.push((p, img, dpi, open)),
            }
        }
        let texts: Vec<Read> = std::thread::scope(|s| {
            let jobs: Vec<_> = drawn
                .iter()
                .map(|(p, img, dpi, _)| {
                    let turn = p.turn;
                    s.spawn(move || read(img, *dpi, turn))
                })
                .collect();
            jobs.into_iter()
                .map(|j| {
                    j.join()
                        .unwrap_or_else(|_| Err(OcrError::Ocr("crashed".into())))
                })
                .collect()
        });
        for ((p, img, dpi, open), text) in drawn.iter().zip(texts) {
            let (rotate, text) = match text {
                Ok(Some(t)) => t,
                Ok(None) => return Err(PdfOcrError::NoTextRecognition),
                Err(_) => continue,
            };
            done.read += 1;
            let layer = pdf::text_layer(
                &PdfPage {
                    jpeg: &[],
                    ccitt: None,
                    mrc: None,
                    width: img.width(),
                    height: img.height(),
                    dpi: *dpi,
                    rotate,
                    text: &text,
                },
                FONT,
                &mut codes,
            );
            if !layer.is_empty() {
                layers.push(Layer {
                    page: p,
                    text: layer,
                    open: *open,
                });
            }
        }
    }
    done.added = layers.len();
    done.pdf = if layers.is_empty() {
        bytes.to_vec()
    } else {
        file.next_page();
        update(&file, &layers, &codes).ok_or(PdfOcrError::Damaged)?
    };
    Ok(done)
}

/// The file's pages in order.
fn pages(file: &File) -> Result<Vec<Page>, PdfOcrError> {
    let damaged = PdfOcrError::Damaged;
    let root = file.dict(&file.trailer, "Root").ok_or(damaged)?;
    let top = get(&root, "Pages").cloned().ok_or(damaged)?;
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // (node, what it inherits)
    let mut todo = vec![(top, Rc::new(Dict::new()))];
    while let Some((node, mut inherited)) = todo.pop() {
        let Obj::Ref(no, version) = node else {
            return Err(damaged);
        };
        if !seen.insert(no) {
            return Err(damaged);
        }
        let Some((Obj::Dict(d), _)) = file.object(no) else {
            return Err(damaged);
        };
        if let Some(Obj::Array(kids)) = file.value(&d, "Kids") {
            for key in ["Resources", "MediaBox", "Rotate"] {
                if let Some(v) = get(&d, key) {
                    set(Rc::make_mut(&mut inherited), key, v.clone());
                }
            }
            if todo.len() + kids.len() > MAX_NODES {
                return Err(PdfOcrError::TooLong);
            }
            todo.extend(kids.into_iter().rev().map(|k| (k, inherited.clone())));
            continue;
        }
        if out.len() == MAX_PAGES {
            return Err(PdfOcrError::TooLong);
        }
        let value = |key: &str| file.follow(get(&d, key).or_else(|| get(&inherited, key))?);
        let corners = value("MediaBox").and_then(|b| {
            let b = b.array()?;
            let n = b.iter().map(|v| file.follow(v)?.num());
            <[f64; 4]>::try_from(n.collect::<Option<Vec<f64>>>()?).ok()
        });
        // US letter is the usual stand-in for a missing size
        let [a, b, c, e] = corners.unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let turn = value("Rotate").and_then(|r| r.num());
        out.push(Page {
            no,
            version,
            own: d,
            inherited,
            area: [a.min(c), b.min(e), (c - a).abs(), (e - b).abs()],
            turn: (turn.unwrap_or(0.0) as i64).rem_euclid(360) as u16 / 90 * 90,
        });
    }
    if out.is_empty() {
        return Err(damaged);
    }
    Ok(out)
}

/// A transformation `[a b c d e f]` as PDF writes it.
type Matrix = [f64; 6];

/// First `m`, then `n`.
fn then(m: Matrix, n: Matrix) -> Matrix {
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

fn matrix(o: &[Obj]) -> Option<Matrix> {
    let n: Vec<f64> = o.iter().map(Obj::num).collect::<Option<_>>()?;
    n.try_into().ok()
}

/// A picture on a page: its object, how many pixels wide it is, where it goes, and the grey it is
/// stamped in if it is a mask.
struct Placed {
    no: u32,
    wide: Option<f64>,
    to: Matrix,
    ink: u8,
}

enum Drawn {
    /// The page has text already.
    Text,
    /// There is no picture on it, or one that cannot be unpacked.
    Nothing,
    /// The picture, its resolution, and how many states the content leaves saved.
    Picture(GrayImage, u16, usize),
}

/// The pictures of a page put together as it lies in the file (not turned).
fn draw(file: &File, p: &Page) -> Drawn {
    let [x, y, w, h] = p.area;
    if !(w >= 1.0 && h >= 1.0 && w <= 20_000.0 && h <= 20_000.0) {
        return Drawn::Nothing;
    }
    let mut look = Look {
        file,
        pictures: Vec::new(),
        text: false,
        strange: false,
        left: MAX_OPERATORS,
        open: 0,
    };
    let dict = p.dict();
    let Some(content) = content(file, &dict) else {
        return Drawn::Nothing;
    };
    let resources = file.dict(&dict, "Resources").unwrap_or_default();
    look.content(&content, &resources, [1.0, 0.0, 0.0, 1.0, -x, -y], 0);
    if look.text {
        return Drawn::Text;
    }
    if look.strange || look.pictures.is_empty() {
        return Drawn::Nothing;
    }
    let long = |a: f64, b: f64| a.hypot(b).max(0.01);
    let finest = look
        .pictures
        .iter()
        .filter_map(|i| Some(i.wide? * 72.0 / long(i.to[0], i.to[1])))
        .fold(0.0, f64::max);
    let dpi = finest
        .clamp(DPI.0, DPI.1)
        .min(MAX_SIDE * 72.0 / w.max(h))
        .round()
        .max(1.0);
    let s = dpi / 72.0;
    let (cw, ch) = ((w * s).round().max(1.0), (h * s).round().max(1.0));
    let mut canvas = GrayImage::from_pixel(cw as u32, ch as u32, Luma([255]));
    for i in &look.pictures {
        let Some(mut img) = picture(file, i) else {
            return Drawn::Nothing;
        };
        // from the unit square to pixels, y downwards
        let to = then(i.to, [s, 0.0, 0.0, -s, 0.0, ch]);
        img.shrink(long(to[0], to[1]), long(to[2], to[3]));
        // twice the page when it covers all of it
        if file.work(2 * (cw * ch) as usize).is_none() {
            return Drawn::Nothing;
        }
        img.stamp(&mut canvas, to);
    }
    Drawn::Picture(canvas, dpi as u16, look.open)
}

/// The content of a page, its streams one after the other.
fn content(file: &File, page: &Dict) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for part in content_parts(file, page) {
        let Obj::Ref(no, _) = part else { return None };
        let (Obj::Dict(d), Some(data)) = file.object(no)? else {
            return None;
        };
        out.extend_from_slice(&file.unfiltered(&d, data)?);
        out.push(b'\n');
        if out.len() > MAX_UNPACKED {
            return None;
        }
    }
    Some(out)
}

/// The references to a page's content streams.
fn content_parts(file: &File, page: &Dict) -> Vec<Obj> {
    match get(page, "Contents") {
        None => Vec::new(),
        Some(c) => match file.follow(c) {
            Some(Obj::Array(a)) => a,
            _ => vec![c.clone()],
        },
    }
}

/// Looks through the content of a page for pictures and text.
struct Look<'a, 'b> {
    file: &'a File<'b>,
    pictures: Vec<Placed>,
    text: bool,
    /// Something this module cannot draw.
    strange: bool,
    /// Operators left to look at.
    left: usize,
    /// How many states the page's own content saves (`q`) without taking them back (`Q`).
    open: usize,
}

impl Look<'_, '_> {
    fn content(&mut self, content: &[u8], resources: &Dict, base: Matrix, depth: usize) {
        if self.file.work(content.len() * 8).is_none() {
            self.strange = true;
            return;
        }
        let mut r = Reader::new(content, 0);
        r.most = MAX_CONTENT_PARTS;
        let mut args: Vec<Obj> = Vec::new();
        let mut now = (base, 0_u8);
        let mut kept = Vec::new();
        loop {
            let from = r.at;
            let Some(o) = r.object() else {
                // past a stray bracket
                r.at = r.at.max(from) + 1;
                if r.at >= content.len() {
                    return;
                }
                continue;
            };
            let Obj::Op(op) = o else {
                if args.len() < 64 {
                    args.push(o);
                }
                continue;
            };
            if self.left == 0 || self.text || self.pictures.len() > MAX_PICTURES {
                self.strange |= !self.text;
                return;
            }
            self.left -= 1;
            let n: Vec<f64> = args.iter().filter_map(Obj::num).collect();
            match (op.as_slice(), n.as_slice()) {
                (b"q", _) if kept.len() < 1000 => {
                    kept.push(now);
                    self.open += usize::from(depth == 0);
                }
                (b"q", _) => self.strange = true,
                (b"Q", _) => match kept.pop() {
                    Some(k) => {
                        now = k;
                        self.open -= usize::from(depth == 0);
                    }
                    // more than were saved: around it, this would take back what is ours
                    None => self.strange |= depth == 0,
                },
                (b"cm", _) => {
                    if let Some(m) = matrix(&args) {
                        now.0 = then(m, now.0);
                    }
                }
                (b"g", [v]) => now.1 = grey(*v, *v, *v),
                (b"rg", [r, g, b]) => now.1 = grey(*r, *g, *b),
                (b"k", [c, m, y, k]) => now.1 = grey(1.0 - c - k, 1.0 - m - k, 1.0 - y - k),
                (b"Tj" | b"TJ" | b"'" | b"\"", _) => self.text |= args.iter().any(has_letters),
                // a picture in the content itself: too small to be a scan
                (b"BI", _) => {
                    let rest = &content[r.at..];
                    let end = rest
                        .windows(4)
                        .position(|w| {
                            w[0].is_ascii_whitespace()
                                && &w[1..3] == b"EI"
                                && w[3].is_ascii_whitespace()
                        })
                        .unwrap_or(rest.len());
                    r.at += (end + 3).min(rest.len());
                    self.strange = true;
                }
                (b"Do", _) => {
                    if let Some(Obj::Name(name)) = args.last() {
                        self.object(name, resources, now, depth);
                    }
                }
                _ => {}
            }
            args.clear();
        }
    }

    /// `Do`: a picture, or a form with a content of its own.
    fn object(&mut self, name: &[u8], resources: &Dict, now: (Matrix, u8), depth: usize) {
        let all = self.file.dict(resources, "XObject").unwrap_or_default();
        let at = all.iter().find(|(k, _)| k == name).map(|(_, v)| v);
        let Some(Obj::Ref(no, _)) = at else { return };
        let Some((Obj::Dict(d), Some(data))) = self.file.object(*no) else {
            return;
        };
        match self.file.value(&d, "Subtype").as_ref().and_then(Obj::name) {
            Some(b"Image") => self.pictures.push(Placed {
                no: *no,
                wide: self
                    .file
                    .value(&d, "Width")
                    .and_then(|w| w.count())
                    .map(|w| w as f64),
                to: now.0,
                ink: now.1,
            }),
            Some(b"Form") if depth < 8 => {
                let Some(content) = self.file.unfiltered(&d, data) else {
                    self.strange = true;
                    return;
                };
                let m = match self.file.value(&d, "Matrix") {
                    Some(Obj::Array(a)) => matrix(&a),
                    _ => None,
                };
                let to = m.map_or(now.0, |m| then(m, now.0));
                let own = self.file.dict(&d, "Resources");
                self.content(&content, own.as_ref().unwrap_or(resources), to, depth + 1);
            }
            _ => self.strange = true,
        }
    }
}

fn has_letters(o: &Obj) -> bool {
    match o {
        Obj::Str(s) => s.iter().any(|b| !matches!(b, 0 | b' ')),
        Obj::Array(a) => a.iter().any(has_letters),
        _ => false,
    }
}

fn grey(r: f64, g: f64, b: f64) -> u8 {
    let part = |v: f64, share: f64| v.clamp(0.0, 1.0) * share;
    ((part(r, 0.299) + part(g, 0.587) + part(b, 0.114)) * 255.0).round() as u8
}

/// A picture unpacked, and how much of it covers what lies below.
struct Unpacked {
    grey: GrayImage,
    cover: Option<GrayImage>,
}

impl Unpacked {
    /// Down to about the size it is shown in, so that no thin line falls between two pixels.
    fn shrink(&mut self, wide: f64, high: f64) {
        let small = |img: &GrayImage| {
            let fit = |now: u32, to: f64| {
                if f64::from(now) > to * 1.1 {
                    (to.ceil() as u32).clamp(1, now)
                } else {
                    now
                }
            };
            let (w, h) = (fit(img.width(), wide), fit(img.height(), high));
            ((w, h) != img.dimensions()).then(|| imageops::thumbnail(img, w, h))
        };
        if let Some(s) = small(&self.grey) {
            self.grey = s;
        }
        if let Some(s) = self.cover.as_ref().and_then(small) {
            self.cover = Some(s);
        }
    }

    /// Onto the page; `to` maps the unit square to its pixels.
    fn stamp(&self, canvas: &mut GrayImage, to: Matrix) {
        let [a, b, c, d, e, f] = to;
        let det = a * d - b * c;
        if !det.is_finite() || det.abs() < 1e-9 {
            return;
        }
        let xs = [e, e + a, e + c, e + a + c];
        let ys = [f, f + b, f + d, f + b + d];
        let range = |v: [f64; 4], end: u32| {
            let low = v.iter().copied().fold(f64::MAX, f64::min).floor();
            let high = v.iter().copied().fold(f64::MIN, f64::max).ceil();
            let end = f64::from(end);
            low.clamp(0.0, end) as u32..high.clamp(0.0, end) as u32
        };
        let at = |img: &GrayImage, u: f64, v: f64| {
            let (w, h) = img.dimensions();
            let x = ((u * f64::from(w)) as u32).min(w - 1);
            let y = (((1.0 - v) * f64::from(h)) as u32).min(h - 1);
            u32::from(img.get_pixel(x, y).0[0])
        };
        let (columns, rows) = (range(xs, canvas.width()), range(ys, canvas.height()));
        for y in rows {
            for x in columns.clone() {
                let (px, py) = (f64::from(x) + 0.5 - e, f64::from(y) + 0.5 - f);
                let u = (px * d - py * c) / det;
                let v = (py * a - px * b) / det;
                if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                    continue;
                }
                let new = at(&self.grey, u, v);
                let cover = self.cover.as_ref().map_or(255, |c| at(c, u, v));
                let below = &mut canvas.get_pixel_mut(x, y).0[0];
                *below = ((new * cover + u32::from(*below) * (255 - cover)) / 255) as u8;
            }
        }
    }
}

/// Unpacks a picture with its mask; `None` if it is packed in a way not known here.
fn picture(file: &File, p: &Placed) -> Option<Unpacked> {
    let (Obj::Dict(dict), data) = file.object(p.no)? else {
        return None;
    };
    let img = samples(file, &dict, data?)?;
    if file.value(&dict, "ImageMask") == Some(Obj::Bool(true)) {
        // black samples (0) are painted, in the colour set before
        let mut cover = img;
        imageops::invert(&mut cover);
        return Some(Unpacked {
            grey: GrayImage::from_pixel(1, 1, Luma([p.ink])),
            cover: Some(cover),
        });
    }
    let mask = |key: &str| {
        let Some(Obj::Ref(no, _)) = get(&dict, key) else {
            return Some(None);
        };
        let (Obj::Dict(d), data) = file.object(*no)? else {
            return None;
        };
        data.map_or(Some(None), |data| samples(file, &d, data).map(Some))
    };
    let cover = match mask("SMask")? {
        Some(m) => Some(m),
        None => mask("Mask")?.map(|mut m| {
            imageops::invert(&mut m);
            m
        }),
    };
    Some(Unpacked { grey: img, cover })
}

/// The samples of an image as grey, 0 to 255.
fn samples(file: &File, d: &Dict, data: &[u8]) -> Option<GrayImage> {
    let w = file.value(d, "Width")?.count()?;
    let h = file.value(d, "Height")?.count()?;
    if w == 0 || h == 0 || w.checked_mul(h)? > MAX_PIXELS {
        return None;
    }
    // its bytes as a colour picture, and the way to grey
    file.work(w * h * 4)?;
    // [1 0] turns the values around
    let turned = match file.value(d, "Decode") {
        Some(Obj::Array(a)) => matches!(a[..], [Obj::Num(a), Obj::Num(b), ..] if a > b),
        _ => false,
    };
    let mut img = None;
    let mut data = std::borrow::Cow::Borrowed(data);
    for (name, parms) in file.filters(d)? {
        if img.is_some() {
            return None;
        }
        match name.as_slice() {
            b"DCTDecode" | b"DCT" => {
                let i = jpeg(&data)?;
                // it may be larger than the file says
                file.work(
                    (i.width() as usize * i.height() as usize * 4).saturating_sub(w * h * 4),
                )?;
                img = Some(i);
            }
            b"CCITTFaxDecode" | b"CCF" => img = Some(fax(file, &parms, &data, w, h)?),
            _ => data = file.unpack(&name, &parms, &data)?.into(),
        }
    }
    let mut img = match img {
        Some(i) => i,
        None => raw(file, d, &data, w, h)?,
    };
    if turned {
        imageops::invert(&mut img);
    }
    Some(img)
}

fn jpeg(data: &[u8]) -> Option<GrayImage> {
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(data), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(65_000);
    limits.max_image_height = Some(65_000);
    limits.max_alloc = Some(MAX_PIXELS as u64 * 3);
    reader.limits(limits);
    Some(reader.decode().ok()?.into_luma8())
}

/// CCITT Group 4; the older kinds are rare in PDF files.
fn fax(file: &File, parms: &Dict, data: &[u8], w: usize, h: usize) -> Option<GrayImage> {
    let on = |key: &str| file.value(parms, key) == Some(Obj::Bool(true));
    let columns = match file.value(parms, "Columns") {
        Some(c) => c.count()?,
        None => 1728,
    };
    let group = file.value(parms, "K").and_then(|k| k.num());
    if group.is_none_or(|k| k >= 0.0) || on("EncodedByteAlign") || columns != w {
        return None;
    }
    let page = crate::tone::decode_g4(data, w as u32, h as u32)?;
    let (black, white) = if on("BlackIs1") { (255, 0) } else { (0, 255) };
    Some(GrayImage::from_fn(w as u32, h as u32, |x, y| {
        Luma([if page.black(x, y) { black } else { white }])
    }))
}

/// How samples become grey.
enum Colors {
    /// Grey, red-green-blue or the four printing colours, by their number.
    Plain(usize),
    /// The grey of each entry of a palette.
    Palette(Vec<u8>),
}

fn colors(file: &File, space: &Obj, depth: usize) -> Option<Colors> {
    let list = match file.follow(space)? {
        Obj::Name(n) => vec![Obj::Name(n)],
        Obj::Array(a) => a,
        _ => return None,
    };
    match file.follow(list.first()?)?.name()? {
        b"DeviceGray" | b"CalGray" | b"G" => Some(Colors::Plain(1)),
        b"DeviceRGB" | b"CalRGB" | b"RGB" => Some(Colors::Plain(3)),
        b"DeviceCMYK" | b"CMYK" => Some(Colors::Plain(4)),
        b"ICCBased" => match file.follow(list.get(1)?)? {
            Obj::Dict(d) => file
                .value(&d, "N")?
                .count()
                .filter(|n| matches!(n, 1 | 3 | 4))
                .map(Colors::Plain),
            _ => None,
        },
        b"Indexed" | b"I" if depth == 0 => {
            let Colors::Plain(n) = colors(file, list.get(1)?, 1)? else {
                return None;
            };
            let table = match list.get(3)? {
                Obj::Ref(no, _) => match file.object(*no)? {
                    (Obj::Str(s), _) => s,
                    (Obj::Dict(d), Some(data)) => file.unfiltered(&d, data)?,
                    _ => return None,
                },
                Obj::Str(s) => s.clone(),
                _ => return None,
            };
            Some(Colors::Palette(
                table.chunks_exact(n).map(one_grey).collect(),
            ))
        }
        _ => None,
    }
}

/// The grey of one colour with a byte per part.
fn one_grey(c: &[u8]) -> u8 {
    let v = |i: usize| f64::from(c[i]) / 255.0;
    match c.len() {
        3 => grey(v(0), v(1), v(2)),
        4 => grey(1.0 - v(0) - v(3), 1.0 - v(1) - v(3), 1.0 - v(2) - v(3)),
        _ => c[0],
    }
}

/// Samples without any packing.
fn raw(file: &File, d: &Dict, data: &[u8], w: usize, h: usize) -> Option<GrayImage> {
    let mask = file.value(d, "ImageMask") == Some(Obj::Bool(true));
    let (bits, colors) = if mask {
        (1, Colors::Plain(1))
    } else {
        (
            file.value(d, "BitsPerComponent")?.count()?,
            colors(file, get(d, "ColorSpace")?, 0)?,
        )
    };
    if !matches!(bits, 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    let parts = match &colors {
        Colors::Plain(n) => *n,
        Colors::Palette(_) => 1,
    };
    let row = (w * parts * bits).div_ceil(8);
    if data.len() < row.checked_mul(h)? {
        return None;
    }
    let most = (1_u32 << bits.min(8)) - 1;
    let mut out = Vec::with_capacity(w * h);
    let mut color = [0_u8; 4];
    for line in data.chunks_exact(row).take(h) {
        for x in 0..w {
            for (i, c) in color[..parts].iter_mut().enumerate() {
                let n = x * parts + i;
                *c = match bits {
                    8 => line[n],
                    16 => line[n * 2],
                    _ => (line[n * bits / 8] >> (8 - bits - n * bits % 8)) & most as u8,
                };
            }
            out.push(match &colors {
                Colors::Palette(p) => *p.get(usize::from(color[0]))?,
                Colors::Plain(_) => {
                    if bits < 8 {
                        for c in &mut color[..parts] {
                            *c = (u32::from(*c) * 255 / most) as u8;
                        }
                    }
                    one_grey(&color[..parts])
                }
            });
        }
    }
    GrayImage::from_raw(w as u32, h as u32, out)
}

/// The file with the pages written again behind it, each with its layer of text.
fn update(file: &File, layers: &[Layer], codes: &pdf::Codes) -> Option<Vec<u8>> {
    let mut start = file.b.to_vec();
    if !start.ends_with(b"\n") {
        start.push(b'\n');
    }
    let mut w = pdf::Writer::behind(start, file.next as usize - 1);
    let font = file.next;
    pdf::write_text_font(&mut w, font as usize, codes);
    // whatever a page's own content leaves set is undone before the text
    let open = w.next();
    w.stream("", b"q");
    let mut pages = Vec::new();
    let mut added = 0;
    for l in layers {
        let p = l.page;
        let dict = p.dict();
        let [x, y, ..] = p.area;
        let text = format!(
            "{}Q\nq 1 0 0 1 {} {} cm\n{}\nQ",
            "Q ".repeat(l.open),
            pdf::num(x),
            pdf::num(y),
            l.text
        );
        let close = w.next();
        w.stream("", text.as_bytes());
        let new = |no: usize| Obj::Ref(no as u32, 0);
        let mut parts = vec![new(open)];
        parts.extend(content_parts(file, &dict));
        parts.push(new(close));
        let mut resources = file.dict(&dict, "Resources").unwrap_or_default();
        let mut fonts = file.dict(&resources, "Font").unwrap_or_default();
        set(&mut fonts, FONT, new(font as usize));
        set(&mut resources, "Font", Obj::Dict(fonts));
        let mut d = dict;
        set(&mut d, "Resources", Obj::Dict(resources));
        set(&mut d, "Contents", Obj::Array(parts));
        let mut source = Vec::new();
        Obj::Dict(d).write(&mut source);
        added += source.len() + text.len();
        if added > MAX_ADDED {
            return None;
        }
        pages.push((p.no as usize, p.version, source));
    }
    let first = file.next as usize;
    let mut places: Vec<(usize, u16, usize)> = w.offsets[first - 1..]
        .iter()
        .enumerate()
        .map(|(i, at)| (first + i, 0, *at))
        .collect();
    let mut size = w.next();
    let mut out = w.out;
    for (no, version, source) in pages {
        places.push((no, version, out.len()));
        out.extend_from_slice(format!("{no} {version} obj\n").as_bytes());
        out.extend_from_slice(&source);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    let mut trailer = Dict::new();
    for key in ["Root", "Info"] {
        if let Some(v) = get(&file.trailer, key) {
            set(&mut trailer, key, v.clone());
        }
    }
    if let Some(Obj::Array(id)) = file.value(&file.trailer, "ID")
        && let Some(first) = id.first()
    {
        let new = Obj::Str(pdf::file_id(&out).to_vec());
        set(&mut trailer, "ID", Obj::Array(vec![first.clone(), new]));
    }
    set(&mut trailer, "Prev", Obj::Num(file.xref_at as f64));
    if file.xref_stream {
        // a file with cross-reference streams goes on with one; it lists itself, too
        places.push((size, 0, xref));
        places.sort_unstable();
        let mut rows = Vec::new();
        let mut index = Vec::new();
        for (no, version, at) in &places {
            index.extend([Obj::Num(*no as f64), Obj::Num(1.0)]);
            rows.push(1);
            rows.extend_from_slice(&(*at as u64).to_be_bytes());
            rows.extend_from_slice(&version.to_be_bytes());
        }
        let own = size;
        size += 1;
        set(&mut trailer, "Size", Obj::Num(size as f64));
        set(&mut trailer, "Type", Obj::Name(b"XRef".to_vec()));
        set(&mut trailer, "Index", Obj::Array(index));
        let widths = [1.0, 8.0, 2.0].map(Obj::Num).to_vec();
        set(&mut trailer, "W", Obj::Array(widths));
        set(&mut trailer, "Length", Obj::Num(rows.len() as f64));
        out.extend_from_slice(format!("{own} 0 obj\n").as_bytes());
        Obj::Dict(trailer).write(&mut out);
        out.extend_from_slice(b"\nstream\n");
        out.extend_from_slice(&rows);
        out.extend_from_slice(b"\nendstream\nendobj\n");
    } else {
        places.sort_unstable();
        out.extend_from_slice(b"xref\n");
        for (no, version, at) in &places {
            // ten digits is all a table has
            if *at > 9_999_999_999 {
                return None;
            }
            out.extend_from_slice(format!("{no} 1\n{at:010} {version:05} n \n").as_bytes());
        }
        set(&mut trailer, "Size", Obj::Num(size as f64));
        out.extend_from_slice(b"trailer\n");
        Obj::Dict(trailer).write(&mut out);
        out.push(b'\n');
    }
    out.extend_from_slice(format!("startxref\n{xref}\n%%EOF\n").as_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::TextWord;
    use std::sync::Mutex;

    static NEVER: AtomicBool = AtomicBool::new(false);

    /// A sheet with a dark bar near its top left corner.
    fn sheet() -> GrayImage {
        GrayImage::from_fn(400, 600, |x, y| {
            Luma([if (40..200).contains(&x) && (60..90).contains(&y) {
                0
            } else {
                255
            }])
        })
    }

    /// A PDF from its objects (`{n}` is not replaced, the numbers are 1, 2, 3, …).
    fn pdf(objects: &[Vec<u8>], trailer: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut table = String::new();
        for (i, o) in objects.iter().enumerate() {
            table += &format!("{:010} 00000 n \n", out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let at = out.len();
        let size = objects.len() + 1;
        out.extend_from_slice(
            format!(
                "xref\n0 {size}\n0000000000 65535 f \n{table}trailer\n<< /Size {size} /Root 1 0 R \
                 {trailer} >>\nstartxref\n{at}\n%%EOF\n"
            )
            .as_bytes(),
        );
        out
    }

    fn stream(keys: &str, data: &[u8]) -> Vec<u8> {
        let mut o = format!("<< {keys} /Length {} >>\nstream\n", data.len()).into_bytes();
        o.extend_from_slice(data);
        o.extend_from_slice(b"\nendstream");
        o
    }

    /// One page of 300 x 450 points with `content` and the image `image` as /I.
    fn one_page(page: &str, content: &str, image: Vec<u8>) -> Vec<u8> {
        pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [10 20 310 470] >>".to_vec(),
                format!(
                    "<< /Type /Page /Parent 2 0 R {page} /Contents 4 0 R \
                     /Resources << /XObject << /I 5 0 R >> >> >>"
                )
                .into_bytes(),
                stream("", content.as_bytes()),
                image,
            ],
            "/ID [<00> <00>]",
        )
    }

    fn grey_image(img: &GrayImage) -> Vec<u8> {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(img.as_raw(), 6);
        stream(
            "/Subtype /Image /Width 400 /Height 600 /BitsPerComponent 8 /ColorSpace /DeviceGray \
             /Filter /FlateDecode",
            &packed,
        )
    }

    const FULL: &str = "q 300 0 0 450 10 20 cm /I Do Q";

    fn word(text: &str) -> Vec<TextLine> {
        vec![TextLine {
            words: vec![TextWord {
                text: text.into(),
                left: 40.0,
                top: 60.0,
                width: 160.0,
                height: 30.0,
            }],
        }]
    }

    /// A picture shown to the reader, its resolution and the page's turn.
    type Shown = (GrayImage, u16, u16);

    /// Runs with a reader that finds one word; also the pictures it was shown.
    fn run(bytes: &[u8]) -> (Result<Searchable, PdfOcrError>, Vec<Shown>) {
        let shown = Mutex::new(Vec::new());
        let done = searchable(bytes, &NEVER, &|img, dpi, turn| {
            shown.lock().unwrap().push((img.clone(), dpi, turn));
            Ok(Some((turn, word("Wort"))))
        });
        (done, shown.into_inner().unwrap())
    }

    /// Where the dark bar of [`sheet`] is in `img`: left, top, right, bottom in percent.
    fn bar(img: &GrayImage) -> [u32; 4] {
        let dark = img.enumerate_pixels().filter(|(_, _, p)| p.0[0] < 100);
        let (w, h) = img.dimensions();
        let mut b = [100, 100, 0, 0];
        for (x, y, _) in dark {
            let (x, y) = (x * 100 / w, y * 100 / h);
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
        b
    }

    /// A pixel more or less at each side is rounding.
    fn near(a: [u32; 4], b: [u32; 4]) {
        let off = a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 1);
        assert!(!off, "{a:?} is not {b:?}");
    }

    #[test]
    fn a_scan_gets_its_text_and_stays_as_it_is() {
        let before = one_page("", FULL, grey_image(&sheet()));
        let (done, shown) = run(&before);
        let done = done.unwrap();
        assert_eq!((done.pages, done.read, done.had_text), (1, 1, 0));
        assert!(done.pdf.starts_with(&before), "nothing changed");
        let [(img, dpi, 0)] = &shown[..] else {
            panic!("one page shown")
        };
        assert_eq!((*dpi, img.dimensions()), (100, (417, 625)));
        near(bar(img), [10, 10, 49, 14]);

        // the file reads again: the page now has text, so it is left alone
        let (again, shown) = run(&done.pdf);
        let again = again.unwrap();
        assert_eq!((again.read, again.had_text, shown.len()), (0, 1, 0));
        assert_eq!(again.pdf, done.pdf);
        let f = File::open(&done.pdf, &NEVER).unwrap();
        let Some((Obj::Dict(p), _)) = f.object(3) else {
            panic!("page")
        };
        assert_eq!(content_parts(&f, &p).len(), 3);
        let r = f.dict(&p, "Resources").unwrap();
        assert!(get(&r, "XObject").is_some() && get(&r, "Font").is_some());
    }

    #[test]
    fn our_own_files_get_text_too() {
        let jpeg = crate::page::encode_luma(&sheet(), 90).unwrap();
        let page = |rotate| PdfPage {
            jpeg: &jpeg,
            ccitt: None,
            mrc: None,
            width: 400,
            height: 600,
            dpi: 200,
            rotate,
            text: &[],
        };
        let before = crate::pdf::write_pdf(&[page(0), page(90)]).unwrap();
        let (done, shown) = run(&before);
        assert_eq!(done.unwrap().read, 2);
        let mut turns: Vec<u16> = shown.iter().map(|s| s.2).collect();
        turns.sort_unstable();
        assert_eq!(turns, [0, 90]);
        assert!(
            shown
                .iter()
                .all(|s| s.1 == 200 && s.0.dimensions() == (400, 600))
        );
    }

    #[test]
    fn pictures_in_every_usual_packing_look_the_same() {
        let s = sheet();
        let head = "/Subtype /Image /Width 400 /Height 600";
        let mut bits = crate::tone::Bilevel::new(400, 600);
        for (x, y, p) in s.enumerate_pixels() {
            if p.0[0] == 0 {
                bits.set_black(x, y);
            }
        }
        let g4 = crate::tone::ccitt_g4(&bits);
        let flat = |v: Vec<u8>| miniz_oxide::deflate::compress_to_vec_zlib(&v, 6);
        let one_bit = |set: u8| {
            let rows = s.as_raw().chunks(400);
            flat(
                rows.flat_map(|r| r.chunks(8))
                    .map(|c| {
                        c.iter()
                            .fold(0, |b, p| (b << 1) | u8::from((*p == set) as u8 == 1))
                    })
                    .collect(),
            )
        };
        let pictures = [
            stream(
                &format!("{head} /BitsPerComponent 8 /ColorSpace /DeviceGray /Filter [/DCTDecode]"),
                &crate::page::encode_luma(&s, 90).unwrap(),
            ),
            stream(
                &format!(
                    "{head} /BitsPerComponent 1 /ColorSpace /DeviceGray /Filter /CCITTFaxDecode \
                     /DecodeParms << /K -1 /Columns 400 >>"
                ),
                &g4,
            ),
            // a mask stamped in black: 0 paints
            stream(
                &format!("{head} /ImageMask true /Filter /FlateDecode"),
                &one_bit(255),
            ),
            stream(
                &format!("{head} /ImageMask true /Decode [1 0] /Filter /FlateDecode"),
                &one_bit(0),
            ),
            stream(
                &format!(
                    "{head} /BitsPerComponent 1 /ColorSpace [/Indexed /DeviceRGB 1 <FFFFFF000000>] \
                     /Filter /FlateDecode"
                ),
                &one_bit(0),
            ),
            stream(
                &format!(
                    "{head} /BitsPerComponent 8 /ColorSpace /DeviceRGB /Filter /FlateDecode \
                     /DecodeParms << /Predictor 15 /Colors 3 /Columns 400 >>"
                ),
                &flat(
                    s.as_raw()
                        .chunks(400)
                        .flat_map(|r| std::iter::once(0).chain(r.iter().flat_map(|p| [*p; 3])))
                        .collect(),
                ),
            ),
            stream(
                &format!("{head} /BitsPerComponent 8 /ColorSpace /DeviceCMYK /Filter /FlateDecode"),
                &flat(s.as_raw().iter().flat_map(|p| [0, 0, 0, 255 - p]).collect()),
            ),
        ];
        for (n, p) in pictures.into_iter().enumerate() {
            let (done, shown) = run(&one_page("", FULL, p));
            assert_eq!(done.unwrap().read, 1, "picture {n}");
            near(bar(&shown[0].0), [10, 10, 49, 14]);
        }
        // one it does not know is left alone
        let jbig2 = stream(
            &format!("{head} /BitsPerComponent 1 /ColorSpace /DeviceGray /Filter /JBIG2Decode"),
            b"x",
        );
        let before = one_page("", FULL, jbig2);
        let done = run(&before).0.unwrap();
        assert_eq!((done.read, done.pdf == before), (0, true));
    }

    #[test]
    fn a_page_of_strips_or_upside_down_pictures_is_put_together() {
        // drawn in two halves, clipped by nothing: the same picture twice, moved
        let strips = "q 300 0 0 225 10 245 cm /I Do Q q 300 0 0 225 10 20 cm /I Do Q";
        let (_, shown) = run(&one_page("", strips, grey_image(&sheet())));
        near(bar(&shown[0].0), [10, 5, 49, 57]);
        let flipped = "300 0 0 -450 10 470 cm /I Do";
        let (_, shown) = run(&one_page("", flipped, grey_image(&sheet())));
        near(bar(&shown[0].0), [10, 85, 49, 89]);
    }

    #[test]
    fn a_page_with_text_is_left_alone() {
        let text = format!("{FULL} BT /F 12 Tf (Hallo) Tj ET");
        let before = one_page("", &text, grey_image(&sheet()));
        let (done, shown) = run(&before);
        let done = done.unwrap();
        assert_eq!((done.read, done.had_text, shown.len()), (0, 1, 0));
        assert_eq!(done.pdf, before);
    }

    #[test]
    fn what_cannot_be_done_is_said() {
        let good = one_page("", FULL, grey_image(&sheet()));
        assert_eq!(run(b"GIF89a").0, Err(PdfOcrError::NoPdf));
        assert_eq!(run(&good[..good.len() / 2]).0, Err(PdfOcrError::Damaged));
        let text = String::from_utf8_lossy(&good);
        assert!(text.contains("/ID [<00> <00>]"));
        let at = good.windows(4).rposition(|w| w == b"/ID ").unwrap();
        let mut locked = good.clone();
        locked.splice(at..at, *b"/Encrypt 5 0 R ");
        assert_eq!(run(&locked).0, Err(PdfOcrError::Protected));
        assert_eq!(
            searchable(&good, &NEVER, &|_, _, _| Ok(None)),
            Err(PdfOcrError::NoTextRecognition)
        );
        // a reading that fails leaves the page as it is
        let done = searchable(&good, &NEVER, &|_, _, _| Err(OcrError::Ocr("no".into()))).unwrap();
        assert_eq!((done.read, done.pdf == good), (0, true));
    }

    #[test]
    fn states_left_saved_are_taken_back_before_the_text() {
        let left = "q 1 0 0 1 100 100 cm q 300 0 0 450 -90 -80 cm /I Do";
        let done = run(&one_page("", left, grey_image(&sheet()))).0.unwrap();
        assert_eq!(done.read, 1);
        let text = String::from_utf8_lossy(&done.pdf).into_owned();
        assert!(
            text.contains("stream\nQ Q Q\nq 1 0 0 1 10 20 cm\n"),
            "two and ours"
        );
        // more taken back than saved: ours would go with them
        let more = format!("{FULL} Q");
        let before = one_page("", &more, grey_image(&sheet()));
        assert_eq!(run(&before).0.unwrap().pdf, before);
    }

    #[test]
    fn a_reading_can_be_stopped() {
        let stop = AtomicBool::new(false);
        let good = one_page("", FULL, grey_image(&sheet()));
        let done = searchable(&good, &stop, &|_, _, turn| Ok(Some((turn, Vec::new()))));
        assert_eq!(done.unwrap().read, 1);
        stop.store(true, Ordering::Relaxed);
        let done = searchable(&good, &stop, &|_, _, _| panic!("read"));
        assert!(done.is_err());
    }

    /// Small files that would take hours or all the memory end soon, and unharmed.
    #[test]
    fn small_files_cannot_ask_for_endless_work() {
        let flat = |v: &[u8]| miniz_oxide::deflate::compress_to_vec_zlib(v, 6);
        let with = |content: &str, five: Vec<u8>| {
            let started = std::time::Instant::now();
            let before = one_page("", content, five);
            assert!(before.len() < 400_000);
            let done = run(&before).0;
            assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
            if let Ok(d) = done {
                assert_eq!((d.read, d.pdf == before), (0, true));
            }
        };
        // a form of blanks, and a big picture, again and again
        let form = stream(
            "/Subtype /Form /Filter /FlateDecode",
            &flat(&vec![b' '; 32 << 20]),
        );
        with(&"/I Do ".repeat(3000), form);
        let big = stream(
            "/Subtype /Image /Width 8000 /Height 8000 /BitsPerComponent 8 /ColorSpace /DeviceGray \
             /Filter /FlateDecode",
            &flat(&vec![255; 64_000_000]),
        );
        with(&"1 0 0 1 0 0 cm /I Do ".repeat(3000), big);
        // a list of millions of names
        let mut list = vec![b'/'; 64 << 20];
        list[0] = b'[';
        let list = stream("/Subtype /Form /Filter /FlateDecode", &flat(&list));
        with("/I Do", list);
        // the same long table under a thousand addresses
        let mut b = b"%PDF-1.4\n".to_vec();
        let blanks = b.len();
        b.resize(blanks + 1000, b' ');
        b.extend_from_slice(b"xref\n0 100000\n");
        b.extend_from_slice(&b"0000000000 00000 f \n".repeat(100_000));
        b.extend_from_slice(format!("trailer\n<< /Size 9 /Prev {blanks} >>\n").as_bytes());
        let mut at = blanks;
        for _ in 0..3000 {
            let here = b.len();
            b.extend_from_slice(
                format!(
                    "xref\ntrailer\n<< /Size 9 /Prev {at} /XRefStm {} >>\n",
                    blanks + here % 1000
                )
                .as_bytes(),
            );
            at = here;
        }
        b.extend_from_slice(format!("startxref\n{at}\n%%EOF\n").as_bytes());
        let started = std::time::Instant::now();
        assert!(run(&b).0.is_err());
        assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
    }

    /// Damaged files give an error or a file, never a crash or an endless run.
    #[test]
    fn damaged_files_never_crash() {
        let small = GrayImage::from_pixel(8, 8, Luma([0]));
        let image = stream(
            "/Subtype /Image /Width 8 /Height 8 /BitsPerComponent 8 /ColorSpace /DeviceGray",
            small.as_raw(),
        );
        let good = one_page("", FULL, image);
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below as u64) as usize
        };
        let quick = |b: &[u8]| {
            searchable(b, &NEVER, &|img, _, turn| {
                assert!(img.width() > 0);
                Ok(Some((turn, word("x"))))
            })
        };
        assert_eq!(quick(&good).unwrap().read, 1);
        let bytes = b"0123456789<>[]()/ \nRq%-.";
        let mut whole = 0;
        for _ in 0..3000 {
            let mut b = good.clone();
            for _ in 0..=next(4) {
                let at = next(b.len());
                match next(3) {
                    0 => b[at] = bytes[next(bytes.len())],
                    1 => {
                        b.remove(at);
                    }
                    _ => b.insert(at, bytes[next(bytes.len())]),
                }
            }
            if let Ok(done) = quick(&b) {
                assert!(done.pdf.starts_with(&b));
                whole += 1;
            }
        }
        assert!(whole > 100, "{whole} still read");
    }
}
