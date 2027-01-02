//! What a document says about itself, for its file name: its date, its sender, what kind of
//! document it is and its subject line, found in the recognised lines of its first page.
//!
//! Plain rules on the words and where they stand; nothing leaves the computer. The rules know
//! German and English letters, invoices, receipts and statements: a date labelled "Datum" or
//! written after the place ("Musterstadt, 24.09.2026"), the sender line above the address
//! window, legal forms (GmbH, AG, Ltd) and authorities, the bold line before "Sehr geehrte".
//! What cannot be found stays empty; the caller then leaves it out of the name.

use std::collections::HashSet;

use crate::ocr::TextLine;

/// A date: year, month, day.
pub type Date = (i32, u8, u8);

/// The kind of a document, from words such as "Rechnung" or "Invoice".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocType {
    /// Rechnung, invoice.
    Invoice,
    /// Mahnung, Zahlungserinnerung, reminder.
    Reminder,
    /// Gutschrift, credit note.
    CreditNote,
    /// Angebot, Kostenvoranschlag, quote.
    Quote,
    /// Auftragsbestätigung, order confirmation.
    OrderConfirmation,
    /// Lieferschein, delivery note.
    DeliveryNote,
    /// Vertrag, contract.
    Contract,
    /// Kündigung, cancellation.
    Termination,
    /// Bescheid (Steuerbescheid …), notice.
    Notice,
    /// Kontoauszug, bank statement.
    BankStatement,
    /// Kassenbon, Quittung, Beleg, receipt.
    Receipt,
    /// Versicherungsschein, insurance policy.
    InsurancePolicy,
    /// Lohnabrechnung, payslip.
    Payslip,
    /// Arztbrief, Befund, medical report.
    MedicalLetter,
}

impl DocType {
    /// A short stable name (`invoice`, `bank_statement` …), for language files.
    pub fn key(self) -> &'static str {
        match self {
            DocType::Invoice => "invoice",
            DocType::Reminder => "reminder",
            DocType::CreditNote => "credit_note",
            DocType::Quote => "quote",
            DocType::OrderConfirmation => "order_confirmation",
            DocType::DeliveryNote => "delivery_note",
            DocType::Contract => "contract",
            DocType::Termination => "termination",
            DocType::Notice => "notice",
            DocType::BankStatement => "bank_statement",
            DocType::Receipt => "receipt",
            DocType::InsurancePolicy => "insurance_policy",
            DocType::Payslip => "payslip",
            DocType::MedicalLetter => "medical_letter",
        }
    }

    /// Every kind, for tests and language files.
    pub const ALL: [DocType; 14] = [
        DocType::Invoice,
        DocType::Reminder,
        DocType::CreditNote,
        DocType::Quote,
        DocType::OrderConfirmation,
        DocType::DeliveryNote,
        DocType::Contract,
        DocType::Termination,
        DocType::Notice,
        DocType::BankStatement,
        DocType::Receipt,
        DocType::InsurancePolicy,
        DocType::Payslip,
        DocType::MedicalLetter,
    ];
}

/// What was found on the page; `None` where nothing convincing was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fields {
    /// The document's own date (letter or invoice date).
    pub date: Option<Date>,
    /// The sender: a company or authority, short ("Musterwerke GmbH").
    pub sender: Option<String>,
    /// The kind of document.
    pub doc_type: Option<DocType>,
    /// The subject line, at most [`SUBJECT_MAX`] characters.
    pub subject: Option<String>,
    /// The amount to pay or paid, in cents (see [`crate::receipt`]).
    pub amount: Option<i64>,
    /// The shop or merchant: the sender, else the name at the top of a receipt.
    pub shop: Option<String>,
}

impl Fields {
    /// Nothing was found.
    pub fn is_empty(&self) -> bool {
        self.date.is_none()
            && self.sender.is_none()
            && self.doc_type.is_none()
            && self.subject.is_none()
            && self.amount.is_none()
            && self.shop.is_none()
    }
}

/// Longest subject, in characters (cut at a word boundary).
pub const SUBJECT_MAX: usize = 60;
/// Longest sender, in characters (cut at a word boundary).
pub const SENDER_MAX: usize = 40;
/// Dates further than this many days after `today` are not the document's date.
const FUTURE_DAYS: i64 = 90;

/// The date, sender, kind, subject, amount and shop of a page from its recognised `lines` (boxes
/// in pixels of the upright page, any scale). `today` tells dates far in the future apart.
pub fn suggest(lines: &[TextLine], today: Date) -> Fields {
    let mut f = letter_fields(lines, today);
    let (till, below) = crate::receipt::till(lines, f.sender.as_deref());
    if below {
        f.sender = None;
    }
    if till && f.doc_type == Some(DocType::Invoice) {
        // "Rechnungsdatum" on a till receipt
        f.doc_type = Some(DocType::Receipt);
    }
    let r = crate::receipt::read_with(&[lines], &f);
    f.amount = r.total;
    f.shop = r.shop;
    f
}

/// Date, sender, kind and subject only (what [`crate::receipt`] builds on).
pub(crate) fn letter_fields(lines: &[TextLine], today: Date) -> Fields {
    let page = Page::new(lines);
    if page.segs.is_empty() {
        return Fields::default();
    }
    let sender_line = page.sender_line();
    let recipient = page.recipient_block(sender_line.as_ref().map(|s| s.0));
    Fields {
        date: page.date(today),
        sender: page.sender(sender_line.as_ref(), &recipient),
        doc_type: page.doc_type(),
        subject: page.subject(sender_line.as_ref().map(|s| s.0), &recipient),
        ..Fields::default()
    }
}

// ---- the page as segments ------------------------------------------------------------------

/// Words standing together on one line: a line of the recognition split where a wide gap
/// separates columns (a letter's address and its side block often come as one line).
#[derive(Debug, Clone)]
struct Seg {
    words: Vec<String>,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    /// Median height of its words.
    height: f32,
}

impl Seg {
    fn text(&self) -> String {
        self.words.join(" ")
    }

    fn lower(&self) -> String {
        self.text().to_lowercase()
    }

    /// How much of the shorter of the two this one shares in height with `o`.
    fn v_overlap(&self, o: &Seg) -> f32 {
        let common = self.bottom.min(o.bottom) - self.top.max(o.top);
        common / (self.bottom - self.top).min(o.bottom - o.top).max(1.0)
    }
}

/// A gap wider than this many word heights splits a line into segments.
const COLUMN_GAP: f32 = 1.8;

struct Page {
    /// Top to bottom, then left to right.
    segs: Vec<Seg>,
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
    /// Median word height: the body text's size.
    body: f32,
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

impl Page {
    fn new(lines: &[TextLine]) -> Page {
        let mut segs = Vec::new();
        for line in lines {
            let mut words: Vec<_> = line
                .words
                .iter()
                .filter(|w| !w.text.trim().is_empty() && w.height > 0.0 && w.width > 0.0)
                .collect();
            if words.is_empty() {
                continue;
            }
            words.sort_by(|a, b| a.left.total_cmp(&b.left));
            let h = median(words.iter().map(|w| w.height).collect()).max(1.0);
            let mut cur: Vec<&crate::ocr::TextWord> = Vec::new();
            let mut flush = |cur: &mut Vec<&crate::ocr::TextWord>| {
                if cur.is_empty() {
                    return;
                }
                segs.push(Seg {
                    words: cur.iter().map(|w| w.text.trim().to_owned()).collect(),
                    left: cur.iter().map(|w| w.left).fold(f32::MAX, f32::min),
                    top: cur.iter().map(|w| w.top).fold(f32::MAX, f32::min),
                    right: cur
                        .iter()
                        .map(|w| w.left + w.width)
                        .fold(f32::MIN, f32::max),
                    bottom: cur
                        .iter()
                        .map(|w| w.top + w.height)
                        .fold(f32::MIN, f32::max),
                    height: median(cur.iter().map(|w| w.height).collect()),
                });
                cur.clear();
            };
            for w in words {
                if let Some(last) = cur.last()
                    && w.left - (last.left + last.width) > COLUMN_GAP * h
                {
                    flush(&mut cur);
                }
                cur.push(w);
            }
            flush(&mut cur);
        }
        segs.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
        let body = median(
            lines
                .iter()
                .flat_map(|l| l.words.iter().map(|w| w.height))
                .filter(|h| *h > 0.0)
                .collect(),
        )
        .max(1.0);
        let top = segs.iter().map(|s| s.top).fold(f32::MAX, f32::min);
        let bottom = segs.iter().map(|s| s.bottom).fold(f32::MIN, f32::max);
        let left = segs.iter().map(|s| s.left).fold(f32::MAX, f32::min);
        let right = segs.iter().map(|s| s.right).fold(f32::MIN, f32::max);
        Page {
            segs,
            top,
            bottom,
            left,
            right,
            body,
        }
    }

    /// Where `s` starts, from the top of the text (0) to its bottom (1).
    fn rel_y(&self, s: &Seg) -> f32 {
        (s.top - self.top) / (self.bottom - self.top).max(1.0)
    }

    fn mid_x(&self) -> f32 {
        (self.left + self.right) / 2.0
    }

    /// The segment left of `i` on the same height, if any (a label in a side block).
    fn left_neighbour(&self, i: usize) -> Option<usize> {
        let s = &self.segs[i];
        self.segs
            .iter()
            .enumerate()
            .filter(|(j, o)| *j != i && o.right <= s.left + 1.0 && o.v_overlap(s) > 0.5)
            .max_by(|a, b| a.1.right.total_cmp(&b.1.right))
            .map(|(j, _)| j)
    }

    /// The segment right above `i` (overlapping it sideways, at most two lines up).
    fn above(&self, i: usize) -> Option<usize> {
        let s = &self.segs[i];
        self.segs
            .iter()
            .enumerate()
            .filter(|(j, o)| {
                *j != i
                    && o.bottom <= s.top + 0.3 * s.height
                    && s.top - o.bottom < 2.0 * s.height.max(o.height)
                    && o.left < s.right
                    && s.left < o.right
            })
            .max_by(|a, b| a.1.bottom.total_cmp(&b.1.bottom))
            .map(|(j, _)| j)
    }

