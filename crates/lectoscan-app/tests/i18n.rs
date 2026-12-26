//! The language files and their use: same keys and placeholders in every language, every key
//! used in the code exists, every key in the files is used, and the lookups behave.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use lectoscan_app::i18n::{
    self, Lang, fill, from_locale, language, set_language, strings, strings_on, table, text,
    text_f, text_in, text_on, variant_base,
};
use lectoscan_app::messages::{net_error_after_pages_in, net_error_in};
use lectoscan_net::{Error, Step};
use lectoscan_proto::scsi::parse_sense;
use lectoscan_proto::users::ListError;
use serde_json::{Map, Value, json};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The files with one of the extensions `ext` in `dir` and its subfolders.
fn files_in(dir: &str, ext: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut folders = vec![repo().join(dir)];
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder)
            .unwrap_or_else(|e| panic!("{}: {e}", folder.display()))
            .filter_map(Result::ok)
            .map(|e| e.path());
        for p in entries {
            if p.is_dir() {
                folders.push(p);
            } else if p
                .extension()
                .is_some_and(|x| ext.iter().any(|e| x.eq_ignore_ascii_case(e)))
            {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn is_key(s: &str) -> bool {
    s.contains('.')
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
}

fn ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Literal keys passed to `call` (e.g. `t(`) in `src`: the first string literal inside the
/// call, if it comes before the call's first closing parenthesis.
fn literal_args(src: &str, call: &str, quotes: &[char]) -> Vec<String> {
    let mut keys = Vec::new();
    let mut from = 0;
    while let Some(i) = src[from..].find(call) {
        let at = from + i;
        from = at + call.len();
        if src[..at].chars().next_back().is_some_and(ident) {
            continue;
        }
        let rest = &src[from..];
        let Some(q) = rest.find(quotes) else { break };
        if rest[..q].contains(')') || q > 40 {
            continue;
        }
        let quote = rest[q..].chars().next().unwrap_or('"');
        let body = &rest[q + 1..];
        if let Some(end) = body.find(quote) {
            let key = &body[..end];
            if is_key(key) {
                keys.push(key.to_owned());
            }
        }
    }
    keys
}

/// Values of `attr="…"` in `src`.
fn attr_values(src: &str, attr: &str) -> Vec<String> {
    let pat = format!("{attr}=\"");
    src.match_indices(&pat)
        .filter_map(|(i, _)| {
            let body = &src[i + pat.len()..];
            body.find('"').map(|end| body[..end].to_owned())
        })
        .collect()
}

/// Every key the code uses: `t("…")`, `tf("…"`, `text(lang, "…"`, `text_f(lang, "…"` in Rust;
/// `T('…'` and the `data-i18n` attributes in the windows.
fn used_keys() -> BTreeSet<String> {
    let mut used = BTreeSet::new();
    let rust = files_in("crates/lectoscan-app/src", &["rs"])
        .into_iter()
        .chain(files_in("apps/lectoscan/src-tauri/src", &["rs"]))
        .chain(files_in("crates/lectoscan-automation/src", &["rs"]))
        .chain(files_in("tools/lectoscan-service/src", &["rs"]));
    for f in rust {
        let src = std::fs::read_to_string(&f).unwrap();
        for call in ["t(", "tf(", "text(", "text_f("] {
            used.extend(literal_args(&src, call, &['"']));
        }
    }
    let pages = files_in("apps/lectoscan/ui", &["js", "html"])
        .into_iter()
        .chain(files_in(
            "tools/lectoscan-service/src/web/ui",
            &["js", "html"],
        ));
    for f in pages {
        let src = std::fs::read_to_string(&f).unwrap();
        used.extend(literal_args(&src, "T(", &['\'', '"']));
        for attr in [
            "data-i18n",
            "data-i18n-title",
            "data-i18n-placeholder",
            "data-i18n-aria",
        ] {
            used.extend(attr_values(&src, attr));
        }
    }
    used
}

fn keys(lang: Lang) -> BTreeSet<String> {
    table(lang).keys().cloned().collect()
}

/// The `{name}` placeholders of a text.
fn placeholders(s: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        rest = &rest[open + 1..];
        if let Some(close) = rest.find('}') {
            let name = &rest[..close];
            if !name.is_empty() && name.chars().all(ident) {
                out.insert(name.to_owned());
            }
        }
    }
    out
}

#[test]
fn every_language_file_is_a_flat_object_of_texts() {
    for lang in Lang::ALL {
        let t = table(lang);
        assert!(t.len() > 100, "{lang:?}: file broken or empty");
        for (k, v) in t {
            assert!(is_key(k), "{lang:?}: odd key {k:?}");
            let text = v
                .as_str()
                .unwrap_or_else(|| panic!("{lang:?}: {k} is no text"));
            assert!(!text.trim().is_empty(), "{lang:?}: {k} is empty");
        }
    }
}

#[test]
fn every_language_has_the_same_keys_and_placeholders() {
    let de = keys(Lang::De);
    for lang in Lang::ALL {
        let own = keys(lang);
        let missing: Vec<_> = de.difference(&own).collect();
        let extra: Vec<_> = own.difference(&de).collect();
        assert!(
            missing.is_empty(),
            "missing in {}.json: {missing:?}",
            lang.code()
        );
        assert!(extra.is_empty(), "only in {}.json: {extra:?}", lang.code());
        for k in &de {
            let a = placeholders(table(Lang::De)[k].as_str().unwrap());
            let b = placeholders(table(lang)[k].as_str().unwrap());
            assert_eq!(a, b, "{lang:?}: placeholders of {k} differ");
        }
    }
}

/// The names shown for the placeholders of a file name are ones the app fills in.
#[test]
fn the_placeholders_named_in_the_help_are_filled() {
    for lang in Lang::ALL {
        for name in ["date", "time", "nr"] {
            let word = text(lang, &format!("pattern.{name}"));
            let filled = lectoscan_app::files::file_name(
                &format!("{{{word}}} x"),
                (2026, 12, 13, 9, 5),
                Path::new("no-such-folder"),
            );
            assert!(!filled.contains('{'), "{lang:?}: {word}: {filled}");
        }
        for name in ["docdate", "sender", "type", "subject", "amount", "shop"] {
            let tag = format!("{{{}}}", text(lang, &format!("pattern.{name}")));
            assert!(
                lectoscan_app::files::uses_doc_parts(&tag),
                "{lang:?}: {tag}"
            );
        }
    }
}

#[test]
fn every_key_used_in_the_code_exists() {
    let used = used_keys();
    assert!(
        used.len() > 100,
        "the scan found too little: {}",
        used.len()
    );
    let known = keys(Lang::De);
    let missing: Vec<_> = used.difference(&known).collect();
    assert!(
        missing.is_empty(),
        "keys used but not in de.json: {missing:?}"
    );
}

#[test]
fn every_key_in_the_files_is_used() {
    let used = used_keys();
    // a per-system variant counts as used with its base key
    let unused: Vec<_> = keys(Lang::De)
        .into_iter()
        .filter(|k| !used.contains(variant_base(k).unwrap_or(k)))
        .collect();
    assert!(unused.is_empty(), "keys nobody uses: {unused:?}");
}

#[test]
fn the_windows_hold_no_german_text_of_their_own() {
    for f in files_in("apps/lectoscan/ui", &["js", "html"]) {
        let src = std::fs::read_to_string(&f).unwrap();
        for (n, line) in src.lines().enumerate() {
            assert!(
                !line.contains(['ä', 'ö', 'ü', 'Ä', 'Ö', 'Ü', 'ß', '„', '“']),
                "{}:{}: {line}",
                f.display(),
                n + 1
            );
        }
    }
}

#[test]
fn placeholders_are_filled_once_and_unknown_ones_stay() {
    assert_eq!(
        fill("Version {version} ist da.", &[("version", "0.2.0")]),
        "Version 0.2.0 ist da."
    );
    assert_eq!(
        fill("{a} und {b}", &[("b", "zwei"), ("a", "eins")]),
        "eins und zwei"
    );
    // a value with braces is not filled again; unknown names and lone braces stay
    assert_eq!(fill("{a}", &[("a", "{a}")]), "{a}");
    assert_eq!(fill("{x} {a", &[("a", "1")]), "{x} {a");
    assert_eq!(
        text_f(Lang::De, "update.available", &[("version", "0.2.0")]),
        "Lectoscan 0.2.0 ist da."
    );
    assert_eq!(
        text_f(Lang::En, "update.available", &[("version", "0.2.0")]),
        "Lectoscan 0.2.0 is available."
    );
}

#[test]
fn missing_texts_fall_back_to_english_then_german_then_the_key() {
    let map = |v: Value| -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => unreachable!(),
        }
    };
    let fr = map(json!({"a.one": "un"}));
    let en = map(json!({"a.one": "one", "a.two": "two"}));
    let de = map(json!({"a.one": "eins", "a.two": "zwei", "a.three": "drei"}));
    let chain = [&fr, &en, &de];
    assert_eq!(text_in(&chain, "a.one"), "un");
    assert_eq!(text_in(&chain, "a.two"), "two");
    assert_eq!(text_in(&chain, "a.three"), "drei");
    assert_eq!(text_in(&chain, "a.four"), "a.four");
    // the real files: an unknown key shows as itself
    assert_eq!(text(Lang::En, "no.such_key"), "no.such_key");
}

