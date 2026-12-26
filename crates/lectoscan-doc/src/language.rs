//! Which language a page is written in, told by its commonest words: a stack of letters may hold
//! one in French among the German ones, which its own recogniser reads best (see
//! [`crate::ocr::read_text`]).

/// A language: its two-letter code, Tesseract's code and common short words. Words with accents
/// are rare here on purpose: a recogniser of another language loses the accents first.
type Known = (&'static str, &'static str, &'static [&'static str]);

const KNOWN: [Known; 9] = [
    (
        "de",
        "deu",
        &[
            "der", "die", "das", "und", "ist", "nicht", "mit", "den", "von", "für", "auf", "ein",
            "eine", "einen", "dem", "des", "sie", "wir", "ihre", "ihr", "im", "zu", "zum", "zur",
            "bei", "oder", "auch", "sich", "werden", "wird", "bitte", "nach", "bis",
        ],
    ),
    (
        "en",
        "eng",
        &[
            "the", "and", "of", "to", "is", "for", "with", "you", "your", "that", "this", "are",
            "be", "on", "or", "we", "our", "by", "from", "not", "have", "has", "will", "it", "as",
            "at", "please",
        ],
    ),
    (
        "fr",
        "fra",
        &[
            "le", "la", "les", "des", "et", "est", "une", "un", "du", "de", "vous", "votre",
            "nous", "notre", "pour", "dans", "que", "qui", "sur", "avec", "par", "au", "aux", "ce",
            "cette", "vos", "pas", "sont", "en",
        ],
    ),
    (
        "es",
        "spa",
        &[
            "el", "la", "los", "las", "de", "del", "que", "en", "un", "una", "por", "para", "con",
            "su", "sus", "se", "es", "al", "como", "no", "lo", "le", "este", "esta", "usted",
        ],
    ),
    (
        "it",
        "ita",
        &[
            "il", "la", "di", "che", "del", "della", "un", "una", "per", "con", "non", "le", "gli",
            "dei", "delle", "al", "alla", "si", "da", "nel", "sono", "questo", "questa", "in",
            "suo", "ed",
        ],
    ),
    (
        "pt",
        "por",
        &[
            "de", "da", "do", "das", "dos", "que", "em", "um", "uma", "para", "com", "os", "as",
            "por", "se", "na", "no", "ao", "seu", "sua", "pelo", "pela", "ou", "mais",
        ],
    ),
    (
        "nl",
        "nld",
        &[
            "de", "het", "een", "en", "van", "is", "dat", "niet", "met", "voor", "op", "aan", "te",
            "zijn", "wij", "uw", "ons", "onze", "bij", "wordt", "naar", "ook", "dit", "deze", "om",
        ],
    ),
    (
        "pl",
        "pol",
        &[
            "na", "do", "nie", "jest", "oraz", "dla", "od", "przez", "ze", "lub", "za", "po",
            "jak", "o", "w", "z", "i", "tym", "tego", "jego", "przy", "pod", "roku",
        ],
    ),
    (
        "sv",
        "swe",
        &[
            "och", "att", "det", "som", "en", "av", "till", "den", "med", "ett", "har", "inte",
            "om", "vi", "du", "ditt", "din", "eller", "vid", "ska", "kan", "detta", "er",
        ],
    ),
];

/// Common in Danish or Norwegian and not in Swedish, which shares most of its words with them.
const NOT_SWEDISH: [&str; 9] = [
    "og", "ikke", "af", "ved", "skal", "jeg", "et", "deres", "fra",
];

/// Fewer common words than this say nothing: an address, a receipt, a table.
const MIN_HITS: usize = 8;

/// `a` and `b` name the same language: `fr-CA`, `fr` and Tesseract's `fra`.
pub(crate) fn same(a: &str, b: &str) -> bool {
    let short = |tag: &str| {
        let main = tag.split(['-', '_']).next().unwrap_or(tag).to_lowercase();
        KNOWN
            .iter()
            .find(|(_, long, _)| *long == main)
            .map_or(main, |(two, ..)| (*two).to_owned())
    };
    short(a) == short(b)
}

/// Whether the language of `tag` is one told apart here.
pub(crate) fn known(tag: &str) -> bool {
    KNOWN.iter().any(|k| same(k.0, tag))
}

/// Whether `words`, mostly in `lang`, are partly in one of the languages `used` as well: words
/// that are common there and not in `lang`.
pub(crate) fn mixed<'a>(words: impl Iterator<Item = &'a str>, lang: &str, used: &[String]) -> bool {
    let of = |tag: &str| KNOWN.iter().find(|k| same(k.0, tag)).map(|k| k.2);
    let Some(main) = of(lang) else { return false };
    let used: Vec<_> = used.iter().filter_map(|u| of(u)).collect();
    let (mut own, mut other) = (0, 0);
    for w in words {
        let w = w
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if main.contains(&w.as_str()) {
            own += 1;
        } else if used.iter().any(|u| u.contains(&w.as_str())) {
            other += 1;
        }
    }
    other >= MIN_HITS / 2 && other * 6 >= own
}

