//! Splitting one scan into several documents: at separator sheets, after every sheet, or every
//! few pages (see [`Split`]).
//!
//! A separator sheet is a sheet blank on both sides (front only when the profile scans the front
//! only), or one with the separator QR code on either side. It is found while the pages are
//! prepared, before blank pages are left out: a blank back side of a printed sheet is never a
//! separator. The separator sheet itself is never saved. The usual sheets of other programs count
//! too (a PATCHT barcode, Patch T bars, see [`lectoscan_doc::patch`]); of these only the page with
//! the mark goes, a back side with something on it stays.
//!
//! The QR code must start with [`SEPARATOR_CODE`]: other QR codes, such as the payment code
//! (GiroCode) on many invoices, never split a stack or drop a page. After the marker, separated
//! by `:` or a line break, the code may name the next document (`LECTOSCAN-SPLIT:Steuer 2026`);
//! the name is made fit for a file name by [`clean_name`].

use std::sync::Arc;

use lectoscan_doc::page_no::PageNo;

use crate::profiles::Split;

/// The text of the separator QR code (`docs/separator-sheet.pdf` carries it), compared without
/// case.
pub const SEPARATOR_CODE: &str = "LECTOSCAN-SPLIT";
/// The separator code of sheets printed under the app's old name, read as [`SEPARATOR_CODE`].
pub const OLD_SEPARATOR_CODE: &str = "ONYXSCAN-SPLIT";

/// The longest name a separator code gives a document, in characters.
const MAX_NAME: usize = 120;

/// What a QR code's `text` says: `None` when it is no separator code; else the name it gives the
/// next document, if any (see [`clean_name`]).
pub fn separator_code(text: &str) -> Option<Option<String>> {
    let text = text.trim_start_matches('\u{feff}').trim();
    let rest = [SEPARATOR_CODE, OLD_SEPARATOR_CODE]
        .iter()
        .find_map(|code| {
            let head = text.get(..code.len())?;
            head.eq_ignore_ascii_case(code).then(|| &text[code.len()..])
        })?;
    if rest.is_empty() {
        return Some(None);
    }
    // the marker alone, or followed by ':' or a line break and the name
    let name = rest
        .strip_prefix(':')
        .or_else(|| rest.strip_prefix("\r\n"))
        .or_else(|| rest.strip_prefix('\n'))?;
    Some(clean_name(name))
}

/// `text` as a file name of its own, without a folder: slashes become ` - ` (so `Steuer
/// 2026/Belege` cannot reach another folder, it becomes `Steuer 2026 - Belege`), characters
/// Windows does not allow, control characters and braces (no placeholder can sneak in) become
/// spaces, spaces collapse, dots and spaces at either end go (no `..`, no hidden file), at most
/// 120 characters. `None` when nothing is left. A Windows device name (`NUL`) is taken care of
/// when the file is written (see [`crate::files::write_new`]).
pub fn clean_name(text: &str) -> Option<String> {
    let mapped: String = text
        .chars()
        .map(|c| match c {
            '/' | '\\' => " - ".to_owned(),
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '{' | '}' => " ".to_owned(),
            c if c.is_control() => " ".to_owned(),
            c => c.to_string(),
        })
        .collect();
    let joined = mapped.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = joined.trim_matches(|c: char| c == '.' || c == ' ' || c == '-');
    let short: String = trimmed.chars().take(MAX_NAME).collect();
    let short = short.trim_end_matches(['.', ' ', '-']);
    (!short.is_empty()).then(|| short.to_owned())
}

/// A page of a scan as the search for separator sheets sees it, in scanner order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanPage {
    /// Sheet number.
    pub sheet: u32,
    /// Nothing on it but paper.
    pub blank: bool,
    /// The texts of the QR codes on it.
    pub codes: Vec<String>,
    /// It is a separator sheet of another program.
    pub patch: bool,
}

/// Where a page of a scan belongs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// The page is part of a separator sheet: never saved.
    Separator,
    /// The page belongs to the scan's document number `nr`, named `name` by the separator code
    /// before it. Number 0 is the start of a scan without a separator sheet before it: it may
    /// continue the document of an earlier scan (more pages added in the main window); the
    /// documents after a separator count from 1.
    Doc { nr: u32, name: Option<String> },
}