#[test]
fn the_windows_get_every_text_of_the_language() {
    for lang in Lang::ALL {
        let s = strings(lang);
        let base: Vec<&String> = table(lang)
            .keys()
            .filter(|k| variant_base(k).is_none())
            .collect();
        assert_eq!(s.len(), base.len());
        for k in base {
            assert_eq!(s[k.as_str()], text(lang, k), "{k}");
        }
    }
    assert_eq!(strings(Lang::En)["scan.start"], "Scan");
    assert_eq!(strings(Lang::De)["scan.start"], "Scannen");
}

#[test]
fn system_locales_map_to_a_language_the_app_speaks() {
    for l in ["de-DE", "de", "de_AT.UTF-8", "DE-ch", "de-LI"] {
        assert_eq!(from_locale(Some(l)), Lang::De, "{l}");
    }
    for l in ["en-US", "en", "pt-BR", "nl_NL.UTF-8", "dev", "C", ""] {
        assert_eq!(from_locale(Some(l)), Lang::En, "{l}");
    }
    for l in ["fr-FR", "fr", "fr_CA.UTF-8"] {
        assert_eq!(from_locale(Some(l)), Lang::Fr, "{l}");
    }
    for l in ["es-ES", "es", "es_MX.UTF-8", "es-419"] {
        assert_eq!(from_locale(Some(l)), Lang::Es, "{l}");
    }
    for l in ["it-IT", "it", "it_CH.UTF-8"] {
        assert_eq!(from_locale(Some(l)), Lang::It, "{l}");
    }
    assert_eq!(from_locale(None), Lang::En);
    assert_eq!(Lang::De.code(), "de");
    assert_eq!(Lang::En.code(), "en");
}

