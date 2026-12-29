//! Checking a document before it is saved: what was read from it (date, sender, kind, subject,
//! amount, shop; a business card's name, company, e-mail address and phone number), corrected by
//! hand or read again, and hints about each page (see `lectoscan_doc::quality`).
//!
//! The corrections live with the held page the document's text came from (the first of its pages
//! that holds it, see [`Core::doc_parts`]): the suggested file name, the PDF's metadata, the
//! receipts list and the contact all take them, whichever window saves. A field left as read
//! stays as reading the saved document gives it.

use std::collections::BTreeMap;
use std::sync::Arc;

use lectoscan_doc::card::{Card, Phone, PhoneKind};
use lectoscan_doc::fields::Fields;
use lectoscan_doc::receipt::{Receipt, format_cents};
use serde::Serialize;

use super::{Core, StoredPage, Target, doc_type_name, now_local};
use crate::files::{DocParts, doc_parts_used};
use crate::i18n::{self, t, tf};
use crate::profiles::Format;

/// The fields the review can show, in their order.
pub const FIELD_KEYS: [&str; 10] = [
    "date", "sender", "type", "subject", "amount", "shop", "name", "company", "email", "phone",
];

/// A field corrected by hand: `Some` with the user's value (`None` inside: emptied).
type Fix<T> = Option<Option<T>>;

/// What the user corrected of a document, field by field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Edits {
    date: Fix<(i32, u8, u8)>,
    sender: Fix<String>,
    doc_type: Fix<String>,
    subject: Fix<String>,
    amount: Fix<i64>,
    shop: Fix<String>,
    name: Fix<String>,
    company: Fix<String>,
    email: Fix<String>,
    phone: Fix<String>,
}

impl Edits {
    fn is_empty(&self) -> bool {
        *self == Edits::default()
    }

    /// Whether the field `key` was corrected.
    fn has(&self, key: &str) -> bool {
        match key {
            "date" => self.date.is_some(),
            "sender" => self.sender.is_some(),
            "type" => self.doc_type.is_some(),
            "subject" => self.subject.is_some(),
            "amount" => self.amount.is_some(),
            "shop" => self.shop.is_some(),
            "name" => self.name.is_some(),
            "company" => self.company.is_some(),
            "email" => self.email.is_some(),
            "phone" => self.phone.is_some(),
            _ => false,
        }
    }

    /// `doc` with the corrections.
    pub(super) fn apply_to_parts(&self, doc: &mut DocParts) {
        let lang_comma = i18n::language().decimal_comma();
        if let Some(v) = &self.date {
            doc.date = *v;
        }
        if let Some(v) = &self.sender {
            doc.sender.clone_from(v);
        }
        if let Some(v) = &self.doc_type {
            doc.doc_type.clone_from(v);
        }
        if let Some(v) = &self.subject {
            doc.subject.clone_from(v);
        }
        if let Some(v) = &self.amount {
            doc.amount = v.map(|c| format_cents(c, lang_comma));
        }
        if let Some(v) = &self.shop {
            doc.shop.clone_from(v);
        }
    }

    /// The receipt read from the saved document with the corrections: its date, shop and total.
    pub(super) fn apply_to_receipt(&self, r: &mut Receipt) {
        if let Some(v) = &self.date {
            r.date = *v;
        }
        if let Some(v) = &self.shop {
            r.shop.clone_from(v);
        }
        if let Some(v) = &self.amount {
            r.total = *v;
        }
    }

    /// The business card read from the saved document with the corrections: the name, the
    /// company, the first e-mail address and the first phone number.
    pub(super) fn apply_to_card(&self, c: &mut Card) {
        if let Some(v) = &self.name {
            c.name.clone_from(v);
        }
        if let Some(v) = &self.company {
            c.company.clone_from(v);
        }
        if let Some(v) = &self.email {
            match v {
                Some(e) if c.emails.is_empty() => c.emails.push(e.clone()),
                Some(e) => c.emails[0].clone_from(e),
                None if !c.emails.is_empty() => {
                    c.emails.remove(0);
                }
                None => {}
            }
        }
        if let Some(v) = &self.phone {
            match v {
                Some(n) if c.phones.is_empty() => c.phones.push(Phone {
                    kind: PhoneKind::Work,
                    number: n.clone(),
                }),
                Some(n) => c.phones[0].number.clone_from(n),
                None if !c.phones.is_empty() => {
                    c.phones.remove(0);
                }
                None => {}
            }
        }
    }
}

/// What the review showed of a document when it is saved: as read when it was scanned (or read
/// again), and the corrections.
#[derive(Debug, Clone, Default)]
pub(super) struct Shown {
    pub(super) read: DocParts,
    pub(super) card: Option<Arc<Card>>,
    pub(super) edits: Option<Arc<Edits>>,
}

impl Shown {
    /// The receipt read from the saved document as the review showed it: what reading it found
    /// missing taken from the review (date, shop, total), then the corrections.
    pub(super) fn receipt(&self, r: &mut Receipt) {
        if r.date.is_none() {
            r.date = self.read.date;
        }
        if r.shop.is_none() {
            r.shop.clone_from(&self.read.shop);
        }
        if r.total.is_none() {
            r.total = self.read.amount.as_deref().and_then(parse_amount);
        }
        if let Some(e) = &self.edits {
            e.apply_to_receipt(r);
        }
    }

