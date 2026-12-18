//! What a business card says: name, company, job title, phone numbers, e-mail addresses,
//! website and address, from the recognised lines of its sides; and the same as a vCard 3.0.
//!
//! E-mail addresses, websites and phone numbers are found by their form, phone numbers sorted by
//! their label ("Mobil", "Fax", "T") or, without one, by a German mobile prefix. The name is the
//! most prominent line of two to four capitalised words that is not a company, a job or contact
//! data, and best one whose words appear in an e-mail address. The company comes from a legal
//! form or an institution's name, else from the domain of the website or e-mail address.

use crate::fields;
use crate::ocr::TextLine;
use crate::textrows::{Row, split_rows};

/// What kind of phone number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhoneKind {
    /// Office or unlabelled landline.
    Work,
    Mobile,
    Fax,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phone {
    pub kind: PhoneKind,
    /// As printed (`0123 456789-21`, `+49 151 23456789`).
    pub number: String,
}

/// A postal address; what is missing stays empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Address {
    pub street: Option<String>,
    pub postcode: Option<String>,
    pub city: Option<String>,
    /// A US state or similar.
    pub region: Option<String>,
    pub country: Option<String>,
}

/// What was found on a business card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Card {
    pub name: Option<String>,
    pub company: Option<String>,
    pub title: Option<String>,
    pub phones: Vec<Phone>,
    pub emails: Vec<String>,
    pub websites: Vec<String>,
    pub address: Option<Address>,
}

impl Card {
    /// Whether nothing to reach the person by was found (no name, e-mail address or phone).
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.emails.is_empty() && self.phones.is_empty()
    }
}

/// The card on `pages` (its sides' recognised lines, boxes in pixels of the upright side): what
/// both sides say, the front first.
pub fn read(pages: &[Vec<TextLine>]) -> Card {
    let refs: Vec<&[TextLine]> = pages.iter().map(Vec::as_slice).collect();
    let rows = split_rows(&refs);
    let mut card = Card::default();
    let mut address = Address::default();
    // rows with contact data or an address: never a name, title or company of their own
    let mut contact = vec![false; rows.len()];
    for (i, row) in rows.iter().enumerate() {
        for w in &row.words {
            if let Some(e) = email(w) {
                contact[i] = true;
                if !card.emails.iter().any(|o| o.eq_ignore_ascii_case(&e)) {
                    card.emails.push(e);
                }
            } else if let Some(u) = website(w) {
                contact[i] = true;
                if !card.websites.iter().any(|o| o.eq_ignore_ascii_case(&u)) {
                    card.websites.push(u);
                }
            }
        }
        let addr = is_address_row(row);
        for p in phones(&row.words, addr) {
            contact[i] = true;
            let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
            if !card
                .phones
                .iter()
                .any(|o| digits(&o.number) == digits(&p.number))
            {
                card.phones.push(p);
            }
        }
        if addr {
            contact[i] = true;
            take_address(&row.words, &mut address);
        } else if COUNTRIES.contains(&row.text().to_lowercase().as_str()) {
            contact[i] = true;
            address.country.get_or_insert_with(|| row.text());
        }
        if row
            .words
            .iter()
            .all(|w| phone_label(w).is_some() || is_contact_label(w))
        {
            contact[i] = true;
        }
    }
    if address != Address::default() {
        card.address = Some(address);
    }
    card.company = company(&rows, &card);
    let name = name(&rows, &contact, &card);
    card.title = title(&rows, &contact, name, &card);
    card.name = name.map(|i| rows[i].text());
    card
}

// ---- contact data ------------------------------------------------------------------------------

/// Labels that stand before an e-mail address or website.
fn is_contact_label(w: &str) -> bool {
    matches!(
        fields::bare(w).to_lowercase().as_str(),
        "e-mail" | "email" | "mail" | "e" | "web" | "www" | "internet" | "url" | "website"
    )
}

/// `w` without the punctuation that surrounds an address in text.
fn unwrap(w: &str) -> &str {
    w.trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')' | '<' | '>' | '[' | ']' | '"'))
        .trim_end_matches('.')
}