#[test]
fn the_active_language_switches() {
    // the only test here that touches the global language
    assert_eq!(language(), Lang::De, "German until set");
    set_language(Lang::En);
    assert_eq!(language(), Lang::En);
    assert_eq!(i18n::t("status.connected"), "Connected");
    assert_eq!(
        i18n::tf("pages.many", &[("n", "3")]),
        "3 pages",
        "placeholders in the active language"
    );
    for l in Lang::ALL {
        set_language(l);
        assert_eq!(language(), l);
    }
    set_language(Lang::De);
    assert_eq!(i18n::t("status.connected"), "Verbunden");
    assert_eq!(i18n::tf("pages.many", &[("n", "3")]), "3 Seiten");
}

#[test]
fn scanner_errors_read_as_before_in_german_and_plainly_in_english() {
    let de = |e: &Error| net_error_in(Lang::De, e);
    let en = |e: &Error| net_error_in(Lang::En, e);
    assert_eq!(de(&Error::FeederEmpty), "Kein Papier im Einzug");
    assert_eq!(en(&Error::FeederEmpty), "No paper in the feeder");
    assert_eq!(
        de(&Error::Timeout(Step::Connect)),
        "Zeitüberschreitung: Verbindungsaufbau"
    );
    assert_eq!(en(&Error::Timeout(Step::Connect)), "Timed out: connecting");
    assert_eq!(
        de(&Error::NotSelected),
        "Lectoscan ist am Scanner nicht ausgewählt: am Display den Benutzer „Lectoscan“ wählen"
    );
    // a paper jam: sense key 3, ASC 0x80, ASCQ 0x01
    let mut raw = [0u8; 18];
    raw[2] = 3;
    raw[12] = 0x80;
    raw[13] = 0x01;
    // stopped on the scanner's panel: ASCQ 0x20
    let mut stop = raw;
    stop[13] = 0x20;
    let stop = parse_sense(&stop).unwrap();
    assert_eq!(
        de(&Error::Scanner(stop)),
        "Am Scanner gestoppt (Sense 3/80/20)"
    );
    let jam = parse_sense(&raw).unwrap();
    assert_eq!(
        de(&Error::Scanner(jam)),
        "Papierstau: Blatt herausnehmen, dann erneut scannen (Sense 3/80/01)"
    );
    assert_eq!(
        en(&Error::Scanner(jam)),
        "Paper jam: take the sheet out, then scan again (sense 3/80/01)"
    );
    raw[13] = 0x04;
    let other = parse_sense(&raw).unwrap();
    assert_eq!(
        de(&Error::Scanner(other)),
        "Scanner meldet Fehler (Sense 3/80/04)"
    );
    // a double feed: sense key 3, ASC 0x80, ASCQ 0x07
    raw[13] = 0x07;
    let double = parse_sense(&raw).unwrap();
    assert_eq!(
        de(&Error::Scanner(double)),
        "Zwei Blätter auf einmal eingezogen: die Blätter wieder einlegen und erneut scannen (Sense 3/80/07)"
    );
    assert_eq!(
        en(&Error::Scanner(double)),
        "Two sheets were pulled in at once: put the sheets back and scan again (sense 3/80/07)"
    );
    // after some pages: they are kept, and the message says so
    assert_eq!(
        net_error_after_pages_in(Lang::En, &Error::Scanner(double)),
        "Two sheets were pulled in at once: the pages so far are kept. Put the sheets back and continue scanning (sense 3/80/07)"
    );
    assert_eq!(
        net_error_after_pages_in(Lang::De, &Error::Scanner(jam)),
        de(&Error::Scanner(jam)),
        "other errors read as before"
    );
    // a scan that stopped with a double feed after one complete sheet
    let page = lectoscan_net::Page {
        side: lectoscan_proto::Side::Front,
        sheet: 1,
        jpeg: Vec::new(),
        width: 1,
        height: 1,
    };
    assert_eq!(
        de(&Error::Partial {
            pages: vec![page],
            cause: Box::new(Error::Scanner(double)),
        }),
        "Zwei Blätter auf einmal eingezogen: die Seiten bis dahin bleiben erhalten. Die Blätter wieder einlegen und weiterscannen (Sense 3/80/07)"
    );
    // an overlap the iX1600 reports in its status after reading the sheet to the end
    let overlap = Error::Overlap { code: 0x55 };
    assert_eq!(
        de(&overlap),
        "Doppeleinzug erkannt (ein überlappendes Blatt oder zwei Blätter auf einmal): das letzte Blatt prüfen und erneut scannen (Fehlercode 55)"
    );
    assert_eq!(
        en(&overlap),
        "Double feed detected (an overlapping sheet or two sheets at once): check the last sheet and scan again (error code 55)"
    );
    let overlap_kept = "Doppeleinzug erkannt (ein überlappendes Blatt oder zwei Blätter auf einmal): alle Seiten bleiben erhalten, auch die des letzten Blatts. Das letzte Blatt prüfen und weiterscannen (Fehlercode 55)";
    assert_eq!(net_error_after_pages_in(Lang::De, &overlap), overlap_kept);
    assert_eq!(
        net_error_after_pages_in(Lang::En, &overlap),
        "Double feed detected (an overlapping sheet or two sheets at once): all pages are kept, the last sheet's too. Check the last sheet and continue scanning (error code 55)"
    );
    let page = lectoscan_net::Page {
        side: lectoscan_proto::Side::Front,
        sheet: 1,
        jpeg: Vec::new(),
        width: 1,
        height: 1,
    };
    assert_eq!(
        de(&Error::Partial {
            pages: vec![page],
            cause: Box::new(overlap),
        }),
        overlap_kept
    );
    let partial = Error::Partial {
        pages: Vec::new(),
        cause: Box::new(Error::Scanner(jam)),
    };
    assert_eq!(
        de(&partial),
        "Scan nach 0 Seiten abgebrochen: Papierstau: Blatt herausnehmen, dann erneut scannen (Sense 3/80/01)"
    );
    assert_eq!(
        de(&Error::UserList(ListError::ForeignHost)),
        "Benutzerliste unbrauchbar: Die Kennung gehört zu einem anderen Computer am Scanner; nur eine eigene Lectoscan-Kennung verwenden"
    );
    assert_eq!(
        de(&Error::UserList(ListError::Unsafe("users"))),
        "Benutzerliste unbrauchbar: Neue Liste würde bestehende Einträge ändern (users); nichts geschrieben"
    );
    assert_eq!(
        de(&Error::UserList(ListError::NotSelected)),
        "Benutzerliste unbrauchbar: Lectoscan ist am Display nicht als Benutzer ausgewählt; nichts geschrieben"
    );
    assert_eq!(
        de(&Error::Timeout(Step::ProfileReply)),
        "Zeitüberschreitung: Antwort auf die am Display gewählte Vorlage"
    );
    assert_eq!(
        de(&Error::ListRejected(0xffff_fff0)),
        "Scanner lehnt die Benutzerliste ab (Code fffffff0); mögliche Ursachen: zu viele Benutzer am Scanner, Name zu lang"
    );
    // detail from the network layer goes into the placeholder
    assert_eq!(
        en(&Error::Protocol("reply too short".into())),
        "Protocol error: reply too short"
    );
}