    /// The business card read from the saved document as the review showed it: its name,
    /// company, e-mail address and phone number from the review where reading found none, then
    /// the corrections.
    pub(super) fn card(&self, c: &mut Card) {
        if let Some(seen) = &self.card {
            if c.name.is_none() {
                c.name.clone_from(&seen.name);
            }
            if c.company.is_none() {
                c.company.clone_from(&seen.company);
            }
            if c.emails.is_empty() {
                c.emails.extend(seen.emails.first().cloned());
            }
            if c.phones.is_empty() {
                c.phones.extend(seen.phones.first().cloned());
            }
        }
        if let Some(e) = &self.edits {
            e.apply_to_card(c);
        }
    }
}

/// What a held page carries for the review.
#[derive(Debug, Clone, Default)]
pub(super) struct Review {
    /// The user's corrections of the document whose text this page holds.
    pub(super) edits: Option<Arc<Edits>>,
    /// The business card read from it when it was scanned or read again (profiles that write
    /// contacts).
    pub(super) card: Option<Arc<Card>>,
    /// Languages its text is read in instead of the settings' (see
    /// `lectoscan_doc::ocr::with_languages`): for reading it again and for the saved document.
    pub(super) ocr_langs: Option<Arc<[String]>>,
    /// Hints about the page.
    pub(super) marks: Vec<PageMark>,
}

impl Review {
    /// The same without the page's hints: for a page made anew by hand (cut or joined), which
    /// they no longer fit.
    pub(super) fn without_marks(&self) -> Review {
        Review {
            marks: Vec::new(),
            ..self.clone()
        }
    }
}

/// A hint about a page (see `lectoscan_doc::quality`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageMark {
    /// Very dark.
    Dark,
    /// Very light.
    Light,
    /// The scan ends before the paper does.
    CutOff,
    /// The text may still stand askew.
    Askew,
    /// Turned by its text, clockwise by this many degrees.
    Turned(u16),
    /// Very little text on a page of a document.
    LittleText,
    /// Much longer than the other sheets: maybe two sheets at once.
    TwoSheets,
}

impl PageMark {
    fn key(self) -> &'static str {
        match self {
            PageMark::Dark => "dark",
            PageMark::Light => "light",
            PageMark::CutOff => "cut_off",
            PageMark::Askew => "askew",
            PageMark::Turned(_) => "turned",
            PageMark::LittleText => "little_text",
            PageMark::TwoSheets => "two_sheets",
        }
    }

    fn text(self) -> String {
        match self {
            PageMark::Dark => t("mark.dark"),
            PageMark::Light => t("mark.light"),
            PageMark::CutOff => t("mark.cut_off"),
            PageMark::Askew => t("mark.askew"),
            PageMark::Turned(deg) => tf("mark.turned", &[("deg", &deg.to_string())]),
            PageMark::LittleText => t("mark.little_text"),
            PageMark::TwoSheets => t("mark.two_sheets"),
        }
    }
}

/// A hint for the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MarkView {
    pub key: &'static str,
    /// In the user's language, for the tooltip.
    pub text: String,
}

/// The hints about one page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageMarks {
    pub id: u64,
    pub marks: Vec<MarkView>,
}

/// One field of the review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldView {
    /// One of [`FIELD_KEYS`].
    pub key: &'static str,
    /// Its name in the user's language.
    pub label: String,
    /// As it goes into the name and the files now.
    pub value: String,
    /// As it was read.
    pub read: String,
    /// Corrected by hand.
    pub edited: bool,
}

/// What the window shows of a document before saving.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct ReviewView {
    /// The fields the profile's name pattern, metadata, receipts list or contact use; none when
    /// it uses nothing from the document.
    pub fields: Vec<FieldView>,
    /// The file name suggested with the values now.
    pub name: String,
    /// Some field is corrected by hand.
    pub edited: bool,
    /// The language the document is read in instead of the settings' (empty: as set).
    pub language: String,
}

/// What reading the document again found.
struct ReadAgain {
    fields: Fields,
    card: Option<Card>,
}