/// Top-level domains a website without `www.` or `http` may end in.
const TLDS: &[&str] = &[
    "de", "com", "net", "org", "eu", "at", "ch", "info", "biz", "io", "uk", "fr", "it", "nl", "be",
    "lu", "dk", "se", "no", "pl", "es", "us", "app", "dev", "shop", "online", "example",
];

/// An e-mail address in `w`, also with a label glued on (`E-Mail:lena@…`).
fn email(w: &str) -> Option<String> {
    let t = unwrap(w);
    let t = t
        .get(..7)
        .filter(|p| p.eq_ignore_ascii_case("mailto:"))
        .map_or(t, |_| &t[7..]);
    let at = t.find('@')?;
    let start = t[..at].rfind(':').map_or(0, |i| i + 1);
    let t = &t[start..];
    let (local, domain) = t.split_once('@')?;
    let local_ok = !local.is_empty()
        && local
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-' | '\''));
    (local_ok && host(domain)).then(|| t.to_owned())
}

/// A host name: two or more labels of letters, digits and hyphens, the last of letters only.
fn host(h: &str) -> bool {
    let labels: Vec<&str> = h.split('.').collect();
    labels.len() >= 2
        && labels
            .iter()
            .all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-'))
        && labels
            .last()
            .is_some_and(|t| t.len() >= 2 && t.chars().all(char::is_alphabetic))
}

/// A website in `w`: `www.…`, `http(s)://…`, or a host name ending in a known domain.
fn website(w: &str) -> Option<String> {
    if w.contains('@') {
        return None;
    }
    let mut t = unwrap(w);
    // a label glued on: "Web:www.musterwerke.example"
    if let Some(i) = t.find(':')
        && !t[i..].starts_with("://")
    {
        t = &t[i + 1..];
    }
    let lower = t.to_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    let explicit = rest.is_some() || lower.starts_with("www.");
    let rest = rest.unwrap_or(&lower);
    let h = rest.split('/').next().unwrap_or("");
    if !host(h) {
        return None;
    }
    let tld = h.rsplit('.').next().unwrap_or("");
    (explicit || TLDS.contains(&tld)).then(|| t.to_owned())
}

/// The kind a phone label names (`Tel.`, `Mobil:`, `F`).
fn phone_label(w: &str) -> Option<PhoneKind> {
    let l = w.trim_end_matches([':', '.', ',']).to_lowercase();
    match l.as_str() {
        "tel" | "telefon" | "phone" | "fon" | "t" | "office" | "büro" | "buero" | "direkt"
        | "durchwahl" | "festnetz" | "ph" => Some(PhoneKind::Work),
        "mobil" | "mobile" | "handy" | "cell" | "m" | "mob" | "mobiltelefon" | "mobilfunk" => {
            Some(PhoneKind::Mobile)
        }
        "fax" | "telefax" | "f" => Some(PhoneKind::Fax),
        _ => None,
    }
}

/// A piece of a phone number: digits with `+ ( ) / - .`, or a lone separator.
fn phone_piece(w: &str) -> bool {
    w.chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '+' | '(' | ')' | '/' | '-' | '.'))
        && (w.chars().any(|c| c.is_ascii_digit()) || matches!(w, "/" | "-"))
}

/// A mobile number by its prefix: German 015x, 016x, 017x (also as +49 or 0049), British +447.
fn mobile_prefix(digits: &str) -> bool {
    let d = digits
        .strip_prefix("0049")
        .or_else(|| digits.strip_prefix("+49"))
        .map(|r| format!("0{}", r.trim_start_matches('0')))
        .unwrap_or_else(|| digits.to_owned());
    ["015", "016", "017"].iter().any(|p| d.starts_with(p)) || digits.starts_with("+447")
}