    /// Long running text, not a heading, label or address.
    fn is_body(&self, s: &Seg) -> bool {
        s.words.len() > 8
    }
}

// ---- words -----------------------------------------------------------------------------------

/// `w` without punctuation around it.
pub(crate) fn bare(w: &str) -> &str {
    w.trim_matches(|c: char| !c.is_alphanumeric())
}

pub(crate) fn letters(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphabetic()).count()
}

/// Collapses spaces and trims separators and marks at the ends.
pub(crate) fn tidy(s: &str) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    joined
        .trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, ',' | ';' | ':' | '·' | '•' | '|' | '-' | '–' | '—')
        })
        .to_owned()
}

/// `s` cut to at most `max` characters at a word boundary (hard cut for one long word).
pub(crate) fn shorten(s: &str, max: usize) -> String {
    let s = tidy(s);
    if s.chars().count() <= max {
        return s;
    }
    let cut: String = s.chars().take(max + 1).collect();
    let at = cut.rfind(' ').filter(|i| *i > 0);
    let kept = match at {
        Some(i) => cut[..i].to_owned(),
        None => s.chars().take(max).collect(),
    };
    tidy(&kept)
}

/// Street words: the end of a street name, followed by the house number.
const STREET_ENDS: &[&str] = &[
    "straße", "strasse", "str.", "str", "weg", "platz", "allee", "gasse", "ring", "damm", "ufer",
    "chaussee", "steig", "pfad", "markt", "graben", "berg",
];
/// English street words (after the house number).
const STREETS_EN: &[&str] = &[
    "road",
    "rd",
    "street",
    "st",
    "avenue",
    "ave",
    "lane",
    "drive",
    "way",
    "close",
    "court",
    "place",
    "crescent",
    "terrace",
    "boulevard",
    "blvd",
];

/// Whether `words[k]` starts a street with house number: `Beispielstraße 12`, `Am
/// Beispielweg 7`, `Postfach 12 34`.
fn street_at(words: &[String], k: usize) -> bool {
    let next_digit = |i: usize| {
        words
            .get(i)
            .is_some_and(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()))
    };
    let w = words[k].to_lowercase();
    let w = w.trim_end_matches(',');
    if w == "postfach" || w == "pf" {
        return next_digit(k + 1);
    }
    let street = STREET_ENDS
        .iter()
        .any(|e| w.ends_with(e) && w.len() > e.len() + 2)
        || (STREET_ENDS.contains(&w) && k > 0);
    street && next_digit(k + 1)
}

/// The words of a street line (German: name then number; English: number then name).
pub(crate) fn is_street(words: &[String]) -> bool {
    if (0..words.len()).any(|k| street_at(words, k)) {
        return true;
    }
    let lower: Vec<String> = words.iter().map(|w| bare(w).to_lowercase()).collect();
    let starts_digit = words
        .first()
        .is_some_and(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()));
    (starts_digit
        && lower
            .iter()
            .skip(1)
            .any(|w| STREETS_EN.contains(&w.as_str())))
        || lower.windows(2).any(|w| w[0] == "po" && w[1] == "box")
        || lower.first().is_some_and(|w| w == "p.o")
}

/// A postcode and town: `12345 Musterstadt`, `D-12345 Musterstadt`, `1010 Wien`, a British
/// postcode (`AB1 2CD`) or a US state and ZIP code at the end.
pub(crate) fn is_postcode(words: &[String]) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    let code = first
        .trim_start_matches("D-")
        .trim_start_matches("DE-")
        .trim_start_matches("A-")
        .trim_start_matches("CH-");
    let town_follows = words
        .get(1)
        .is_some_and(|w| w.chars().next().is_some_and(char::is_alphabetic));
    if matches!(code.len(), 4 | 5) && code.chars().all(|c| c.is_ascii_digit()) && town_follows {
        return true;
    }
    let n = words.len();
    if n >= 3 {
        let (a, b) = (bare(&words[n - 2]), bare(&words[n - 1]));
        // British: outward code (A9, A99, AA9, AA99, A9A, AA9A) and inward code (9AA)
        let outward = (2..=4).contains(&a.len())
            && a.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && a.chars().any(|c| c.is_ascii_digit())
            && a.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        let inward = b.len() == 3
            && b.chars().next().is_some_and(|c| c.is_ascii_digit())
            && b.chars().skip(1).all(|c| c.is_ascii_uppercase());
        if outward && inward {
            return true;
        }
        // US: state and ZIP code
        let zip = b.split('-').next().unwrap_or("");
        if a.len() == 2
            && a.chars().all(|c| c.is_ascii_uppercase())
            && zip.len() == 5
            && zip.chars().all(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

/// Words before a recipient's name or in their own line above the address.
const ADDRESS_HEADS: &[&str] = &[
    "frau", "herrn", "herr", "familie", "firma", "eheleute", "an", "mr", "mrs", "ms", "miss",
];
/// Labels of a recipient's address.
const RECIPIENT_LABELS: &[&str] = &[
    "bill to",
    "invoice to",
    "ship to",
    "deliver to",
    "to",
    "an",
    "empfänger",
    "rechnungsempfänger",
    "rechnungsanschrift",
    "lieferanschrift",
];

// ---- dates -----------------------------------------------------------------------------------

const MONTHS: &[(&str, u8)] = &[
    ("januar", 1),
    ("jänner", 1),
    ("january", 1),
    ("jan", 1),
    ("februar", 2),
    ("february", 2),
    ("feb", 2),
    ("märz", 3),
    ("maerz", 3),
    ("march", 3),
    ("mär", 3),
    ("mrz", 3),
    ("mar", 3),
    ("april", 4),
    ("apr", 4),
    ("mai", 5),
    ("may", 5),
    ("juni", 6),
    ("june", 6),
    ("jun", 6),
    ("juli", 7),
    ("july", 7),
    ("jul", 7),
    ("august", 8),
    ("aug", 8),
    ("september", 9),
    ("sept", 9),
    ("sep", 9),
    ("oktober", 10),
    ("october", 10),
    ("okt", 10),
    ("oct", 10),
    ("november", 11),
    ("nov", 11),
    ("dezember", 12),
    ("december", 12),
    ("dez", 12),
    ("dec", 12),
];

fn month(word: &str) -> Option<u8> {
    let w = word.trim_end_matches(['.', ',']).to_lowercase();
    MONTHS.iter().find(|(n, _)| *n == w).map(|(_, m)| *m)
}

fn days_in(y: i32, m: u8) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

fn valid(y: i32, m: u8, d: u8) -> Option<Date> {
    ((1900..=2200).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= days_in(y, m))
        .then_some((y, m, d))
}

/// Days since 1970-01-01 (proleptic Gregorian calendar).
fn day_number((y, m, d): Date) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A two-digit year: this century unless that is more than a year ahead.
fn full_year(y: &str, today: Date) -> Option<i32> {
    let n: i32 = y.parse().ok()?;
    match y.len() {
        4 => Some(n),
        2 if 2000 + n <= today.0 + 1 => Some(2000 + n),
        2 => Some(1900 + n),
        _ => None,
    }
}

/// One date written with digits: `24.09.2026`, `24.9.26`, `2026-09-24`, `24/09/2026`.
fn numeric_date(s: &str, today: Date) -> Option<Date> {
    let num = |p: &str| -> Option<u8> {
        (!p.is_empty() && p.len() <= 2 && p.chars().all(|c| c.is_ascii_digit()))
            .then(|| p.parse().ok())
            .flatten()
    };
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() == 3 && parts[0].len() == 4 {
        return valid(parts[0].parse().ok()?, num(parts[1])?, num(parts[2])?);
    }
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() == 3 && matches!(parts[2].len(), 2 | 4) {
        return valid(full_year(parts[2], today)?, num(parts[1])?, num(parts[0])?);
    }
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() == 3 && parts[2].len() == 4 {
        let (a, b) = (num(parts[0])?, num(parts[1])?);
        let y = parts[2].parse().ok()?;
        // day first unless the first number cannot be a month's day and the second can
        return if b > 12 {
            valid(y, a, b)
        } else {
            valid(y, b, a)
        };
    }
    None
}

/// Where a date stands in a segment's words, and whether it starts or ends a period written
/// in one word (`01.11.2026-30.11.2026`).
#[derive(Debug, Clone, Copy)]
struct Found {
    date: Date,
    start: usize,
    end: usize,
    glued: Option<bool>,
}

/// A date the recognition tore apart at its dots (`27 . 03.2026`) at the start of `words`, and how
/// many words it takes. Only with a four-digit year, and only torn next to a dot: in
/// `1 4.09.2026` the 1 is a number of its own.
fn torn_date(words: &[String], today: Date) -> Option<(Date, usize)> {
    let mut joined = words.first()?.trim_start_matches('(').to_owned();
    for (n, w) in words.iter().enumerate().take(5).skip(1) {
        if !joined.chars().all(|c| c.is_ascii_digit() || c == '.')
            || !(joined.ends_with('.') || w.starts_with('.'))
        {
            return None;
        }
        joined.push_str(w);
        let whole = joined.trim_end_matches([',', ';', ')']);
        if whole.rsplit('.').next().is_some_and(|y| y.len() == 4)
            && let Some(date) = numeric_date(whole, today)
        {
            return Some((date, n + 1));
        }
    }
    None
}

/// The date of a time stamp (`2026-09-24T19:21:38`) whose T was read as a digit or not at all:
/// `run` is the digits up to the first colon of `word`, the hour the last two of them.
fn stamp_date(run: &str, word: &str) -> Option<Date> {
    let (date, rest) = run.split_at_checked(10)?;
    let hour = match rest.len() {
        2 => rest,
        3 => rest.get(1..)?,
        _ => return None,
    };
    let minutes = word.split_once(run)?.1.strip_prefix(':')?;
    let two = |s: &str, below: u8| {
        s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u8>().is_ok_and(|n| n < below)
    };
    if !two(hour, 24) || !two(minutes.get(..2)?, 60) {
        return None;
    }
    let mut parts = date.split('-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    valid(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
}

/// The dates in `words`, in order.
fn dates_in(words: &[String], today: Date) -> Vec<Found> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        // 24. September 2026, 24 September 2026, 24th September 2026
        let day = bare(w)
            .trim_end_matches(|c: char| c.is_alphabetic())
            .parse::<u8>()
            .ok()
            .filter(|_| {
                let b = bare(w);
                b.chars().all(|c| c.is_ascii_digit())
                    || ["st", "nd", "rd", "th"].iter().any(|s| b.ends_with(s))
            });
        if let (Some(d), Some(m), Some(y)) = (
            day,
            words.get(i + 1).and_then(|w| month(w)),
            words.get(i + 2).map(|w| bare(w)).filter(|y| y.len() == 4),
        ) && let Some(date) = y.parse().ok().and_then(|y| valid(y, m, d))
        {
            out.push(Found {
                date,
                start: i,
                end: i + 3,
                glued: None,
            });
            i += 3;
            continue;
        }
        // September 24, 2026
        if let (Some(m), Some(d), Some(y)) = (
            month(w),
            words.get(i + 1).and_then(|w| {
                bare(w)
                    .trim_end_matches(|c: char| c.is_alphabetic())
                    .parse::<u8>()
                    .ok()
            }),
            words.get(i + 2).map(|w| bare(w)).filter(|y| y.len() == 4),
        ) && let Some(date) = y.parse().ok().and_then(|y| valid(y, m, d))
        {
            out.push(Found {
                date,
                start: i,
                end: i + 3,
                glued: None,
            });
            i += 3;
            continue;
        }
        if let Some((date, n)) = torn_date(&words[i..], today) {
            out.push(Found {
                date,
                start: i,
                end: i + n,
                glued: None,
            });
            i += n;
            continue;
        }
        // digits, also glued to a label ("Datum:24.09.2026") or a second date
        let runs = w
            .split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '/')))
            .map(|r| r.trim_matches(['.', '-', '/']))
            .filter(|r| !r.is_empty());
        for run in runs {
            let pair: Vec<&str> = if run.contains('.') && run.contains('-') {
                run.split('-').collect()
            } else {
                vec![run]
            };
            let found: Vec<Date> = pair.iter().filter_map(|p| numeric_date(p, today)).collect();
            if found.len() == 2 && pair.len() == 2 {
                for (n, date) in found.into_iter().enumerate() {
                    out.push(Found {
                        date,
                        start: i,
                        end: i + 1,
                        glued: Some(n == 0),
                    });
                }
            } else if let Some(date) = found
                .first()
                .copied()
                .or_else(|| stamp_date(run, w))
                .filter(|_| pair.len() == 1)
            {
                out.push(Found {
                    date,
                    start: i,
                    end: i + 1,
                    glued: None,
                });
            }
        }
        i += 1;
    }
    out
}