/// A date as typed: `2026-12-08`, `8.12.2026` or `08.12.26`.
pub fn parse_date(text: &str) -> Option<(i32, u8, u8)> {
    let s = text.trim();
    let nums: Vec<&str> = s.split(['-', '.', '/']).map(str::trim).collect();
    if nums.len() != 3
        || nums
            .iter()
            .any(|n| n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let (y, m, d) = if s.contains('-') && nums[0].len() == 4 {
        (nums[0], nums[1], nums[2])
    } else if s.contains('.') && !s.contains('-') {
        (nums[2], nums[1], nums[0])
    } else {
        return None;
    };
    let mut year: i32 = y.parse().ok()?;
    if y.len() == 2 {
        year += 2000;
    } else if y.len() != 4 {
        return None;
    }
    let month: u8 = m.parse().ok()?;
    let day: u8 = d.parse().ok()?;
    let month_t = time::Month::try_from(month).ok()?;
    time::Date::from_calendar_date(year, month_t, day).ok()?;
    Some((year, month, day))
}

/// An amount as typed, in cents: `18,50`, `18.50`, `1.234,56`, `1,234.56`, `18`, `-4,20`, with or
/// without a currency.
pub fn parse_amount(text: &str) -> Option<i64> {
    let s: String = text
        .trim()
        .trim_start_matches(['€', '$', '£'])
        .trim_end_matches(['€', '$', '£'])
        .trim()
        .trim_end_matches("EUR")
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\'')
        .collect();
    let (negative, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.as_str()),
    };
    if s.is_empty()
        || !s
            .chars()
            .all(|c| c.is_ascii_digit() || c == ',' || c == '.')
    {
        return None;
    }
    // the last separator with one or two digits after it is the decimal one
    let (whole, cents) = match s.rfind([',', '.']) {
        Some(at) if (1..=2).contains(&(s.len() - at - 1)) => {
            let frac = &s[at + 1..];
            let cents: i64 = frac.parse().ok()?;
            (&s[..at], if frac.len() == 1 { cents * 10 } else { cents })
        }
        _ => (s, 0),
    };
    // the others group thousands: three digits after each
    let groups: Vec<&str> = whole.split([',', '.']).collect();
    if groups[0].is_empty() || groups[1..].iter().any(|g| g.len() != 3) {
        return None;
    }
    let units: i64 = groups.concat().parse().ok()?;
    let value = units.checked_mul(100)?.checked_add(cents)?;
    Some(if negative { -value } else { value })
}

/// A text field as typed: trimmed, inner runs of spaces kept, line breaks as spaces; empty is
/// `None`.
fn plain_value(text: &str) -> Option<String> {
    let s: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.chars().take(200).collect())
}

/// The fields `target` uses: its pattern's document parts; with them and the metadata on (PDF)
/// also date, sender, kind and subject; date, shop and amount for the receipts list; name,
/// company, e-mail address and phone for a contact. In the order of [`FIELD_KEYS`].
pub(super) fn shown_fields(target: &Target, automatic: bool) -> Vec<&'static str> {
    if automatic {
        // each document is named by its own profile
        return Vec::new();
    }
    let mut keys = doc_parts_used(&target.name_pattern);
    if !keys.is_empty() && target.metadata && target.format == Format::Pdf {
        keys.extend(["date", "sender", "type", "subject"]);
    }
    if target.receipt_csv {
        keys.extend(["date", "shop", "amount"]);
    }
    if target.card_vcard {
        keys.extend(["name", "company", "email", "phone"]);
    }
    FIELD_KEYS
        .iter()
        .copied()
        .filter(|k| keys.contains(k))
        .collect()
}

/// The parts of the document as read, the kind in the user's language. On a receipt without a
/// sender the shop is the sender.
pub(super) fn parts_read(f: &Fields) -> DocParts {
    DocParts {
        date: f.date,
        sender: f.sender.clone().or_else(|| {
            (f.doc_type == Some(lectoscan_doc::fields::DocType::Receipt))
                .then(|| f.shop.clone())
                .flatten()
        }),
        doc_type: f.doc_type.map(doc_type_name),
        subject: f.subject.clone(),
        amount: f
            .amount
            .map(|a| format_cents(a, i18n::language().decimal_comma())),
        shop: f.shop.clone(),
    }
}

/// The name of field `key` in the user's language.
fn label(key: &str) -> String {
    match key {
        "date" => t("review.field.date"),
        "sender" => t("review.field.sender"),
        "type" => t("review.field.type"),
        "subject" => t("review.field.subject"),
        "amount" => t("review.field.amount"),
        "shop" => t("review.field.shop"),
        "name" => t("review.field.name"),
        "company" => t("review.field.company"),
        "email" => t("review.field.email"),
        _ => t("review.field.phone"),
    }
}

/// The value of field `key` in `doc` and `card`, as the window shows it.
fn value_of(key: &str, doc: &DocParts, card: Option<&Card>) -> String {
    let card_value = |f: fn(&Card) -> Option<String>| card.and_then(f).unwrap_or_default();
    match key {
        "date" => doc
            .date
            .map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}"))
            .unwrap_or_default(),
        "sender" => doc.sender.clone().unwrap_or_default(),
        "type" => doc.doc_type.clone().unwrap_or_default(),
        "subject" => doc.subject.clone().unwrap_or_default(),
        "amount" => doc.amount.clone().unwrap_or_default(),
        "shop" => doc.shop.clone().unwrap_or_default(),
        "name" => card_value(|c| c.name.clone()),
        "company" => card_value(|c| c.company.clone()),
        "email" => card_value(|c| c.emails.first().cloned()),
        "phone" => card_value(|c| c.phones.first().map(|p| p.number.clone())),
        _ => String::new(),
    }
}

impl Core {
    /// The held page whose text stands for the document of `pages`: the first that holds what
    /// was read or corrected, else the first that is held.
    pub(super) fn doc_page(map: &BTreeMap<u64, StoredPage>, pages: &[u64]) -> Option<u64> {
        pages
            .iter()
            .find(|id| {
                map.get(id).is_some_and(|p| {
                    p.doc.is_some() || p.review.edits.is_some() || p.review.card.is_some()
                })
            })
            .or_else(|| pages.iter().find(|id| map.contains_key(id)))
            .copied()
    }

