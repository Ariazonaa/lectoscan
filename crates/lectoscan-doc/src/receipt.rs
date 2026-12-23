//! What a till receipt says: date and time, shop, total, VAT, how it was paid, a tip, and the
//! litres and price per litre of a fuel receipt. Read from the recognised lines with their
//! places, on the computer; what cannot be found stays empty.
//!
//! The rules know German and English receipts: totals labelled "Summe", "Gesamt", "Total" or
//! "Zu zahlen", VAT lines such as `A 7 %  Netto 11,68  MwSt 0,82` or a table under a header
//! `Steuer % Netto Steuer Brutto`, payment by "Bar", "EC"/"girocard" or card, amounts written
//! `18,50`, `1.234,56` or `£9.64`.

use crate::fields::{self, Date, Fields};
use crate::ocr::TextLine;
use crate::textrows::{Row, joined_rows};

/// How a receipt was paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Payment {
    /// Bar, cash.
    Cash,
    /// EC card, girocard (the German debit card).
    Ec,
    /// Credit or other card (Visa, Mastercard, contactless …).
    Card,
}

impl Payment {
    /// A short stable name (`cash`, `ec`, `card`), for language files.
    pub fn key(self) -> &'static str {
        match self {
            Payment::Cash => "cash",
            Payment::Ec => "ec",
            Payment::Card => "card",
        }
    }
}

/// A number as printed, `value` with `places` decimal places (`1,799` is 1799 with 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decimal {
    pub value: i64,
    pub places: u8,
}

impl Decimal {
    /// The number with a decimal comma (`comma`) or point, all its places kept.
    pub fn format(self, comma: bool) -> String {
        let scale = 10_i64.pow(u32::from(self.places));
        let sign = if self.value < 0 { "-" } else { "" };
        let v = self.value.unsigned_abs();
        let scale = scale.unsigned_abs();
        if self.places == 0 {
            return format!("{sign}{v}");
        }
        let sep = if comma { ',' } else { '.' };
        format!(
            "{sign}{}{sep}{:0width$}",
            v / scale,
            v % scale,
            width = usize::from(self.places)
        )
    }
}

/// An amount in cents with two decimal places and a decimal comma (`comma`) or point, no
/// thousands separators: `1234,50`.
pub fn format_cents(cents: i64, comma: bool) -> String {
    Decimal {
        value: cents,
        places: 2,
    }
    .format(comma)
}

/// One VAT rate of a receipt and what it says about it, amounts in cents.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Vat {
    /// The letter or number that marks the rate on the item lines (`A`, `B`, `1`).
    pub code: Option<char>,
    /// The rate in tenths of a percent: 70 for 7 %, 190 for 19 %, 77 for 7.7 %.
    pub rate: u16,
    pub net: Option<i64>,
    pub tax: Option<i64>,
    pub gross: Option<i64>,
}

/// What a fuel receipt says about the fuel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fuel {
    pub litres: Decimal,
    pub price_per_litre: Option<Decimal>,
}

/// What was found on a receipt; amounts in cents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub date: Option<Date>,
    /// Hour and minute.
    pub time: Option<(u8, u8)>,
    /// The shop or merchant.
    pub shop: Option<String>,
    /// The amount paid, with a tip if the receipt adds it up.
    pub total: Option<i64>,
    /// ISO code; `EUR` unless the receipt names another.
    pub currency: &'static str,
    /// One entry per rate, in the order printed.
    pub vat: Vec<Vat>,
    pub payment: Option<Payment>,
    pub tip: Option<i64>,
    pub fuel: Option<Fuel>,
}

impl Default for Receipt {
    fn default() -> Self {
        Receipt {
            date: None,
            time: None,
            shop: None,
            total: None,
            currency: "EUR",
            vat: Vec::new(),
            payment: None,
            tip: None,
            fuel: None,
        }
    }
}

impl Receipt {
    /// Whether nothing worth writing down was found (no total, no VAT, no shop).
    pub fn is_empty(&self) -> bool {
        self.total.is_none() && self.vat.is_empty() && self.shop.is_none()
    }
}

/// The receipt on `pages` (each page's recognised lines, boxes in pixels of the upright page);
/// a long receipt may run over several. `today` tells dates far in the future apart.
pub fn read(pages: &[Vec<TextLine>], today: Date) -> Receipt {
    let first = pages.iter().find(|p| !p.is_empty());
    let f = first.map_or_else(Fields::default, |l| fields::letter_fields(l, today));
    let refs: Vec<&[TextLine]> = pages.iter().map(Vec::as_slice).collect();
    read_with(&refs, &f)
}