/// The phone numbers in a row's `words`. Without a label a number must start like one (`+`,
/// `0`, `(`) and the row must not be an address (house number and postcode).
fn phones(words: &[String], address: bool) -> Vec<Phone> {
    let mut out = Vec::new();
    let mut kind: Option<PhoneKind> = None;
    let mut cur: Vec<&str> = Vec::new();
    let finish = |cur: &mut Vec<&str>, kind: Option<PhoneKind>, out: &mut Vec<Phone>| {
        let number = cur
            .join(" ")
            .trim_matches(|c: char| matches!(c, '/' | '-' | '.' | ' '))
            .to_owned();
        cur.clear();
        let digits: String = number
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == '+')
            .collect();
        let count = digits.chars().filter(char::is_ascii_digit).count();
        let looks = number.starts_with(['+', '0', '(']);
        let date = number.split('.').count() == 3 && !number.contains(' ');
        if (6..=17).contains(&count) && !date && (kind.is_some() || (looks && !address)) {
            let kind = kind.unwrap_or(if mobile_prefix(&digits) {
                PhoneKind::Mobile
            } else {
                PhoneKind::Work
            });
            out.push(Phone { kind, number });
        }
    };
    for w in words {
        // "Tel.:0123 …", "T:0123"
        let split = w
            .find(|c: char| c.is_ascii_digit() || c == '+' || c == '(')
            .filter(|&i| i > 0)
            .and_then(|i| phone_label(&w[..i]).map(|k| (k, &w[i..])));
        if let Some((k, rest)) = split {
            finish(&mut cur, kind, &mut out);
            kind = Some(k);
            cur.push(rest);
            continue;
        }
        if let Some(k) = phone_label(w) {
            finish(&mut cur, kind, &mut out);
            kind = Some(k);
            continue;
        }
        if phone_piece(w) {
            cur.push(w);
        } else {
            finish(&mut cur, kind, &mut out);
            kind = None;
        }
    }
    finish(&mut cur, kind, &mut out);
    out
}

const COUNTRIES: &[&str] = &[
    "deutschland",
    "germany",
    "österreich",
    "austria",
    "schweiz",
    "switzerland",
    "united kingdom",
    "uk",
    "usa",
    "united states",
];

/// Whether a row holds a street or a postcode and town.
fn is_address_row(row: &Row) -> bool {
    fields::is_street(&row.words)
        || fields::is_postcode(&row.words)
        || fields::parts(&row.words)
            .iter()
            .any(|p| fields::is_street(p) || fields::is_postcode(p))
}

/// Fills `a` from the street, postcode and town in `words`.
fn take_address(words: &[String], a: &mut Address) {
    let mut pieces = fields::parts(words);
    pieces.push(words.to_vec());
    for p in &pieces {
        let text = p.join(" ");
        if a.street.is_none() && fields::is_street(p) && !fields::is_postcode(p) {
            a.street = Some(fields::tidy(&text));
        } else if a.postcode.is_none() && fields::is_postcode(p) {
            let first = &p[0];
            let code = first
                .trim_start_matches("D-")
                .trim_start_matches("DE-")
                .trim_start_matches("A-")
                .trim_start_matches("CH-");
            if code.len() >= 4 && code.chars().all(|c| c.is_ascii_digit()) {
                a.postcode = Some(code.to_owned());
                a.city = Some(fields::tidy(&p[1..].join(" ")));
            } else if p.len() >= 3 {
                let n = p.len();
                let (x, y) = (fields::bare(&p[n - 2]), fields::bare(&p[n - 1]));
                if x.len() == 2 && x.chars().all(|c| c.is_ascii_uppercase()) {
                    // US: town, state ZIP
                    a.region = Some(x.to_owned());
                    a.postcode = Some(y.to_owned());
                } else {
                    // British: town and postcode
                    a.postcode = Some(format!("{x} {y}"));
                }
                a.city = Some(fields::tidy(&p[..n - 2].join(" ")));
            }
        } else if a.country.is_none() && COUNTRIES.contains(&text.to_lowercase().as_str()) {
            a.country = Some(text);
        }
    }
}

// ---- name, company, title ----------------------------------------------------------------------