/// What the words before a date say about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DateKind {
    /// "Datum", "Rechnungsdatum", "Date", "Invoice date".
    Labelled,
    /// After the place: "Musterstadt, 24.09.2026".
    Placed,
    /// No label.
    Plain,
    /// A deadline, delivery or order date, a date in running text.
    Other,
    /// The end of a period: taken only when nothing better is there.
    PeriodEnd,
    /// A birth date or the start of a period: never the document's date.
    Never,
}

const BIRTH: &[&str] = &[
    "geburtsdatum",
    "geb",
    "geb.",
    "geboren",
    "birth",
    "dob",
    "born",
];
const OTHER_DATES: &[&str] = &[
    "lieferdatum",
    "leistungsdatum",
    "bestelldatum",
    "auftragsdatum",
    "buchungsdatum",
    "fälligkeitsdatum",
    "zahlungsdatum",
    "eingangsdatum",
    "valutadatum",
    "ablaufdatum",
    "fällig",
    "zahlbar",
    "zahlungsziel",
    "valuta",
    "wertstellung",
    "gültig",
    "bis",
    "zum",
    "am",
    "ab",
    "seit",
    "vom",
    "von",
    "due",
    "until",
    "till",
    "valid",
    "expires",
    "expiry",
    "on",
    "from",
    "since",
    "by",
];
const LABELS: &[&str] = &[
    "datum",
    "date",
    "dated",
    "issued",
    "rechnungsdatum",
    "belegdatum",
    "ausstellungsdatum",
    "bescheiddatum",
    "briefdatum",
    "erstellungsdatum",
    "druckdatum",
    "auszugsdatum",
];
/// Two words that label the document's date though the last alone would not.
const LABELS_2: &[(&str, &str)] = &[
    ("erstellt", "am"),
    ("ausgestellt", "am"),
    ("gedruckt", "am"),
    ("invoice", "date"),
    ("statement", "date"),
    ("issue", "date"),
    ("of", "issue"),
];
/// Before a date they are no place: "Dienstag, den 10. März 2026" is often an appointment.
const WEEKDAYS: &[&str] = &[
    "montag",
    "dienstag",
    "mittwoch",
    "donnerstag",
    "freitag",
    "samstag",
    "sonnabend",
    "sonntag",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
/// Words before "date" that make it another date.
const OTHER_BEFORE_DATE: &[&str] = &[
    "due", "delivery", "order", "birth", "payment", "start", "end", "expiry", "service", "ship",
    "shipping", "value", "booking",
];

impl Page {
    /// The words before word `start` of segment `i`: in the segment, else the label left of it
    /// or right above it.
    fn words_before(&self, i: usize, start: usize) -> Vec<String> {
        let s = &self.segs[i];
        if start > 0 {
            return s.words[..start].to_vec();
        }
        if let Some(j) = self.left_neighbour(i) {
            return self.segs[j].words.clone();
        }
        if let Some(j) = self.above(i) {
            let a = &self.segs[j];
            if a.words.len() <= 3 && a.words.last().is_some_and(|w| w.ends_with(':')) {
                return a.words.clone();
            }
        }
        Vec::new()
    }

    fn date_kind(&self, i: usize, f: &Found, all: &[Found]) -> DateKind {
        let s = &self.segs[i];
        match f.glued {
            Some(true) => return DateKind::Never,
            Some(false) => return DateKind::PeriodEnd,
            None => {}
        }
        let before: Vec<String> = self
            .words_before(i, f.start)
            .iter()
            .map(|w| w.to_lowercase())
            .collect();
        let clean: Vec<&str> = before
            .iter()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '.'))
            .map(|w| w.trim_end_matches(':'))
            .collect();
        let tail = &clean[clean.len().saturating_sub(4)..];
        if tail
            .iter()
            .any(|w| BIRTH.contains(w) || BIRTH.contains(&w.trim_end_matches('.')))
        {
            return DateKind::Never;
        }
        // a period: "vom 01.11. bis 30.11.2026", "01.11.2026 - 30.11.2026"
        let joins = ["bis", "to", "-", "–", "until", "till", "and"];
        let between = |a: &Found, b: &Found| -> bool {
            s.words[a.end..b.start]
                .iter()
                .any(|w| joins.contains(&w.to_lowercase().as_str()))
                && b.start - a.end <= 2
        };
        if all.iter().any(|o| o.end <= f.start && between(o, f)) {
            return DateKind::PeriodEnd;
        }
        if all.iter().any(|o| o.start >= f.end && between(f, o)) {
            return DateKind::Never;
        }
        let last = clean.last().copied().unwrap_or("");
        let last2 = clean.len().checked_sub(2).map(|k| clean[k]).unwrap_or("");
        if LABELS_2.contains(&(last2, last)) {
            return DateKind::Labelled;
        }
        if last == "date" && OTHER_BEFORE_DATE.contains(&last2) {
            return DateKind::Other;
        }
        if LABELS.contains(&last) {
            return DateKind::Labelled;
        }
        if OTHER_DATES.contains(&last) || last.ends_with("datum") {
            return DateKind::Other;
        }
        // "Musterstadt, 24.09.2026", "Musterstadt, den 24.09.2026"
        if f.start > 0 && f.start <= 3 && s.words.len() - f.end <= 1 {
            let k = if s.words[f.start - 1].eq_ignore_ascii_case("den") && f.start >= 2 {
                f.start - 2
            } else {
                f.start - 1
            };
            if s.words[k].ends_with(',')
                && !WEEKDAYS.contains(&bare(&s.words[k]).to_lowercase().as_str())
                && s.words[0].chars().next().is_some_and(char::is_uppercase)
            {
                return DateKind::Placed;
            }
        }
        DateKind::Plain
    }

    /// The document's date: labelled or after the place first, then a plain date near the
    /// top, then anything else; birth dates, period starts and dates far ahead never.
    fn date(&self, today: Date) -> Option<Date> {
        let mut best: Option<(i32, Date)> = None;
        let limit = day_number(today) + FUTURE_DAYS;
        for (i, s) in self.segs.iter().enumerate() {
            let found = dates_in(&s.words, today);
            for f in &found {
                if day_number(f.date) > limit {
                    continue;
                }
                let score = match self.date_kind(i, f, &found) {
                    DateKind::Never => continue,
                    DateKind::Labelled => 100,
                    DateKind::Placed => 95,
                    DateKind::Plain => {
                        // near the top a plain date is the letter's; further down it is a
                        // booking or a deadline, and a period's end says more
                        let mut v = if self.rel_y(s) < 0.4 { 55 } else { 20 };
                        // the date alone (maybe with a time) in its place
                        let rest = s.words.len() - (f.end - f.start);
                        if rest == 0
                            || (rest == 1 && s.words[f.end..].iter().any(|w| w.contains(':')))
                        {
                            v += 10;
                        }
                        if self.is_body(s) {
                            v -= 25;
                        }
                        v
                    }
                    DateKind::Other => 10,
                    DateKind::PeriodEnd => 25,
                };
                if best.is_none_or(|(b, _)| score > b) {
                    best = Some((score, f.date));
                }
            }
        }
        best.map(|(_, d)| d)
    }
}

// ---- sender ----------------------------------------------------------------------------------

