//! File names and writing without ever overwriting.

use std::path::{Path, PathBuf};

/// Fills a name pattern: `{datum}` or `{date}` → `YYYY-MM-DD`, `{zeit}` or `{time}` → `HH-MM`,
/// `{nr}` → the lowest number
/// from 1 for which no `<name>.pdf` exists in `dir` yet. Characters Windows does not allow become
/// `_`; an empty result becomes `Scan`. `now` is (year, month, day, hour, minute).
pub fn file_name(pattern: &str, now: (i32, u8, u8, u8, u8), dir: &Path) -> String {
    file_name_with(pattern, now, |name| {
        dir.join(format!("{name}.pdf")).exists()
    })
}

/// Like [`file_name`], with `taken` telling whether a name is in use already (`{nr}` counts on
/// past it): for JPEG files, whose names differ from the PDF's.
pub fn file_name_with(
    pattern: &str,
    now: (i32, u8, u8, u8, u8),
    taken: impl Fn(&str) -> bool,
) -> String {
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
    for n in 1..1000 {
        let stem = if n == 1 {
            stem.to_owned()
        } else {
            format!("{stem}-{n}")
        };
        if let Some(path) = write_new(dir, &stem, ext, data)? {
            return Ok(path);
        }
    }
    Err(std::io::Error::other(crate::i18n::t(
        "error.too_many_files",
    )))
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

/// `stem` with `_` after a Windows device name at its start (`NUL` → `NUL_`, `con.alt` →
/// `con_.alt`): Windows 10 takes `NUL.pdf` for the device itself, and the data would vanish
/// without an error. Done on every system, so the files can be copied to Windows later.
fn not_a_device(stem: &str) -> std::borrow::Cow<'_, str> {
    let base = stem.split('.').next().unwrap_or("").trim_end();
    let device = DEVICES.iter().any(|d| d.eq_ignore_ascii_case(base));
    if device {
        format!("{base}_{}", &stem[base.len()..]).into()
    } else {
        stem.into()
    }
}

/// Writes `data` to `<dir>/<stem>.<ext>` if no such file exists yet (`Ok(None)` if one does);
/// creates `dir` if needed. A failed write removes the partial file. A stem that would name a
/// Windows device gets a `_` (see [`not_a_device`]).
pub fn write_new(
    dir: &Path,
    stem: &str,
    ext: &str,
    data: &[u8],
) -> std::io::Result<Option<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}.{ext}", not_a_device(stem)));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut f) => match std::io::Write::write_all(&mut f, data) {
            Ok(()) => Ok(Some(path)),
            Err(e) => {
                drop(f);
                let _ = std::fs::remove_file(&path);
                Err(e)
            }
        },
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
        let d = std::env::temp_dir().join(format!("onyxscan-app-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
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
    fn write_unique_creates_the_folder() {
        let dir = tmp("mkdir").join("neu").join("tiefer");
        let p = write_unique(&dir, "x", "pdf", b"1").unwrap();
        assert!(p.exists());
    }
}