    /// What was read from the document of `pages` and what the user corrected of it.
    pub(super) fn doc_review(
        &self,
        pages: &[u64],
    ) -> (DocParts, Option<Arc<Card>>, Option<Arc<Edits>>) {
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        let Some(p) = Self::doc_page(&map, pages).and_then(|id| map.get(&id)) else {
            return (DocParts::default(), None, None);
        };
        let read = p.doc.as_deref().map(parts_read).unwrap_or_default();
        (read, p.review.card.clone(), p.review.edits.clone())
    }

    /// The target the window's review goes by: `profile` (the small window's scan), else the
    /// active profile; and whether it is the automatic one.
    fn review_target(&self, profile: Option<&str>) -> (Target, bool) {
        match profile {
            Some(id) => {
                let (p, _) = self.bound_profile(id);
                (Target::of(&p), p.automatic)
            }
            None => {
                let s = self.settings();
                let automatic = s.active().is_some_and(|p| p.automatic);
                (Target::active(&s), automatic)
            }
        }
    }

    /// What the window shows of the document of `pages` (in their order) before saving with
    /// `profile` (an id: the small window's scan; `None`: the active profile).
    pub fn review(&self, profile: Option<&str>, pages: &[u64]) -> ReviewView {
        let (target, automatic) = self.review_target(profile);
        let (read, card, edits) = self.doc_review(pages);
        let mut now = read.clone();
        let mut card_now = card.as_deref().cloned();
        if let Some(e) = &edits {
            e.apply_to_parts(&mut now);
            let c = card_now.get_or_insert_with(Card::default);
            e.apply_to_card(c);
        }
        let language = {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            Self::doc_page(&map, pages)
                .and_then(|id| map.get(&id))
                .and_then(|p| p.review.ocr_langs.as_ref())
                .and_then(|l| l.first().cloned())
                .unwrap_or_default()
        };
        let fields: Vec<FieldView> = shown_fields(&target, automatic)
            .into_iter()
            .map(|key| FieldView {
                key,
                label: label(key),
                value: value_of(key, &now, card_now.as_ref()),
                read: value_of(key, &read, card.as_deref()),
                edited: edits.as_ref().is_some_and(|e| e.has(key)),
            })
            .collect();
        ReviewView {
            edited: fields.iter().any(|f| f.edited),
            fields,
            name: if pages.is_empty() {
                String::new()
            } else {
                self.suggested_in(&target, &self.doc_parts(pages))
            },
            language,
        }
    }

    /// Takes the window's `values` of the review's fields (by key; those not given stay as they
    /// are) as the document's: a value as read counts as not corrected. A date or amount that
    /// cannot be read is refused with a message and nothing changes.
    pub fn review_set(
        &self,
        profile: Option<&str>,
        pages: &[u64],
        values: &BTreeMap<String, String>,
    ) -> Result<ReviewView, String> {
        let (read, card, edits) = self.doc_review(pages);
        let e = corrections(&read, card.as_deref(), edits.as_deref(), values, true)?;
        self.store_edits(pages, (!e.is_empty()).then(|| Arc::new(e)));
        Ok(self.review(profile, pages))
    }

    /// The file name the document of `pages` gets with the window's `values` while they are
    /// typed (see [`Core::review_set`]): nothing is stored, and a date or amount that cannot be
    /// read yet (half typed) keeps the value it had, without a message.
    pub fn review_preview(
        &self,
        profile: Option<&str>,
        pages: &[u64],
        values: &BTreeMap<String, String>,
    ) -> String {
        if pages.is_empty() {
            return String::new();
        }
        let (target, _) = self.review_target(profile);
        let (mut doc, card, edits) = self.doc_review(pages);
        let e =
            corrections(&doc, card.as_deref(), edits.as_deref(), values, false).unwrap_or_default();
        e.apply_to_parts(&mut doc);
        self.suggested_in(&target, &doc)
    }

    /// Forgets the corrections of the document of `pages`: the values as read again.
    pub fn review_reset(&self, profile: Option<&str>, pages: &[u64]) -> ReviewView {
        self.store_edits(pages, None);
        self.review(profile, pages)
    }

    fn store_edits(&self, pages: &[u64], edits: Option<Arc<Edits>>) {
        let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(p) = Self::doc_page(&map, pages).and_then(|id| map.get_mut(&id)) {
            p.review.edits = edits;
        }
    }