/// Legal forms written the same in any case.
const LEGAL_ANY_CASE: &[&str] = &[
    "gmbh",
    "mbh",
    "e.v.",
    "ev",
    "ltd",
    "ltd.",
    "limited",
    "inc",
    "inc.",
    "llc",
    "plc",
    "kgaa",
    "gbr",
    "ohg",
    "corp",
    "corp.",
    "llp",
    "gmbh&co.kg",
];
/// Legal forms that are ordinary words in small letters.
const LEGAL_EXACT: &[&str] = &[
    "AG", "KG", "SE", "UG", "eG", "e.K.", "Co.", "S.A.", "B.V.", "N.V.",
];
/// The beginning of an authority's or institution's name.
const INSTITUTION_STARTS: &[&str] = &[
    "finanzamt",
    "landratsamt",
    "bundesamt",
    "landesamt",
    "bundeszentralamt",
    "amtsgericht",
    "landgericht",
    "jobcenter",
    "bundesagentur",
    "agentur",
    "stadtverwaltung",
    "stadtwerke",
    "gemeindeverwaltung",
    "sparkasse",
    "volksbank",
    "raiffeisenbank",
    "krankenkasse",
    "aok",
    "rentenversicherung",
    "berufsgenossenschaft",
    "universität",
    "hochschule",
    "klinikum",
    "krankenhaus",
    "praxis",
    "kanzlei",
    "polizei",
    "bürgeramt",
    "standesamt",
    "hauptzollamt",
    "zollamt",
];
/// Single words that start an authority's name: "Stadt Musterstadt", "Gemeinde …".
const INSTITUTION_WORDS: &[&str] = &[
    "stadt",
    "gemeinde",
    "landkreis",
    "kreis",
    "markt",
    "amt",
    "council",
    "university",
    "hospital",
    "clinic",
    "hm",
];
/// The end of an institution's name: "Musterbank", "Beispiel Versicherung".
const INSTITUTION_ENDS: &[&str] = &[
    "bank",
    "versicherung",
    "kasse",
    "amt",
    "werke",
    "gericht",
    "verwaltung",
    "insurance",
    "bank,",
];
/// Words ending like an institution that are none.
const NOT_INSTITUTIONS: &[&str] = &["gesamt", "insgesamt", "kasse", "datenbank"];

pub(crate) fn is_legal_form(w: &str) -> bool {
    let t = w.trim_end_matches([',', ';', ':', ')']);
    LEGAL_EXACT.contains(&t) || LEGAL_ANY_CASE.contains(&t.to_lowercase().as_str())
}

fn is_institution(w: &str) -> bool {
    let l = bare(w).to_lowercase();
    if l.len() < 3
        || NOT_INSTITUTIONS
            .iter()
            .any(|n| l.ends_with(n) && l.len() <= n.len() + 2)
    {
        return false;
    }
    INSTITUTION_STARTS.iter().any(|s| l.starts_with(s))
        || INSTITUTION_ENDS
            .iter()
            .any(|e| l.ends_with(e) && l.len() >= e.len() + 3)
}

