//! File names and writing without ever overwriting.

use std::path::{Path, PathBuf};

/// Fills a name pattern: `{datum}` or `{date}` → `YYYY-MM-DD`, `{zeit}` or `{time}` → `HH-MM`,
/// `{nr}` → the lowest number
/// from 1 for which no `<name>.pdf` exists in `dir` yet. Characters Windows does not allow become
/// `_`; an empty result becomes `Scan`. `now` is (year, month, day, hour, minute).
pub fn file_name(pattern: &str, now: (i32, u8, u8, u8, u8), dir: &Path) -> String {
    file_name_with(pattern, now, &DocParts::default(), |name| {
        dir.join(format!("{name}.pdf")).exists()
    })
}

/// What a document says about itself, ready for its file name (see
/// [`lectoscan_doc::fields`]): the kind already in the user's language.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocParts {
    /// The document's own date.
    pub date: Option<(i32, u8, u8)>,
    /// The sender.
    pub sender: Option<String>,
    /// The kind of document ("Rechnung").
    pub doc_type: Option<String>,
    /// The subject line.
    pub subject: Option<String>,
    /// The total of a receipt or invoice, written as in the user's language ("18,50").
    pub amount: Option<String>,
    /// The shop or merchant of a receipt.
    pub shop: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocTag {
    Date,
    Sender,
    Type,
    Subject,
    Amount,
    Shop,
}

/// The placeholders filled from the document, German and English names.
const DOC_TAGS: [(&str, DocTag); 12] = [
    ("{docdate}", DocTag::Date),
    ("{dokdatum}", DocTag::Date),
    ("{sender}", DocTag::Sender),
    ("{absender}", DocTag::Sender),
    ("{type}", DocTag::Type),
    ("{typ}", DocTag::Type),
    ("{subject}", DocTag::Subject),
    ("{betreff}", DocTag::Subject),
    ("{amount}", DocTag::Amount),
    ("{betrag}", DocTag::Amount),
    ("{shop}", DocTag::Shop),
    ("{haendler}", DocTag::Shop),
];

/// The placeholders of the scan itself.
const SCAN_TAGS: [&str; 5] = ["{datum}", "{date}", "{zeit}", "{time}", "{nr}"];

/// Whether `pattern` has a placeholder filled from the document's text (`{docdate}`,
/// `{sender}`, `{type}`, `{subject}`, `{amount}`, `{shop}` or their German names).
pub fn uses_doc_parts(pattern: &str) -> bool {
    DOC_TAGS.iter().any(|(tag, _)| pattern.contains(tag))
}

/// The document's parts `pattern` takes, by their keys (`date`, `sender`, `type`, `subject`,
/// `amount`, `shop`), each once, in that order.
pub fn doc_parts_used(pattern: &str) -> Vec<&'static str> {
    [
        (DocTag::Date, "date"),
        (DocTag::Sender, "sender"),
        (DocTag::Type, "type"),
        (DocTag::Subject, "subject"),
        (DocTag::Amount, "amount"),
        (DocTag::Shop, "shop"),
    ]
    .into_iter()
    .filter(|(kind, _)| {
        DOC_TAGS
            .iter()
            .any(|(tag, k)| k == kind && pattern.contains(tag))
    })
    .map(|(_, key)| key)
    .collect()
}

/// `text` without `word` at its start (any case, whole word only) and the separators after it.
fn without_leading_word<'a>(text: &'a str, word: &str) -> &'a str {
    let t = text.trim_start();
    match t.get(..word.len()) {
        Some(head)
            if head.eq_ignore_ascii_case(word) || head.to_lowercase() == word.to_lowercase() =>
        {
            let rest = &t[word.len()..];
            if rest.is_empty() || rest.starts_with(|c: char| !c.is_alphanumeric()) {
                rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '-' | ','))
            } else {
                text
            }
        }
        _ => text,
    }
}

/// Characters that separate the parts of a name: one of them is dropped with a missing part.
fn is_separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '_' | '-' | '–' | '—' | '.' | ',' | ';' | '·' | '+')
}