/// Like [`read`] with the date and sender already found on the first page.
pub(crate) fn read_with(pages: &[&[TextLine]], f: &Fields) -> Receipt {
    let rows = joined_rows(pages);
    if rows.is_empty() {
        return Receipt::default();
    }
    let lower = lowered(&rows);
    let total_row = total_row(&rows, &lower);
    Receipt {
        date: f.date,
        time: time(&rows),
        shop: match &f.sender {
            Some(s) if !below_total(&rows, &lower, s) => Some(s.clone()),
            other => shop(&rows).or_else(|| other.clone()),
        },
        total: total(&rows, &lower),
        currency: currency(&rows),
        vat: vat(&rows, &lower),
        payment: payment(&rows, &lower, total_row),
        tip: (0..rows.len())
            .filter(|&i| lower[i].iter().any(|w| TIP_WORDS.contains(&w.as_str())))
            .find_map(|i| last_amount(&rows[i])),
        fuel: fuel(&rows, &lower),
    }
}

/// Whether `lines` are a till receipt, and whether `sender` stands on it below the total only:
/// someone the till took money for, not the shop.
pub(crate) fn till(lines: &[TextLine], sender: Option<&str>) -> (bool, bool) {
    let rows = joined_rows(&[lines]);
    let lower = lowered(&rows);
    let below = sender.is_some_and(|s| below_total(&rows, &lower, s));
    (is_till(&rows, &lower), below)
}

/// A total and two things only a till prints; an invoice has none or one of them.
fn is_till(rows: &[Row], lower: &[Vec<String>]) -> bool {
    let any = |f: fn(&str) -> bool| lower.iter().flatten().any(|w| f(w));
    let marks = [
        any(|w| w.starts_with("bon-nr")),
        any(|w| w.starts_with("tse-")),
        any(|w| w == "kasse" || w.starts_with("kasse:")),
        any(|w| w == "geg" || w == "gegeben"),
    ];
    total_row(rows, lower).is_some() && marks.iter().filter(|m| **m).count() >= 2
}

fn total_row(rows: &[Row], lower: &[Vec<String>]) -> Option<usize> {
    (0..rows.len()).find(|&i| is_total(&lower[i]) && last_amount(&rows[i]).is_some())
}

fn below_total(rows: &[Row], lower: &[Vec<String>], sender: &str) -> bool {
    let named = |r: &Row| r.text().contains(sender);
    total_row(rows, lower).is_some_and(|total| {
        is_till(rows, lower) && !rows[..=total].iter().any(named) && rows[total..].iter().any(named)
    })
}

/// The words of each row in lower case without marks around them.
fn lowered(rows: &[Row]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|r| {
            r.words
                .iter()
                .map(|w| fields::bare(w).to_lowercase())
                .collect()
        })
        .collect()
}

// ---- numbers ---------------------------------------------------------------------------------

/// `w` without currency marks and brackets around it.
fn strip_currency(w: &str) -> &str {
    let mut s =
        w.trim_matches(|c: char| matches!(c, '€' | '$' | '£' | '(' | ')' | ':' | '*' | '=' | ';'));
    for code in ["EUR", "GBP", "USD", "CHF"] {
        s = s.strip_prefix(code).unwrap_or(s);
        s = s.strip_suffix(code).unwrap_or(s);
    }
    s.trim_matches(|c: char| matches!(c, '€' | '$' | '£'))
}

/// An amount written with two decimal places (`18,50`, `1.234,56`, `1,234.56`, `-3,20`,
/// `3,20-`, `€18.50`, `2,40A` with its VAT code glued on), in cents.
pub(crate) fn money(word: &str) -> Option<i64> {
    let s = strip_currency(word);
    let neg = s.starts_with('-') || s.ends_with('-');
    let mut s = s.trim_matches('-');
    // a VAT code glued to the amount
    if s.len() >= 5
        && s.ends_with(|c: char| c.is_ascii_uppercase())
        && s[..s.len() - 1].ends_with(|c: char| c.is_ascii_digit())
    {
        s = &s[..s.len() - 1];
    }
    let b = s.as_bytes();
    let n = b.len();
    if n < 4 || !matches!(b[n - 3], b',' | b'.') {
        return None;
    }
    let frac = &s[n - 2..];
    let int = &s[..n - 3];
    if !frac.bytes().all(|c| c.is_ascii_digit()) || int.is_empty() {
        return None;
    }
    let other = if b[n - 3] == b',' { '.' } else { ',' };
    let groups: Vec<&str> = int.split([other, '\'']).collect();
    let digits_ok = groups
        .iter()
        .all(|g| !g.is_empty() && g.bytes().all(|c| c.is_ascii_digit()));
    let grouped =
        groups.len() == 1 || (groups[0].len() <= 3 && groups[1..].iter().all(|g| g.len() == 3));
    if !digits_ok || !grouped || groups.concat().len() > 9 {
        return None;
    }
    let v: i64 = groups.concat().parse::<i64>().ok()? * 100 + frac.parse::<i64>().ok()?;
    Some(if neg { -v } else { v })
}