/// Where each of `pages` (one scan, scanner order) belongs: separator sheets and the documents
/// between them. Separator sheets with nothing between them start a single document, which
/// takes the last name given. A scan of nothing but separator sheets keeps every
/// page in one document (then the scan had a reason, as with blank pages).
pub fn find_separators(pages: &[ScanPage]) -> Vec<Mark> {
    // the sheets, as runs of pages with the same sheet number
    let mut sheets: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        match sheets.last_mut() {
            Some(r) if pages[r.start].sheet == p.sheet => r.end = i + 1,
            _ => sheets.push(i..i + 1),
        }
    }
    // per sheet: `None` for a document sheet, else the separator's name, if it gives one
    let separators: Vec<Option<Option<String>>> = sheets
        .iter()
        .map(|r| {
            let sheet = &pages[r.clone()];
            let code = sheet
                .iter()
                .flat_map(|p| p.codes.iter())
                .filter_map(|c| separator_code(c))
                .max_by_key(Option::is_some);
            match code {
                Some(name) => Some(name),
                None if sheet.iter().all(|p| p.blank) => Some(None),
                None => None,
            }
        })
        .collect();
    // a sheet of another program separates with one side; what is on the other one is kept
    let other = |r: &std::ops::Range<usize>| pages[r.clone()].iter().any(|p| p.patch);
    let left = |i: usize| !pages[i].patch && !pages[i].blank;
    if sheets
        .iter()
        .zip(&separators)
        .all(|(r, s)| s.is_some() || other(r) && !r.clone().any(left))
    {
        return vec![Mark::Doc { nr: 0, name: None }; pages.len()];
    }
    let mut marks = Vec::with_capacity(pages.len());
    // the start of the scan counts as a document with pages: a separator sheet first starts
    // document 1
    let (mut nr, mut name, mut has_pages) = (0u32, None::<String>, true);
    for (range, separator) in sheets.iter().zip(separators) {
        match separator {
            Some(given) => {
                if has_pages {
                    nr += 1;
                    has_pages = false;
                    name = given;
                } else if given.is_some() {
                    name = given;
                }
                marks.extend(range.clone().map(|_| Mark::Separator));
            }
            None if other(range) => {
                if has_pages {
                    nr += 1;
                    name = None;
                }
                has_pages = false;
                for i in range.clone() {
                    has_pages |= left(i);
                    marks.push(if left(i) {
                        Mark::Doc {
                            nr,
                            name: name.clone(),
                        }
                    } else {
                        Mark::Separator
                    });
                }
            }
            None => {
                has_pages = true;
                marks.extend(range.clone().map(|_| Mark::Doc {
                    nr,
                    name: name.clone(),
                }));
            }
        }
    }
    marks
}

/// A page of a scan as the search for the beginnings of documents sees it, in scanner order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadPage {
    pub sheet: u32,
    pub blank: bool,
    /// The page number printed on it.
    pub no: Option<PageNo>,
    /// It looks like a letter's first page, with a subject or kind of its own: the sender and the
    /// date.
    pub head: Option<(String, (i32, u8, u8))>,
}

/// The document of each of `pages` (one scan, scanner order), told by their text: one begins on a
/// sheet with page number 1, or whose first page looks like a letter's first page unless its
/// number, the count of the pages before or the same sender and date say that it goes on
/// (many letters repeat their head on every page). When in doubt the
/// pages stay together: two letters in one PDF are found and parted, a page of a letter lost in
/// another PDF is not. Number 0 is as in [`Mark::Doc`].
pub fn find_documents(pages: &[ReadPage]) -> Vec<Mark> {
    let mut nr = 0;
    // the last number seen in this document, and the pages with something on them since
    let mut last: Option<PageNo> = None;
    let mut since = 0;
    let mut head = None;
    let mut marks = Vec::with_capacity(pages.len());
    let mut looked = None;
    for p in pages {
        if !p.blank {
            let begins = looked != Some(p.sheet)
                && match (p.no, last) {
                    (Some(no), _) => no.n == 1,
                    // "1 of 3" and one page since: the third is still to come
                    (None, Some(PageNo { n, of: Some(of) })) if n + since < of => false,
                    (None, _) => p.head.is_some() && p.head != head,
                };
            if begins {
                nr += 1;
                last = None;
                head = None;
            }
            if head.is_none() {
                head.clone_from(&p.head);
            }
            since += 1;
            if p.no.is_some() {
                (last, since) = (p.no, 0);
            }
            looked = Some(p.sheet);
        }
        marks.push((nr, p.sheet));
    }
    // a blank front goes with the back it belongs to
    for i in (1..marks.len()).rev() {
        if marks[i - 1].1 == marks[i].1 {
            marks[i - 1].0 = marks[i].0;
        }
    }
    marks
        .into_iter()
        .map(|(nr, _)| Mark::Doc { nr, name: None })
        .collect()
}

