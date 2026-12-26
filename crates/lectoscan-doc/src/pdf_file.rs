//! Reads the objects of a PDF file from any program, as far as [`crate::pdf_ocr`] needs them: the
//! cross-reference tables and streams, object streams and Flate data. The file is not trusted:
//! everything is bounded, nothing panics, and what does not fit gives `None`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Arrays and dictionaries inside each other at most.
const MAX_DEPTH: usize = 40;
/// The most a compressed stream may unpack to.
pub(crate) const MAX_UNPACKED: usize = 256 << 20;
/// Objects inside one object, and inside one in a page's content, at most: each takes some room.
const MAX_PARTS: usize = 1_000_000;
pub(crate) const MAX_CONTENT_PARTS: usize = 100_000;
/// Filters on one stream at most.
const MAX_FILTERS: usize = 8;
/// Reading source costs about this many times what unpacking the same bytes does.
const READING: usize = 8;
/// The work spent on a file at most, in bytes handled (about a nanosecond each): for the file
/// itself, for each page more, and what a single page may take of it. A small file can ask for
/// endless work (the same picture drawn again and again); a real one stays far below.
const WORK: u64 = 4 << 30;
const PAGE_WORK: u64 = 128 << 20;
const ONE_PAGE_WORK: u64 = 2 << 30;
/// The highest object number taken.
const MAX_OBJECTS: usize = 8_000_000;

/// A dictionary, its keys as written (without the slash).
pub(crate) type Dict = Vec<(Vec<u8>, Obj)>;

/// An object, or an operator in a page's content.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Obj {
    Null,
    Bool(bool),
    Num(f64),
    Name(Vec<u8>),
    Str(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    Ref(u32, u16),
    Op(Vec<u8>),
}

pub(crate) fn get<'a>(d: &'a Dict, key: &str) -> Option<&'a Obj> {
    d.iter().find(|(k, _)| k == key.as_bytes()).map(|(_, v)| v)
}

pub(crate) fn set(d: &mut Dict, key: &str, v: Obj) {
    d.retain(|(k, _)| k != key.as_bytes());
    d.push((key.as_bytes().to_vec(), v));
}

impl Obj {
    pub fn num(&self) -> Option<f64> {
        match self {
            Obj::Num(n) if n.is_finite() => Some(*n),
            _ => None,
        }
    }

    /// A whole number from 0 on.
    pub fn count(&self) -> Option<usize> {
        let n = self.num()?;
        (n >= 0.0 && n.fract() == 0.0 && n < 1e15).then_some(n as usize)
    }

    pub fn name(&self) -> Option<&[u8]> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }

    pub fn array(&self) -> Option<&[Obj]> {
        match self {
            Obj::Array(a) => Some(a),
            _ => None,
        }
    }

    /// Writes it as PDF source.
    pub fn write(&self, out: &mut Vec<u8>) {
        match self {
            Obj::Null => out.extend_from_slice(b"null"),
            Obj::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
            Obj::Num(n) if n.fract() == 0.0 => out.extend_from_slice(format!("{n:.0}").as_bytes()),
            Obj::Num(n) => {
                let s = format!("{n:.6}");
                out.extend_from_slice(s.trim_end_matches('0').as_bytes());
            }
            Obj::Name(n) => {
                out.push(b'/');
                out.extend_from_slice(n);
            }
            Obj::Str(s) => {
                out.extend_from_slice(format!("<{}>", crate::pdf_crypt::hex(s)).as_bytes());
            }
            Obj::Array(a) => {
                out.push(b'[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(b' ');
                    }
                    v.write(out);
                }
                out.push(b']');
            }
            Obj::Dict(d) => {
                out.extend_from_slice(b"<<");
                for (k, v) in d {
                    out.extend_from_slice(b" /");
                    out.extend_from_slice(k);
                    out.push(b' ');
                    v.write(out);
                }
                out.extend_from_slice(b" >>");
            }
            Obj::Ref(n, g) => out.extend_from_slice(format!("{n} {g} R").as_bytes()),
            Obj::Op(o) => out.extend_from_slice(o),
        }
    }
}

fn is_space(b: u8) -> bool {
    matches!(b, 0 | b'\t' | b'\n' | 12 | b'\r' | b' ')
}