#[test]
fn every_system_variant_has_its_base_text_and_the_same_placeholders() {
    let mut variants = 0;
    for lang in Lang::ALL {
        for k in table(lang).keys() {
            let Some(base) = variant_base(k) else {
                continue;
            };
            variants += 1;
            let base_text = table(lang)
                .get(base)
                .and_then(|v| v.as_str())
                .unwrap_or_else(|| panic!("{lang:?}: {k} has no base key {base}"));
            assert_eq!(
                placeholders(table(lang)[k.as_str()].as_str().unwrap()),
                placeholders(base_text),
                "{lang:?}: placeholders of {k} differ from {base}"
            );
        }
    }
    assert!(variants >= 10, "{variants}");
}

#[test]
fn each_system_gets_its_own_wording() {
    let tables = [table(Lang::De)];
    let windows = text_on(&tables, "settings.start.autostart", None);
    let mac = text_on(&tables, "settings.start.autostart", Some("mac"));
    let linux = text_on(&tables, "settings.start.autostart", Some("linux"));
    assert!(windows.contains("Windows"), "{windows}");
    assert!(
        mac.contains("Menüleiste") && !mac.contains("Windows"),
        "{mac}"
    );
    assert!(!linux.contains("Windows"), "{linux}");
    // without a variant every system reads the base text
    assert_eq!(
        text_on(&tables, "scan.start", Some("mac")),
        text_on(&tables, "scan.start", None)
    );
    // the windows get the variant under the base key and no variant keys
    let mac_strings = strings_on(Lang::En, Some("mac"));
    assert_eq!(
        mac_strings["settings.start.autostart"],
        "Start at login and wait in the menu bar"
    );
    assert_eq!(mac_strings["settings.hotkey.win"], "⌘");
    assert!(!mac_strings.contains_key("settings.start.autostart.mac"));
    assert_eq!(strings_on(Lang::En, None)["settings.hotkey.win"], "Win");
    assert_eq!(
        strings_on(Lang::De, Some("linux"))["settings.hotkey.win"],
        "Super"
    );
    assert_eq!(variant_base("error.hotkey.mac"), Some("error.hotkey"));
    assert_eq!(variant_base("settings.old.package"), None);
    assert_eq!(variant_base("mac"), None);
}