/// Free mail domains, which name no company.
const FREE_MAIL: &[&str] = &[
    "gmail",
    "googlemail",
    "gmx",
    "web",
    "outlook",
    "hotmail",
    "live",
    "yahoo",
    "t-online",
    "icloud",
    "me",
    "posteo",
    "mailbox",
    "aol",
    "proton",
    "protonmail",
    "freenet",
    "arcor",
];

/// The company's name in the domain of the website or a business e-mail address.
fn domain_label(card: &Card) -> Option<String> {
    let from_web = card.websites.iter().map(|w| {
        let l = w.to_lowercase();
        let l = l
            .strip_prefix("https://")
            .or_else(|| l.strip_prefix("http://"))
            .unwrap_or(&l)
            .to_owned();
        l.split('/').next().unwrap_or("").to_owned()
    });
    let from_mail = card
        .emails
        .iter()
        .filter_map(|e| e.split_once('@').map(|(_, d)| d.to_lowercase()));
    from_web
        .chain(from_mail)
        .filter_map(|h| {
            let labels: Vec<&str> = h.split('.').filter(|l| *l != "www").collect();
            let label = labels.len().checked_sub(2).map(|i| labels[i])?;
            (!FREE_MAIL.contains(&label) && label.len() >= 2).then(|| label.to_owned())
        })
        .next()
}

/// Letters only, lower case: for comparing a printed name with a domain.
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// `s` in ASCII the way e-mail addresses write it (`ä` as `ae`).
fn ascii(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            'ä' => "ae".chars().collect::<Vec<_>>(),
            'ö' => "oe".chars().collect(),
            'ü' => "ue".chars().collect(),
            'ß' => "ss".chars().collect(),
            c => c.to_lowercase().collect(),
        })
        .collect()
}

/// The company: a legal form (the front side first; with the brand line right above it when
/// that spells the domain's name: "Musterwerke" over "Mess- und Regeltechnik GmbH"), else an
/// institution, else a line spelling the domain's name, else the domain's name itself.
fn company(rows: &[Row], card: &Card) -> Option<String> {
    let label = domain_label(card).map(|l| squash(&l));
    let brand_above = |i: usize| -> Option<String> {
        let (r, l) = (&rows[i], label.as_ref()?);
        rows.iter()
            .filter(|o| {
                o.page == r.page
                    && o.bottom <= r.top + 0.3 * r.height
                    && r.top - o.bottom < 1.5 * o.height.max(r.height)
                    && o.left < r.right
                    && r.left < o.right
            })
            .max_by(|a, b| a.bottom.total_cmp(&b.bottom))
            .filter(|o| squash(&o.text()) == *l)
            .map(|o| fields::tidy(&o.text()))
    };
    for legal in [true, false] {
        for (i, row) in rows.iter().enumerate() {
            for part in fields::parts(&row.words) {
                if part
                    .iter()
                    .any(|w| email(w).is_some() || website(w).is_some())
                    || legal != part.iter().any(|w| fields::is_legal_form(w))
                {
                    continue;
                }
                if let Some(c) = fields::company(&part) {
                    return Some(match brand_above(i) {
                        Some(b) if legal && !squash(&c).starts_with(&squash(&b)) => {
                            format!("{b} {c}")
                        }
                        _ => c,
                    });
                }
            }
        }
    }
    let label = domain_label(card)?;
    let spelled = rows
        .iter()
        .find(|r| squash(&r.text()) == squash(&label))
        .map(|r| fields::tidy(&r.text()));
    spelled.or_else(|| {
        let mut cs = label.chars();
        cs.next()
            .map(|c| c.to_uppercase().chain(cs).collect::<String>())
    })
}