    /// Reads the held pages of `order` (id, clockwise turn as shown) again: their text, and from
    /// it what the document says (from the first page; a business card from all of them). In
    /// `language` (a tag as `ocr_languages` lists it) instead of the settings' when given, also
    /// when the document is saved. The corrections are forgotten: the fields show the new
    /// reading. `progress` is told after each page (done, total). Blocks while it reads: call it
    /// off the async threads.
    pub fn read_again(
        &self,
        profile: Option<&str>,
        order: &[(u64, u16)],
        language: Option<&str>,
        progress: impl Fn(usize, usize),
    ) -> Result<ReviewView, String> {
        let language = language.map(str::trim).filter(|l| !l.is_empty());
        if let Some(l) = language
            && !lectoscan_doc::ocr::valid_language_tag(l)
        {
            return Err(t("review.bad_language"));
        }
        let langs: Option<Arc<[String]>> = language.map(|l| Arc::from(vec![l.to_owned()]));
        let pages: Vec<(Arc<[u8]>, u16, u16)> = {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            order
                .iter()
                .map(|(id, turn)| {
                    map.get(id)
                        .map(|p| (p.jpeg.clone(), *turn, p.dpi))
                        .ok_or_else(|| t("error.page_gone"))
                })
                .collect::<Result<_, _>>()?
        };
        if pages.is_empty() {
            return Ok(self.review(profile, &[]));
        }
        let (target, _) = self.review_target(profile);
        let started = std::time::Instant::now();
        let total = pages.len();
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .clamp(1, 4);
        let mut texts: Vec<Vec<lectoscan_doc::TextLine>> = Vec::with_capacity(total);
        let mut failed = 0usize;
        progress(0, total);
        for batch in pages.chunks(threads) {
            std::thread::scope(|scope| {
                let jobs: Vec<_> = batch
                    .iter()
                    .map(|(jpeg, turn, dpi)| {
                        let langs = langs.clone();
                        scope.spawn(move || {
                            lectoscan_doc::ocr::with_languages(langs.as_deref(), || {
                                lectoscan_doc::ocr::read_text_scaled(
                                    jpeg,
                                    *turn,
                                    *dpi,
                                    lectoscan_doc::orient::MAX_SIDE,
                                )
                            })
                        })
                    })
                    .collect();
                for job in jobs {
                    let lines = match job.join() {
                        Ok(Ok(lines)) => lines.unwrap_or_default(),
                        _ => {
                            failed += 1;
                            Vec::new()
                        }
                    };
                    texts.push(lines);
                    progress(texts.len(), total);
                }
            });
        }
        let t_now = now_local();
        let found = ReadAgain {
            fields: lectoscan_doc::fields::suggest(
                &texts[0],
                (t_now.year(), t_now.month().into(), t_now.day()),
            ),
            card: target.card_vcard.then(|| lectoscan_doc::card::read(&texts)),
        };
        let words: usize = texts.iter().flatten().map(|l| l.words.len()).sum();
        self.log.info(format!(
            "document read again: {total} pages, {words} words, {} not readable, {:.1} s{}",
            failed,
            started.elapsed().as_secs_f64(),
            if language.is_some() {
                ", in another language"
            } else {
                ""
            }
        ));
        {
            let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            for (i, (id, _)) in order.iter().enumerate() {
                let Some(p) = map.get_mut(id) else {
                    continue;
                };
                p.review.ocr_langs.clone_from(&langs);
                if i == 0 {
                    p.doc = Some(Arc::new(found.fields.clone()));
                    p.review.card = found.card.clone().map(Arc::new);
                }
                p.review.edits = None;
            }
        }
        let ids: Vec<u64> = order.iter().map(|(id, _)| *id).collect();
        Ok(self.review(profile, &ids))
    }

    /// The hints about each of the held pages `ids` (those gone are left out).
    pub fn page_marks(&self, ids: &[u64]) -> Vec<PageMarks> {
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        ids.iter()
            .filter_map(|id| {
                map.get(id).map(|p| PageMarks {
                    id: *id,
                    marks: p
                        .review
                        .marks
                        .iter()
                        .map(|m| MarkView {
                            key: m.key(),
                            text: m.text(),
                        })
                        .collect(),
                })
            })
            .collect()
    }
}