/// A number with one to three decimal places (`45,23`, `1,799`, `45.230`).
fn decimal(word: &str) -> Option<Decimal> {
    let s = strip_currency(word);
    let at = s.rfind([',', '.'])?;
    let (int, frac) = (&s[..at], &s[at + 1..]);
    let ok = |p: &str| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit());
    if !ok(int) || !ok(frac) || frac.len() > 3 || int.len() > 6 {
        return None;
    }
    Some(Decimal {
        value: format!("{int}{frac}").parse().ok()?,
        places: u8::try_from(frac.len()).ok()?,
    })
}

/// The amounts on a row with the index of their word.
fn amounts(row: &Row) -> Vec<(usize, i64)> {
    row.words
        .iter()
        .enumerate()
        .filter_map(|(i, w)| money(w).map(|a| (i, a)))
        .collect()
}

fn last_amount(row: &Row) -> Option<i64> {
    amounts(row).last().map(|(_, a)| *a)
}

/// A rate written `7 %`, `7%`, `19,0%`, `7,7 %`, in tenths of a percent, and the index of its
/// number.
fn percent(row: &Row) -> Option<(usize, u16)> {
    let rate = |s: &str| -> Option<u16> {
        let d = decimal(s).or_else(|| {
            (!s.is_empty() && s.len() <= 2 && s.bytes().all(|c| c.is_ascii_digit())).then(|| {
                Decimal {
                    value: s.parse().unwrap_or(0),
                    places: 0,
                }
            })
        })?;
        let tenths = match d.places {
            0 => d.value * 10,
            1 => d.value,
            2 => d.value / 10,
            _ => return None,
        };
        u16::try_from(tenths).ok().filter(|t| (1..=300).contains(t))
    };
    for (i, w) in row.words.iter().enumerate() {
        let w = w
            .trim_start_matches(['(', '@'])
            .trim_end_matches([')', ':', ',']);
        if let Some(num) = w.strip_suffix('%') {
            if num.is_empty() {
                continue;
            }
            if let Some(r) = rate(num.trim_end()) {
                return Some((i, r));
            }
        } else if row.words.get(i + 1).is_some_and(|n| n.starts_with('%'))
            && let Some(r) = rate(w)
        {
            return Some((i, r));
        }
    }
    None
}

