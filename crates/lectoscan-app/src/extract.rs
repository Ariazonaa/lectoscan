//! Receipts into a list, business cards into contacts: what a profile with "Receipt data → CSV"
//! or "Business card → vCard" writes next to the saved files (the reading itself is in
//! `lectoscan_doc::receipt` and `lectoscan_doc::card`).
//!
//! The receipts list is one CSV file per folder, named in the app's language (`belege.csv`,
//! `receipts.csv`, `receipts.file` in `locales/`): UTF-8 with a byte order mark so Excel reads the
//! umlauts, semicolons by default, amounts with a decimal comma (a point in English), no thousands separators,
//! dates as `YYYY-MM-DD`. One line per saved file; saving a file of the same name again replaces
//! its line instead of adding a second one. Renaming a file under "Recently saved" changes its
//! name in the list (see [`rename_rows`]); a file moved into another folder there keeps its line,
//! which then has the whole path. The columns:
//!
//! | German | English | |
//! |---|---|---|
//! | Datei | File | the saved file's name |
//! | Datum, Uhrzeit | Date, Time | from the receipt (`YYYY-MM-DD`, `HH:MM`) |
//! | Händler | Merchant | the shop's name |
//! | Betrag, Währung | Total, Currency | the amount paid (with a tip if added up), ISO code |
//! | Zahlungsart | Payment | Bar, EC or Karte / Cash, EC or Card |
//! | MwSt 7 %, MwSt 19 % | VAT 7 %, VAT 19 % | the tax of the two German rates |
//! | Netto 7 %, Netto 19 % | Net 7 %, Net 19 % | the net amounts of those rates |
//! | MwSt andere | Other VAT | other rates as `20 %: 1,17`, several joined by ` / ` |
//! | Trinkgeld | Tip | |
//! | Liter, Preis pro Liter | Litres, Price per litre | fuel receipts |
//!
//! Business cards become a vCard 3.0 file (UTF-8) with the saved file's name and `.vcf`; it
//! goes along when the file is renamed or moved there (see [`follow_vcard`]).

use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lectoscan_doc::card::Card;
use lectoscan_doc::receipt::{Payment, Receipt, Vat, format_cents};

use crate::files::write_unique;
use crate::history::{move_file, same_folder, taken};
use crate::i18n::{Lang, t, text};

/// The receipts list's file name in `lang` (`belege.csv`, `receipts.csv`).
pub fn receipts_file(lang: Lang) -> String {
    text(lang, "receipts.file")
}

/// The column names in `lang`.
pub fn header(lang: Lang) -> Vec<String> {
    vec![
        text(lang, "receipts.col.file"),
        text(lang, "receipts.col.date"),
        text(lang, "receipts.col.time"),
        text(lang, "receipts.col.shop"),
        text(lang, "receipts.col.total"),
        text(lang, "receipts.col.currency"),
        text(lang, "receipts.col.payment"),
        text(lang, "receipts.col.vat7"),
        text(lang, "receipts.col.vat19"),
        text(lang, "receipts.col.net7"),
        text(lang, "receipts.col.net19"),
        text(lang, "receipts.col.vat_other"),
        text(lang, "receipts.col.tip"),
        text(lang, "receipts.col.litres"),
        text(lang, "receipts.col.price_per_litre"),
    ]
}

/// A rate in tenths of a percent as written in `lang`: `7`, `7,7`.
fn rate(tenths: u16, comma: bool) -> String {
    if tenths.is_multiple_of(10) {
        (tenths / 10).to_string()
    } else {
        format!(
            "{}{}{}",
            tenths / 10,
            if comma { ',' } else { '.' },
            tenths % 10
        )
    }
}