/// A page to save, with what splitting needs to know about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub id: u64,
    /// Clockwise turn.
    pub rotate: u16,
    /// The scan and sheet it came from (sheet numbers start again with every scan).
    pub sheet: (u64, u32),
    /// The document between separator sheets it belongs to (see [`find_separators`]; numbered
    /// across scans by the caller).
    pub doc: u64,
    /// The name a separator code gave its document.
    pub name: Option<Arc<str>>,
}

/// One document of a split scan.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Part {
    /// The pages in order with their turns.
    pub pages: Vec<(u64, u16)>,
    /// The name a separator code gave it.
    pub name: Option<String>,
}

/// `pieces` (in the order they are saved) as documents: one with [`Split::Off`]; a new one
/// wherever the document between separator sheets or told by the text changes
/// ([`Split::Separator`], [`Split::Content`]), the sheet changes ([`Split::Sheet`]) or every `per_part` pages ([`Split::Pages`]). Empty without
/// pieces.
pub fn parts(pieces: &[Piece], how: Split, per_part: u16) -> Vec<Part> {
    let per_part = usize::from(per_part.max(1));
    let mut out: Vec<Part> = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        let new = match (i, how) {
            (0, _) => true,
            (_, Split::Off) => false,
            (_, Split::Separator | Split::Content) => p.doc != pieces[i - 1].doc,
            (_, Split::Sheet) => p.sheet != pieces[i - 1].sheet,
            (_, Split::Pages) => i % per_part == 0,
        };
        if new {
            out.push(Part {
                pages: Vec::new(),
                name: (how == Split::Separator)
                    .then(|| p.name.as_deref().map(str::to_owned))
                    .flatten(),
            });
        }
        if let Some(part) = out.last_mut() {
            part.pages.push((p.id, p.rotate));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(sheet: u32, blank: bool, codes: &[&str]) -> ScanPage {
        ScanPage {
            sheet,
            blank,
            codes: codes.iter().map(|c| (*c).to_owned()).collect(),
            patch: false,
        }
    }

    #[test]
    fn a_sheet_of_another_program_separates_but_takes_no_content_with_it() {
        let patch = |sheet| ScanPage {
            patch: true,
            ..page(sheet, false, &[])
        };
        // letter, separator (its back blank), invoice, separator printed on the back of an old
        // letter, invoice
        let pages = [
            page(1, false, &[]),
            page(1, true, &[]),
            patch(2),
            page(2, true, &[]),
            page(3, false, &[]),
            page(3, false, &[]),
            patch(4),
            page(4, false, &[]),
            page(5, false, &[]),
        ];
        assert_eq!(
            find_separators(&pages),
            [
                doc(0, None),
                doc(0, None),
                Mark::Separator,
                Mark::Separator,
                doc(1, None),
                doc(1, None),
                Mark::Separator,
                doc(2, None),
                doc(2, None),
            ]
        );
        // two in a row, after one of ours that names the next document
        let pages = [
            page(1, false, &["LECTOSCAN-SPLIT:Post"]),
            patch(2),
            page(3, false, &[]),
        ];
        assert_eq!(
            find_separators(&pages),
            [Mark::Separator, Mark::Separator, doc(1, Some("Post"))]
        );
        // nothing else in the feeder: kept, there was a reason to scan them
        assert_eq!(
            find_separators(&[patch(1), page(1, true, &[]), page(2, true, &[])]),
            vec![doc(0, None); 3]
        );
        assert_eq!(
            find_separators(&[patch(1), page(1, false, &[])]),
            [Mark::Separator, doc(1, None)]
        );
    }

    fn doc(nr: u32, name: Option<&str>) -> Mark {
        Mark::Doc {
            nr,
            name: name.map(str::to_owned),
        }
    }

    /// Documents of one-sided or two-sided stacks: `(sheet, "1/3" or "", head of a letter)`, each
    /// head another sender's.
    fn told(pages: &[(u32, &str, bool)]) -> Vec<u32> {
        let pages: Vec<ReadPage> = pages
            .iter()
            .zip(1u8..)
            .map(|((sheet, no, head), i)| ReadPage {
                sheet: *sheet,
                blank: *no == "blank",
                no: no.split_once('/').map(|(n, of)| PageNo {
                    n: n.parse().unwrap(),
                    of: of.parse().ok(),
                }),
                head: head.then(|| ("Musterwerke GmbH".into(), (2026, 12, i))),
            })
            .collect();
        numbers(&pages)
    }

    fn numbers(pages: &[ReadPage]) -> Vec<u32> {
        let nr = |m| match m {
            Mark::Doc { nr, .. } => nr,
            Mark::Separator => panic!(),
        };
        find_documents(pages).into_iter().map(nr).collect()
    }

    #[test]
    fn documents_begin_at_page_one_or_a_letterhead() {
        // three letters of 3, 1 and 2 pages; the second sheet of the last has no number
        let pages = [
            (1, "1/3", true),
            (2, "2/3", false),
            (3, "3/3", false),
            (4, "", true),
            (5, "1/2", true),
            (6, "", true),
        ];
        assert_eq!(told(&pages), [1, 1, 1, 2, 3, 3]);
        // letterheads only
        assert_eq!(
            told(&[(1, "", true), (2, "", false), (3, "", true)]),
            [1, 1, 2]
        );
        // a letterhead on every page of a statement: the numbers count
        assert_eq!(
            told(&[(1, "1/", true), (2, "2/", true), (3, "3/", true)]),
            [1, 1, 1]
        );
    }

    #[test]
    fn a_letter_that_repeats_its_head_stays_together() {
        let page = |sheet, sender: &str, day| ReadPage {
            sheet,
            head: Some((sender.to_owned(), (2026, 12, day))),
            ..ReadPage::default()
        };
        let stack = [
            page(1, "Musterwerke GmbH", 3),
            page(2, "Musterwerke GmbH", 3),
            page(3, "Musterwerke GmbH", 4),
            page(4, "Beispielbank AG", 4),
        ];
        assert_eq!(numbers(&stack), [1, 1, 2, 3]);
    }

    #[test]
    fn a_document_never_begins_in_the_middle_of_a_sheet_or_when_in_doubt() {
        // terms on the back with a number and a head of their own
        assert_eq!(
            told(&[(1, "1/2", true), (1, "1/", true), (2, "2/2", false)]),
            [1; 3]
        );
        // nothing says anything: one document, which may go on from the scan before
        assert_eq!(told(&[(1, "", false), (2, "", false)]), [0, 0]);
        // the pages after the last one of a letter: an annex or another letter
        assert_eq!(told(&[(1, "1/1", true), (2, "", false)]), [1, 1]);
        // the numbered back of a sheet whose front is blank
        assert_eq!(
            told(&[(1, "1/", true), (2, "blank", false), (2, "1/", true)]),
            [1, 2, 2]
        );
        assert_eq!(told(&[]), Vec::<u32>::new());
    }

    #[test]
    fn only_our_code_is_a_separator() {
        assert_eq!(separator_code("LECTOSCAN-SPLIT"), Some(None));
        assert_eq!(separator_code(" lectoscan-split \n"), Some(None));
        assert_eq!(
            separator_code("LECTOSCAN-SPLIT:Steuer 2026/Belege"),
            Some(Some("Steuer 2026 - Belege".to_owned()))
        );
        assert_eq!(
            separator_code("LECTOSCAN-SPLIT\nKontoauszüge"),
            Some(Some("Kontoauszüge".to_owned()))
        );
        assert_eq!(separator_code("LECTOSCAN-SPLIT:"), Some(None));
        assert_eq!(separator_code("LECTOSCAN-SPLIT: ../.. "), Some(None));
        // a payment code on an invoice, a web address, a longer word
        assert_eq!(
            separator_code("BCD\n002\n1\nSCT\n\nMusterwerke GmbH\nDE00"),
            None
        );
        assert_eq!(separator_code("https://example.org/"), None);
        assert_eq!(separator_code("LECTOSCAN-SPLITTER"), None);
        assert_eq!(separator_code("LECTO"), None);
        // sheets printed under the old name
        assert_eq!(separator_code("ONYXSCAN-SPLIT"), Some(None));
        assert_eq!(
            separator_code("onyxscan-split:Steuer 2026"),
            Some(Some("Steuer 2026".to_owned()))
        );
        assert_eq!(separator_code("ONYXSCAN-SPLITTER"), None);
        assert_eq!(separator_code(""), None);
        assert_eq!(separator_code("Ä"), None);
    }

    #[test]
    fn names_from_a_code_stay_in_the_folder() {
        let cases = [
            ("Steuer 2026/Belege", Some("Steuer 2026 - Belege")),
            ("../../Windows/System32/x", Some("Windows - System32 - x")),
            ("C:\\Users\\x", Some("C - Users - x")),
            ("..", None),
            ("  .hidden ", Some("hidden")),
            ("Rechnung {nr}?*", Some("Rechnung nr")),
            ("a\u{0}b\tc\r\nd", Some("a b c d")),
            ("Name.", Some("Name")),
            ("   ", None),
            ("Bäckerei Müller", Some("Bäckerei Müller")),
        ];
        for (text, want) in cases {
            assert_eq!(clean_name(text).as_deref(), want, "{text:?}");
        }
        let long = "x".repeat(300);
        assert_eq!(clean_name(&long).unwrap().chars().count(), 120);
    }

    #[test]
    fn a_sheet_blank_on_both_sides_separates() {
        // letter (2 sheets), blank sheet, invoice
        let pages = [
            page(1, false, &[]),
            page(1, true, &[]),
            page(2, false, &[]),
            page(2, false, &[]),
            page(3, true, &[]),
            page(3, true, &[]),
            page(4, false, &[]),
            page(4, true, &[]),
        ];
        assert_eq!(
            find_separators(&pages),
            [
                doc(0, None),
                doc(0, None),
                doc(0, None),
                doc(0, None),
                Mark::Separator,
                Mark::Separator,
                doc(1, None),
                doc(1, None),
            ]
        );
    }

    #[test]
    fn a_blank_back_side_alone_does_not_separate() {
        let pages = [
            page(1, false, &[]),
            page(1, true, &[]),
            page(2, true, &[]),
            page(2, false, &[]),
        ];
        assert_eq!(find_separators(&pages), vec![doc(0, None); 4]);
    }

    #[test]
    fn a_blank_front_separates_when_only_fronts_are_scanned() {
        let pages = [page(1, false, &[]), page(2, true, &[]), page(3, false, &[])];
        assert_eq!(
            find_separators(&pages),
            [doc(0, None), Mark::Separator, doc(1, None)]
        );
    }

    #[test]
    fn a_code_on_either_side_separates_and_names_the_next_document() {
        let pages = [
            page(1, false, &["LECTOSCAN-SPLIT:Steuer 2026/Belege"]),
            page(1, false, &[]),
            page(2, false, &[]),
            page(2, true, &[]),
            // the separator lay the wrong way round: its code is on the back
            page(3, false, &[]),
            page(3, false, &["LECTOSCAN-SPLIT"]),
            page(4, false, &["BCD\n002"]),
        ];
        assert_eq!(
            find_separators(&pages),
            [
                Mark::Separator,
                Mark::Separator,
                doc(1, Some("Steuer 2026 - Belege")),
                doc(1, Some("Steuer 2026 - Belege")),
                Mark::Separator,
                Mark::Separator,
                doc(2, None),
            ]
        );
    }

    #[test]
    fn separators_in_a_row_make_no_empty_documents() {
        let pages = [
            page(1, false, &[]),
            page(2, false, &["LECTOSCAN-SPLIT:Erst"]),
            page(3, true, &[]),
            page(4, false, &["LECTOSCAN-SPLIT:Zweit"]),
            page(5, false, &[]),
            page(6, true, &[]),
        ];
        assert_eq!(
            find_separators(&pages),
            [
                doc(0, None),
                Mark::Separator,
                Mark::Separator,
                Mark::Separator,
                doc(1, Some("Zweit")),
                Mark::Separator,
            ]
        );
        // a blank sheet after a named one keeps the name
        let pages = [
            page(1, false, &["LECTOSCAN-SPLIT:Erst"]),
            page(2, true, &[]),
            page(3, false, &[]),
        ];
        assert_eq!(
            find_separators(&pages),
            [Mark::Separator, Mark::Separator, doc(1, Some("Erst"))]
        );
    }

    #[test]
    fn a_scan_of_separators_only_keeps_its_pages() {
        let pages = [
            page(1, true, &[]),
            page(1, true, &[]),
            page(2, false, &["LECTOSCAN-SPLIT"]),
        ];
        assert_eq!(find_separators(&pages), vec![doc(0, None); 3]);
        assert!(find_separators(&[]).is_empty());
    }

    fn piece(id: u64, sheet: u32, doc: u64, name: Option<&str>) -> Piece {
        Piece {
            id,
            rotate: if id == 2 { 180 } else { 0 },
            sheet: (1, sheet),
            doc,
            name: name.map(Arc::from),
        }
    }

    fn ids(parts: &[Part]) -> Vec<Vec<u64>> {
        parts
            .iter()
            .map(|p| p.pages.iter().map(|(id, _)| *id).collect())
            .collect()
    }

    #[test]
    fn pieces_split_as_the_profile_says() {
        let pieces = [
            piece(1, 1, 0, None),
            piece(2, 1, 0, None),
            piece(3, 2, 0, None),
            piece(4, 4, 1, Some("Belege")),
            piece(5, 4, 1, Some("Belege")),
        ];
        let off = parts(&pieces, Split::Off, 2);
        assert_eq!(ids(&off), [vec![1, 2, 3, 4, 5]]);
        assert_eq!(off[0].pages[1], (2, 180), "turns stay with their pages");
        assert_eq!(off[0].name, None);
        let sep = parts(&pieces, Split::Separator, 2);
        assert_eq!(ids(&sep), [vec![1, 2, 3], vec![4, 5]]);
        assert_eq!(sep[0].name, None);
        assert_eq!(sep[1].name.as_deref(), Some("Belege"));
        let sheets = parts(&pieces, Split::Sheet, 2);
        assert_eq!(ids(&sheets), [vec![1, 2], vec![3], vec![4, 5]]);
        assert!(
            sheets.iter().all(|p| p.name.is_none()),
            "names only from codes"
        );
        assert_eq!(
            ids(&parts(&pieces, Split::Pages, 2)),
            [vec![1, 2], vec![3, 4], vec![5]]
        );
        assert_eq!(
            ids(&parts(&pieces, Split::Pages, 0)).len(),
            5,
            "at least one page each"
        );
        assert_eq!(ids(&parts(&pieces, Split::Pages, 9)).len(), 1);
        assert!(parts(&[], Split::Sheet, 1).is_empty());
    }

    #[test]
    fn a_sheet_of_another_scan_is_another_sheet() {
        let mut second = piece(3, 1, 0, None);
        second.sheet.0 = 2;
        let pieces = [piece(1, 1, 0, None), piece(2, 1, 0, None), second];
        assert_eq!(ids(&parts(&pieces, Split::Sheet, 1)), [vec![1, 2], vec![3]]);
        // the document goes on: the caller numbers it so
        assert_eq!(ids(&parts(&pieces, Split::Separator, 1)), [vec![1, 2, 3]]);
    }
}