fn is_delimiter(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// Reads objects one after the other.
pub(crate) struct Reader<'a> {
    pub b: &'a [u8],
    pub at: usize,
    /// How many objects one may hold, and how many the one read now still may.
    pub most: usize,
    left: usize,
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8], at: usize) -> Self {
        Reader {
            b,
            at,
            most: MAX_PARTS,
            left: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }

    /// Past white space and comments.
    pub fn space(&mut self) {
        while let Some(c) = self.peek() {
            if c == b'%' {
                while self.peek().is_some_and(|c| c != b'\n' && c != b'\r') {
                    self.at += 1;
                }
            } else if is_space(c) {
                self.at += 1;
            } else {
                return;
            }
        }
    }

    /// Past `word`, if it comes next.
    pub fn word(&mut self, word: &[u8]) -> bool {
        self.space();
        let there = self.b[self.at.min(self.b.len())..].starts_with(word);
        if there {
            self.at += word.len();
        }
        there
    }

    fn plain(&mut self) -> &'a [u8] {
        let from = self.at;
        while self
            .peek()
            .is_some_and(|c| !is_space(c) && !is_delimiter(c))
        {
            self.at += 1;
        }
        &self.b[from..self.at]
    }

    /// The next object; `None` at the end or where there is none.
    pub fn object(&mut self) -> Option<Obj> {
        self.left = self.most;
        self.nested(0)
    }

    fn nested(&mut self, depth: usize) -> Option<Obj> {
        if depth > MAX_DEPTH || self.left == 0 {
            return None;
        }
        self.left -= 1;
        self.space();
        match self.peek()? {
            b'/' => {
                self.at += 1;
                Some(Obj::Name(self.plain().to_vec()))
            }
            b'(' => self.literal(),
            b'<' if self.b.get(self.at + 1) == Some(&b'<') => {
                self.at += 2;
                let mut d = Dict::new();
                loop {
                    if self.word(b">>") {
                        return Some(Obj::Dict(d));
                    }
                    let Obj::Name(key) = self.nested(depth + 1)? else {
                        return None;
                    };
                    let v = self.nested(depth + 1)?;
                    d.push((key, v));
                }
            }
            b'<' => {
                self.at += 1;
                let mut digits = Vec::new();
                loop {
                    let c = self.peek()?;
                    self.at += 1;
                    match c {
                        b'>' => break,
                        c if is_space(c) => {}
                        c => digits.push(char::from(c).to_digit(16)? as u8),
                    }
                }
                if digits.len() % 2 == 1 {
                    digits.push(0);
                }
                let pairs = digits.as_chunks::<2>().0;
                Some(Obj::Str(pairs.iter().map(|[a, b]| a * 16 + b).collect()))
            }
            b'[' => {
                self.at += 1;
                let mut a = Vec::new();
                loop {
                    if self.word(b"]") {
                        return Some(Obj::Array(a));
                    }
                    a.push(self.nested(depth + 1)?);
                }
            }
            b')' | b'>' | b']' => None,
            b'{' | b'}' => {
                self.at += 1;
                Some(Obj::Op(Vec::new()))
            }
            _ => {
                let word = self.plain();
                let number = std::str::from_utf8(word)
                    .ok()
                    .filter(|w| w.bytes().all(|b| b.is_ascii_digit() || b"+-.".contains(&b)));
                if let Some(w) = number {
                    let n: f64 = w.parse().ok()?;
                    return Some(self.reference(w).unwrap_or(Obj::Num(n)));
                }
                Some(match word {
                    b"null" => Obj::Null,
                    b"true" => Obj::Bool(true),
                    b"false" => Obj::Bool(false),
                    w => Obj::Op(w.to_vec()),
                })
            }
        }
    }

    /// `12 0 R`, after its first number.
    fn reference(&mut self, first: &str) -> Option<Obj> {
        let no: u32 = first.parse().ok()?;
        let mut ahead = Reader::new(self.b, self.at);
        ahead.space();
        let version: u16 = std::str::from_utf8(ahead.plain()).ok()?.parse().ok()?;
        ahead.space();
        if ahead.plain() != b"R" {
            return None;
        }
        self.at = ahead.at;
        Some(Obj::Ref(no, version))
    }

    fn literal(&mut self) -> Option<Obj> {
        self.at += 1;
        let mut out = Vec::new();
        let mut open = 1;
        loop {
            let c = self.peek()?;
            self.at += 1;
            match c {
                b'(' => open += 1,
                b')' => {
                    open -= 1;
                    if open == 0 {
                        return Some(Obj::Str(out));
                    }
                }
                b'\\' => {
                    let c = self.peek()?;
                    self.at += 1;
                    match c {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\n' => {}
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.at += 1;
                            }
                        }
                        b'0'..=b'7' => {
                            let mut v = u32::from(c - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        v = v * 8 + u32::from(d - b'0');
                                        self.at += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        c => out.push(c),
                    }
                    continue;
                }
                _ => {}
            }
            out.push(c);
        }
    }
}