/// The language of `words` as its two-letter code. `None` unless it is plain: enough common
/// words, more than one word in six, and half as many again as any other language has.
pub(crate) fn of<'a>(words: impl Iterator<Item = &'a str>) -> Option<&'static str> {
    let mut hits = [0; KNOWN.len()];
    let (mut all, mut not_swedish) = (0, 0);
    for w in words {
        let w = w
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        if w.is_empty() || !w.chars().all(char::is_alphabetic) {
            continue;
        }
        all += 1;
        not_swedish += usize::from(NOT_SWEDISH.contains(&w.as_str()));
        for (n, (_, _, common)) in KNOWN.iter().enumerate() {
            hits[n] += usize::from(common.contains(&w.as_str()));
        }
    }
    let best = (0..KNOWN.len()).max_by_key(|n| hits[*n])?;
    let next = (0..KNOWN.len())
        .filter(|n| *n != best)
        .map(|n| hits[n])
        .max()?;
    let plain = hits[best] >= MIN_HITS && hits[best] * 6 >= all && hits[best] * 2 >= next * 3;
    let lang = KNOWN[best].0;
    (plain && !(lang == "sv" && not_swedish >= 2)).then_some(lang)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(text: &str) -> Option<&'static str> {
        of(text.split_whitespace())
    }

    #[test]
    fn letters_are_told_apart() {
        for (lang, text) in [
            (
                "de",
                "Sehr geehrte Damen und Herren, wir bestätigen den Eingang Ihrer Zahlung und \
                 senden Ihnen die Rechnung für den Monat Mai. Bitte prüfen Sie, ob die Angaben \
                 auf der Rückseite stimmen, und melden Sie sich bis zum Ende des Monats bei uns.",
            ),
            (
                "en",
                "Dear customer, thank you for your order. We have received the payment and will \
                 send the goods to your address by the end of the week. Please keep this letter \
                 with your records and contact us if any of the details are not correct.",
            ),
            (
                "fr",
                "Madame, Monsieur, nous vous remercions pour votre commande. Le montant de la \
                 facture est à payer dans les trente jours. Vous trouverez les conditions sur \
                 notre site et une copie de votre contrat avec cette lettre.",
            ),
            (
                "es",
                "Estimado cliente, le enviamos la factura del mes de mayo. El importe se cargará \
                 en su cuenta en los próximos días. Para cualquier duda puede llamar al número \
                 que aparece en la carta o escribir a la dirección de correo de su oficina.",
            ),
            (
                "it",
                "Gentile cliente, la ringraziamo per il suo ordine. La fattura del mese di maggio \
                 è allegata alla presente. Il pagamento non è ancora stato ricevuto e la preghiamo \
                 di versare la somma entro la fine del mese con il bollettino della banca.",
            ),
            (
                "pt",
                "Caro cliente, enviamos a fatura do mês de maio. O valor da compra será cobrado na \
                 sua conta em dez dias. Para mais informações sobre os serviços da empresa, ligue \
                 para o número que está no verso ou escreva para o endereço do seu balcão.",
            ),
            (
                "nl",
                "Geachte heer, wij hebben uw betaling van mei nog niet ontvangen. Het bedrag op de \
                 rekening is te voldoen voor het einde van de maand. Neem contact met ons op als \
                 dit niet klopt, dan zoeken wij het voor u uit.",
            ),
            (
                "pl",
                "Szanowni Państwo, dziękujemy za wpłatę za maj. Faktura jest do pobrania na stronie \
                 oraz w biurze. W razie pytań prosimy o kontakt z nami do końca miesiąca. Umowa nie \
                 ulega zmianie i jest ważna od pierwszego dnia roku.",
            ),
            (
                "sv",
                "Hej, vi har fått din betalning och skickar det du har beställt till den adress som \
                 finns i avtalet. Om det är något som inte stämmer kan du ringa oss eller skriva \
                 ett brev med ditt nummer.",
            ),
        ] {
            assert_eq!(told(text), Some(lang), "{text}");
        }
    }

    #[test]
    fn languages_close_to_another_are_not_taken_for_it() {
        for text in [
            "Hej, vi har modtaget din betaling og sender det, du har bestilt, til den adresse som \
             står i aftalen. Hvis der er noget som ikke stemmer, kan du ringe til os eller skrive \
             et brev med dit nummer.",
            "Hei, vi har mottatt betalingen din og sender det du har bestilt til den adressen som \
             står i avtalen. Hvis det er noe som ikke stemmer, kan du ringe oss eller skrive et \
             brev med ditt nummer.",
        ] {
            let lang = told(text);
            assert!(lang != Some("sv"), "{lang:?}: {text}");
        }
    }

    #[test]
    fn a_page_partly_in_the_language_used_is_mixed() {
        let french = "Madame, Monsieur, nous vous remercions pour votre commande. Le montant de la \
                      facture est à payer dans les trente jours. Vous trouverez les conditions sur \
                      notre site et une copie de votre contrat avec cette lettre.";
        let german = " Bitte prüfen Sie die Angaben und melden Sie sich bei uns, wenn sie nicht \
                      stimmen.";
        let used = ["de-DE".to_owned()];
        assert!(!mixed(french.split_whitespace(), "fr", &used));
        let both = french.to_owned() + german;
        assert!(mixed(both.split_whitespace(), "fr", &used));
    }

    #[test]
    fn too_little_text_or_a_mix_says_nothing() {
        assert_eq!(told(""), None);
        assert_eq!(told("Summe EUR 18,50 Karte 18,50 Bon 0815 Kasse 2"), None);
        assert_eq!(told("Rue de la Paix 12, 75002 Paris"), None);
        let both = "Bitte lesen Sie die Anleitung und bewahren Sie sie mit dem Gerät auf. Please \
                    read the manual and keep it with the device for you and your family.";
        assert_eq!(told(both), None);
    }

    #[test]
    fn tags_and_tesseract_codes_name_the_same_language() {
        assert!(same("fr-CA", "fra") && same("fr", "fr-FR") && same("deu", "de"));
        assert!(same("rus", "rus") && same("tr-TR", "tr"));
        assert!(!same("fr", "de-DE") && !same("fil", "fi"));
        assert!(known("deu") && !known("nb-NO") && !known("ca-ES"));
    }
}