/// A time of day, `08:42`, `8:42`, `14:05:33`, maybe with `Uhr` glued on.
fn clock(word: &str) -> Option<(u8, u8)> {
    let w = word
        .trim_end_matches(|c: char| c.is_alphabetic() || c == '.')
        .trim_matches(|c: char| !c.is_ascii_digit());
    let parts: Vec<&str> = w.split(':').collect();
    if !(2..=3).contains(&parts.len())
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
        || parts[0].len() > 2
        || parts[1].len() != 2
    {
        return None;
    }
    let (h, m): (u8, u8) = (parts[0].parse().ok()?, parts[1].parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// Whether `word` looks like a date written with digits (`12.12.2026`, `18/12/2026`).
fn date_like(word: &str) -> bool {
    let w = fields::bare(word);
    let parts: Vec<&str> = w.split(['.', '/', '-']).collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 4 && p.bytes().all(|c| c.is_ascii_digit()))
}

// ---- words -------------------------------------------------------------------------------------

/// Words and phrases of a total (matched as whole words on the bare, lower-case row).
const TOTAL_WORDS: &[&str] = &[
    "summe",
    "gesamt",
    "gesamtbetrag",
    "gesamtsumme",
    "endbetrag",
    "endsumme",
    "rechnungsbetrag",
    "zu zahlen",
    "betrag",
    "total",
    "grand total",
    "total due",
    "amount due",
    "balance due",
    "to pay",
];
/// Words that make a total line something else.
const NOT_TOTAL: &[&str] = &[
    "zwischensumme",
    "subtotal",
    "sub",
    "netto",
    "net",
    "rabatt",
    "ersparnis",
    "gespart",
    "savings",
    "discount",
    "artikel",
    "items",
    "trinkgeld",
    "tip",
];
const VAT_WORDS: &[&str] = &[
    "mwst",
    "mwst.",
    "ust",
    "mehrwertsteuer",
    "umsatzsteuer",
    "steuer",
    "vat",
    "tax",
    "mws",
];
/// Words that say a total includes the VAT.
const INCLUDING: &[&str] = &["inkl", "incl", "including", "inklusive", "brutto", "gross"];
const NET_WORDS: &[&str] = &["netto", "net", "nettobetrag"];
const GROSS_WORDS: &[&str] = &["brutto", "gross", "umsatz", "bruttobetrag"];
const TIP_WORDS: &[&str] = &["trinkgeld", "tip", "gratuity"];
const EC_WORDS: &[&str] = &[
    "ec",
    "ec-karte",
    "eckarte",
    "girocard",
    "maestro",
    "v-pay",
    "vpay",
    "electronic",
    "debitkarte",
];
const CARD_WORDS: &[&str] = &[
    "karte",
    "kartenzahlung",
    "kreditkarte",
    "visa",
    "mastercard",
    "amex",
    "american",
    "card",
    "contactless",
    "kontaktlos",
    "debit",
    "credit",
    "apple",
    "google",
];
const CASH_WORDS: &[&str] = &[
    "bar",
    "bargeld",
    "barzahlung",
    "cash",
    "gegeben",
    "rückgeld",
];
/// Words on a row that names the payment even without an amount.
const PAYMENT_LABELS: &[&str] = &[
    "zahlung",
    "zahlungsart",
    "bezahlt",
    "payment",
    "paid",
    "kartenzahlung",
    "barzahlung",
];
const FUEL_WORDS: &[&str] = &[
    "super",
    "e10",
    "e5",
    "diesel",
    "benzin",
    "kraftstoff",
    "säule",
    "zapfsäule",
    "tankstelle",
    "fuel",
    "petrol",
    "unleaded",
    "pump",
    "adblue",
    "autogas",
    "lpg",
];
const LITRE_WORDS: &[&str] = &["l", "ltr", "liter", "litre", "litres", "liters"];

/// Whether the lower-case `words` contain `phrase` (one or more words) as whole words.
fn has(words: &[String], phrase: &str) -> bool {
    let p: Vec<&str> = phrase.split(' ').collect();
    words
        .windows(p.len())
        .any(|w| w.iter().zip(&p).all(|(a, b)| a == b))
}

fn has_any(words: &[String], list: &[&str]) -> bool {
    list.iter().any(|p| has(words, p))
}

/// A row with the receipt's total.
fn is_total(words: &[String]) -> bool {
    has_any(words, TOTAL_WORDS)
        && !has_any(words, NOT_TOTAL)
        && (!has_any(words, VAT_WORDS) || has_any(words, INCLUDING))
}

// ---- the parts ---------------------------------------------------------------------------------

/// The total: the largest amount ending a total row (a total after a tip is larger than the
/// sum before it; a VAT table's total row ends with the gross sum), else the amount paid by card.
fn total(rows: &[Row], lower: &[Vec<String>]) -> Option<i64> {
    let labelled = rows
        .iter()
        .zip(lower)
        .filter(|(_, l)| is_total(l))
        .filter_map(|(r, _)| last_amount(r))
        .filter(|a| *a > 0)
        .max();
    labelled.or_else(|| {
        rows.iter()
            .zip(lower)
            .filter(|(_, l)| has_any(l, EC_WORDS) || has_any(l, CARD_WORDS))
            .find_map(|(r, _)| last_amount(r))
    })
}

fn currency(rows: &[Row]) -> &'static str {
    let mut counts = [0usize; 4];
    const CODES: [&str; 4] = ["EUR", "GBP", "USD", "CHF"];
    for w in rows.iter().flat_map(|r| r.words.iter()) {
        let up = w.to_uppercase();
        for (i, (code, sign)) in CODES.iter().zip(['€', '£', '$', '\0']).enumerate() {
            if up.contains(code) || (sign != '\0' && w.contains(sign)) {
                counts[i] += 1;
            }
        }
    }
    let best = (0..4).max_by_key(|&i| (counts[i], i == 0)).unwrap_or(0);
    if counts[best] == 0 {
        "EUR"
    } else {
        CODES[best]
    }
}

/// The time: on the row with the date first, else after a label ("Uhrzeit", "Time").
fn time(rows: &[Row]) -> Option<(u8, u8)> {
    let on = |r: &Row| r.words.iter().find_map(|w| clock(w));
    rows.iter()
        .filter(|r| r.words.iter().any(|w| date_like(w)))
        .find_map(on)
        .or_else(|| {
            rows.iter()
                .filter(|r| {
                    r.words.iter().any(|w| {
                        let l = fields::bare(w).to_lowercase();
                        matches!(l.as_str(), "uhrzeit" | "zeit" | "time" | "uhr")
                    })
                })
                .find_map(on)
        })
}

/// The shop when the sender rules found none: the first short line of letters at the top.
fn shop(rows: &[Row]) -> Option<String> {
    let top = rows.iter().map(|r| r.top).fold(f32::MAX, f32::min);
    let bottom = rows.iter().map(|r| r.bottom).fold(f32::MIN, f32::max);
    rows.iter()
        .filter(|r| r.page == 0 && (r.top - top) / (bottom - top).max(1.0) < 0.2)
        .find(|r| {
            let text = r.text();
            fields::letters(&text) >= 3
                && fields::letters(&text) * 2
                    >= text
                        .chars()
                        .filter(|c| !c.is_whitespace() && *c != '*')
                        .count()
                && r.words.iter().filter(|w| w.contains(|c| c != '*')).count() <= 6
                && !fields::is_street(&r.words)
                && !fields::is_postcode(&r.words)
                && amounts(r).is_empty()
                && !r.words.iter().any(|w| date_like(w))
        })
        .map(|r| {
            // rows of stars around the name
            let name = r.text();
            fields::shorten(
                name.trim_matches(|c: char| c == '*' || c.is_whitespace()),
                fields::SENDER_MAX,
            )
        })
}