/// The cells of one receipt's line for the saved `file`, in `lang`.
pub fn row(file: &str, r: &Receipt, lang: Lang) -> Vec<String> {
    let comma = lang.decimal_comma();
    let money = |v: Option<i64>| v.map(|c| format_cents(c, comma)).unwrap_or_default();
    let at = |tenths: u16| r.vat.iter().find(|v| v.rate == tenths);
    let others: Vec<String> = r
        .vat
        .iter()
        .filter(|v| v.rate != 70 && v.rate != 190)
        .filter_map(|v: &Vat| {
            v.tax
                .map(|t| format!("{} %: {}", rate(v.rate, comma), format_cents(t, comma)))
        })
        .collect();
    let payment = r.payment.map(|p| match p {
        Payment::Cash => text(lang, "receipts.payment.cash"),
        Payment::Ec => text(lang, "receipts.payment.ec"),
        Payment::Card => text(lang, "receipts.payment.card"),
    });
    vec![
        file.to_owned(),
        r.date
            .map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}"))
            .unwrap_or_default(),
        r.time
            .map(|(h, m)| format!("{h:02}:{m:02}"))
            .unwrap_or_default(),
        r.shop.clone().unwrap_or_default(),
        money(r.total),
        if r.total.is_some() || !r.vat.is_empty() {
            r.currency.to_owned()
        } else {
            String::new()
        },
        payment.unwrap_or_default(),
        money(at(70).and_then(|v| v.tax)),
        money(at(190).and_then(|v| v.tax)),
        money(at(70).and_then(|v| v.net)),
        money(at(190).and_then(|v| v.net)),
        others.join(" / "),
        money(r.tip),
        r.fuel.map(|f| f.litres.format(comma)).unwrap_or_default(),
        r.fuel
            .and_then(|f| f.price_per_litre)
            .map(|p| p.format(comma))
            .unwrap_or_default(),
    ]
}

/// A text cell that a spreadsheet would take for a formula (`=`, `+`, `-`, `@` first) gets an
/// apostrophe in front; line breaks become spaces.
fn plain(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    if s.starts_with(['=', '+', '-', '@', '\t']) {
        format!("'{s}")
    } else {
        s
    }
}

/// One CSV cell: in quotes (doubled inside) when it holds `;`, a quote or a line break, or
/// starts or ends with a space.
pub fn cell(s: &str) -> String {
    separated_cell(s, Some(';'))
}