/// The corrections of a document read as `read` (and `card`) with the stored `edits` and the
/// window's `values` (by key; those not given stay as they are): a value as read counts as not
/// corrected. A date or amount that cannot be read is refused with a message when `strict`,
/// else it keeps the value it had.
fn corrections(
    read: &DocParts,
    card: Option<&Card>,
    edits: Option<&Edits>,
    values: &BTreeMap<String, String>,
    strict: bool,
) -> Result<Edits, String> {
    let mut e = edits.cloned().unwrap_or_default();
    let read_text = |key: &str| value_of(key, read, card);
    let text = |key: &str| -> Fix<String> {
        let v = values.get(key)?;
        if plain_value(v) == plain_value(&read_text(key)) {
            return None;
        }
        Some(plain_value(v))
    };
    for (key, v) in values {
        let same = plain_value(v) == plain_value(&read_text(key));
        match key.as_str() {
            "date" => match plain_value(v) {
                _ if same => e.date = None,
                None => e.date = Some(None),
                Some(d) => match parse_date(&d) {
                    Some(day) => e.date = Some(Some(day)),
                    None if strict => return Err(tf("review.bad_date", &[("value", &d)])),
                    None => {}
                },
            },
            "amount" => match plain_value(v) {
                _ if same => e.amount = None,
                None => e.amount = Some(None),
                Some(a) => match parse_amount(&a) {
                    Some(cents) => e.amount = Some(Some(cents)),
                    None if strict => return Err(tf("review.bad_amount", &[("value", &a)])),
                    None => {}
                },
            },
            "sender" => e.sender = text("sender"),
            "type" => e.doc_type = text("type"),
            "subject" => e.subject = text("subject"),
            "shop" => e.shop = text("shop"),
            "name" => e.name = text("name"),
            "company" => e.company = text("company"),
            "email" => e.email = text("email"),
            "phone" => e.phone = text("phone"),
            _ => {}
        }
    }
    // a date or amount typed as read (in another form) is no correction either
    if e.date.as_ref().is_some_and(|d| *d == read.date) {
        e.date = None;
    }
    let read_cents = read.amount.as_deref().and_then(parse_amount);
    if e.amount.as_ref().is_some_and(|a| *a == read_cents) {
        e.amount = None;
    }
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_read_as_typed() {
        assert_eq!(parse_date("2026-12-08"), Some((2026, 12, 8)));
        assert_eq!(parse_date(" 8.12.2026 "), Some((2026, 12, 8)));
        assert_eq!(parse_date("08.12.26"), Some((2026, 12, 8)));
        assert_eq!(parse_date("2026-02-30"), None);
        assert_eq!(
            parse_date("12/08/2026"),
            None,
            "month or day first: unclear"
        );
        assert_eq!(parse_date("gestern"), None);
        assert_eq!(parse_date("2026-12"), None);
    }

    #[test]
    fn amounts_are_read_in_either_form() {
        assert_eq!(parse_amount("18,50"), Some(1850));
        assert_eq!(parse_amount("18.50"), Some(1850));
        assert_eq!(parse_amount("18,5"), Some(1850));
        assert_eq!(parse_amount("18"), Some(1800));
        assert_eq!(parse_amount("1.234,56 €"), Some(123_456));
        assert_eq!(parse_amount("1,234.56"), Some(123_456));
        assert_eq!(parse_amount("1.234"), Some(123_400), "a thousands point");
        assert_eq!(parse_amount("-4,20 EUR"), Some(-420));
        assert_eq!(parse_amount("12,3,4"), None);
        assert_eq!(parse_amount("zwölf"), None);
        assert_eq!(parse_amount(""), None);
    }

    #[test]
    fn the_shop_is_the_sender_of_a_receipt() {
        let receipt = Fields {
            doc_type: Some(DocType::Receipt),
            shop: Some("Bäckerei Musterkorn".into()),
            ..Fields::default()
        };
        let shop = Some("Bäckerei Musterkorn".to_owned());
        assert_eq!(parts_read(&receipt).sender, shop);
        // a sender that was read stays, and other papers have none without one
        let with_sender = Fields {
            sender: Some("Musterkorn GmbH".into()),
            ..receipt.clone()
        };
        assert_eq!(
            parts_read(&with_sender).sender.as_deref(),
            Some("Musterkorn GmbH")
        );
        let notice = Fields {
            doc_type: Some(DocType::Notice),
            ..receipt
        };
        assert_eq!(parts_read(&notice).sender, None);
    }

    #[test]
    fn corrections_go_into_receipts_and_cards() {
        let e = Edits {
            date: Some(Some((2026, 12, 1))),
            shop: Some(None),
            amount: Some(Some(999)),
            name: Some(Some("Erika Beispiel".into())),
            email: Some(Some("erika@beispiel.example".into())),
            phone: Some(None),
            ..Edits::default()
        };
        let mut r = Receipt {
            shop: Some("Falsch".into()),
            total: Some(1),
            ..Receipt::default()
        };
        e.apply_to_receipt(&mut r);
        assert_eq!(r.date, Some((2026, 12, 1)));
        assert_eq!(r.shop, None);
        assert_eq!(r.total, Some(999));
        let mut c = Card {
            name: Some("Erika Beisp1el".into()),
            company: Some("Musterbau".into()),
            emails: vec![
                "alt@beispiel.example".into(),
                "zwei@beispiel.example".into(),
            ],
            phones: vec![Phone {
                kind: PhoneKind::Mobile,
                number: "0151 000".into(),
            }],
            ..Card::default()
        };
        e.apply_to_card(&mut c);
        assert_eq!(c.name.as_deref(), Some("Erika Beispiel"));
        assert_eq!(c.company.as_deref(), Some("Musterbau"), "not corrected");
        assert_eq!(
            c.emails,
            vec!["erika@beispiel.example", "zwei@beispiel.example"]
        );
        assert!(c.phones.is_empty());
        assert!(!e.is_empty() && Edits::default().is_empty());
    }

    use super::super::{AppDirs, StoredScan};
    use lectoscan_doc::fields::DocType;
    use lectoscan_proto::scsi::Side;
    use std::path::PathBuf;

    /// A core in a folder of its own whose active profile saves into `<dir>/out` with `pattern`,
    /// without text recognition; `change` sets the rest of the profile.
    fn core(
        name: &str,
        pattern: &str,
        change: impl FnOnce(&mut crate::profiles::Profile),
    ) -> (Core, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("lectoscan-review-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let core = Core::new(AppDirs { base: dir.clone() });
        let mut p = core.settings().active().cloned().unwrap();
        p.folder = dir.join("out");
        p.name_pattern = pattern.into();
        p.ocr = false;
        change(&mut p);
        core.save_profile(p).unwrap();
        (core, dir)
    }

    /// A white page held as scanned, with what reading it gave.
    fn held(core: &Core, fields: Option<Fields>, card: Option<Card>) -> Vec<u64> {
        let img = image::RgbImage::from_pixel(240, 340, image::Rgb([250, 250, 250]));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80)
            .encode_image(&img)
            .unwrap();
        let scan = StoredScan {
            page: lectoscan_net::Page {
                side: Side::Front,
                sheet: 1,
                jpeg,
                width: 240,
                height: 340,
            },
            turn: 0,
            blank: false,
            fields,
            ccitt: None,
            part: 0,
            part_name: None,
            kind: None,
            raw: None,
            card,
            marks: vec![PageMark::Turned(180)],
            on_disk: false,
            kept: Vec::new(),
        };
        core.store(vec![scan], 150).iter().map(|p| p.id).collect()
    }

    fn letter() -> Fields {
        Fields {
            date: Some((2026, 12, 8)),
            sender: Some("Musterwerke GmbH".into()),
            doc_type: Some(DocType::Invoice),
            subject: Some("Rechnung Nr. 17".into()),
            ..Fields::default()
        }
    }

    fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn xmp(pdf: &[u8]) -> String {
        let text = String::from_utf8_lossy(pdf);
        let start = text.find("<x:xmpmeta").expect("XMP");
        let end = text[start..].find("</x:xmpmeta>").expect("XMP end") + start;
        text[start..end].to_owned()
    }

    #[test]
    fn the_preview_names_while_typing_and_stores_nothing() {
        let (core, _dir) = core("preview", "{dokdatum} {absender} {betreff}", |_| {});
        let ids = held(&core, Some(letter()), None);
        // the sender as typed so far
        let name = core.review_preview(None, &ids, &values(&[("sender", "Beisp")]));
        assert_eq!(name, "2026-12-08 Beisp Rechnung Nr. 17");
        let v = core.review(None, &ids);
        assert_eq!(v.name, "2026-12-08 Musterwerke GmbH Rechnung Nr. 17");
        assert!(!v.edited);
        // a date half typed keeps the date it had, without a message; a whole one counts
        let name = core.review_preview(None, &ids, &values(&[("date", "1.12.")]));
        assert_eq!(name, "2026-12-08 Musterwerke GmbH Rechnung Nr. 17");
        let name = core.review_preview(None, &ids, &values(&[("date", "1.12.2026")]));
        assert_eq!(name, "2026-12-01 Musterwerke GmbH Rechnung Nr. 17");
        // over a stored correction
        core.review_set(None, &ids, &values(&[("subject", "Mahnung")]))
            .unwrap();
        let name = core.review_preview(None, &ids, &values(&[("sender", "Beispiel AG")]));
        assert_eq!(name, "2026-12-08 Beispiel AG Mahnung");
        assert_eq!(core.review_preview(None, &[], &values(&[])), "");
    }

    #[tokio::test]
    async fn a_corrected_field_changes_the_name_and_the_metadata_until_reset() {
        let (core, dir) = core("fields", "{dokdatum} {absender} {betreff}", |_| {});
        let ids = held(&core, Some(letter()), None);
        let v = core.review(None, &ids);
        let keys: Vec<&str> = v.fields.iter().map(|f| f.key).collect();
        // the pattern's parts, and with the metadata on the kind too
        assert_eq!(keys, ["date", "sender", "type", "subject"]);
        assert_eq!(v.name, "2026-12-08 Musterwerke GmbH Rechnung Nr. 17");
        assert!(!v.edited);
        let v = core
            .review_set(
                None,
                &ids,
                &values(&[("sender", " Beispiel AG "), ("date", "1.12.2026")]),
            )
            .unwrap();
        assert_eq!(v.name, "2026-12-01 Beispiel AG Rechnung Nr. 17");
        let sender = v.fields.iter().find(|f| f.key == "sender").unwrap();
        assert_eq!(
            (sender.value.as_str(), sender.read.as_str(), sender.edited),
            ("Beispiel AG", "Musterwerke GmbH", true)
        );
        assert_eq!(core.suggested_name(&ids), v.name);
        // a date that is none: refused, nothing changes
        let e = core
            .review_set(None, &ids, &values(&[("date", "gestern")]))
            .unwrap_err();
        assert!(e.contains("gestern"), "{e}");
        assert_eq!(core.review(None, &ids).name, v.name);
        // typed back as read: no correction
        let back = core
            .review_set(None, &ids, &values(&[("date", "2026-12-08")]))
            .unwrap();
        assert!(!back.fields.iter().find(|f| f.key == "date").unwrap().edited);
        // saved: named and described with the corrections
        let path = core
            .save_pdf(&[(ids[0], 0)], None)
            .await
            .unwrap()
            .path
            .unwrap();
        assert_eq!(
            path.file_stem().unwrap().to_string_lossy(),
            "2026-12-08 Beispiel AG Rechnung Nr. 17"
        );
        let x = xmp(&std::fs::read(&path).unwrap());
        assert!(
            x.contains("<dc:creator><rdf:Seq><rdf:li>Beispiel AG</rdf:li></rdf:Seq></dc:creator>"),
            "{x}"
        );
        assert!(!x.contains("Musterwerke"), "{x}");
        // reset: as read again
        let v = core.review_reset(None, &ids);
        assert!(!v.edited);
        assert!(
            v.name.starts_with("2026-12-08 Musterwerke GmbH"),
            "{}",
            v.name
        );
        // the hints come along
        assert_eq!(core.page_marks(&ids)[0].marks[0].key, "turned");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pattern_without_document_parts_shows_nothing() {
        let (core, dir) = core("none", "{datum} Scan {nr}", |_| {});
        let ids = held(&core, Some(letter()), None);
        let v = core.review(None, &ids);
        assert!(v.fields.is_empty());
        assert!(v.name.contains("Scan"), "{}", v.name);
        // a field typed without anything read is kept on the first page
        let (core, dir2) = core_empty();
        let ids = held(&core, None, None);
        let v = core
            .review_set(None, &ids, &values(&[("sender", "Beispiel AG")]))
            .unwrap();
        assert_eq!(v.name, "Beispiel AG");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    fn core_empty() -> (Core, PathBuf) {
        core("empty", "{absender}", |p| p.pdf_metadata = false)
    }

    #[tokio::test]
    async fn the_receipts_list_takes_the_corrected_values() {
        let (core, dir) = core("receipt", "{haendler} {betrag}", |p| {
            p.receipt_csv = true;
            // the metadata would add the letter's parts
            p.pdf_metadata = false;
        });
        let ids = held(
            &core,
            Some(Fields {
                date: Some((2026, 12, 12)),
                amount: Some(1850),
                shop: Some("Bäckerei Musterk0rn".into()),
                ..Fields::default()
            }),
            None,
        );
        let keys: Vec<&str> = core
            .review(None, &ids)
            .fields
            .iter()
            .map(|f| f.key)
            .collect();
        assert_eq!(keys, ["date", "amount", "shop"]);
        let v = core
            .review_set(
                None,
                &ids,
                &values(&[("shop", "Bäckerei Musterkorn"), ("amount", "7,40")]),
            )
            .unwrap();
        assert!(v.name.starts_with("Bäckerei Musterkorn 7"), "{}", v.name);
        core.save_pdf(&[(ids[0], 0)], None).await.unwrap();
        let list = std::fs::read_dir(dir.join("out"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "csv"))
            .expect("receipts list");
        let text = std::fs::read_to_string(list).unwrap();
        // the white page reads as nothing: the date as read, the corrected shop and total
        assert!(text.contains(";2026-12-12;"), "{text}");
        assert!(text.contains(";Bäckerei Musterkorn;"), "{text}");
        assert!(text.contains(";7,40;") || text.contains(";7.40;"), "{text}");
        assert!(!text.contains("Musterk0rn"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_contact_takes_the_corrected_values() {
        let (core, dir) = core("card", "Karte {nr}", |p| p.card_vcard = true);
        let card = Card {
            name: Some("Lena Beispie1".into()),
            company: Some("Musterbau GmbH".into()),
            emails: vec!["lena@beispiel.example".into()],
            phones: vec![Phone {
                kind: PhoneKind::Mobile,
                number: "0151 2345678".into(),
            }],
            ..Card::default()
        };
        let ids = held(&core, None, Some(card));
        let v = core.review(None, &ids);
        let shown: Vec<(&str, &str)> = v.fields.iter().map(|f| (f.key, f.value.as_str())).collect();
        assert_eq!(
            shown,
            [
                ("name", "Lena Beispie1"),
                ("company", "Musterbau GmbH"),
                ("email", "lena@beispiel.example"),
                ("phone", "0151 2345678")
            ]
        );
        core.review_set(
            None,
            &ids,
            &values(&[("name", "Lena Beispiel"), ("phone", "0151 7654321")]),
        )
        .unwrap();
        core.save_pdf(&[(ids[0], 0)], None).await.unwrap();
        let vcf = std::fs::read_dir(dir.join("out"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "vcf"))
            .expect("contact");
        let text = std::fs::read_to_string(vcf).unwrap();
        assert!(text.contains("FN:Lena Beispiel\r\n"), "{text}");
        assert!(text.contains("ORG:Musterbau GmbH\r\n"), "{text}");
        assert!(
            text.contains("EMAIL;TYPE=INTERNET:lena@beispiel.example"),
            "{text}"
        );
        assert!(text.contains(":0151 7654321\r\n"), "{text}");
        assert!(!text.contains("Beispie1"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reading_again_refuses_odd_languages_and_takes_pages_that_are_held() {
        let (core, dir) = core("again", "{absender}", |_| {});
        let ids = held(&core, Some(letter()), None);
        assert!(
            core.read_again(None, &[(ids[0], 0)], Some("de DE; x"), |_, _| {})
                .is_err()
        );
        assert!(
            core.read_again(None, &[(999_999, 0)], None, |_, _| {})
                .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