/// Where an object is.
#[derive(Debug, Clone, Copy)]
enum Place {
    Free,
    At(usize),
    /// In an object stream, as its n-th.
    In(u32, usize),
}

/// A PDF file, opened.
pub(crate) struct File<'a> {
    pub b: &'a [u8],
    places: HashMap<u32, Place>,
    /// The newest trailer.
    pub trailer: Dict,
    /// Where the newest cross-reference section starts, and whether it is a stream.
    pub xref_at: usize,
    pub xref_stream: bool,
    /// The first object number not used.
    pub next: u32,
    unpacked: RefCell<HashMap<u32, Option<Rc<Vec<u8>>>>>,
    /// The work left for the file and for the page looked at (see [`WORK`]).
    work: Cell<u64>,
    page_work: Cell<u64>,
    stop: &'a AtomicBool,
}

impl<'a> File<'a> {
    /// Opens `b`; once `stop` is set, nothing more is read (see [`File::spent`]).
    pub fn open(b: &'a [u8], stop: &'a AtomicBool) -> Option<File<'a>> {
        let tail = b.len().saturating_sub(2048);
        let start = tail + b[tail..].windows(9).rposition(|w| w == b"startxref")? + 9;
        let xref_at = Reader::new(b, start).object()?.count()?;
        let mut file = File {
            b,
            places: HashMap::new(),
            trailer: Dict::new(),
            xref_at,
            xref_stream: false,
            next: 1,
            unpacked: RefCell::default(),
            work: Cell::new(WORK),
            page_work: Cell::new(WORK),
            stop,
        };
        let mut todo = vec![xref_at];
        let mut seen = Vec::new();
        while let Some(at) = todo.pop() {
            if seen.contains(&at) || seen.len() > 4000 {
                continue;
            }
            let (trailer, stream) = file.section(at)?;
            // the older section last: what a newer one says counts
            for key in ["Prev", "XRefStm"] {
                todo.extend(get(&trailer, key).and_then(Obj::count));
            }
            if seen.is_empty() {
                file.trailer = trailer;
                file.xref_stream = stream;
            }
            seen.push(at);
        }
        let last = file.places.keys().max().copied().unwrap_or(0) as usize;
        let size = get(&file.trailer, "Size").and_then(Obj::count)?;
        let next = size.max(last + 1);
        if next > MAX_OBJECTS {
            return None;
        }
        file.next = next as u32;
        Some(file)
    }

    /// Takes `n` bytes of work off what is left; `None` when it is used up or the reading is to stop.
    pub fn work(&self, n: usize) -> Option<()> {
        let n = n as u64;
        let (all, page) = (self.work.get(), self.page_work.get());
        self.work.set(all.saturating_sub(n));
        self.page_work.set(page.saturating_sub(n));
        (n <= all && n <= page && !self.stop.load(Ordering::Relaxed)).then_some(())
    }

    /// The work of a file with `n` pages.
    pub fn allow_pages(&self, n: usize) {
        self.work.set(self.work.get() + n as u64 * PAGE_WORK);
    }

    /// Another page is looked at.
    pub fn next_page(&self) {
        self.page_work.set(ONE_PAGE_WORK);
    }

    /// Whether the work for the whole file is used up.
    pub fn spent(&self) -> bool {
        self.work.get() == 0
    }

    fn place(&mut self, no: usize, p: Place) {
        if no < MAX_OBJECTS {
            self.places.entry(no as u32).or_insert(p);
        }
    }

    /// Reads the cross-reference section at `at`: its trailer, and whether it is a stream.
    fn section(&mut self, at: usize) -> Option<(Dict, bool)> {
        let mut r = Reader::new(self.b, at);
        if !r.word(b"xref") {
            let (Obj::Dict(d), Some(data)) = self.read_at(at, None)? else {
                return None;
            };
            self.stream_section(&d, data)?;
            return Some((d, true));
        }
        let mut from = at;
        while !r.word(b"trailer") {
            let first = r.object()?.count()?;
            let count = r.object()?.count()?;
            for no in first..first.checked_add(count)? {
                let offset = r.object()?.count()?;
                r.object()?.count()?;
                match r.object()? {
                    Obj::Op(o) if o == b"n" => self.place(no, Place::At(offset)),
                    Obj::Op(o) if o == b"f" => self.place(no, Place::Free),
                    _ => return None,
                }
            }
            self.work((r.at - from) * READING)?;
            from = r.at;
        }
        self.work((r.at - from) * READING)?;
        match r.object()? {
            Obj::Dict(d) => Some((d, false)),
            _ => None,
        }
    }

    fn stream_section(&mut self, d: &Dict, data: &[u8]) -> Option<()> {
        let rows = self.unfiltered(d, data)?;
        let widths: Vec<usize> = get(d, "W")?
            .array()?
            .iter()
            .map(|w| w.count().filter(|w| *w <= 8))
            .collect::<Option<_>>()?;
        let [kind, second, third] = widths[..] else {
            return None;
        };
        let row = kind + second + third;
        if row == 0 {
            return None;
        }
        let whole = [Obj::Num(0.0), get(d, "Size")?.clone()];
        let index = get(d, "Index").and_then(Obj::array).unwrap_or(&whole);
        let mut rows = rows.chunks_exact(row);
        for part in index.as_chunks::<2>().0 {
            let first = part[0].count()?;
            for no in first..first.checked_add(part[1].count()?)? {
                let Some(r) = rows.next() else {
                    return Some(());
                };
                let int = |b: &[u8]| {
                    b.iter()
                        .fold(0_u64, |n, b| (n << 8) | u64::from(*b))
                        .try_into()
                        .unwrap_or(usize::MAX)
                };
                let (k, rest) = r.split_at(kind);
                let (a, b) = rest.split_at(second);
                match if kind == 0 { 1 } else { int(k) } {
                    0 => self.place(no, Place::Free),
                    1 => self.place(no, Place::At(int(a))),
                    2 => {
                        let holder = u32::try_from(int(a)).ok()?;
                        self.place(no, Place::In(holder, int(b)));
                    }
                    _ => {}
                }
            }
        }
        Some(())
    }

    /// The object at `at` (its number `no`, if given) and the data of a stream.
    fn read_at(&self, at: usize, no: Option<u32>) -> Option<(Obj, Option<&'a [u8]>)> {
        let mut r = Reader::new(self.b, at);
        let found = r.object()?.count()?;
        r.object()?.count()?;
        if !r.word(b"obj") || no.is_some_and(|n| n as usize != found) {
            return None;
        }
        let o = r.object();
        self.work(r.at.saturating_sub(at) * READING)?;
        let o = o?;
        let Obj::Dict(d) = &o else {
            return Some((o, None));
        };
        if !r.word(b"stream") {
            return Some((o, None));
        }
        if self.b.get(r.at) == Some(&b'\r') {
            r.at += 1;
        }
        if self.b.get(r.at) == Some(&b'\n') {
            r.at += 1;
        }
        let rest = self.b.get(r.at..)?;
        let said = match get(d, "Length") {
            // its own length cannot be in a stream
            Some(Obj::Ref(n, _)) if Some(*n) != no => match self.places.get(n) {
                Some(Place::At(at)) => {
                    let mut r = Reader::new(self.b, *at);
                    r.object()?;
                    r.object()?;
                    r.word(b"obj");
                    r.object()?.count()
                }
                _ => None,
            },
            Some(v) => v.count(),
            None => None,
        };
        let ends = |n: &usize| *n <= rest.len() && Reader::new(rest, *n).word(b"endstream");
        let len = match said.filter(ends) {
            Some(n) => n,
            // a wrong length: up to the end mark
            None => {
                let end = rest.windows(9).position(|w| w == b"endstream");
                self.work(end.unwrap_or(rest.len()))?;
                end?
            }
        };
        Some((o, Some(&rest[..len])))
    }

    /// Object `no` and the data of a stream, still packed.
    pub fn object(&self, no: u32) -> Option<(Obj, Option<&'a [u8]>)> {
        match self.places.get(&no)? {
            Place::Free => None,
            Place::At(at) => self.read_at(*at, Some(no)),
            Place::In(holder, index) => {
                let Some(Place::At(at)) = self.places.get(holder) else {
                    return None;
                };
                let (Obj::Dict(d), Some(data)) = self.read_at(*at, Some(*holder))? else {
                    return None;
                };
                let known = self.unpacked.borrow().get(holder).cloned();
                let data = known.unwrap_or_else(|| {
                    let data = self.unfiltered(&d, data).map(Rc::new);
                    let mut all = self.unpacked.borrow_mut();
                    let size = |d: &Option<Rc<Vec<u8>>>| d.as_ref().map_or(0, |d| d.len());
                    if all.values().map(size).sum::<usize>() + size(&data) > MAX_UNPACKED {
                        all.clear();
                    }
                    all.insert(*holder, data.clone());
                    data
                })?;
                let mut heads = Reader::new(&data, 0);
                for _ in 0..*index {
                    heads.object()?;
                    heads.object()?;
                }
                self.work(heads.at * READING)?;
                if heads.object()?.count()? != no as usize {
                    return None;
                }
                let at = get(&d, "First")?.count()? + heads.object()?.count()?;
                let mut r = Reader::new(&data, at);
                let o = r.object();
                self.work(r.at.saturating_sub(at) * READING)?;
                Some((o?, None))
            }
        }
    }

    /// `o`, or the object it points to.
    pub fn follow(&self, o: &Obj) -> Option<Obj> {
        let mut o = o.clone();
        for _ in 0..8 {
            match o {
                Obj::Ref(n, _) => o = self.object(n)?.0,
                o => return Some(o),
            }
        }
        None
    }

    /// The value of `key`, looked up.
    pub fn value(&self, d: &Dict, key: &str) -> Option<Obj> {
        self.follow(get(d, key)?)
    }

    pub fn dict(&self, d: &Dict, key: &str) -> Option<Dict> {
        match self.value(d, key)? {
            Obj::Dict(d) => Some(d),
            _ => None,
        }
    }

    /// The filters of a stream with their parameters, in the order they are taken off.
    pub fn filters(&self, d: &Dict) -> Option<Vec<(Vec<u8>, Dict)>> {
        let list = |key: &str, short: &str| -> Option<Vec<Obj>> {
            let Some(v) = get(d, key).or_else(|| get(d, short)) else {
                return Some(Vec::new());
            };
            match self.follow(v)? {
                Obj::Array(a) => a.iter().map(|v| self.follow(v)).collect(),
                Obj::Null => Some(Vec::new()),
                v => Some(vec![v]),
            }
        };
        let names = list("Filter", "F")?;
        if names.len() > MAX_FILTERS {
            return None;
        }
        let mut parms = list("DecodeParms", "DP")?.into_iter();
        names
            .into_iter()
            .map(|n| {
                let p = match parms.next() {
                    Some(Obj::Dict(d)) => d,
                    _ => Dict::new(),
                };
                Some((n.name()?.to_vec(), p))
            })
            .collect()
    }

    /// The data of a stream that is packed with Flate at most.
    pub fn unfiltered(&self, d: &Dict, data: &[u8]) -> Option<Vec<u8>> {
        self.work(data.len())?;
        let mut data = data.to_vec();
        for (name, parms) in self.filters(d)? {
            data = self.unpack(&name, &parms, &data)?;
        }
        Some(data)
    }

    /// Takes one filter off; `None` for one that is not Flate or does not fit the data.
    pub fn unpack(&self, name: &[u8], parms: &Dict, data: &[u8]) -> Option<Vec<u8>> {
        if !matches!(name, b"FlateDecode" | b"Fl") {
            return None;
        }
        let out = match miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(data, MAX_UNPACKED)
        {
            Ok(v) => v,
            // cut short or with a wrong check sum: what is there counts, but not a bomb
            Err(e) if e.output.len() < MAX_UNPACKED && !e.output.is_empty() => e.output,
            Err(e) => {
                self.work(e.output.len())?;
                return None;
            }
        };
        self.work(data.len() + out.len())?;
        let number = |key: &str, or: usize| match self.value(parms, key) {
            Some(v) => v.count(),
            None => Some(or),
        };
        let predictor = number("Predictor", 1)?;
        if predictor < 2 {
            return Some(out);
        }
        let colors = number("Colors", 1)?.clamp(1, 32);
        let bits = number("BitsPerComponent", 8)?.clamp(1, 16);
        let columns = number("Columns", 1)?;
        let row = columns.checked_mul(colors * bits)?.div_ceil(8);
        let pixel = (colors * bits).div_ceil(8);
        if row == 0 {
            return None;
        }
        if predictor == 2 {
            return (bits == 8).then(|| tiff_rows(out, row, pixel));
        }
        png_rows(&out, row, pixel)
    }
}