/// How it was paid: on the rows after the total first (a card slip, "Gegeben Bar"), a row that
/// has an amount or says it is about paying.
fn payment(rows: &[Row], lower: &[Vec<String>], total_row: Option<usize>) -> Option<Payment> {
    let of = |i: usize| -> Option<Payment> {
        let l = &lower[i];
        if !(last_amount(&rows[i]).is_some() || has_any(l, PAYMENT_LABELS)) {
            return None;
        }
        if has_any(l, EC_WORDS) {
            Some(Payment::Ec)
        } else if has_any(l, CARD_WORDS) {
            Some(Payment::Card)
        } else if has_any(l, CASH_WORDS) {
            Some(Payment::Cash)
        } else {
            None
        }
    };
    let start = total_row.unwrap_or(0);
    (start..rows.len())
        .find_map(of)
        .or_else(|| (0..start).find_map(of))
}

/// Which column of a VAT table holds what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Col {
    Net,
    Tax,
    Gross,
}

fn col_of(word: &str) -> Option<Col> {
    if NET_WORDS.contains(&word) {
        Some(Col::Net)
    } else if GROSS_WORDS.contains(&word) {
        Some(Col::Gross)
    } else if VAT_WORDS.contains(&word) || word.ends_with("steuer") || word == "mwst-betrag" {
        Some(Col::Tax)
    } else {
        None
    }
}

/// `a` and `b` are the same amount, give or take two cents of rounding.
fn near(a: i64, b: i64) -> bool {
    (a - b).abs() <= 2
}

/// The VAT rates with their amounts: rows that name a rate and say they are about VAT (by
/// word, or by a rate code at their start below a table header).
fn vat(rows: &[Row], lower: &[Vec<String>]) -> Vec<Vat> {
    let mut out: Vec<Vat> = Vec::new();
    let mut header: Option<Vec<Col>> = None;
    for (row, l) in rows.iter().zip(lower) {
        let found = percent(row);
        let amounts: Vec<(usize, i64)> = amounts(row)
            .into_iter()
            .filter(|(i, _)| found.is_none_or(|(p, _)| p != *i))
            .collect();
        let cols: Vec<Col> = l.iter().filter_map(|w| col_of(w)).collect();
        if found.is_none() && amounts.is_empty() && cols.len() >= 2 {
            header = Some(cols);
            continue;
        }
        let Some((at, rate)) = found else {
            continue;
        };
        if is_total(l) && !has_any(l, VAT_WORDS) {
            continue;
        }
        let code = row.words.first().and_then(|w| {
            let b = fields::bare(w);
            let mut cs = b.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) if (c.is_ascii_uppercase() || c.is_ascii_digit()) && at <= 2 => {
                    Some(c)
                }
                _ => None,
            }
        });
        let worded = has_any(l, VAT_WORDS) || has_any(l, NET_WORDS) || has_any(l, GROSS_WORDS);
        if !worded && code.is_none() {
            continue;
        }
        let mut v = Vat {
            code,
            rate,
            ..Vat::default()
        };
        // amounts with a label right before them
        let mut rest = Vec::new();
        for (i, a) in amounts {
            let label = (1..=2)
                .filter_map(|k| i.checked_sub(k))
                .map(|k| l[k].as_str())
                .find_map(col_of);
            match label {
                Some(Col::Net) if v.net.is_none() => v.net = Some(a),
                Some(Col::Tax) if v.tax.is_none() && i > at => v.tax = Some(a),
                Some(Col::Gross) if v.gross.is_none() => v.gross = Some(a),
                _ => rest.push(a),
            }
        }
        let labelled = v.net.is_some() || v.tax.is_some() || v.gross.is_some();
        if !labelled {
            match (rest.as_slice(), &header) {
                ([a, b, c], _) => {
                    let (net, tax, gross) = if near(a + b, *c) {
                        (*a, *b, *c)
                    } else if near(b + c, *a) {
                        (*b, *c, *a)
                    } else {
                        (*a, *b, *c)
                    };
                    (v.net, v.tax, v.gross) = (Some(net), Some(tax), Some(gross));
                }
                (amts, Some(h)) if amts.len() >= 2 && h.len() >= amts.len() => {
                    // the last columns of the header hold the amounts
                    for (a, c) in amts.iter().zip(&h[h.len() - amts.len()..]) {
                        match c {
                            Col::Net => v.net = Some(*a),
                            Col::Tax => v.tax = Some(*a),
                            Col::Gross => v.gross = Some(*a),
                        }
                    }
                }
                ([a, b], _) => {
                    let r = i64::from(rate);
                    if near(a * r / 1000, *b) {
                        (v.net, v.tax) = (Some(*a), Some(*b));
                    } else if near(a * r / (1000 + r), *b) {
                        (v.gross, v.tax) = (Some(*a), Some(*b));
                    } else if near(b * r / 1000, *a) {
                        (v.tax, v.net) = (Some(*a), Some(*b));
                    } else if near(b * r / (1000 + r), *a) {
                        (v.tax, v.gross) = (Some(*a), Some(*b));
                    } else {
                        (v.net, v.tax) = (Some(*a), Some(*b));
                    }
                }
                ([a], _) => v.tax = Some(*a),
                _ => {}
            }
        }
        // the third amount from the other two
        match (v.net, v.tax, v.gross) {
            (Some(n), Some(t), None) => v.gross = Some(n + t),
            (None, Some(t), Some(g)) => v.net = Some(g - t),
            (Some(n), None, Some(g)) => v.tax = Some(g - n),
            _ => {}
        }
        if v.net.is_none() && v.tax.is_none() && v.gross.is_none() {
            continue;
        }
        match out.iter_mut().find(|o| o.rate == v.rate) {
            Some(o) => {
                o.code = o.code.or(v.code);
                o.net = o.net.or(v.net);
                o.tax = o.tax.or(v.tax);
                o.gross = o.gross.or(v.gross);
            }
            None => out.push(v),
        }
    }
    out
}