/// Words of job titles, whole or as the end of a longer word ("Projektleitung").
const JOB_WORDS: &[&str] = &[
    "leitung",
    "leiter",
    "leiterin",
    "führer",
    "führerin",
    "berater",
    "beraterin",
    "manager",
    "managerin",
    "ingenieur",
    "ingenieurin",
    "entwickler",
    "entwicklerin",
    "referent",
    "referentin",
    "assistent",
    "assistentin",
    "inhaber",
    "inhaberin",
    "vertrieb",
    "vorstand",
    "prokurist",
    "prokuristin",
    "architekt",
    "architektin",
    "rechtsanwalt",
    "rechtsanwältin",
    "steuerberater",
    "steuerberaterin",
    "sachbearbeiter",
    "sachbearbeiterin",
    "techniker",
    "technikerin",
    "director",
    "head",
    "engineer",
    "consultant",
    "developer",
    "designer",
    "assistant",
    "officer",
    "president",
    "founder",
    "partner",
    "specialist",
    "sales",
    "ceo",
    "cto",
    "cfo",
    "coo",
    "owner",
    "lead",
];

fn is_job(words: &[String]) -> bool {
    words.iter().any(|w| {
        let l = fields::bare(w).to_lowercase();
        JOB_WORDS
            .iter()
            .any(|j| l == *j || (j.chars().count() >= 6 && l.ends_with(j)))
    })
}

/// Academic titles before a name.
const NAME_TITLES: &[&str] = &[
    "dr.",
    "prof.",
    "dipl.-ing.",
    "dipl.-kfm.",
    "mag.",
    "ing.",
    "dr.-ing.",
    "mr",
    "mrs",
    "ms",
    "mr.",
    "mrs.",
    "ms.",
];
/// Small words inside a name ("Anna von Beispiel").
const PARTICLES: &[&str] = &[
    "von", "van", "de", "der", "den", "zu", "di", "da", "le", "la",
];

/// The row with the person's name: the most prominent short line of capitalised words, best one
/// whose words are in an e-mail address.
fn name(rows: &[Row], contact: &[bool], card: &Card) -> Option<usize> {
    let body = {
        let mut h: Vec<f32> = rows.iter().map(|r| r.height).collect();
        h.sort_by(f32::total_cmp);
        h.get(h.len() / 2).copied().unwrap_or(1.0).max(1.0)
    };
    let locals: Vec<String> = card
        .emails
        .iter()
        .filter_map(|e| e.split_once('@').map(|(l, _)| l.to_lowercase()))
        .collect();
    let company = card.company.as_deref().map(squash);
    let mut best: Option<(f32, usize)> = None;
    for (i, row) in rows.iter().enumerate() {
        if contact[i] || is_job(&row.words) {
            continue;
        }
        let core: Vec<&String> = row
            .words
            .iter()
            .filter(|w| {
                let l = w.to_lowercase();
                !NAME_TITLES.contains(&l.as_str()) && !PARTICLES.contains(&l.as_str())
            })
            .collect();
        let capitalised = core.iter().all(|w| {
            let mut cs = w.chars();
            cs.next().is_some_and(char::is_uppercase)
                && cs.all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '.'))
        });
        let squashed = squash(&row.text());
        if !(2..=4).contains(&core.len())
            || !capitalised
            || row.words.iter().any(|w| fields::is_legal_form(w))
            || company
                .as_ref()
                .is_some_and(|c| c.contains(&squashed) || squashed.contains(c.as_str()))
            || fields::company(&row.words).is_some()
        {
            continue;
        }
        let in_mail = core.iter().any(|w| {
            let a = ascii(fields::bare(w));
            a.len() >= 2 && locals.iter().any(|l| l.contains(&a))
        });
        let page_top = rows
            .iter()
            .filter(|r| r.page == row.page)
            .map(|r| r.top)
            .fold(f32::MAX, f32::min);
        let page_bottom = rows
            .iter()
            .filter(|r| r.page == row.page)
            .map(|r| r.bottom)
            .fold(f32::MIN, f32::max);
        let rel = (row.top - page_top) / (page_bottom - page_top).max(1.0);
        let score = row.height / body * 10.0
            + if row.page == 0 { 3.0 } else { 0.0 }
            + (1.0 - rel) * 3.0
            + if in_mail { 15.0 } else { 0.0 };
        if best.is_none_or(|(b, _)| score > b) {
            best = Some((score, i));
        }
    }
    best.map(|(_, i)| i)
}