fn separated_cell(s: &str, sep: Option<char>) -> String {
    let quote = match sep {
        Some(c) => s.contains(c),
        None => s.contains([';', ',', '\t']),
    } || s.contains(['"', '\r', '\n'])
        || s.starts_with(char::is_whitespace)
        || s.ends_with(char::is_whitespace);
    if quote {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// One line of the list (without its line end): the text cells made safe, joined by `;`.
fn line(cells: &[String], text_cells: &[usize]) -> String {
    cells
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if text_cells.contains(&i) {
                cell(&plain(c))
            } else {
                cell(c)
            }
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// The cells that come from the document's text (file name and shop): made safe for
/// spreadsheets. The others are numbers, dates and fixed words.
const TEXT_CELLS: [usize; 2] = [0, 3];

struct Layout {
    sep: u8,
    /// Positions in row(), or None for a user's own column.
    columns: Vec<Option<usize>>,
    file: Option<usize>,
    header_end: usize,
    rows: std::vec::IntoIter<Vec<Range<usize>>>,
}

/// Match only the first non-empty record. A note further down can itself say "File".
fn layout(csv: &[u8], utf8: bool) -> std::io::Result<Option<Layout>> {
    let names = Lang::ALL.map(|lang| {
        header(lang)
            .iter()
            .map(|s| encode(s, utf8))
            .collect::<Vec<_>>()
    });
    let mut without_file = None;
    for &sep in b";\t," {
        let Some(mut rows) = cell_ranges(csv, sep) else {
            continue;
        };
        let Some(head) = rows.find(|r| r.len() > 1 || !r[0].is_empty()) else {
            continue;
        };
        let columns: Vec<_> = head
            .iter()
            .map(|range| {
                let name = unquoted(&csv[range.clone()]);
                names
                    .iter()
                    .find_map(|h| h.iter().position(|s| s.as_ref() == Some(&name)))
            })
            .collect();
        if columns.iter().all(Option::is_none) {
            continue;
        }
        // Two headings for the same field could overwrite a user's own values.
        for (i, col) in columns.iter().enumerate() {
            if col.is_some() && columns[..i].contains(col) {
                return Err(std::io::Error::new(
                    ErrorKind::InvalidData,
                    t("extract.duplicate_header"),
                ));
            }
        }
        let list = Layout {
            sep,
            file: columns.iter().position(|c| *c == Some(0)),
            columns,
            header_end: head.last().unwrap().end,
            rows,
        };
        if list.file.is_some() {
            return Ok(Some(list));
        }
        // A custom heading can contain another separator. Prefer a file column.
        without_file.get_or_insert(list);
    }
    Ok(without_file)
}

/// Keep all other records and copy custom cells verbatim, including quotes and line breaks.
fn update_list(csv: &str, mut values: Vec<String>) -> std::io::Result<String> {
    let Layout {
        sep,
        columns,
        file,
        header_end,
        rows,
    } = layout(csv.as_bytes(), true)?
        .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidData, t("extract.unknown_header")))?;
    for i in TEXT_CELLS {
        values[i] = plain(&values[i]);
    }
    let delimiter = char::from(sep).to_string();
    let quote_for = (columns.len() > 1).then_some(char::from(sep));
    let render = |old: &[Range<usize>]| {
        (0..columns.len().max(old.len()))
            .map(|i| match columns.get(i) {
                Some(Some(field)) => separated_cell(&values[*field], quote_for),
                _ => old
                    .get(i)
                    .map(|r| csv[r.clone()].to_owned())
                    .unwrap_or_default(),
            })
            .collect::<Vec<_>>()
            .join(&delimiter)
    };
    let newline = if csv[header_end..].starts_with('\n') {
        "\n"
    } else {
        "\r\n"
    };
    let mut out = String::new();
    let mut copied = 0;
    for record in rows {
        let Some(range) = file.and_then(|i| record.get(i)) else {
            continue;
        };
        if unquoted(&csv.as_bytes()[range.clone()]) == values[0].as_bytes() {
            out.push_str(&csv[copied..record[0].start]);
            out.push_str(&render(&record));
            copied = record.last().unwrap().end;
        }
    }
    out.push_str(&csv[copied..]);
    if !out.ends_with(['\r', '\n']) {
        out.push_str(newline);
    }
    if copied == 0 {
        out.push_str(&render(&[]));
        out.push_str(newline);
    }
    Ok(out)
}

/// Adds the line of receipt `r` for the saved `file` to the receipts list in `folder` (made
/// with a header if new), or replaces the line already there for a file of that name. Written
/// to a temporary file first, so the list is never left half written; fails when the list is
/// open in a program that locks it.
pub fn add_receipt(folder: &Path, file: &str, r: &Receipt, lang: Lang) -> std::io::Result<PathBuf> {
    add_row(folder, row(file, r, lang), lang)
}

/// [`add_receipt`] with the line's `values` as [`row`] gives them.
pub fn add_row(folder: &Path, values: Vec<String>, lang: Lang) -> std::io::Result<PathBuf> {
    let path = folder.join(receipts_file(lang));
    let old = match std::fs::read(&path) {
        Ok(bytes) => decode(bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let csv = old.strip_prefix('\u{feff}').unwrap_or(&old);
    let body = if csv.is_empty() {
        format!(
            "{}\r\n{}\r\n",
            line(&header(lang), &[]),
            line(&values, &TEXT_CELLS)
        )
    } else {
        update_list(csv, values)?
    };
    let out = format!("\u{feff}{body}");
    crate::files::make_folder(folder)?;
    replace_list(&path, out.as_bytes())?;
    Ok(path)
}

/// Puts `bytes` in place of the list, through a temporary file next to it.
fn replace_list(list: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = list.file_name().unwrap_or_default().to_string_lossy();
    let tmp = list.with_file_name(format!(".{name}.tmp"));
    let done = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, list));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// What `list` calls `file`: its name, or its whole path when it lies in another folder.
pub fn list_name(list: &Path, file: &Path) -> String {
    let here = match (list.parent(), file.parent()) {
        (Some(a), Some(b)) => same_folder(a, b),
        _ => false,
    };
    match file.file_name() {
        Some(name) if here => plain(&name.to_string_lossy()),
        _ => plain(&file.to_string_lossy()),
    }
}

/// The characters Windows-1252 has at 0x80 to 0x9F (a space where it has none).
const CP1252: &str = "€ ‚ƒ„…†‡ˆ‰Š‹Œ Ž  ‘’“”•–—˜™š›œ žŸ";

/// The text of a list: UTF-8, or else Windows-1252 (see [`encode`]).
fn decode(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| {
        e.as_bytes()
            .iter()
            .map(|&b| match b {
                0x80..=0x9F => CP1252
                    .chars()
                    .nth(usize::from(b - 0x80))
                    .unwrap_or(char::REPLACEMENT_CHARACTER),
                _ => char::from(b),
            })
            .collect()
    })
}

/// `s` as the list is written: UTF-8, or Windows-1252 as Excel saves plain "CSV". `None` when
/// that has no such character.
fn encode(s: &str, utf8: bool) -> Option<Vec<u8>> {
    if utf8 {
        return Some(s.as_bytes().to_vec());
    }
    s.chars()
        .map(|c| match u32::from(c) {
            n @ (0..0x80 | 0xA0..=0xFF) => u8::try_from(n).ok(),
            _ => CP1252
                .chars()
                .position(|x| x == c)
                .and_then(|i| u8::try_from(0x80 + i).ok()),
        })
        .collect()
}

/// Where the cells of each record lie in a CSV file, quotes included. A quote inside a cell that
/// does not start with one is a plain character, as in Excel.
fn cell_ranges(csv: &[u8], sep: u8) -> Option<std::vec::IntoIter<Vec<Range<usize>>>> {
    let mut out = vec![Vec::new()];
    let mut start = 0;
    let mut quoted = false;
    for (i, &b) in csv.iter().enumerate() {
        // a doubled quote closes and opens again
        if b == b'"' && (quoted || i == start || (csv[start] == b'"' && csv[i - 1] == b'"')) {
            quoted = !quoted;
        } else if !quoted && (b == sep || b == b'\n' || b == b'\r') {
            if let Some(record) = out.last_mut() {
                record.push(start..i);
            }
            if b != sep {
                out.push(Vec::new());
            }
            start = i + 1;
        }
    }
    if let Some(record) = out.last_mut() {
        record.push(start..csv.len());
    }
    // An unclosed quote could swallow the next row.
    (!quoted).then(|| out.into_iter())
}

/// A cell's content without its quotes.
fn unquoted(cell: &[u8]) -> Vec<u8> {
    match cell {
        [b'"', inner @ .., b'"'] => {
            let mut out = Vec::with_capacity(inner.len());
            let mut bytes = inner.iter().peekable();
            while let Some(&b) = bytes.next() {
                out.push(b);
                if b == b'"' {
                    bytes.next_if_eq(&&b'"');
                }
            }
            out
        }
        _ => cell.to_vec(),
    }
}

/// Every line of `list` that names a file as the first of a pair in `names` gets the second
/// name (the first pair that fits; all in one go, so two files can swap names). Everything else
/// stays byte for byte, also what the user changed in Excel: own columns, another order, another
/// separator, Windows-1252 text. Written through a temporary file. No list or no such line:
/// nothing happens. Fails when the list cannot be read or written (open in Excel, read-only, its
/// folder not there); it is whole then.
pub fn rename_rows(list: &Path, names: &[(String, String)]) -> std::io::Result<()> {
    let old = match std::fs::read(list) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound && list.parent().is_some_and(Path::is_dir) => {
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let bom: &[u8] = b"\xEF\xBB\xBF";
    let begin = if old.starts_with(bom) { bom.len() } else { 0 };
    let csv = &old[begin..];
    let utf8 = std::str::from_utf8(csv).is_ok();
    // the column with the file names, by its heading; else as Lectoscan writes the list
    let (sep, column, rows) = match layout(csv, utf8)? {
        Some(list) => {
            let Some(column) = list.file else {
                return Ok(());
            };
            (list.sep, column, list.rows)
        }
        None => (b';', 0, cell_ranges(csv, b';').unwrap_or_default()),
    };
    let mut new = old[..begin].to_vec();
    let mut copied = 0;
    for record in rows {
        let Some(range) = record.get(column) else {
            continue;
        };
        let raw = &csv[range.clone()];
        let name = unquoted(raw);
        let Some((_, to)) = names
            .iter()
            .find(|(from, _)| encode(from, utf8).is_some_and(|f| f == name))
        else {
            continue;
        };
        let to_bytes = encode(to, utf8).ok_or_else(|| {
            std::io::Error::new(ErrorKind::InvalidData, "a character the list cannot hold")
        })?;
        new.extend_from_slice(&csv[copied..range.start]);
        let quote = raw.starts_with(b"\"") || cell(to) != *to || to_bytes.contains(&sep);
        if quote {
            new.push(b'"');
            for b in to_bytes {
                new.push(b);
                if b == b'"' {
                    new.push(b);
                }
            }
            new.push(b'"');
        } else {
            new.extend(to_bytes);
        }
        copied = range.end;
    }
    if copied == 0 {
        return Ok(());
    }
    new.extend_from_slice(&csv[copied..]);
    if new == old {
        return Ok(());
    }
    // replacing the file would get around its protection
    if std::fs::metadata(list)?.permissions().readonly() {
        return Err(ErrorKind::PermissionDenied.into());
    }
    replace_list(list, &new)
}

/// The receipts list next to `file` with a line for it, in any language. One that cannot be
/// read now counts too: it may have the line.
pub fn find_list(file: &Path) -> Option<PathBuf> {
    let folder = file.parent()?;
    let name = plain(&file.file_name()?.to_string_lossy());
    Lang::ALL
        .map(|l| folder.join(receipts_file(l)))
        .into_iter()
        .find(|list| match std::fs::read(list) {
            Ok(bytes) => {
                let utf8 = std::str::from_utf8(&bytes).is_ok();
                let line = encode(&name, utf8).unwrap_or_default();
                b";\t,".iter().any(|&sep| {
                    cell_ranges(&bytes, sep)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .any(|c| unquoted(&bytes[c]) == line)
                })
            }
            Err(e) => e.kind() != ErrorKind::NotFound,
        })
}

/// Writes `card` as `<stem>.vcf` into `folder` (never over another file: `-2` … then).
pub fn write_vcard(folder: &Path, stem: &str, card: &Card) -> std::io::Result<PathBuf> {
    write_unique(folder, stem, "vcf", card.to_vcard().as_bytes())
}

/// How long after a document its contact may be written (the PDF goes to Paperless-ngx in
/// between) for [`find_vcard`] to take it for the document's.
const VCARD_AFTER: Duration = Duration::from_secs(120);

/// The contact Lectoscan wrote for `file` without a note of it: next to it with its name, laid
/// out as Lectoscan does and written right after the file. In doubt none.
pub fn find_vcard(file: &Path) -> Option<PathBuf> {
    let vcf = file.with_extension("vcf");
    let text = std::fs::read(&vcf).ok()?;
    if !text.starts_with(b"BEGIN:VCARD\r\nVERSION:3.0\r\nN:") || !text.ends_with(b"END:VCARD\r\n") {
        return None;
    }
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    // some drives keep the time to two seconds only
    let slack = Duration::from_secs(2);
    let after = (time(&vcf)? + slack).duration_since(time(file)?).ok()?;
    (after <= VCARD_AFTER + slack).then_some(vcf)
}

/// The contact `vcf` goes where its document `file` is now, with its name (never over another
/// file: `-2` … then). Returns where it is; `None` when it is gone, then nothing is made.
pub fn follow_vcard(vcf: &Path, file: &Path) -> std::io::Result<Option<PathBuf>> {
    match std::fs::symlink_metadata(vcf) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound && vcf.parent().is_some_and(Path::is_dir) => {
            return Ok(None);
        }
        Err(e) => return Err(e),
    }
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    for n in 1..1000 {
        let to = file.with_file_name(if n == 1 {
            format!("{stem}.vcf")
        } else {
            format!("{stem}-{n}.vcf")
        });
        if to == vcf {
            return Ok(Some(to));
        }
        if !taken(&to, vcf) {
            move_file(vcf, &to)?;
            return Ok(Some(to));
        }
    }
    Err(std::io::Error::other(crate::i18n::t(
        "error.too_many_files",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lectoscan_doc::receipt::{Decimal, Fuel};

    fn records(text: &str) -> Vec<&str> {
        cell_ranges(text.as_bytes(), b';')
            .unwrap()
            .map(|r| &text[r[0].start..r.last().unwrap().end])
            .filter(|s| !s.trim().is_empty())
            .collect()
    }

    fn first_cell(record: &str) -> String {
        let range = cell_ranges(record.as_bytes(), b';')
            .unwrap()
            .next()
            .unwrap()[0]
            .clone();
        String::from_utf8(unquoted(&record.as_bytes()[range])).unwrap()
    }

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("lectoscan-extract-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn bakery() -> Receipt {
        Receipt {
            date: Some((2026, 12, 12)),
            time: Some((8, 42)),
            shop: Some("Bäckerei Musterkorn".into()),
            total: Some(1850),
            vat: vec![
                Vat {
                    code: Some('A'),
                    rate: 70,
                    net: Some(1168),
                    tax: Some(82),
                    gross: Some(1250),
                },
                Vat {
                    code: Some('B'),
                    rate: 190,
                    net: Some(504),
                    tax: Some(96),
                    gross: Some(600),
                },
                Vat {
                    code: None,
                    rate: 55,
                    net: None,
                    tax: Some(30),
                    gross: None,
                },
            ],
            payment: Some(Payment::Ec),
            ..Receipt::default()
        }
    }

    #[test]
    fn a_receipt_line_in_german_and_english() {
        assert_eq!(
            row("Beleg 1.pdf", &bakery(), Lang::De).join("|"),
            "Beleg 1.pdf|2026-12-12|08:42|Bäckerei Musterkorn|18,50|EUR|EC|0,82|0,96|11,68|5,04|5,5 %: 0,30|||"
        );
        let fuel = Receipt {
            fuel: Some(Fuel {
                litres: Decimal {
                    value: 4523,
                    places: 2,
                },
                price_per_litre: Some(Decimal {
                    value: 1799,
                    places: 3,
                }),
            }),
            tip: Some(450),
            payment: Some(Payment::Card),
            ..bakery()
        };
        assert_eq!(
            row("r.pdf", &fuel, Lang::En).join("|"),
            "r.pdf|2026-12-12|08:42|Bäckerei Musterkorn|18.50|EUR|Card|0.82|0.96|11.68|5.04|5.5 %: 0.30|4.50|45.23|1.799"
        );
        assert_eq!(header(Lang::De).len(), header(Lang::En).len());
        assert_eq!(header(Lang::De)[0], "Datei");
        // nothing found: the file and empty cells
        let empty = row("x.pdf", &Receipt::default(), Lang::De);
        assert_eq!(empty.len(), header(Lang::En).len());
        assert!(empty[1..].iter().all(String::is_empty));
    }

    #[test]
    fn csv_cells_are_quoted_and_made_safe() {
        assert_eq!(cell("plain"), "plain");
        assert_eq!(cell("A;B"), "\"A;B\"");
        assert_eq!(cell("Sagt \"Hallo\""), "\"Sagt \"\"Hallo\"\"\"");
        assert_eq!(cell(" x"), "\" x\"");
        assert_eq!(plain("=SUMME(A1)"), "'=SUMME(A1)");
        assert_eq!(plain("@cmd"), "'@cmd");
        assert_eq!(plain("Zeile\r\nzwei"), "Zeile  zwei");
        let r = Receipt {
            shop: Some("Müller; \"Söhne\" =Laden".into()),
            ..Receipt::default()
        };
        let l = line(&row("=a;b.pdf", &r, Lang::De), &TEXT_CELLS);
        assert!(
            l.starts_with("\"'=a;b.pdf\";;;\"Müller; \"\"Söhne\"\" =Laden\";"),
            "{l}"
        );
        assert_eq!(first_cell("\"'=a;b.pdf\";;"), "'=a;b.pdf");
        assert_eq!(first_cell("x.pdf;1"), "x.pdf");
        assert_eq!(
            records("a;\"b\r\nc\"\r\n\r\nd\n"),
            vec!["a;\"b\r\nc\"", "d"]
        );
    }

    #[test]
    fn the_list_gets_a_bom_a_header_and_one_line_per_file() {
        let dir = tmp("csv");
        let p = add_receipt(&dir, "Beleg 1.pdf", &bakery(), Lang::De).unwrap();
        assert_eq!(p, dir.join("belege.csv"));
        let other = Receipt {
            shop: Some("Frischemarkt; Muster".into()),
            total: Some(602),
            ..Receipt::default()
        };
        add_receipt(&dir, "Beleg 2.pdf", &other, Lang::De).unwrap();
        // saved again under the same name: replaced, not added
        let changed = Receipt {
            total: Some(1900),
            ..bakery()
        };
        add_receipt(&dir, "Beleg 1.pdf", &changed, Lang::De).unwrap();
        add_receipt(&dir, "Beleg 1.pdf", &changed, Lang::De).unwrap();
        let bytes = std::fs::read(&p).unwrap();
        assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let text = String::from_utf8(bytes[3..].to_vec()).unwrap();
        let lines: Vec<&str> = text.split("\r\n").filter(|l| !l.is_empty()).collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(lines[0].starts_with("Datei;Datum;Uhrzeit;Händler;Betrag;"));
        assert!(
            lines[1].starts_with("Beleg 1.pdf;2026-12-12;08:42;Bäckerei Musterkorn;19,00;EUR;")
        );
        assert!(lines[2].starts_with("Beleg 2.pdf;;;\"Frischemarkt; Muster\";6,02;EUR;"));
        assert!(!dir.join(".belege.csv.tmp").exists());
        // English: its own list with points
        let e = add_receipt(&dir, "Receipt.pdf", &bakery(), Lang::En).unwrap();
        assert_eq!(e, dir.join("receipts.csv"));
        let text = std::fs::read_to_string(&e).unwrap();
        assert!(
            text.contains(
                "\r\nReceipt.pdf;2026-12-12;08:42;Bäckerei Musterkorn;18.50;EUR;EC;0.82;"
            )
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edited_list_matches_both_languages_and_keeps_custom_cells() {
        let dir = tmp("edited");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(receipts_file(Lang::De));
        let head = "\"Note; private\",Total,\"Datei\",Merchant,Tag\n";
        let other = "a.pdf,7,b.pdf,\"old, shop\",x\n";
        let note = "\"a, \"\"quote\"\"\r\nnext\"";
        std::fs::write(
            &path,
            format!("{head}{other}{note},0,a.pdf,old,keep,extra\n"),
        )
        .unwrap();
        let receipt = Receipt {
            shop: Some("=A,B".into()),
            ..bakery()
        };
        add_receipt(&dir, "a.pdf", &receipt, Lang::De).unwrap();
        add_receipt(&dir, "@a,b.pdf", &receipt, Lang::De).unwrap();
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            format!(
                "\u{feff}{head}{other}{note},\"18,50\",a.pdf,\"'=A,B\",keep,extra\n,\"18,50\",\"'@a,b.pdf\",\"'=A,B\",\n"
            )
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edited_list_with_tabs_and_missing_columns() {
        let dir = tmp("tabs");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(receipts_file(Lang::En));
        std::fs::write(&path, "Händler\tNote\tFile\tDate\r\nold\tmine\ta.pdf").unwrap();
        let receipt = Receipt {
            shop: Some("A\tB".into()),
            ..bakery()
        };
        add_receipt(&dir, "a.pdf", &receipt, Lang::En).unwrap();
        add_receipt(&dir, "b.pdf", &receipt, Lang::En).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{feff}Händler\tNote\tFile\tDate\r\n\"A\tB\"\tmine\ta.pdf\t2026-12-12\r\n\"A\tB\"\t\tb.pdf\t2026-12-12\r\n"
        );
        std::fs::write(&path, "Total;Note\r\n1;mine\r\n").unwrap();
        add_receipt(&dir, "c.pdf", &bakery(), Lang::En).unwrap();
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "\u{feff}Total;Note\r\n1;mine\r\n18.50;\r\n"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edited_list_prefers_the_file_heading_over_part_of_a_note() {
        let dir = tmp("heading");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(receipts_file(Lang::En));
        std::fs::write(&path, "Total; monthly,File,Date\nkeep,a.pdf,old\n").unwrap();
        add_receipt(&dir, "a.pdf", &bakery(), Lang::En).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{feff}Total; monthly,File,Date\nkeep,a.pdf,2026-12-12\n"
        );
        // A single column cannot tell us which separator the spreadsheet uses.
        std::fs::write(&path, "File\n").unwrap();
        add_receipt(&dir, "a,b.pdf", &bakery(), Lang::En).unwrap();
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "\u{feff}File\n\"a,b.pdf\"\n"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edited_list_does_not_guess_at_ambiguous_or_unfinished_cells() {
        let dir = tmp("ambiguous");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(receipts_file(Lang::En));
        for before in [
            "File;Total;Datei\r\na.pdf;1;b.pdf\r\n",
            "File;Merchant\r\na.pdf;\"missing end\r\nb.pdf;shop\r\n",
        ] {
            std::fs::write(&path, before).unwrap();
            assert!(add_receipt(&dir, "a.pdf", &bakery(), Lang::En).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edited_list_without_known_headings_is_left_alone() {
        let dir = tmp("unknown");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(receipts_file(Lang::En));
        let before = "Notes;Custom\r\na.pdf;File\r\n";
        std::fs::write(&path, before).unwrap();
        assert!(add_receipt(&dir, "a.pdf", &bakery(), Lang::En).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), before);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_list_saved_by_excel_as_plain_csv_keeps_its_umlauts() {
        let dir = tmp("ansi");
        let p = add_receipt(&dir, "Beleg 1.pdf", &bakery(), Lang::De).unwrap();
        // the user corrects a line in Excel and saves: Windows-1252, no byte order mark
        let ansi = encode(
            "Datei;Händler;Notiz\r\nBüro.pdf;Bäckerei Größe;12 € – „bar“\r\n",
            false,
        )
        .unwrap();
        std::fs::write(&p, &ansi).unwrap();
        add_receipt(&dir, "Beleg 2.pdf", &bakery(), Lang::De).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(
            text.starts_with(
                "\u{feff}Datei;Händler;Notiz\r\nBüro.pdf;Bäckerei Größe;12 € – „bar“\r\nBeleg 2.pdf;"
            ),
            "{text}"
        );
        // its own line is found by a name with an umlaut
        std::fs::write(&p, &ansi).unwrap();
        add_receipt(&dir, "Büro.pdf", &bakery(), Lang::De).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(text.matches("Büro.pdf").count(), 1, "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn several_lines_get_their_new_names_in_one_go() {
        let dir = tmp("rows");
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("belege.csv");
        // doubled quotes before a line break and a separator inside a cell
        let before = "Datei;Händler\r\nA.pdf;\"Zum \"\"Eck\"\"\r\nA.pdf;\"\"\"\r\n\"\";leer\r\nB.pdf;x\r\n'=c.pdf;y\r\n";
        std::fs::write(&list, before).unwrap();
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        rename_rows(
            &list,
            &[
                pair("A.pdf", "B.pdf"),
                pair("B.pdf", "A.pdf"),
                pair("A.pdf", "never.pdf"),
                pair("'=c.pdf", "d.pdf"),
            ],
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&list).unwrap(),
            before
                .replacen("\r\nA.pdf", "\r\n#", 1)
                .replace("\nB.pdf;x", "\nA.pdf;x")
                .replace("\n#", "\nB.pdf")
                .replace("'=c.pdf", "d.pdf")
        );
        assert!(!dir.join(".belege.csv.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_card_becomes_a_vcf_next_to_the_file() {
        let dir = tmp("vcf");
        let card = Card {
            name: Some("Lena Beispiel".into()),
            emails: vec!["lena@beispiel.example".into()],
            ..Card::default()
        };
        let a = write_vcard(&dir, "Karte 1", &card).unwrap();
        let b = write_vcard(&dir, "Karte 1", &card).unwrap();
        assert_eq!(a, dir.join("Karte 1.vcf"));
        assert_ne!(a, b);
        let v = std::fs::read_to_string(&a).unwrap();
        assert!(v.contains("FN:Lena Beispiel\r\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