/// A value from the document fit for a file name: slashes become `-`, characters Windows does
/// not allow and braces (no placeholder can sneak in) become spaces, spaces collapse; `None`
/// when nothing is left.
fn name_part(value: &str) -> Option<String> {
    let mapped: String = value
        .chars()
        .map(|c| match c {
            '/' | '\\' => '-',
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '{' | '}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let joined = mapped.split_whitespace().collect::<Vec<_>>().join(" ");
    let part = joined.trim_matches(|c: char| is_separator(c) && c != '.');
    let part = part.trim_end_matches(|c: char| is_separator(c));
    (!part.is_empty()).then(|| part.to_owned())
}

/// `pattern` with the document's placeholders filled from `doc`. `{docdate}` without a date
/// found becomes `{date}` (the scan date). A missing part is left out together with one of the
/// separators around it (`{date}_{sender}_{nr}` without a sender gives `{date}_{nr}`, never
/// `__`); empty brackets go too. A pattern whose parts are all missing and that has nothing
/// else in it behaves like `{date}`. The scan's own placeholders stay for [`file_name_with`].
pub fn with_doc_parts(pattern: &str, doc: &DocParts) -> String {
    if !uses_doc_parts(pattern) {
        return pattern.to_owned();
    }
    let uses = |tag: DocTag| {
        DOC_TAGS
            .iter()
            .any(|(t, kind)| *kind == tag && pattern.contains(t))
    };
    let value = |tag: DocTag| -> Option<String> {
        match tag {
            DocTag::Date => Some(match doc.date {
                Some((y, m, d)) => format!("{y:04}-{m:02}-{d:02}"),
                None => "{date}".to_owned(),
            }),
            // "{shop} {sender}" on a receipt: say the shop once
            DocTag::Sender if doc.sender == doc.shop && uses(DocTag::Shop) => None,
            DocTag::Sender => doc.sender.as_deref().and_then(name_part),
            DocTag::Type => doc.doc_type.as_deref().and_then(name_part),
            DocTag::Amount => doc.amount.as_deref().and_then(name_part),
            DocTag::Shop => doc.shop.as_deref().and_then(name_part),
            DocTag::Subject => {
                let subject = doc.subject.as_deref()?;
                // "{type} {subject}" with the subject "Rechnung Nr. 17": say "Rechnung" once
                let subject = match doc.doc_type.as_deref() {
                    Some(ty) if uses(DocTag::Type) => without_leading_word(subject, ty),
                    _ => subject,
                };
                name_part(subject)
            }
        }
    };
    let mut out = String::new();
    // a part was left out right before what comes next
    let mut dropped = false;
    let push = |out: &mut String, text: &str, dropped: &mut bool| {
        let mut text = text;
        if *dropped {
            let lead = text.len() - text.trim_start_matches(is_separator).len();
            let trail = out.len() - out.trim_end_matches(is_separator).len();
            if out.trim_end_matches(is_separator).is_empty() {
                out.clear();
                text = &text[lead..];
            } else if lead > 0 && trail > 0 {
                text = &text[lead..];
            }
            *dropped = false;
        }
        out.push_str(text);
    };
    let mut rest = pattern;
    while !rest.is_empty() {
        let next = DOC_TAGS
            .iter()
            .filter_map(|(tag, kind)| rest.find(tag).map(|at| (at, *tag, *kind)))
            .min_by_key(|(at, _, _)| *at);
        let Some((at, tag, kind)) = next else {
            push(&mut out, rest, &mut dropped);
            break;
        };
        if at > 0 {
            push(&mut out, &rest[..at], &mut dropped);
        }
        match value(kind) {
            Some(v) => push(&mut out, &v, &mut dropped),
            None => dropped = true,
        }
        rest = &rest[at + tag.len()..];
    }
    if dropped {
        let kept = out.trim_end_matches(is_separator).len();
        out.truncate(kept);
    }
    for empty in ["()", "[]", "( )", "[ ]"] {
        while let Some(at) = out.find(empty) {
            out.replace_range(at..at + empty.len(), "");
            // the space before the brackets would now stand doubled or at the end
            if out[..at].ends_with(' ') && (out[at..].starts_with(' ') || at == out.len()) {
                out.remove(at - 1);
            }
        }
    }
    let bare = SCAN_TAGS
        .iter()
        .fold(out.clone(), |s, tag| s.replace(tag, ""));
    let dated = ["{datum}", "{date}", "{zeit}", "{time}"]
        .iter()
        .any(|t| out.contains(t));
    if !dated && !bare.chars().any(char::is_alphanumeric) {
        let rest = out.trim_matches(is_separator);
        return if rest.is_empty() {
            "{date}".to_owned()
        } else {
            format!("{{date}} {rest}")
        };
    }
    out
}

/// Like [`file_name`], with `doc` for the placeholders filled from the document (see
/// [`with_doc_parts`]) and `taken` telling whether a name is in use already (`{nr}` counts on
/// past it): for JPEG files, whose names differ from the PDF's.
pub fn file_name_with(
    pattern: &str,
    now: (i32, u8, u8, u8, u8),
    doc: &DocParts,
    taken: impl Fn(&str) -> bool,
) -> String {
    let pattern = with_doc_parts(pattern, doc);
    let pattern = pattern.as_str();
    let (y, mo, d, h, mi) = now;
    let date = format!("{y:04}-{mo:02}-{d:02}");
    let time = format!("{h:02}-{mi:02}");
    let base = pattern
        .replace("{datum}", &date)
        .replace("{date}", &date)
        .replace("{zeit}", &time)
        .replace("{time}", &time);
    let clean = |s: &str| -> String {
        let s: String = s
            .chars()
            .map(|c| {
                if r#"<>:"/\|?*"#.contains(c) || c.is_control() {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let s = s.trim().trim_end_matches('.').to_owned();
        if s.is_empty() { "Scan".to_owned() } else { s }
    };
    if !base.contains("{nr}") {
        return clean(&base);
    }
    (1..10_000)
        .map(|n| clean(&base.replace("{nr}", &n.to_string())))
        .find(|name| !taken(name))
        .unwrap_or_else(|| clean(&base.replace("{nr}", "x")))
}

/// One piece of a name pattern, for matching a name against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece {
    Char(char),
    Date,
    Time,
    Nr,
}

/// A file name made from a pattern with `{nr}`: the text around the number, so the same name
/// can be made with other numbers (JPEG pages each take the next free number).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberedName {
    /// The text between the places of the number (one more than there are places).
    parts: Vec<String>,
    nr: u32,
}

impl NumberedName {
    /// Reads `name` as made by [`file_name`] from `pattern`: `{datum}`/`{date}` and
    /// `{zeit}`/`{time}` stand for any date and time in their form, `{nr}` for a number from 1
    /// (the same one wherever it appears). `None` if the pattern has no `{nr}` or the name does
    /// not fit it (typed by hand, say).
    pub fn parse(pattern: &str, name: &str) -> Option<Self> {
        let mut pieces = Vec::new();
        let mut rest = pattern;
        'outer: while let Some(c) = rest.chars().next() {
            for (tag, piece) in [
                ("{datum}", Piece::Date),
                ("{date}", Piece::Date),
                ("{zeit}", Piece::Time),
                ("{time}", Piece::Time),
                ("{nr}", Piece::Nr),
            ] {
                if let Some(r) = rest.strip_prefix(tag) {
                    pieces.push(piece);
                    rest = r;
                    continue 'outer;
                }
            }
            rest = &rest[c.len_utf8()..];
            let c = if r#"<>:"/\|?*"#.contains(c) || c.is_control() {
                '_'
            } else {
                c
            };
            pieces.push(Piece::Char(c));
        }
        // the ends are trimmed as in [`file_name`]
        let is =
            |p: Option<&Piece>, f: fn(char) -> bool| matches!(p, Some(Piece::Char(c)) if f(*c));
        while is(pieces.first(), char::is_whitespace) {
            pieces.remove(0);
        }
        while is(pieces.last(), char::is_whitespace) {
            pieces.pop();
        }
        while is(pieces.last(), |c| c == '.') {
            pieces.pop();
        }
        if !pieces.contains(&Piece::Nr) {
            return None;
        }
        let name: Vec<char> = name.chars().collect();
        let mut spans = Vec::new();
        if !fits(&pieces, &name, 0, &mut spans) {
            return None;
        }
        let (s, e) = spans[0];
        let nr: u32 = name[s..e].iter().collect::<String>().parse().ok()?;
        let mut parts = Vec::new();
        let mut at = 0;
        for (s, e) in spans {
            parts.push(name[at..s].iter().collect());
            at = e;
        }
        parts.push(name[at..].iter().collect());
        Some(Self { parts, nr })
    }

    /// The number in the name.
    pub fn number(&self) -> u32 {
        self.nr
    }

    /// The name with `n` in place of the number.
    pub fn with(&self, n: u32) -> String {
        self.parts.join(&n.to_string())
    }
}