/// TIFF predictor: each sample is the difference to the one before.
fn tiff_rows(mut data: Vec<u8>, row: usize, pixel: usize) -> Vec<u8> {
    for r in data.chunks_mut(row) {
        for i in pixel..r.len() {
            r[i] = r[i].wrapping_add(r[i - pixel]);
        }
    }
    data
}

/// PNG predictors: every row starts with the one it uses.
fn png_rows(data: &[u8], row: usize, pixel: usize) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(data.len());
    for line in data.chunks(row + 1) {
        let (kind, line) = line.split_first()?;
        let start = out.len();
        for (i, v) in line.iter().enumerate() {
            let left = if i < pixel { 0 } else { out[start + i - pixel] };
            let up = if start == 0 { 0 } else { out[start + i - row] };
            let corner = if start == 0 || i < pixel {
                0
            } else {
                out[start + i - row - pixel]
            };
            let guess = match kind {
                0 => 0,
                1 => left,
                2 => up,
                3 => u16::midpoint(u16::from(left), u16::from(up)) as u8,
                4 => {
                    let (a, b, c) = (i32::from(left), i32::from(up), i32::from(corner));
                    let p = a + b - c;
                    let (da, db, dc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                    if da <= db && da <= dc {
                        left
                    } else if db <= dc {
                        up
                    } else {
                        corner
                    }
                }
                _ => return None,
            };
            out.push(v.wrapping_add(guess));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str) -> Option<Obj> {
        Reader::new(s.as_bytes(), 0).object()
    }

    #[test]
    fn objects_are_read_and_written_back() {
        let o =
            read("<< /A#20b [1 -2.5 (a\\(b\\051\\n) <4 1 5>] /R 12 0 R /N null % c\n /T true>>")
                .unwrap();
        let mut out = Vec::new();
        o.write(&mut out);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(
            text,
            "<< /A#20b [1 -2.5 <612862290A> <4150>] /R 12 0 R /N null /T true >>"
        );
        assert_eq!(read(&text), Some(o));
    }

    #[test]
    fn broken_objects_are_refused() {
        for s in [
            "",
            "<< /A",
            "[1 2",
            "(abc",
            "<4x>",
            "<< 1 2 >>",
            ">>",
            "1.2.3",
        ] {
            assert_eq!(read(s), None, "{s}");
        }
        assert_eq!(read(&"[".repeat(100_000)), None);
    }

    #[test]
    fn png_rows_are_put_together_again() {
        let rows = [[1, 5, 1, 1], [2, 1, 1, 1], [4, 0, 0, 0], [3, 2, 2, 2]].concat();
        let out = png_rows(&rows, 3, 1).unwrap();
        assert_eq!(out, [5, 6, 7, 6, 7, 8, 6, 7, 8, 5, 8, 10]);
        assert_eq!(png_rows(&[9, 0, 0, 0], 3, 1), None);
    }
}