#[test]
fn no_text_says_pc_where_a_mac_or_linux_computer_reads_it() {
    // "PC" only in texts that only Windows shows
    let windows_only = ["webview.missing"];
    for lang in Lang::ALL {
        for (k, v) in table(lang) {
            let v = v.as_str().unwrap();
            if windows_only.contains(&k.as_str()) {
                continue;
            }
            assert!(
                !v.split(|c: char| !c.is_alphanumeric())
                    .any(|w| w == "PC" || w == "PCs"),
                "{lang:?}: {k} says PC: {v}"
            );
        }
    }
}

/// No key twice in a language file: JSON parsing keeps only the last value of a duplicate, so a
/// text would silently get lost (0.2.0 showed "Uninstall" instead of the Onyxscan hint).
#[test]
fn no_key_appears_twice_in_a_language_file() {
    for lang in Lang::ALL.map(Lang::code) {
        let path = repo().join(format!("crates/lectoscan-app/locales/{lang}.json"));
        let text = std::fs::read_to_string(&path).unwrap();
        let mut seen = BTreeSet::new();
        let mut twice = Vec::new();
        for line in text.lines() {
            let line = line.trim_start();
            if let Some(rest) = line.strip_prefix('"')
                && let Some(end) = rest.find("\":")
            {
                let key = &rest[..end];
                if !seen.insert(key.to_string()) {
                    twice.push(key.to_string());
                }
            }
        }
        assert!(twice.is_empty(), "{lang}.json has keys twice: {twice:?}");
    }
}