/// Whether `name[at..]` fits `pieces`; `spans` collects where the numbers stand (all the same
/// digits, from 1, without leading zero).
fn fits(pieces: &[Piece], name: &[char], at: usize, spans: &mut Vec<(usize, usize)>) -> bool {
    let digit = |i: usize| name.get(i).is_some_and(char::is_ascii_digit);
    let form = |shape: &str| {
        shape.chars().enumerate().all(|(i, s)| match s {
            'd' => digit(at + i),
            c => name.get(at + i) == Some(&c),
        })
    };
    let Some((first, rest)) = pieces.split_first() else {
        return at == name.len();
    };
    match first {
        Piece::Char(c) => name.get(at) == Some(c) && fits(rest, name, at + 1, spans),
        Piece::Date => form("dddd-dd-dd") && fits(rest, name, at + 10, spans),
        Piece::Time => form("dd-dd") && fits(rest, name, at + 5, spans),
        Piece::Nr => {
            if let Some(&(s, e)) = spans.first() {
                let len = e - s;
                if name.get(at..at + len) != Some(&name[s..e]) {
                    return false;
                }
                spans.push((at, at + len));
                if fits(rest, name, at + len, spans) {
                    return true;
                }
                spans.pop();
                return false;
            }
            if !digit(at) || name[at] == '0' {
                return false;
            }
            let mut end = at;
            while digit(end) && end - at < 9 {
                end += 1;
            }
            // longest first, then shorter if the rest does not fit
            for e in (at + 1..=end).rev() {
                spans.push((at, e));
                if fits(rest, name, e, spans) {
                    return true;
                }
                spans.pop();
            }
            false
        }
    }
}