/// The job title: a line with a job word (the nearest to the name), else the line right below
/// the name.
fn title(rows: &[Row], contact: &[bool], name: Option<usize>, card: &Card) -> Option<String> {
    let company = card.company.as_deref().map(squash);
    let usable = |i: usize| {
        let r = &rows[i];
        Some(i) != name
            && !contact[i]
            && fields::letters(&r.text()) >= 3
            && !r.words.iter().any(|w| fields::is_legal_form(w))
            && company.as_ref().is_none_or(|c| *c != squash(&r.text()))
    };
    let distance = |i: usize| -> f32 {
        name.map_or(rows[i].top, |n| {
            let (a, b) = (&rows[i], &rows[n]);
            (a.top - b.top).abs() + if a.page == b.page { 0.0 } else { 1e6 }
        })
    };
    let job = (0..rows.len())
        .filter(|&i| usable(i) && is_job(&rows[i].words))
        .min_by(|a, b| distance(*a).total_cmp(&distance(*b)));
    let below = name.and_then(|n| {
        let nr = &rows[n];
        (0..rows.len())
            .filter(|&i| {
                let r = &rows[i];
                usable(i)
                    && r.page == nr.page
                    && r.top >= nr.bottom - 0.3 * nr.height
                    && r.top - nr.bottom < 2.5 * nr.height
                    && r.left < nr.right
                    && nr.left < r.right
            })
            .min_by(|a, b| rows[*a].top.total_cmp(&rows[*b].top))
    });
    job.or(below).map(|i| fields::tidy(&rows[i].text()))
}

// ---- vCard -------------------------------------------------------------------------------------

/// A text value with the characters vCard gives a meaning escaped (`\`, `,`, `;`, line breaks).
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    out.push_str("\\n");
                }
            }
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// A content line folded after at most 75 octets (continuations start with a space), never
/// inside a character; ends with CRLF.
fn fold(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + 8);
    let mut used = 0;
    for c in line.chars() {
        let n = c.len_utf8();
        if used + n > 75 {
            out.push_str("\r\n ");
            used = 1;
        }
        out.push(c);
        used += n;
    }
    out.push_str("\r\n");
    out
}

/// The parts of a name for vCard's `N`: family, given, additional names, prefixes.
fn name_parts(name: &str) -> [String; 4] {
    let words: Vec<&str> = name.split_whitespace().collect();
    let prefixes: Vec<&str> = words
        .iter()
        .take_while(|w| NAME_TITLES.contains(&w.to_lowercase().as_str()))
        .copied()
        .collect();
    let rest = &words[prefixes.len()..];
    let Some((last, before)) = rest.split_last() else {
        return [
            String::new(),
            String::new(),
            String::new(),
            prefixes.join(" "),
        ];
    };
    // "von Beispiel" stays together as the family name
    let mut k = before.len();
    while k > 0 && PARTICLES.contains(&before[k - 1].to_lowercase().as_str()) {
        k -= 1;
    }
    let mut family: Vec<&str> = before[k..].to_vec();
    family.push(last);
    let given = &before[..k];
    let (first, additional) = match given.split_first() {
        Some((f, more)) => (f.to_string(), more.join(" ")),
        None => (String::new(), String::new()),
    };
    [family.join(" "), first, additional, prefixes.join(" ")]
}

