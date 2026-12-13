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
    std::fs::create_dir_all(dir)?;
    for n in 1..1000 {
        let name = if n == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem}-{n}.{ext}")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                return match std::io::Write::write_all(&mut f, data) {
                    Ok(()) => Ok(path),
                    Err(e) => {
                        drop(f);
                        let _ = std::fs::remove_file(&path);
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other(crate::i18n::t(
        "error.too_many_files",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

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