/// File names (without extension) for `count` pages saved one file each: the name itself for one
/// page, else `<name>_01`, `_02`, … (three digits from 100 pages on), so they sort in page order.
pub fn numbered_stems(name: &str, count: usize) -> Vec<String> {
    if count == 1 {
        return vec![name.to_owned()];
    }
    let width = if count >= 100 { 3 } else { 2 };
    (1..=count).map(|n| format!("{name}_{n:0width$}")).collect()
}

/// Writes `data` to `<dir>/<stem>.<ext>`, or `<stem>-2.<ext>`, `-3`, … if that exists; creates
/// `dir` if needed. Never overwrites; a failed write removes the partial file.
pub fn write_unique(dir: &Path, stem: &str, ext: &str, data: &[u8]) -> std::io::Result<PathBuf> {
    for stem in unique_stems(stem) {
        if let Some(path) = write_new(dir, &stem, ext, data)? {
            return Ok(path);
        }
    }
    Err(std::io::Error::other(crate::i18n::t(
        "error.too_many_files",
    )))
}

/// Puts `data` into `dir` under the first of `stems` that is free, like [`write_unique`], for a
/// file that was tried before: a file there with exactly this content is taken for it, and one
/// that is only its beginning (the drive went away while it was written) is replaced. Never one of
/// `others`, which are other files of the same document.
pub fn write_again(
    dir: &Path,
    stems: impl IntoIterator<Item = String>,
    ext: &str,
    data: &[u8],
    others: &[PathBuf],
) -> std::io::Result<PathBuf> {
    for stem in stems {
        if let Some(path) = write_new(dir, &stem, ext, data)? {
            return Ok(path);
        }
        let path = dir.join(format!("{}.{ext}", not_a_device(&stem)));
        if others.contains(&path) {
            continue;
        }
        let len = std::fs::metadata(&path).map_or(u64::MAX, |m| m.len());
        // a few bytes could be the beginning of anything
        if len > data.len() as u64 || len < (data.len() as u64).min(LEAST_BEGINNING) {
            continue;
        }
        // one that cannot be read is somebody else's
        let Ok(there) = std::fs::read(&path) else {
            continue;
        };
        if there == data {
            return Ok(path);
        }
        if data.starts_with(&there) {
            std::fs::remove_file(&path)?;
            if let Some(path) = write_new(dir, &stem, ext, data)? {
                return Ok(path);
            }
        }
    }
    Err(std::io::Error::other(crate::i18n::t(
        "error.too_many_files",
    )))
}

/// See [`write_again`].
const LEAST_BEGINNING: u64 = 4096;

/// The names [`write_unique`] tries for `stem`.
pub fn unique_stems(stem: &str) -> impl Iterator<Item = String> + '_ {
    (1..1000).map(move |n| {
        if n == 1 {
            stem.to_owned()
        } else {
            format!("{stem}-{n}")
        }
    })
}

/// Device names Windows reserves in every folder (compared without case).
const DEVICES: [&str; 32] = [
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "CONIN$",
    "CONOUT$",
    "COM0",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{b9}",
    "COM\u{b2}",
    "COM\u{b3}",
    "LPT0",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{b9}",
    "LPT\u{b2}",
    "LPT\u{b3}",
];

/// Whether Windows takes the file name `stem` (without extension) for a device: its part before
/// the first dot is one of [`DEVICES`] (`NUL`, `con.alt`, `Com1 `).
pub(crate) fn is_device(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or("").trim_end();
    DEVICES.iter().any(|d| d.eq_ignore_ascii_case(base))
}