/// Litres and price per litre, when the receipt is about fuel (fuel words or a price per
/// litre printed).
fn fuel(rows: &[Row], lower: &[Vec<String>]) -> Option<Fuel> {
    let mut litres = None;
    let mut price = None;
    for (row, l) in rows.iter().zip(lower) {
        let w = &row.words;
        for (i, word) in w.iter().enumerate() {
            let lw = word.to_lowercase();
            // 45,23 l   45,23l
            if litres.is_none() {
                if let Some(d) = decimal(word)
                    && d.places >= 2
                    && l.get(i + 1)
                        .is_some_and(|n| LITRE_WORDS.contains(&n.as_str()))
                {
                    litres = Some(d);
                } else if let Some(num) = lw.strip_suffix('l')
                    && let Some(d) = decimal(num)
                    && d.places >= 2
                {
                    litres = Some(d);
                }
            }
            // 1,799 EUR/l   1,799 €/l   Preis/l 1,799   x 1,799
            if price.is_none() {
                let per_litre = |s: &str| {
                    let s = s.to_lowercase();
                    s.ends_with("/l") || s.ends_with("/liter") || s.ends_with("/litre")
                };
                if per_litre(word) {
                    let glued = word.split('/').next().and_then(decimal);
                    let before = i.checked_sub(1).and_then(|k| decimal(&w[k]));
                    let after = w.get(i + 1).and_then(|n| decimal(n));
                    price = glued
                        .or(before.filter(|d| d.places == 3))
                        .or(after)
                        .or(before);
                } else if matches!(l[i].as_str(), "literpreis" | "ppl")
                    && let Some(d) = w.get(i + 1).and_then(|n| decimal(n))
                {
                    price = Some(d);
                }
            }
        }
    }
    let litres = litres?;
    let fuel_words = lower.iter().any(|l| has_any(l, FUEL_WORDS));
    (fuel_words || price.is_some()).then_some(Fuel {
        litres,
        price_per_litre: price,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::DocType;
    use crate::textrows::lines;

    const TODAY: Date = (2026, 12, 18);

    /// A receipt from text rows: the first row large (the shop), the others small, one per
    /// 20 pixels.
    fn receipt(rows: &[&str]) -> Receipt {
        let mut spec = Vec::new();
        let mut y = 10.0;
        for (i, r) in rows.iter().enumerate() {
            let h = if i == 0 { 24.0 } else { 12.0 };
            spec.push((y, h, *r));
            y += h + 8.0;
        }
        read(&[lines(&spec)], TODAY)
    }

    #[test]
    fn amounts_in_their_forms() {
        assert_eq!(money("18,50"), Some(1850));
        assert_eq!(money("1.234,56"), Some(123_456));
        assert_eq!(money("1,234.56"), Some(123_456));
        assert_eq!(money("€18.50"), Some(1850));
        assert_eq!(money("£9.64"), Some(964));
        assert_eq!(money("3,20-"), Some(-320));
        assert_eq!(money("-3,20"), Some(-320));
        assert_eq!(money("2,40A"), Some(240));
        assert_eq!(money("18,50EUR"), Some(1850));
        assert_eq!(money("1,799"), None);
        assert_eq!(money("0,2"), None);
        assert_eq!(money("12.12.2026"), None);
        assert_eq!(money("1,234,56"), None);
        assert_eq!(money("Bon"), None);
        assert_eq!(format_cents(123_456, true), "1234,56");
        assert_eq!(format_cents(-5, false), "-0.05");
        assert_eq!(
            Decimal {
                value: 1799,
                places: 3
            }
            .format(true),
            "1,799"
        );
    }

    /// A payment for a bank at a supermarket's till: the bank stands below the total.
    const FOR_A_BANK: &[&str] = &[
        "****** FRISCHE-MARKT ******",
        "****** Beispielweg 5 ******",
        "12345 Musterstadt",
        "Einzahlung                 50,00 C",
        "SUMME                 EUR  50,00",
        "Geg. BAR              EUR  50,00",
        "Zahlungen im Namen und auf Rechnung des Leistenden",
        "Beispiel Bank AG",
        "Neuer Platz 2",
        "12345 Beispielstadt",
        "TSE-Signaturzähler: 1234",
        "Lieferdatum = Rechnungsdatum",
        "15.12.2026 18:03   Bon-Nr.:1234   Kasse:2",
    ];

    fn fields_of(rows: &[&str]) -> Fields {
        let spec: Vec<_> = (0u8..)
            .zip(rows)
            .map(|(i, r)| (10.0 + 20.0 * f32::from(i), 12.0, *r))
            .collect();
        fields::suggest(&lines(&spec), TODAY)
    }

    #[test]
    fn a_company_below_the_total_is_not_the_shop() {
        assert_eq!(receipt(FOR_A_BANK).shop.as_deref(), Some("FRISCHE-MARKT"));
        let f = fields_of(FOR_A_BANK);
        assert_eq!(f.shop.as_deref(), Some("FRISCHE-MARKT"));
        assert_eq!(f.sender, None);
        assert_eq!(f.doc_type, Some(DocType::Receipt));
        assert_eq!(f.amount, Some(5000));
    }

    #[test]
    fn an_invoice_keeps_the_company_below_its_total() {
        let f = fields_of(&[
            "Rechnung",
            "Rechnungsdatum 15.12.2026",
            "Wartung                    50,00",
            "Summe                 EUR  50,00",
            "Beispiel Technik GmbH",
            "Neuer Platz 2, 12345 Beispielstadt",
        ]);
        assert_eq!(f.doc_type, Some(DocType::Invoice));
        assert!(
            f.sender
                .is_some_and(|s| s.contains("Beispiel Technik GmbH"))
        );
    }

    #[test]
    fn supermarket_receipt() {
        let r = receipt(&[
            "Frischemarkt Muster",
            "Beispielweg 5, 12345 Musterstadt",
            "Bananen                     1,99 A",
            "Vollmilch 1,5%              1,29 A",
            "Spülmittel                  2,49 B",
            "Pfand                       0,25 B",
            "SUMME                 EUR   6,02",
            "Gegeben Bar                10,00",
            "Rückgeld                    3,98",
            "Steuer   %      Netto   Steuer   Brutto",
            "A        7,0%   3,07    0,21     3,28",
            "B       19,0%   2,30    0,44     2,74",
            "Gesamtbetrag    5,37    0,65     6,02",
            "15.12.2026 18:03   Bon-Nr. 1234   Markt 0815",
        ]);
        assert_eq!(r.shop.as_deref(), Some("Frischemarkt Muster"));
        assert_eq!(r.date, Some((2026, 12, 15)));
        assert_eq!(r.time, Some((18, 3)));
        assert_eq!(r.total, Some(602));
        assert_eq!(r.currency, "EUR");
        assert_eq!(r.payment, Some(Payment::Cash));
        assert_eq!(
            r.vat,
            vec![
                Vat {
                    code: Some('A'),
                    rate: 70,
                    net: Some(307),
                    tax: Some(21),
                    gross: Some(328)
                },
                Vat {
                    code: Some('B'),
                    rate: 190,
                    net: Some(230),
                    tax: Some(44),
                    gross: Some(274)
                },
            ]
        );
        assert_eq!(r.fuel, None);
        assert_eq!(r.tip, None);
    }

    #[test]
    fn bakery_receipt_with_codes_and_girocard() {
        let r = receipt(&[
            "Bäckerei Musterkorn",
            "Beispielstraße 40",
            "12345 Musterstadt",
            "Tel. 0123 98765",
            "Bon 0815                    12.12.2026 08:42",
            "Kasse 2                     Bed. Anna",
            "2 x Laugenbrezel            2,40 A",
            "1 x Dinkelvollkornbrot      4,90 A",
            "1 x Orangensaft 0,2 l       2,60 B",
            "SUMME EUR                   18,50",
            "Karte (girocard)            18,50",
            "A 7 %   Netto 11,68         MwSt 0,82",
            "B 19 %  Netto 5,04          MwSt 0,96",
            "Vielen Dank für Ihren Einkauf!",
        ]);
        assert_eq!(r.shop.as_deref(), Some("Bäckerei Musterkorn"));
        assert_eq!(r.date, Some((2026, 12, 12)));
        assert_eq!(r.time, Some((8, 42)));
        assert_eq!(r.total, Some(1850));
        assert_eq!(r.payment, Some(Payment::Ec));
        assert_eq!(r.vat.len(), 2);
        assert_eq!(
            r.vat[0],
            Vat {
                code: Some('A'),
                rate: 70,
                net: Some(1168),
                tax: Some(82),
                gross: Some(1250)
            }
        );
        assert_eq!(r.vat[1].rate, 190);
        assert_eq!(r.vat[1].tax, Some(96));
        assert_eq!(r.vat[1].net, Some(504));
        // a small bottle is no fuel
        assert_eq!(r.fuel, None);
    }

    #[test]
    fn fuel_receipt_with_litres_and_price() {
        let r = receipt(&[
            "Tankstelle Beispiel",
            "Musterallee 3, 12345 Musterstadt",
            "16.12.2026          07:15",
            "Säule 3  Super E10",
            "45,23 l x 1,799 EUR/l          81,37 A",
            "Summe EUR                      81,37",
            "EC-Karte                       81,37",
            "MwSt 19 %  Netto 68,38  MwSt 12,99",
        ]);
        assert_eq!(r.shop.as_deref(), Some("Tankstelle Beispiel"));
        assert_eq!(r.total, Some(8137));
        assert_eq!(r.time, Some((7, 15)));
        assert_eq!(r.payment, Some(Payment::Ec));
        let fuel = r.fuel.unwrap();
        assert_eq!(fuel.litres.format(true), "45,23");
        assert_eq!(fuel.price_per_litre.unwrap().format(true), "1,799");
        assert_eq!(r.vat.len(), 1);
        assert_eq!(r.vat[0].gross, Some(8137));
    }

    #[test]
    fn restaurant_receipt_with_tip() {
        let r = receipt(&[
            "Trattoria Beispiel",
            "Tisch 12",
            "14.12.2026 19:58",
            "2 x Pizza Margherita        17,00",
            "1 x Pasta al forno          12,50",
            "2 x Wasser                   6,00",
            "Summe                       35,50",
            "inkl. MwSt 19 %              5,67",
            "Trinkgeld                    4,50",
            "Gesamt                      40,00",
            "Kreditkarte (Visa)          40,00",
        ]);
        assert_eq!(r.shop.as_deref(), Some("Trattoria Beispiel"));
        assert_eq!(r.total, Some(4000));
        assert_eq!(r.tip, Some(450));
        assert_eq!(r.payment, Some(Payment::Card));
        assert_eq!(r.vat.len(), 1);
        assert_eq!(r.vat[0].rate, 190);
        assert_eq!(r.vat[0].tax, Some(567));
        assert_eq!(r.vat[0].net, None);
    }

    #[test]
    fn english_receipt_in_pounds() {
        let r = receipt(&[
            "Corner Shop Example Ltd",
            "1 High Street, Exampletown AB1 2CD",
            "Date: 18/12/2026   Time: 14:05",
            "Milk 2L                     1.45",
            "Bread                       1.20",
            "Coffee beans                6.99",
            "TOTAL                      £9.64",
            "VAT @ 20%                  £1.17",
            "Card payment (contactless) £9.64",
        ]);
        assert_eq!(r.shop.as_deref(), Some("Corner Shop Example Ltd"));
        assert_eq!(r.date, Some((2026, 12, 18)));
        assert_eq!(r.time, Some((14, 5)));
        assert_eq!(r.total, Some(964));
        assert_eq!(r.currency, "GBP");
        assert_eq!(r.payment, Some(Payment::Card));
        assert_eq!(r.vat.len(), 1);
        assert_eq!(r.vat[0].rate, 200);
        assert_eq!(r.vat[0].tax, Some(117));
    }

    #[test]
    fn a_page_without_a_receipt_gives_nothing_wrong() {
        let r = receipt(&["Sushi Bar Beispiel", "Montag bis Samstag ab 6 Uhr"]);
        assert_eq!(r.total, None);
        assert_eq!(r.payment, None);
        assert!(r.vat.is_empty());
        assert_eq!(read(&[], TODAY), Receipt::default());
        assert!(Receipt::default().is_empty());
    }

    #[test]
    fn the_amount_also_comes_with_the_document_fields() {
        let l = lines(&[
            (10.0, 24.0, "Bäckerei Musterkorn"),
            (50.0, 12.0, "SUMME EUR        18,50"),
        ]);
        let f = fields::suggest(&l, TODAY);
        assert_eq!(f.amount, Some(1850));
        assert_eq!(f.shop.as_deref(), Some("Bäckerei Musterkorn"));
    }
}