impl Card {
    /// The card as a vCard 3.0 (UTF-8, CRLF line ends, long lines folded).
    pub fn to_vcard(&self) -> String {
        let mut lines = vec!["BEGIN:VCARD".to_owned(), "VERSION:3.0".to_owned()];
        let shown = self
            .name
            .clone()
            .or_else(|| self.company.clone())
            .or_else(|| self.emails.first().cloned())
            .or_else(|| self.phones.first().map(|p| p.number.clone()))
            .unwrap_or_default();
        let n = match &self.name {
            Some(name) => name_parts(name),
            None => Default::default(),
        };
        lines.push(format!(
            "N:{};{};{};{};",
            escape(&n[0]),
            escape(&n[1]),
            escape(&n[2]),
            escape(&n[3])
        ));
        lines.push(format!("FN:{}", escape(&shown)));
        if let Some(c) = &self.company {
            lines.push(format!("ORG:{}", escape(c)));
        }
        if let Some(t) = &self.title {
            lines.push(format!("TITLE:{}", escape(t)));
        }
        for p in &self.phones {
            let kind = match p.kind {
                PhoneKind::Work => "WORK,VOICE",
                PhoneKind::Mobile => "CELL,VOICE",
                PhoneKind::Fax => "WORK,FAX",
            };
            lines.push(format!("TEL;TYPE={kind}:{}", escape(&p.number)));
        }
        for e in &self.emails {
            lines.push(format!("EMAIL;TYPE=INTERNET:{}", escape(e)));
        }
        for w in &self.websites {
            let url = if w.contains("://") {
                w.clone()
            } else {
                format!("https://{w}")
            };
            lines.push(format!("URL:{}", escape(&url)));
        }
        if let Some(a) = &self.address {
            let f = |v: &Option<String>| escape(v.as_deref().unwrap_or(""));
            lines.push(format!(
                "ADR;TYPE=WORK:;;{};{};{};{};{}",
                f(&a.street),
                f(&a.city),
                f(&a.region),
                f(&a.postcode),
                f(&a.country)
            ));
        }
        lines.push("END:VCARD".to_owned());
        lines.iter().map(|l| fold(l)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textrows::lines;

    /// One side from `(height, text)` rows, one below the other.
    fn side(rows: &[(f32, &str)]) -> Vec<TextLine> {
        let mut spec = Vec::new();
        let mut y = 10.0;
        for (h, text) in rows {
            spec.push((y, *h, *text));
            y += h + 6.0;
        }
        lines(&spec)
    }

    #[test]
    fn german_card_with_both_sides() {
        let front = side(&[
            (16.0, "Musterwerke"),
            (7.0, "Mess- und Regeltechnik GmbH"),
            (14.0, "Lena Beispiel"),
            (9.0, "Projektleitung Gebäudetechnik"),
            (8.0, "Telefon 0123 456789-21"),
            (8.0, "lena.beispiel@musterwerke.example"),
            (8.0, "Beispielstraße 12 · 12345 Musterstadt"),
        ]);
        let back = side(&[
            (8.0, "Mobil +49 151 23456789"),
            (8.0, "Fax 0123 456789-99"),
            (8.0, "www.musterwerke.example"),
        ]);
        let c = read(&[front, back]);
        assert_eq!(c.name.as_deref(), Some("Lena Beispiel"));
        assert_eq!(
            c.company.as_deref(),
            Some("Musterwerke Mess- und Regeltechnik GmbH")
        );
        assert_eq!(c.title.as_deref(), Some("Projektleitung Gebäudetechnik"));
        assert_eq!(
            c.phones,
            vec![
                Phone {
                    kind: PhoneKind::Work,
                    number: "0123 456789-21".into()
                },
                Phone {
                    kind: PhoneKind::Mobile,
                    number: "+49 151 23456789".into()
                },
                Phone {
                    kind: PhoneKind::Fax,
                    number: "0123 456789-99".into()
                },
            ]
        );
        assert_eq!(c.emails, vec!["lena.beispiel@musterwerke.example"]);
        assert_eq!(c.websites, vec!["www.musterwerke.example"]);
        assert_eq!(
            c.address,
            Some(Address {
                street: Some("Beispielstraße 12".into()),
                postcode: Some("12345".into()),
                city: Some("Musterstadt".into()),
                region: None,
                country: None,
            })
        );
    }

    #[test]
    fn english_card_with_labels_and_no_legal_form() {
        let front = side(&[
            (15.0, "Dr. Sam Example"),
            (8.0, "Head of Research"),
            (8.0, "M: +44 7700 900123"),
            (8.0, "T: +44 20 7946 0000"),
            (8.0, "E: sam.example@northwind.example"),
        ]);
        let back = side(&[
            (16.0, "NORTHWIND"),
            (8.0, "1 High Street, Exampletown AB1 2CD"),
            (8.0, "United Kingdom"),
        ]);
        let c = read(&[front, back]);
        assert_eq!(c.name.as_deref(), Some("Dr. Sam Example"));
        assert_eq!(c.title.as_deref(), Some("Head of Research"));
        // no legal form: the line that spells the domain's name
        assert_eq!(c.company.as_deref(), Some("NORTHWIND"));
        assert_eq!(c.phones.len(), 2);
        assert_eq!(c.phones[0].kind, PhoneKind::Mobile);
        assert_eq!(c.phones[1].kind, PhoneKind::Work);
        assert_eq!(c.emails, vec!["sam.example@northwind.example"]);
        let a = c.address.clone().unwrap();
        assert_eq!(a.street.as_deref(), Some("1 High Street"));
        assert_eq!(a.postcode.as_deref(), Some("AB1 2CD"));
        assert_eq!(a.city.as_deref(), Some("Exampletown"));
        assert_eq!(a.country.as_deref(), Some("United Kingdom"));
        let v = c.to_vcard();
        assert!(v.contains("N:Example;Sam;;Dr.;\r\n"), "{v}");
    }

    #[test]
    fn card_with_only_mail_and_phone() {
        let c = read(&[side(&[
            (8.0, "info@beispiel-werkstatt.example"),
            (8.0, "0171 2345678"),
        ])]);
        assert_eq!(c.name, None);
        assert_eq!(c.emails, vec!["info@beispiel-werkstatt.example"]);
        assert_eq!(
            c.phones,
            vec![Phone {
                kind: PhoneKind::Mobile,
                number: "0171 2345678".into()
            }]
        );
        // the domain names the company
        assert_eq!(c.company.as_deref(), Some("Beispiel-werkstatt"));
        assert!(!c.is_empty());
        let v = c.to_vcard();
        assert!(
            v.starts_with("BEGIN:VCARD\r\nVERSION:3.0\r\nN:;;;;\r\n"),
            "{v}"
        );
        assert!(v.contains("FN:Beispiel-werkstatt\r\n"));
        assert!(v.contains("TEL;TYPE=CELL,VOICE:0171 2345678\r\n"));
        assert!(v.ends_with("END:VCARD\r\n"));
        assert!(read(&[]).is_empty());
    }

    #[test]
    fn house_numbers_and_postcodes_are_no_phones() {
        let c = read(&[side(&[
            (12.0, "Anna von Beispiel"),
            (8.0, "Beispielstraße 12 12345 Musterstadt"),
            (8.0, "anna@gmail.example"),
        ])]);
        assert!(c.phones.is_empty(), "{:?}", c.phones);
        assert_eq!(c.name.as_deref(), Some("Anna von Beispiel"));
        assert_eq!(name_parts("Anna von Beispiel")[0], "von Beispiel");
    }

    #[test]
    fn vcard_escapes_commas_semicolons_newlines_and_keeps_umlauts() {
        let c = Card {
            name: Some("Jürgen Müßig".into()),
            company: Some("Beispiel; Söhne, Partner\nGmbH".into()),
            title: Some("Leiter \\ Technik".into()),
            ..Card::default()
        };
        let v = c.to_vcard();
        assert!(v.contains("N:Müßig;Jürgen;;;\r\n"), "{v}");
        assert!(v.contains("FN:Jürgen Müßig\r\n"));
        assert!(
            v.contains("ORG:Beispiel\\; Söhne\\, Partner\\nGmbH\r\n"),
            "{v}"
        );
        assert!(v.contains("TITLE:Leiter \\\\ Technik\r\n"));
        // long lines folded inside the 75 octets, never inside a character
        let long = Card {
            title: Some("Ä".repeat(60)),
            ..Card::default()
        };
        let v = long.to_vcard();
        for line in v.split("\r\n") {
            assert!(line.len() <= 75, "{line}");
        }
        let unfolded = v.replace("\r\n ", "");
        assert!(unfolded.contains(&format!("TITLE:{}\r\n", "Ä".repeat(60))));
    }
}