/// Splits a line at its separators (`·`, `•`, `|`, ` - `, ` . `, `, `) into its parts' words.
pub(crate) fn parts(words: &[String]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = vec![Vec::new()];
    for w in words {
        let sep = matches!(w.as_str(), "·" | "•" | "|" | "-" | "–" | "." | "*" | "/");
        if sep {
            out.push(Vec::new());
            continue;
        }
        // a separator glued to a word: "GmbH·Beispielstraße", "GmbH,"
        let pieces: Vec<&str> = w.split(['·', '•', '|']).collect();
        for (n, p) in pieces.iter().enumerate() {
            if n > 0 {
                out.push(Vec::new());
            }
            if p.is_empty() {
                continue;
            }
            if let Some(stem) = p.strip_suffix(',') {
                if let Some(last) = out.last_mut() {
                    last.push(stem.to_owned());
                }
                out.push(Vec::new());
            } else if let Some(last) = out.last_mut() {
                last.push((*p).to_owned());
            }
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

/// The name in front of a street, for a sender line without separators: `Musterwerke GmbH
/// Beispielstraße 12 12345 Musterstadt`.
fn before_street(words: &[String]) -> Option<Vec<String>> {
    let k = (1..words.len()).find(|k| street_at(words, *k))?;
    let starts = [
        "am", "an", "im", "in", "auf", "zum", "zur", "unter", "hinter", "alte", "neue",
    ];
    let k = if k > 1 && starts.contains(&words[k - 1].to_lowercase().as_str()) {
        k - 1
    } else {
        k
    };
    let tail = &words[k..];
    let has_town = (0..tail.len()).any(|j| is_postcode(&tail[j..]));
    (has_town && k <= 6).then(|| words[..k].to_vec())
}

/// A name worth naming a file after: letters, not a street, town, date or kind of document.
fn plausible_name(words: &[String]) -> bool {
    let text = words.join(" ");
    letters(&text) >= 2
        && letters(&text) * 2 >= text.chars().filter(|c| !c.is_whitespace()).count()
        && !is_street(words)
        && !is_postcode(words)
        && !words.iter().all(|w| is_code(w))
        && !is_area(words)
        && words.len() <= 8
}

/// A part of a town (`MONTRÉAL - ZONE 1`, `Bezirk 4`): it ends in such a word and its number.
fn is_area(words: &[String]) -> bool {
    const AREAS: &[&str] = &[
        "zone",
        "zona",
        "secteur",
        "sector",
        "sektor",
        "settore",
        "bezirk",
        "district",
        "distrito",
        "distretto",
        "arrondissement",
        "quartier",
    ];
    let [.., area, number] = words else {
        return false;
    };
    let number = bare(number);
    AREAS.contains(&bare(area).to_lowercase().as_str())
        && (1..=2).contains(&number.chars().count())
        && number.chars().all(char::is_alphanumeric)
}

/// A word that changes between letters and digits more than once (`H5B`), or has no letters.
fn is_code(word: &str) -> bool {
    let kinds: Vec<bool> = word
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(char::is_numeric)
        .collect();
    kinds.iter().all(|k| *k) || kinds.windows(2).filter(|k| k[0] != k[1]).count() > 1
}

impl Page {
    /// The sender line above the address window: its segment and the sender's name.
    fn sender_line(&self) -> Option<(usize, String)> {
        for (i, s) in self.segs.iter().enumerate() {
            if self.rel_y(s) > 0.5 {
                break;
            }
            let ps = parts(&s.words);
            if ps.len() >= 2 {
                let rest = &ps[1..];
                let address = rest.iter().any(|p| is_street(p) || is_postcode(p));
                if address && plausible_name(&ps[0]) {
                    return Some((i, shorten(&ps[0].join(" "), SENDER_MAX)));
                }
            }
            if let Some(name) = before_street(&s.words)
                && plausible_name(&name)
                && s.words.len() >= 4
            {
                return Some((i, shorten(&name.join(" "), SENDER_MAX)));
            }
        }
        None
    }

    /// The segments of the recipient's address: the block with a name, a street and a town
    /// that follows an "Frau", "Herrn" or a label, sits right below the sender line or, failing
    /// those, is the lowest such block in the left half of the upper page.
    fn recipient_block(&self, sender_line: Option<usize>) -> HashSet<usize> {
        let mut blocks: Vec<Vec<usize>> = Vec::new();
        for (p, s) in self.segs.iter().enumerate() {
            if Some(p) == sender_line || !is_postcode(&s.words) {
                continue;
            }
            let mut block = vec![p];
            let mut cur = p;
            while block.len() < 6 {
                let c = &self.segs[cur];
                let next = self
                    .segs
                    .iter()
                    .enumerate()
                    .filter(|(j, o)| {
                        Some(*j) != sender_line
                            && !block.contains(j)
                            && o.bottom <= c.top + 0.3 * c.height
                            && c.top - o.bottom < 1.2 * c.height.max(o.height)
                            && (o.left - c.left).abs() < 1.5 * c.height
                            && o.height < 1.4 * c.height
                            && c.height < 1.4 * o.height
                    })
                    .max_by(|a, b| a.1.bottom.total_cmp(&b.1.bottom))
                    .map(|(j, _)| j);
                match next {
                    Some(j) => {
                        block.push(j);
                        cur = j;
                    }
                    None => break,
                }
            }
            let named = block.iter().any(|j| {
                let w = &self.segs[*j].words;
                !is_street(w) && !is_postcode(w)
            });
            let street = block.iter().any(|j| is_street(&self.segs[*j].words));
            if named && (street || block.len() >= 3) {
                block.reverse();
                blocks.push(block);
            }
        }
        let headed = |b: &Vec<usize>| {
            b.iter().any(|j| {
                self.segs[*j]
                    .words
                    .first()
                    .is_some_and(|w| ADDRESS_HEADS.contains(&bare(w).to_lowercase().as_str()))
            })
        };
        let labelled = |b: &Vec<usize>| {
            let first = b[0];
            let label = self.above(first).map(|j| {
                let l = self.segs[j].lower();
                (j, l.trim_end_matches(':').trim().to_owned())
            });
            let first_line = self.segs[first].lower();
            label.is_some_and(|(j, l)| {
                RECIPIENT_LABELS.contains(&l.as_str()) || Some(j) == sender_line
            }) || RECIPIENT_LABELS
                .iter()
                .any(|l| first_line.starts_with(&format!("{l}:")))
        };
        let chosen = blocks
            .iter()
            .find(|b| headed(b) || labelled(b))
            .or_else(|| {
                blocks
                    .iter()
                    .filter(|b| {
                        let s = &self.segs[b[0]];
                        s.left < self.mid_x() && self.rel_y(s) < 0.5
                    })
                    .max_by(|a, b| self.segs[a[0]].top.total_cmp(&self.segs[b[0]].top))
            });
        let mut out: HashSet<usize> = chosen.into_iter().flatten().copied().collect();
        // a label line of its own ("Bill to:") belongs to it
        if let Some(first) = chosen.and_then(|b| b.first())
            && let Some(j) = self.above(*first)
            && RECIPIENT_LABELS.contains(&self.segs[j].lower().trim_end_matches(':').trim())
        {
            out.insert(j);
        }
        out
    }

    /// `name` with a misread letter put right in the word for an authority or a bank: the small
    /// print of the sender line gives "Finanzami" where the page says "Finanzamt" twice. Other
    /// words stay, two people's names may differ in one letter.
    fn respelled(&self, name: &str) -> String {
        let count = |w: &str| {
            self.segs
                .iter()
                .flat_map(|s| &s.words)
                .filter(|o| bare(o) == w)
                .count()
        };
        let fixed = |w: &str| -> Option<String> {
            let len = w.chars().count();
            if len < 6 || count(w) > 1 {
                return None;
            }
            self.segs
                .iter()
                .flat_map(|s| &s.words)
                .map(|o| bare(o))
                .find(|o| {
                    o.chars().count() == len
                        && o.chars().zip(w.chars()).filter(|(a, b)| a != b).count() == 1
                        && is_institution(o)
                        && count(o) > 1
                })
                .map(str::to_owned)
        };
        name.split(' ')
            .map(|w| fixed(w).unwrap_or_else(|| w.to_owned()))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The sender: the sender line, else a company or authority near the top, else the
    /// largest print at the top (a shop's name on a receipt), else a company in the footer.
    fn sender(
        &self,
        sender_line: Option<&(usize, String)>,
        recipient: &HashSet<usize>,
    ) -> Option<String> {
        if let Some((_, name)) = sender_line {
            return Some(self.respelled(name));
        }
        let mut best: Option<(f32, String)> = None;
        let mut offer = |score: f32, name: String| {
            if best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, name));
            }
        };
        for (i, s) in self.segs.iter().enumerate() {
            if recipient.contains(&i) || self.is_body(s) {
                continue;
            }
            let y = self.rel_y(s);
            let size = ((s.height / self.body) - 1.0).clamp(0.0, 1.0) * 20.0;
            for part in parts(&s.words) {
                if let Some(name) = company(&part) {
                    let score = if y < 0.35 {
                        80.0
                    } else if y > 0.8 {
                        40.0
                    } else {
                        30.0
                    };
                    offer(score + size, name);
                }
            }
            if y < 0.25
                && s.height >= 1.3 * self.body
                && plausible_name(&s.words)
                && s.words.len() <= 6
                && !s.words.iter().any(|w| matches_type(w).is_some())
                && dates_in(&s.words, (2100, 1, 1)).is_empty()
            {
                offer(60.0 + size, shorten(&s.text(), SENDER_MAX));
            }
        }
        best.map(|(_, n)| n)
    }
}

/// The company or authority named in `part`, cut after its legal form.
pub(crate) fn company(part: &[String]) -> Option<String> {
    if let Some(k) = part.iter().position(|w| is_legal_form(w)) {
        // "GmbH & Co. KG" stays whole
        let mut end = k + 1;
        if part.get(end).is_some_and(|w| w == "&")
            && part.get(end + 1).is_some_and(|w| w.starts_with("Co"))
        {
            end = (end + 3).min(part.len());
        }
        let start = k.saturating_sub(5);
        let name = &part[start..end];
        return (k > 0 && plausible_name(name)).then(|| shorten(&name.join(" "), SENDER_MAX));
    }
    let k = part.iter().position(|w| {
        is_institution(w) || INSTITUTION_WORDS.contains(&bare(w).to_lowercase().as_str())
    })?;
    // the institution's word and what follows up to a street or town
    let mut name: Vec<String> = Vec::new();
    for (n, w) in part[k..].iter().enumerate() {
        if street_at(part, k + n) || is_postcode(&part[k + n..]) || name.len() >= 5 {
            break;
        }
        name.push(w.clone());
    }
    // a lone "Stadt" or "Amt" is no name
    let single_word =
        name.len() == 1 && INSTITUTION_WORDS.contains(&bare(&name[0]).to_lowercase().as_str());
    (!single_word && plausible_name(&name)).then(|| shorten(&name.join(" "), SENDER_MAX))
}

// ---- kind of document -------------------------------------------------------------------------

/// Keywords per kind, the more specific kinds first ("Mahnung zur Rechnung" is a reminder).
/// One word also matches as the end of a longer one ("Steuerbescheid"); phrases match as a
/// whole.
const TYPES: &[(DocType, &[&str])] = &[
    (
        DocType::Reminder,
        &[
            "mahnung",
            "zahlungserinnerung",
            "payment reminder",
            "reminder",
            "final notice",
        ],
    ),
    (DocType::CreditNote, &["gutschrift", "credit note"]),
    (
        DocType::Termination,
        &[
            "kündigung",
            "kuendigung",
            "kündigungsbestätigung",
            "termination",
            "cancellation",
        ],
    ),
    (
        DocType::OrderConfirmation,
        &[
            "auftragsbestätigung",
            "bestellbestätigung",
            "order confirmation",
        ],
    ),
    (
        DocType::DeliveryNote,
        &["lieferschein", "delivery note", "packing slip"],
    ),
    (
        DocType::Payslip,
        &[
            "lohnabrechnung",
            "gehaltsabrechnung",
            "entgeltabrechnung",
            "verdienstabrechnung",
            "payslip",
            "pay slip",
            "salary statement",
            "earnings statement",
        ],
    ),
    (
        DocType::BankStatement,
        &[
            "kontoauszug",
            "depotauszug",
            "bank statement",
            "account statement",
            "statement of account",
        ],
    ),
    (DocType::Notice, &["bescheid", "notice of assessment"]),
    (
        DocType::InsurancePolicy,
        &[
            "versicherungsschein",
            "versicherungspolice",
            "insurance policy",
            "policy schedule",
        ],
    ),
    (
        DocType::MedicalLetter,
        &[
            "arztbrief",
            "befund",
            "befundbericht",
            "entlassungsbrief",
            "medical report",
            "discharge letter",
        ],
    ),
    (
        DocType::Quote,
        &["angebot", "kostenvoranschlag", "quotation", "quote"],
    ),
    (DocType::Contract, &["vertrag", "contract", "agreement"]),
    (
        DocType::Receipt,
        &[
            "kassenbon",
            "kassenbeleg",
            "kassenzettel",
            "quittung",
            "beleg",
            "receipt",
        ],
    ),
    (
        DocType::Invoice,
        &["rechnung", "invoice", "tax invoice", "faktura"],
    ),
];

/// Words ending in a keyword that mean something else.
const NOT_TYPES: &[&str] = &[
    "berechnung",
    "anrechnung",
    "verrechnung",
    "umrechnung",
    "hochrechnung",
    "zurechnung",
];

/// The kind one word names.
fn matches_type(word: &str) -> Option<DocType> {
    let w = bare(word).to_lowercase();
    if w.is_empty() || NOT_TYPES.iter().any(|n| w.ends_with(n)) {
        return None;
    }
    TYPES.iter().find_map(|(t, keys)| {
        keys.iter()
            .filter(|k| !k.contains(' '))
            .any(|k| {
                w == *k
                    || (k.chars().count() >= 6
                        && w.ends_with(k)
                        && w.chars().count() >= k.chars().count() + 3)
            })
            .then_some(*t)
    })
}

/// The kind a segment names, the most specific first.
fn type_of(s: &Seg) -> Option<DocType> {
    let lower = format!(" {} ", s.lower());
    let words: Vec<String> = s.words.iter().map(|w| bare(w).to_lowercase()).collect();
    let spaced = format!(" {} ", words.join(" "));
    TYPES.iter().find_map(|(t, keys)| {
        keys.iter()
            .any(|k| {
                if k.contains(' ') {
                    spaced.contains(&format!(" {k} ")) || lower.contains(&format!(" {k} "))
                } else {
                    s.words.iter().any(|w| matches_type(w) == Some(*t))
                }
            })
            .then_some(*t)
    })
}

/// Words on a till receipt.
const RECEIPT_WORDS: &[&str] = &[
    "bon",
    "kasse",
    "mwst",
    "girocard",
    "bar",
    "rückgeld",
    "kartenzahlung",
    "tse",
    "cash",
    "change",
    "vat",
    "bon-nr",
    "beleg-nr",
    "ec-karte",
    "kassierer",
];
const TOTAL_WORDS: &[&str] = &["summe", "total", "gesamt", "gesamtbetrag", "zu zahlen"];

impl Page {
    /// The kind of document: the most prominent heading or short line naming one (the first of
    /// equal ones), else the first mention, else a till receipt by its words.
    fn doc_type(&self) -> Option<DocType> {
        let mut best: Option<(f32, DocType)> = None;
        let mut mention = None;
        for s in &self.segs {
            let Some(t) = type_of(s) else {
                continue;
            };
            let prominence = s.height / self.body;
            let strong = s.words.len() <= 8 || prominence >= 1.2;
            if strong {
                // a tenth of the body size apart counts as the same size
                let p = (prominence * 10.0).round() / 10.0;
                if best.is_none_or(|(b, _)| p > b) {
                    best = Some((p, t));
                }
            } else if mention.is_none() {
                mention = Some(t);
            }
        }
        if let Some((_, t)) = best {
            return Some(t);
        }
        if mention.is_some() {
            return mention;
        }
        let words: HashSet<String> = self
            .segs
            .iter()
            .flat_map(|s| s.words.iter().map(|w| bare(w).to_lowercase()))
            .collect();
        let text = self
            .segs
            .iter()
            .map(Seg::lower)
            .collect::<Vec<_>>()
            .join(" ");
        let total = TOTAL_WORDS
            .iter()
            .any(|t| words.contains(*t) || (t.contains(' ') && text.contains(t)));
        let hints = RECEIPT_WORDS.iter().filter(|w| words.contains(**w)).count();
        (total && hints >= 2).then_some(DocType::Receipt)
    }
}

// ---- subject ---------------------------------------------------------------------------------

const SUBJECT_LABELS: &[&str] = &["betreff", "betr", "betrifft", "subject", "re"];
const SALUTATIONS: &[&str] = &[
    "sehr geehrte",
    "guten tag",
    "hallo",
    "liebe ",
    "lieber ",
    "dear ",
    "hello",
    "good morning",
    "moin",
    "servus",
    "grüß gott",
    "hi ",
];

impl Page {
    /// The subject: after "Betreff:" or "Subject:", else the line (or two) right above the
    /// salutation.
    fn subject(&self, sender_line: Option<usize>, recipient: &HashSet<usize>) -> Option<String> {
        for (i, s) in self.segs.iter().enumerate() {
            let first = s.words[0].to_lowercase();
            let label = first.trim_end_matches(':').trim_end_matches('.');
            // "Betreff" in small print often has no colon; no sentence starts with it
            let is_label = first.ends_with(':')
                || s.words.len() == 1
                || (label == "betreff" && !self.is_body(s));
            if SUBJECT_LABELS.contains(&label) && is_label {
                let rest = s.words[1..].join(" ");
                // further right on the same height: a column of its own
                let beside = self
                    .segs
                    .iter()
                    .filter(|o| o.left >= s.right && o.v_overlap(s) > 0.5)
                    .min_by(|a, b| a.left.total_cmp(&b.left))
                    .map(Seg::text)
                    .filter(|t| letters(t) >= 2);
                let text = if letters(&rest) >= 2 {
                    rest
                } else if let Some(beside) = beside {
                    beside
                } else {
                    // the subject in the line below its label
                    self.segs
                        .iter()
                        .enumerate()
                        .filter(|(j, o)| {
                            *j != i
                                && o.top >= s.bottom - 0.3 * s.height
                                && o.top - s.bottom < 2.0 * s.height
                                && o.left < s.right + 30.0 * s.height
                        })
                        .min_by(|a, b| a.1.top.total_cmp(&b.1.top))
                        .map(|(_, o)| o.text())?
                };
                return Some(shorten(&text, SUBJECT_MAX)).filter(|t| letters(t) >= 2);
            }
        }
        let (si, sal) = self.segs.iter().enumerate().find(|(_, s)| {
            let l = format!("{} ", s.lower());
            SALUTATIONS.iter().any(|g| l.starts_with(g))
        })?;
        let width = (self.right - self.left).max(1.0);
        let fits = |j: usize, o: &Seg| {
            j != si
                && Some(j) != sender_line
                && !recipient.contains(&j)
                && o.bottom <= sal.top + 0.3 * sal.height
                && sal.top - o.bottom < 8.0 * self.body
                && (o.left - sal.left).abs() < 0.2 * width
                && letters(&o.text()) >= 3
                && !self.is_date_line(o)
        };
        // the nearest line above, or the nearest in larger print (a bold heading often is)
        let nearest = |big: bool| {
            self.segs
                .iter()
                .enumerate()
                .filter(|(j, o)| fits(*j, o) && (!big || o.height >= 1.15 * self.body))
                .max_by(|a, b| a.1.bottom.total_cmp(&b.1.bottom))
        };
        let (j, line) = nearest(true).or_else(|| nearest(false))?;
        let mut text = line.text();
        // a subject over two lines: the one above, as close as lines in a paragraph
        if let Some((_, up)) = self
            .segs
            .iter()
            .enumerate()
            .filter(|(k, o)| {
                *k != j
                    && fits(*k, o)
                    && o.bottom <= line.top + 0.3 * line.height
                    && line.top - o.bottom < 0.9 * line.height
                    && (o.left - line.left).abs() < 1.5 * line.height
                    && (o.height / line.height - 1.0).abs() < 0.2
            })
            .max_by(|a, b| a.1.bottom.total_cmp(&b.1.bottom))
        {
            text = format!("{} {text}", up.text());
        }
        Some(shorten(&text, SUBJECT_MAX)).filter(|t| letters(t) >= 3)
    }

    /// A line that is mostly a date ("Musterstadt, 24.09.2026", "Datum: 24.09.2026").
    fn is_date_line(&self, s: &Seg) -> bool {
        let found = dates_in(&s.words, (2100, 1, 1));
        let date_words: usize = found.iter().map(|f| f.end - f.start).sum();
        !found.is_empty() && s.words.len() - date_words.min(s.words.len()) <= 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::TextWord;

    const TODAY: Date = (2026, 12, 17);

    /// A line of made-up OCR words: pieces of text at `x` (millimetres from the left, one
    /// recognised line even across columns, as Tesseract gives it), `y` from the top, letters
    /// `h` mm tall. Words get boxes as a proportional font would.
    fn row(y: f32, h: f32, pieces: &[(f32, &str)]) -> TextLine {
        let px = 6.0; // about 150 dpi
        let mut words = Vec::new();
        for (x, text) in pieces {
            let mut left = *x * px;
            for w in text.split_whitespace() {
                let width = w.chars().count() as f32 * h * px * 0.55;
                words.push(TextWord {
                    text: w.to_owned(),
                    left,
                    top: y * px,
                    width,
                    height: h * px,
                });
                left += width + h * px * 0.35;
            }
        }
        TextLine { words }
    }

    fn line(x: f32, y: f32, h: f32, text: &str) -> TextLine {
        row(y, h, &[(x, text)])
    }

    /// The text body every letter has: a few paragraphs and a closing.
    fn body(from: f32) -> Vec<TextLine> {
        let mut v = Vec::new();
        let mut y = from;
        for text in [
            "vielen Dank für Ihre Nachricht. Wir haben die Unterlagen geprüft und",
            "senden Ihnen hiermit die gewünschten Angaben zu. Bitte prüfen Sie diese",
            "sorgfältig und melden Sie sich bei Fragen gerne bei uns.",
            "Mit freundlichen Grüßen",
        ] {
            v.push(line(25.0, y, 3.0, text));
            y += 5.0;
        }
        v
    }

    fn invoice() -> Vec<TextLine> {
        let mut v = vec![
            line(34.0, 14.0, 7.0, "Musterwerke"),
            line(34.0, 23.0, 3.0, "Mess- und Regeltechnik GmbH"),
            line(
                25.0,
                47.0,
                2.4,
                "Musterwerke GmbH · Beispielstraße 12 · 12345 Musterstadt",
            ),
            row(
                54.0,
                3.0,
                &[
                    (25.0, "Frau"),
                    (125.0, "Rechnungsnummer"),
                    (172.0, "RE-2026-0417"),
                ],
            ),
            row(
                59.0,
                3.0,
                &[
                    (25.0, "Erika Mustermann"),
                    (125.0, "Kundennummer"),
                    (177.0, "10 4711"),
                ],
            ),
            row(
                64.0,
                3.0,
                &[
                    (25.0, "Am Beispielweg 7"),
                    (125.0, "Auftrag vom"),
                    (174.0, "18.11.2026"),
                ],
            ),
            row(
                69.0,
                3.0,
                &[
                    (25.0, "54321 Beispielhausen"),
                    (125.0, "Datum"),
                    (174.0, "08.12.2026"),
                ],
            ),
            line(25.0, 100.0, 4.5, "Rechnung Nr. RE-2026-0417"),
            line(25.0, 112.0, 3.0, "Sehr geehrte Frau Mustermann,"),
        ];
        v.extend(body(120.0));
        v.push(line(
            25.0,
            200.0,
            3.0,
            "Bitte überweisen Sie den Rechnungsbetrag bis zum 22.12.2026 auf das Konto.",
        ));
        v.push(row(
            275.0,
            2.4,
            &[(25.0, "Musterwerke GmbH"), (90.0, "Musterbank Musterstadt")],
        ));
        v.push(row(
            279.0,
            2.4,
            &[
                (25.0, "Beispielstraße 12"),
                (90.0, "IBAN DE00 1234 5678 9012 3456 78"),
            ],
        ));
        v.push(row(
            283.0,
            2.4,
            &[
                (25.0, "12345 Musterstadt"),
                (90.0, "Amtsgericht Musterstadt HRB 0000"),
            ],
        ));
        v
    }

    #[test]
    fn an_invoice_with_a_sender_line_and_a_side_block() {
        let f = suggest(&invoice(), TODAY);
        assert_eq!(f.date, Some((2026, 12, 8)));
        assert_eq!(f.sender.as_deref(), Some("Musterwerke GmbH"));
        assert_eq!(f.doc_type, Some(DocType::Invoice));
        assert_eq!(f.subject.as_deref(), Some("Rechnung Nr. RE-2026-0417"));
    }

    #[test]
    fn an_invoice_read_without_the_dots_of_its_sender_line() {
        // the small middle dots are often lost in the recognition
        let mut lines = invoice();
        lines[2] = line(
            25.0,
            47.0,
            2.4,
            "Musterwerke GmbH Beispielstraße 12 12345 Musterstadt",
        );
        assert_eq!(
            suggest(&lines, TODAY).sender.as_deref(),
            Some("Musterwerke GmbH")
        );
        // and without the sender line, the company at the top
        lines.remove(2);
        let f = suggest(&lines, TODAY);
        assert_eq!(f.sender.as_deref(), Some("Musterwerke"));
        assert_eq!(f.date, Some((2026, 12, 8)));
    }

    #[test]
    fn a_subject_label_in_small_print_without_a_colon() {
        // the label small, the subject right behind it, then further away (a column of its own)
        for x in [36.0, 60.0] {
            let mut small = line(25.0, 95.5, 2.0, "Betreff");
            let text = line(x, 95.0, 3.0, "Ihr Auskunftsersuchen");
            small.words.extend(text.words);
            let mut v = vec![
                line(25.0, 15.0, 3.0, "Musterwerke AG"),
                small,
                line(25.0, 100.0, 3.0, "Kundennummer 10 4711"),
                line(25.0, 110.0, 3.0, "Guten Tag Erika Mustermann,"),
            ];
            v.extend(body(118.0));
            assert_eq!(
                suggest(&v, TODAY).subject.as_deref(),
                Some("Ihr Auskunftsersuchen"),
                "{x}"
            );
        }
        // running text is no subject
        let mut v = vec![
            line(25.0, 95.0, 3.0, "Ihre Anfrage"),
            line(25.0, 110.0, 3.0, "Guten Tag Erika Mustermann,"),
        ];
        v.extend(body(118.0));
        v.push(line(
            25.0,
            150.0,
            3.0,
            "Betrifft die Änderung auch Ihre Angehörigen, melden Sie sich bitte",
        ));
        assert_eq!(suggest(&v, TODAY).subject.as_deref(), Some("Ihre Anfrage"));
    }

    #[test]
    fn a_weekday_is_no_place_the_letter_was_written_at() {
        // the label of the letter's own date was not read
        let mut v = vec![
            line(25.0, 15.0, 5.0, "Amt Musterstadt"),
            line(140.0, 40.0, 3.0, "23. Februar 2026"),
            line(25.0, 95.0, 4.0, "Einladung"),
            line(25.0, 105.0, 3.0, "Guten Tag Erika Mustermann,"),
            row(
                125.0,
                3.0,
                &[(25.0, "Datum:"), (70.0, "Dienstag, den 10. März 2026")],
            ),
        ];
        v.extend(body(135.0));
        v.push(line(
            25.0,
            270.0,
            2.4,
            "Beispielstraße 1, 12345 Musterstadt",
        ));
        assert_eq!(suggest(&v, TODAY).date, Some((2026, 2, 23)));
        // a place is one still
        v[1] = line(120.0, 40.0, 3.0, "Musterstadt, den 23. Februar 2026");
        assert_eq!(suggest(&v, TODAY).date, Some((2026, 2, 23)));
    }

    #[test]
    fn an_authority_letter_with_a_side_block_and_a_subject_line() {
        let mut v = vec![
            line(25.0, 15.0, 5.0, "Finanzamt Musterstadt"),
            line(
                25.0,
                45.0,
                2.4,
                "Finanzamt Musterstadt, Postfach 12 34, 12345 Musterstadt",
            ),
            row(
                52.0,
                3.0,
                &[(25.0, "Herrn"), (130.0, "Steuernummer 00/000/00000")],
            ),
            row(
                57.0,
                3.0,
                &[
                    (25.0, "Max Mustermann"),
                    (130.0, "Bearbeiter Herr Beispiel"),
                ],
            ),
            row(
                62.0,
                3.0,
                &[(25.0, "Beispielgasse 3"), (130.0, "Telefon 0123 4567-0")],
            ),
            row(
                67.0,
                3.0,
                &[(25.0, "12345 Musterstadt"), (130.0, "Datum: 24.09.2026")],
            ),
            line(25.0, 95.0, 3.6, "Einkommensteuerbescheid für 2025"),
            line(25.0, 100.0, 3.6, "Ihre Erklärung vom 3.6.2026"),
            line(25.0, 110.0, 3.0, "Sehr geehrter Herr Mustermann,"),
        ];
        v.extend(body(118.0));
        let f = suggest(&v, TODAY);
        assert_eq!(f.date, Some((2026, 9, 24)));
        assert_eq!(f.sender.as_deref(), Some("Finanzamt Musterstadt"));
        assert_eq!(f.doc_type, Some(DocType::Notice));
        assert_eq!(
            f.subject.as_deref(),
            Some("Einkommensteuerbescheid für 2025 Ihre Erklärung vom 3.6.2026")
        );
        // an explicit subject label wins
        v.push(line(
            25.0,
            88.0,
            3.0,
            "Betreff: Antrag auf Fristverlängerung",
        ));
        assert_eq!(
            suggest(&v, TODAY).subject.as_deref(),
            Some("Antrag auf Fristverlängerung")
        );
    }

    #[test]
    fn a_till_receipt_names_the_shop_at_the_top() {
        // a narrow strip: the shop's name large and centred, date and time in a row
        let v = vec![
            line(14.0, 8.0, 5.5, "Bäckerei Musterkorn"),
            line(22.0, 16.0, 2.6, "Beispielstraße 40"),
            line(22.0, 20.0, 2.6, "12345 Musterstadt"),
            line(24.0, 24.0, 2.6, "Tel. 0123 98765"),
            row(32.0, 2.6, &[(5.0, "Bon 0815"), (44.0, "12.12.2026 08:42")]),
            row(36.0, 2.6, &[(5.0, "Kasse 2"), (52.0, "Bed. Anna")]),
            row(44.0, 2.6, &[(5.0, "2 x Laugenbrezel"), (62.0, "2,40 A")]),
            row(
                48.0,
                2.6,
                &[(5.0, "1 x Dinkelvollkornbrot"), (62.0, "4,90 A")],
            ),
            row(60.0, 3.2, &[(5.0, "SUMME EUR"), (60.0, "18,50")]),
            row(66.0, 2.6, &[(5.0, "Karte (girocard)"), (60.0, "18,50")]),
            row(
                72.0,
                2.6,
                &[(5.0, "A 7 % Netto 11,68"), (55.0, "MwSt 0,82")],
            ),
            line(10.0, 84.0, 2.6, "Vielen Dank für Ihren Einkauf!"),
        ];
        let f = suggest(&v, TODAY);
        assert_eq!(f.date, Some((2026, 12, 12)));
        assert_eq!(f.sender.as_deref(), Some("Bäckerei Musterkorn"));
        assert_eq!(f.doc_type, Some(DocType::Receipt));
        assert_eq!(f.subject, None);
    }

    #[test]
    fn a_bank_statement_takes_the_end_of_its_period_without_a_better_date() {
        let mut v = vec![
            line(36.0, 14.0, 6.0, "Musterbank"),
            line(36.0, 21.0, 2.6, "Beispielplatz 1 · 12345 Musterstadt"),
            line(25.0, 50.0, 3.0, "Erika Mustermann"),
            line(25.0, 55.0, 3.0, "Am Beispielweg 7"),
            line(25.0, 60.0, 3.0, "54321 Beispielhausen"),
            line(25.0, 85.0, 4.5, "Kontoauszug 11/2026"),
            line(
                25.0,
                93.0,
                3.0,
                "Girokonto DE00 1234 5678 9012 3456 78 vom 01.11.2026 bis 30.11.2026",
            ),
            row(
                105.0,
                3.0,
                &[
                    (25.0, "03.11.2026 Lastschrift Stadtwerke"),
                    (170.0, "-54,00"),
                ],
            ),
            row(
                110.0,
                3.0,
                &[(25.0, "15.11.2026 Gehalt"), (170.0, "2.100,00")],
            ),
            row(
                115.0,
                3.0,
                &[(25.0, "28.11.2026 Miete"), (170.0, "-780,00")],
            ),
        ];
        let f = suggest(&v, TODAY);
        assert_eq!(f.sender.as_deref(), Some("Musterbank"));
        assert_eq!(f.doc_type, Some(DocType::BankStatement));
        // the bookings are plain dates down in a table: the period's end says more
        assert_eq!(f.date, Some((2026, 11, 30)));
        // with "Erstellt am" the statement has its own date
        v.push(row(85.0, 3.0, &[(140.0, "Erstellt am 01.12.2026")]));
        assert_eq!(suggest(&v, TODAY).date, Some((2026, 12, 1)));
        // only a period: its end
        let only = vec![
            line(36.0, 14.0, 6.0, "Musterbank"),
            line(25.0, 85.0, 4.5, "Kontoauszug"),
            line(25.0, 93.0, 3.0, "Zeitraum vom 01.11.2026 bis 30.11.2026"),
        ];
        assert_eq!(suggest(&only, TODAY).date, Some((2026, 11, 30)));
        let glued = vec![
            line(25.0, 85.0, 4.5, "Kontoauszug"),
            line(25.0, 93.0, 3.0, "Zeitraum 01.11.2026-30.11.2026"),
        ];
        assert_eq!(suggest(&glued, TODAY).date, Some((2026, 11, 30)));
    }

    #[test]
    fn an_english_invoice() {
        let mut v = vec![
            line(20.0, 15.0, 6.0, "Example Widgets Ltd"),
            line(20.0, 23.0, 2.6, "1 Sample Road, Exampleton EX1 2AB"),
            line(140.0, 15.0, 8.0, "INVOICE"),
            line(20.0, 50.0, 3.0, "Bill to:"),
            line(20.0, 55.0, 3.0, "Sample Trading Limited"),
            line(20.0, 60.0, 3.0, "22 Example Street"),
            line(20.0, 65.0, 3.0, "Sampletown SA2 3CD"),
            row(55.0, 3.0, &[(130.0, "Invoice No."), (170.0, "INV-0042")]),
            row(
                60.0,
                3.0,
                &[(130.0, "Invoice date:"), (165.0, "September 24, 2026")],
            ),
            row(
                65.0,
                3.0,
                &[(130.0, "Due date:"), (165.0, "October 24, 2026")],
            ),
            line(20.0, 85.0, 3.6, "Maintenance of the heating control"),
            line(20.0, 95.0, 3.0, "Dear Sir or Madam,"),
            line(
                20.0,
                103.0,
                3.0,
                "please find below the services provided in September.",
            ),
        ];
        v.push(line(20.0, 110.0, 3.0, "Thank you for your business."));
        let f = suggest(&v, TODAY);
        assert_eq!(f.date, Some((2026, 9, 24)));
        assert_eq!(f.sender.as_deref(), Some("Example Widgets Ltd"));
        assert_eq!(f.doc_type, Some(DocType::Invoice));
        assert_eq!(
            f.subject.as_deref(),
            Some("Maintenance of the heating control")
        );
    }

    #[test]
    fn a_letter_without_a_date() {
        let mut v = vec![
            line(25.0, 15.0, 5.0, "Beispiel Versicherung AG"),
            line(25.0, 50.0, 3.0, "Frau"),
            line(25.0, 55.0, 3.0, "Erika Mustermann"),
            line(25.0, 60.0, 3.0, "Am Beispielweg 7"),
            line(25.0, 65.0, 3.0, "54321 Beispielhausen"),
            line(25.0, 95.0, 3.6, "Ihr Versicherungsschein"),
            line(25.0, 105.0, 3.0, "Sehr geehrte Frau Mustermann,"),
        ];
        v.extend(body(112.0));
        let f = suggest(&v, TODAY);
        assert_eq!(f.date, None);
        assert_eq!(f.sender.as_deref(), Some("Beispiel Versicherung AG"));
        assert_eq!(f.doc_type, Some(DocType::InsurancePolicy));
        assert_eq!(f.subject.as_deref(), Some("Ihr Versicherungsschein"));
    }

    #[test]
    fn a_birth_date_is_not_the_letters_date() {
        let mut v = vec![
            line(25.0, 15.0, 5.0, "Praxis Dr. Beispiel"),
            line(25.0, 50.0, 3.0, "Herrn"),
            line(25.0, 55.0, 3.0, "Max Mustermann"),
            line(25.0, 60.0, 3.0, "Beispielgasse 3"),
            line(25.0, 65.0, 3.0, "12345 Musterstadt"),
            line(25.0, 90.0, 4.0, "Arztbrief"),
            line(25.0, 96.0, 3.0, "Patient: Max Mustermann, geb. 14.03.1980"),
            line(25.0, 101.0, 3.0, "Geburtsdatum 14.03.1980"),
            line(25.0, 110.0, 3.0, "Sehr geehrter Herr Kollege,"),
        ];
        v.extend(body(118.0));
        let f = suggest(&v, TODAY);
        assert_eq!(f.date, None, "only the birth date is on the page");
        assert_eq!(f.doc_type, Some(DocType::MedicalLetter));
        assert_eq!(f.sender.as_deref(), Some("Praxis Dr. Beispiel"));
        // the heading above the patient line is the subject
        assert_eq!(f.subject.as_deref(), Some("Arztbrief"));
        // with the letter date after the place
        v.push(line(130.0, 80.0, 3.0, "Musterstadt, 02.12.2026"));
        assert_eq!(suggest(&v, TODAY).date, Some((2026, 12, 2)));
    }

    #[test]
    fn a_code_is_no_name() {
        let plausible =
            |t: &str| plausible_name(&t.split(' ').map(str::to_owned).collect::<Vec<_>>());
        // Canadian post codes in a table, as they are read
        for code in ["Å5B", "H5B", "H5B H4P", "K1A 0B1", "H2X 3"] {
            assert!(!plausible(code), "{code}");
        }
        for area in ["MONTRÉAL - ZONE 1", "Musterstadt, Bezirk 4", "ZONA B"] {
            assert!(!plausible(area), "{area}");
        }
        for name in [
            "dm",
            "C&A",
            "OBI",
            "Musterwerke H5B",
            "Zone 7 Musterwerke",
            "Parkzone",
        ] {
            assert!(plausible(name), "{name}");
        }
    }

    #[test]
    fn a_company_as_recipient_is_not_the_sender() {
        // a private sender without a letterhead writes to a company
        let mut v = vec![
            line(
                25.0,
                20.0,
                3.0,
                "Max Mustermann · Beispielgasse 3 · 12345 Musterstadt",
            ),
            line(25.0, 45.0, 3.0, "Beispiel Handels GmbH"),
            line(25.0, 50.0, 3.0, "Kundenservice"),
            line(25.0, 55.0, 3.0, "Musterallee 99"),
            line(25.0, 60.0, 3.0, "12345 Musterstadt"),
            line(130.0, 80.0, 3.0, "Musterstadt, den 10. Dezember 2026"),
            line(25.0, 90.0, 3.6, "Kündigung meines Vertrags Nr. 4711"),
            line(25.0, 100.0, 3.0, "Sehr geehrte Damen und Herren,"),
        ];
        v.extend(body(108.0));
        let f = suggest(&v, TODAY);
        assert_eq!(f.sender.as_deref(), Some("Max Mustermann"));
        assert_eq!(f.date, Some((2026, 12, 10)));
        assert_eq!(f.doc_type, Some(DocType::Termination));
        assert_eq!(
            f.subject.as_deref(),
            Some("Kündigung meines Vertrags Nr. 4711")
        );
        // without the sender line the company in the address block is still not the sender
        v.remove(0);
        let f = suggest(&v, TODAY);
        assert_ne!(f.sender.as_deref(), Some("Beispiel Handels GmbH"), "{f:?}");
    }

    #[test]
    fn dates_in_the_usual_forms() {
        let d = |s: &str| {
            let words: Vec<String> = s.split_whitespace().map(str::to_owned).collect();
            dates_in(&words, TODAY).first().map(|f| f.date)
        };
        assert_eq!(d("24.09.2026"), Some((2026, 9, 24)));
        assert_eq!(d("24.9.26"), Some((2026, 9, 24)));
        assert_eq!(d("24. September 2026"), Some((2026, 9, 24)));
        assert_eq!(d("24 Sept. 2026"), Some((2026, 9, 24)));
        assert_eq!(d("2026-09-24"), Some((2026, 9, 24)));
        assert_eq!(d("September 24, 2026"), Some((2026, 9, 24)));
        assert_eq!(d("24th September 2026"), Some((2026, 9, 24)));
        assert_eq!(d("24/09/2026"), Some((2026, 9, 24)));
        assert_eq!(d("09/24/2026"), Some((2026, 9, 24)));
        assert_eq!(d("Datum:24.09.2026"), Some((2026, 9, 24)));
        assert_eq!(d("3. März 2026"), Some((2026, 3, 3)));
        // torn apart by the recognition
        assert_eq!(d("27 . 03.2026"), Some((2026, 3, 27)));
        assert_eq!(d("27 .03.2026"), Some((2026, 3, 27)));
        assert_eq!(d("27. 03. 2026,"), Some((2026, 3, 27)));
        assert_eq!(d("vom 27.03 . 2026"), Some((2026, 3, 27)));
        // a number before a date is not part of it
        assert_eq!(d("1 4.09.2026"), Some((2026, 9, 4)));
        assert_eq!(d("3. 24.09.2026"), Some((2026, 9, 24)));
        // not dates
        assert_eq!(d("31.02.2026"), None);
        assert_eq!(d("2 .831 ,00"), None);
        assert_eq!(d("Nr. 3 . 1 . 20"), None);
        assert_eq!(d("1.234,56"), None);
        assert_eq!(d("RE-2026-0417"), None);
        assert_eq!(d("12/2026"), None);
        assert_eq!(d("Mai 2026"), None);
    }

    /// A tax assessment: the date at the top torn apart, a later day named further down, and one
    /// letter of the sender line misread.
    #[test]
    fn a_torn_date_and_a_misread_letter_in_the_sender_line() {
        let letter = |sender_line: &str| {
            let mut v = vec![
                row(
                    15.0,
                    3.0,
                    &[(25.0, "Finanzamt Musterstadt"), (160.0, "27 . 03.2026")],
                ),
                line(25.0, 45.0, 2.4, sender_line),
                line(25.0, 52.0, 3.0, "Herrn"),
                line(25.0, 57.0, 3.0, "Max Mustermann"),
                line(25.0, 62.0, 3.0, "Beispielgasse 3"),
                line(25.0, 67.0, 3.0, "12345 Musterstadt"),
                line(130.0, 70.0, 4.0, "Bescheid für 2025"),
                line(25.0, 120.0, 3.0, "Abrechnung (Stichtag 19.03.2026)"),
            ];
            v.extend(body(130.0));
            v.push(line(25.0, 280.0, 2.4, "Empfänger: Finanzamt Musterstadt"));
            suggest(&v, TODAY)
        };
        let f = letter("Finanzami, Postf. 180, 12345 Musterstadt");
        assert_eq!(f.date, Some((2026, 3, 27)));
        assert_eq!(f.sender.as_deref(), Some("Finanzamt"));
        // a name of its own stays, however close it is
        let f = letter("Mustermana, Postf. 180, 12345 Musterstadt");
        assert_eq!(f.sender.as_deref(), Some("Mustermana"));
    }

    /// The till's time stamp, its T read as a 1; the printed date is worn off.
    #[test]
    fn a_time_stamp_whose_t_was_read_as_a_digit() {
        let date = |stamp: &str| {
            let v = vec![
                line(14.0, 8.0, 5.5, "Musterkorn"),
                row(60.0, 3.2, &[(5.0, "SUMME EUR"), (60.0, "18,50")]),
                row(90.0, 2.0, &[(5.0, "TSE-Stop:"), (30.0, stamp)]),
                row(99.0, 2.6, &[(5.0, "2 . 1 ). 20"), (30.0, "08:42")]),
            ];
            suggest(&v, TODAY).date
        };
        assert_eq!(date("2026-12-12T08:42:01.000"), Some((2026, 12, 12)));
        for t in ["1", "7", "I", ""] {
            let stamp = format!("2026-12-12{t}08:42:01.000");
            assert_eq!(date(&stamp), Some((2026, 12, 12)), "{stamp}");
        }
        // a number that only begins like a date
        assert_eq!(date("2026-12-12108"), None);
        assert_eq!(date("2026-12-12199:42:01"), None);
    }

    #[test]
    fn dates_far_ahead_are_skipped() {
        let v = vec![
            line(25.0, 15.0, 5.0, "Musterwerke GmbH"),
            line(130.0, 30.0, 3.0, "Datum 01.06.2027"),
            line(130.0, 35.0, 3.0, "Musterstadt, 15.12.2026"),
        ];
        assert_eq!(suggest(&v, TODAY).date, Some((2026, 12, 15)));
    }

    #[test]
    fn nothing_found_on_an_empty_or_odd_page() {
        assert_eq!(suggest(&[], TODAY), Fields::default());
        assert!(suggest(&[], TODAY).is_empty());
        let v = vec![line(25.0, 15.0, 3.0, "Notizen")];
        let f = suggest(&v, TODAY);
        assert_eq!(f.date, None);
        assert_eq!(f.doc_type, None);
        assert_eq!(f.subject, None);
    }

    #[test]
    fn kinds_by_their_words() {
        for (word, kind) in [
            ("Rechnung", Some(DocType::Invoice)),
            ("Stromrechnung", Some(DocType::Invoice)),
            ("Rechnungsnummer", None),
            ("Berechnung", None),
            ("Steuerbescheid", Some(DocType::Notice)),
            ("Bescheinigung", None),
            ("Mietvertrag", Some(DocType::Contract)),
            ("Vertragsnummer", None),
            ("Lohnabrechnung", Some(DocType::Payslip)),
            ("Zahlungserinnerung", Some(DocType::Reminder)),
            ("Kündigungsbestätigung", Some(DocType::Termination)),
            ("INVOICE", Some(DocType::Invoice)),
            ("Belegnummer", None),
        ] {
            assert_eq!(matches_type(word), kind, "{word}");
        }
        // the more specific kind in one line wins
        let s = |t: &str| Seg {
            words: t.split_whitespace().map(str::to_owned).collect(),
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
            height: 1.0,
        };
        assert_eq!(
            type_of(&s("1. Mahnung zur Rechnung 4711")),
            Some(DocType::Reminder)
        );
        assert_eq!(
            type_of(&s("Gutschrift zur Rechnung 4711")),
            Some(DocType::CreditNote)
        );
        assert_eq!(type_of(&s("Credit note")), Some(DocType::CreditNote));
    }

    #[test]
    fn long_subjects_are_cut_at_a_word() {
        let long = "Ihre Anfrage zur Verlängerung des Wartungsvertrags für die Heizungsanlage im \
                    Erdgeschoss";
        let s = shorten(long, SUBJECT_MAX);
        assert!(s.chars().count() <= SUBJECT_MAX, "{s}");
        assert_eq!(
            s,
            "Ihre Anfrage zur Verlängerung des Wartungsvertrags für die"
        );
        assert_eq!(shorten("Kurz.", 60), "Kurz.");
        assert_eq!(shorten(&"x".repeat(80), 60).chars().count(), 60);
    }

    #[test]
    fn day_numbers_count_days() {
        assert_eq!(day_number((1970, 1, 1)), 0);
        assert_eq!(day_number((2026, 12, 17)) - day_number((2026, 9, 18)), 90);
        assert_eq!(day_number((2028, 3, 1)) - day_number((2028, 2, 28)), 2);
    }
}