/// `stem` with `_` after a Windows device name at its start (`NUL` → `NUL_`, `con.alt` →
/// `con_.alt`): Windows 10 takes `NUL.pdf` for the device itself, and the data would vanish
/// without an error. Done on every system, so the files can be copied to Windows later.
fn not_a_device(stem: &str) -> std::borrow::Cow<'_, str> {
    let base = stem.split('.').next().unwrap_or("").trim_end();
    if is_device(stem) {
        format!("{base}_{}", &stem[base.len()..]).into()
    } else {
        stem.into()
    }
}

/// Creates `dir` if needed. Of a network folder whose server is gone the system says "File exists"
/// when asked to create it; this says what is wrong instead.
pub fn make_folder(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir).map_err(|e| match std::fs::metadata(dir) {
        Err(why) if e.kind() == std::io::ErrorKind::AlreadyExists => why,
        _ => e,
    })
}

/// Waits until `file`, new in `dir`, is on the disk. Some network drives cannot tell.
fn to_disk(file: &std::fs::File, dir: &Path) -> std::io::Result<()> {
    use std::io::ErrorKind::{InvalidInput, Unsupported};
    match file.sync_all() {
        Err(e) if !matches!(e.kind(), InvalidInput | Unsupported) => return Err(e),
        _ => {}
    }
    // its name is in the folder, which is written apart (Windows does both)
    if cfg!(unix)
        && let Ok(d) = std::fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Longest file name without its ending, in bytes: file systems take 255 with it and a number.
const NAME_BYTES: usize = 230;

/// `name` cut to what every file system takes, at a word where there is one. A letter outside
/// ASCII counts for two bytes or more on Linux and macOS.
pub(crate) fn fit(name: &str) -> &str {
    if name.len() <= NAME_BYTES {
        return name;
    }
    let mut end = NAME_BYTES;
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let cut = &name[..end];
    let word = match name[end..].chars().next() {
        Some(' ') => None,
        // one long word is cut in the middle
        _ => cut.rfind(' ').filter(|i| *i > NAME_BYTES / 2),
    };
    word.map_or(cut, |i| &cut[..i])
        .trim_end_matches([' ', '.', ',', '-'])
}

/// Writes `data` to `<dir>/<stem>.<ext>` if no such file exists yet (`Ok(None)` if one does);
/// creates `dir` if needed. A failed write removes the partial file. The file is on the disk when
/// this returns: the scanned pages may be forgotten then. A stem that would name a Windows device
/// gets a `_` (see [`not_a_device`]).
pub fn write_new(
    dir: &Path,
    stem: &str,
    ext: &str,
    data: &[u8],
) -> std::io::Result<Option<PathBuf>> {
    make_folder(dir)?;
    let path = dir.join(format!("{}.{ext}", not_a_device(stem)));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut f) => {
            match std::io::Write::write_all(&mut f, data).and_then(|()| to_disk(&f, dir)) {
                Ok(()) => Ok(Some(path)),
                Err(e) => {
                    drop(f);
                    let _ = std::fs::remove_file(&path);
                    Err(e)
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_a_pattern_can_be_made_with_other_numbers() {
        let n = NumberedName::parse("{datum} Scan {nr}", "2026-12-13 Scan 7").unwrap();
        assert_eq!(n.number(), 7);
        assert_eq!(n.with(8), "2026-12-13 Scan 8");
        // the date and time stay as in the name, even if the clock moved on
        let n = NumberedName::parse("Foto_{date}_{time}_{nr}", "Foto_2026-12-13_09-05_12").unwrap();
        assert_eq!(n.number(), 12);
        assert_eq!(n.with(13), "Foto_2026-12-13_09-05_13");
        // the number in the middle, several digits, and twice
        let n = NumberedName::parse("{nr}. Brief {nr}", "10. Brief 10").unwrap();
        assert_eq!(n.with(11), "11. Brief 11");
        // characters Windows does not allow are compared as `_`, the ends trimmed as in names
        let n = NumberedName::parse(" a/b {nr}. ", "a_b 3").unwrap();
        assert_eq!(n.with(4), "a_b 4");
    }

    #[test]
    fn a_name_too_long_for_the_file_system_is_cut_at_a_word() {
        assert_eq!(fit("2026-12-13 Scan 1"), "2026-12-13 Scan 1");
        for text in ["Übergabeprotokoll für ", "Scan ", "ÄÖÜ"] {
            let long = text.repeat(60);
            let short = fit(&long);
            assert!(short.len() <= NAME_BYTES && short.len() > 150, "{short}");
            assert!(long.starts_with(short));
            if text.contains(' ') {
                assert!(text.repeat(2).contains(short.rsplit(' ').next().unwrap()));
                assert!(
                    long[short.len()..].starts_with(' '),
                    "a whole word: {short}"
                );
            }
        }
        let dir = std::env::temp_dir().join(format!("lectoscan-long-{}", std::process::id()));
        let stem = format!("{} (2)", fit(&"ü".repeat(400)));
        assert!(write_new(&dir, &stem, "pdf", b"x").unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_not_made_from_the_pattern_has_no_number() {
        assert_eq!(NumberedName::parse("Scan {nr}", "Brief"), None);
        assert_eq!(NumberedName::parse("Scan {nr}", "Scan "), None);
        assert_eq!(NumberedName::parse("Scan {nr}", "Scan x"), None);
        assert_eq!(NumberedName::parse("Scan {nr}", "Scan 0"), None);
        assert_eq!(NumberedName::parse("Scan", "Scan"), None);
        assert_eq!(NumberedName::parse("{datum} {nr}", "2026-1-13 1"), None);
        assert_eq!(NumberedName::parse("{nr}-{nr}", "1-2"), None);
    }

    #[test]
    fn write_new_leaves_existing_files_alone() {
        let dir = tmp("new");
        let a = write_new(&dir, "x", "jpg", b"one").unwrap();
        assert_eq!(a, Some(dir.join("x.jpg")));
        assert_eq!(write_new(&dir, "x", "jpg", b"two").unwrap(), None);
        assert_eq!(std::fs::read(dir.join("x.jpg")).unwrap(), b"one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn device_names_of_windows_never_become_file_names() {
        // `NUL.pdf` is the null device on Windows 10: the scan would vanish without an error
        let dir = tmp("devices");
        for (stem, file) in [
            ("NUL", "NUL_.pdf"),
            ("con", "con_.pdf"),
            ("Aux ", "Aux_ .pdf"),
            ("COM1", "COM1_.pdf"),
            ("lpt9.alt", "lpt9_.alt.pdf"),
            ("COM\u{b2}", "COM\u{b2}_.pdf"),
            ("CONIN$", "CONIN$_.pdf"),
        ] {
            let p = write_new(&dir, stem, "pdf", b"x").unwrap().unwrap();
            assert_eq!(p, dir.join(file), "{stem}");
            assert_eq!(std::fs::read(&p).unwrap(), b"x");
        }
        // names that only start like a device stay as they are
        for stem in ["Console", "NUL-Brief", "COM10", "Auxiliar", "Scan NUL"] {
            let p = write_new(&dir, stem, "pdf", b"x").unwrap().unwrap();
            assert_eq!(p, dir.join(format!("{stem}.pdf")));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_page_keeps_the_name_several_are_numbered() {
        assert_eq!(numbered_stems("Brief", 1), ["Brief"]);
        assert_eq!(
            numbered_stems("Fotos", 3),
            ["Fotos_01", "Fotos_02", "Fotos_03"]
        );
        let many = numbered_stems("X", 120);
        assert_eq!(many[0], "X_001");
        assert_eq!(many[119], "X_120");
        assert!(numbered_stems("X", 0).is_empty());
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("lectoscan-app-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_is_gone_is_not_said_to_exist() {
        // a link to nowhere: there, but not usable, as a network folder without its server
        let dir = tmp("gone");
        let link = dir.join("nas");
        std::os::unix::fs::symlink(dir.join("nowhere"), &link).unwrap();
        let e = write_new(&link, "Scan", "pdf", b"x").unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        // a file in its place still counts as that
        std::fs::write(dir.join("file"), b"x").unwrap();
        let e = make_folder(&dir.join("file")).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pattern_fills_date_time_and_number() {
        let dir = tmp("pattern");
        let n = file_name("{datum} Scan {nr}", (2026, 12, 13, 9, 5), &dir);
        assert_eq!(n, "2026-12-13 Scan 1");
        std::fs::write(dir.join("2026-12-13 Scan 1.pdf"), b"x").unwrap();
        assert_eq!(
            file_name("{datum} Scan {nr}", (2026, 12, 13, 9, 5), &dir),
            "2026-12-13 Scan 2"
        );
        assert_eq!(
            file_name("{datum}_{zeit}", (2026, 12, 13, 9, 5), &dir),
            "2026-12-13_09-05"
        );
        // the English names work the same
        assert_eq!(
            file_name("{date}_{time}", (2026, 12, 13, 9, 5), &dir),
            "2026-12-13_09-05"
        );
        assert_eq!(
            file_name("{date} Scan {nr}", (2026, 12, 13, 9, 5), &dir),
            "2026-12-13 Scan 2"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn invoice() -> DocParts {
        DocParts {
            date: Some((2026, 12, 8)),
            sender: Some("Musterwerke GmbH".into()),
            doc_type: Some("Rechnung".into()),
            subject: Some("Rechnung Nr. RE-2026-0417".into()),
            ..DocParts::default()
        }
    }

    const NOW: (i32, u8, u8, u8, u8) = (2026, 12, 13, 9, 5);

    fn named(pattern: &str, doc: &DocParts) -> String {
        file_name_with(pattern, NOW, doc, |_| false)
    }

    #[test]
    fn the_documents_own_text_fills_its_placeholders() {
        let doc = invoice();
        assert_eq!(
            named("{docdate} {sender} {type} {subject}", &doc),
            "2026-12-08 Musterwerke GmbH Rechnung Nr. RE-2026-0417"
        );
        // the subject repeats the type: said once; a subject that is only the type goes
        let only_type = DocParts {
            subject: Some("rechnung".into()),
            ..invoice()
        };
        assert_eq!(named("{type} {subject}", &only_type), "Rechnung");
        // without {type} in the pattern the subject stays whole
        assert_eq!(named("{subject}", &doc), "Rechnung Nr. RE-2026-0417");
        // the German names work the same, next to the scan's own placeholders
        assert_eq!(
            named("{dokdatum}_{absender}_{typ}_{nr}", &doc),
            "2026-12-08_Musterwerke GmbH_Rechnung_1"
        );
        assert_eq!(
            named("{betreff} (gescannt {datum})", &doc),
            "Rechnung Nr. RE-2026-0417 (gescannt 2026-12-13)"
        );
        // patterns without them stay as they were
        assert_eq!(named("{datum} Scan {nr}", &doc), "2026-12-13 Scan 1");
        assert!(uses_doc_parts("{datum} {absender}"));
        assert!(!uses_doc_parts("{datum} Scan {nr}"));
        assert_eq!(
            doc_parts_used("{betreff} {absender} {sender} {dokdatum}"),
            vec!["date", "sender", "subject"]
        );
        assert!(doc_parts_used("{datum} Scan {nr}").is_empty());
    }

    #[test]
    fn receipt_amount_and_shop_fill_their_placeholders() {
        let doc = DocParts {
            date: Some((2026, 12, 12)),
            amount: Some("18,50".into()),
            shop: Some("Bäckerei Musterkorn".into()),
            ..DocParts::default()
        };
        assert_eq!(
            named("{dokdatum} {haendler} {betrag} EUR", &doc),
            "2026-12-12 Bäckerei Musterkorn 18,50 EUR"
        );
        assert_eq!(
            named("{docdate}_{shop}_{amount}", &doc),
            "2026-12-12_Bäckerei Musterkorn_18,50"
        );
        assert!(uses_doc_parts("{datum} {betrag}"));
        assert!(uses_doc_parts("{shop}"));
        // the shop is the sender too: named once
        let both = DocParts {
            sender: doc.shop.clone(),
            ..doc.clone()
        };
        assert_eq!(
            named("{docdate} {sender} {amount}", &both),
            "2026-12-12 Bäckerei Musterkorn 18,50"
        );
        assert_eq!(named("{sender}_{shop}", &both), "Bäckerei Musterkorn");
        // no total found: left out with its separator
        let none = DocParts {
            amount: None,
            ..doc
        };
        assert_eq!(
            named("{haendler}_{betrag}_{nr}", &none),
            "Bäckerei Musterkorn_1"
        );
    }

    #[test]
    fn missing_parts_drop_out_cleanly() {
        let mut doc = invoice();
        doc.sender = None;
        assert_eq!(named("{docdate}_{sender}_{nr}", &doc), "2026-12-08_1");
        assert_eq!(
            named("{docdate} - {sender} - {subject}", &doc),
            "2026-12-08 - Rechnung Nr. RE-2026-0417"
        );
        assert_eq!(named("{sender} {type}", &doc), "Rechnung");
        assert_eq!(named("{type} {sender}", &doc), "Rechnung");
        assert_eq!(named("{type} ({sender})", &doc), "Rechnung");
        assert_eq!(
            named("{type}, {sender}, {docdate}", &doc),
            "Rechnung, 2026-12-08"
        );
        // no date in the document: the scan date
        doc.date = None;
        assert_eq!(named("{docdate} {type}", &doc), "2026-12-13 Rechnung");
        // nothing found at all: like {date}, never an empty name
        let none = DocParts::default();
        assert_eq!(named("{sender} {type}", &none), "2026-12-13");
        assert_eq!(named("{sender}_{subject}", &none), "2026-12-13");
        assert_eq!(named("{sender} {nr}", &none), "2026-12-13 1");
        assert_eq!(named("{docdate}", &none), "2026-12-13");
        assert_eq!(named("Brief {sender}", &none), "Brief");
        assert_eq!(named("{sender} {time}", &none), "09-05");
    }

    #[test]
    fn document_text_is_made_safe_for_a_file_name() {
        let doc = DocParts {
            date: None,
            sender: Some("A/B <Handel> GmbH".into()),
            doc_type: Some("Rechnung".into()),
            subject: Some("Abrechnung 12/2026: Strom? {nr} \"neu\"\t.".into()),
            ..DocParts::default()
        };
        assert_eq!(
            named("{sender} {subject}", &doc),
            "A-B Handel GmbH Abrechnung 12-2026 Strom nr neu"
        );
        // a value that is only marks counts as missing
        let doc = DocParts {
            subject: Some(" ** ".into()),
            ..invoice()
        };
        assert_eq!(named("{type}_{subject}", &doc), "Rechnung");
        // a Windows device name from the document still gets its `_` when written
        let doc = DocParts {
            sender: Some("CON".into()),
            ..DocParts::default()
        };
        assert_eq!(named("{sender}", &doc), "CON");
        let dir = tmp("doc-device");
        let p = write_new(&dir, &named("{sender}", &doc), "pdf", b"x")
            .unwrap()
            .unwrap();
        assert_eq!(p, dir.join("CON_.pdf"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn numbered_names_from_document_text_count_on() {
        // JPEG pages each take the next number: the filled pattern reads the name back
        let doc = invoice();
        let pattern = with_doc_parts("{docdate} {sender} {nr}", &doc);
        let name = named("{docdate} {sender} {nr}", &doc);
        let n = NumberedName::parse(&pattern, &name).unwrap();
        assert_eq!(n.with(2), "2026-12-08 Musterwerke GmbH 2");
        let none = with_doc_parts("{sender} {nr}", &DocParts::default());
        let n = NumberedName::parse(&none, "2026-12-13 4").unwrap();
        assert_eq!(n.with(5), "2026-12-13 5");
    }

    #[test]
    fn forbidden_characters_are_replaced() {
        let dir = tmp("chars");
        assert_eq!(
            file_name("a/b:c*d?e\"f<g>h|i", (2026, 1, 1, 0, 0), &dir),
            "a_b_c_d_e_f_g_h_i"
        );
        assert_eq!(file_name("   ", (2026, 1, 1, 0, 0), &dir), "Scan");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_unique_never_overwrites() {
        let dir = tmp("unique");
        let a = write_unique(&dir, "x", "pdf", b"one").unwrap();
        let b = write_unique(&dir, "x", "pdf", b"two").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        assert_eq!(std::fs::read(&b).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_tried_again_is_found_instead_of_written_twice() {
        let dir = tmp("again");
        let data = vec![7u8; 9000];
        let again = |data: &[u8], others: &[std::path::PathBuf]| {
            write_again(&dir, unique_stems("x"), "pdf", data, others).unwrap()
        };
        let other = write_unique(&dir, "x", "pdf", b"another document").unwrap();
        let first = again(&data, &[]);
        assert_eq!(first, dir.join("x-2.pdf"), "never over another file");
        assert_eq!(again(&data, &[]), first, "arrived already");
        // two pages that look the same are two files
        assert_eq!(
            again(&data, std::slice::from_ref(&first)),
            dir.join("x-3.pdf")
        );
        // cut short by a drive that went away: finished under its name
        std::fs::write(&first, &data[..5000]).unwrap();
        assert_eq!(again(&data, &[]), first);
        assert_eq!(std::fs::read(&first).unwrap(), data);
        // a tiny file is no proof
        std::fs::write(&first, &data[..10]).unwrap();
        assert_eq!(again(&data, &[]), dir.join("x-3.pdf"));
        assert_eq!(std::fs::read(&other).unwrap(), b"another document");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_unique_creates_the_folder() {
        let dir = tmp("mkdir").join("neu").join("tiefer");
        let p = write_unique(&dir, "x", "pdf", b"1").unwrap();
        assert!(p.exists());
    }
}
