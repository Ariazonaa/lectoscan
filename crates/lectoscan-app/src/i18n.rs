//! The app's texts in German, English, French, Spanish and Italian.
//!
//! One JSON file per language in `locales/` (`de.json`, `en.json`, ...) holds every text the user
//! sees, Rust messages and window texts alike: a flat object of dotted keys grouped by area
//! (`status.not_found`, `settings.updates.title`). Placeholders are written `{name}` and filled
//! by [`tf`]. A key missing in a language falls back to English, then German, then the key
//! itself, so a half-finished translation still shows something readable.
//!
//! A text that reads differently on one system has a variant for it: `<key>.mac` (macOS) or
//! `<key>.linux`, next to the base key, which is the Windows text and the fallback (see
//! [`PLATFORM`]). Lookups and the windows' texts take the variant of this system first.
//!
//! The active language is global: set once at start from the settings (`auto` follows the
//! system, see [`detect`]) and again when the user changes it.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use serde_json::{Map, Value};

/// A language the app speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    /// German.
    De,
    /// English.
    En,
    /// French.
    Fr,
    /// Spanish.
    Es,
    /// Italian.
    It,
}

impl Lang {
    /// Every language, German first.
    pub const ALL: [Lang; 5] = [Lang::De, Lang::En, Lang::Fr, Lang::Es, Lang::It];

    /// The language code (`de`, `en`, ...), also used for `<html lang>`.
    pub fn code(self) -> &'static str {
        match self {
            Lang::De => "de",
            Lang::En => "en",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::It => "it",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Lang::De => include_str!("../locales/de.json"),
            Lang::En => include_str!("../locales/en.json"),
            Lang::Fr => include_str!("../locales/fr.json"),
            Lang::Es => include_str!("../locales/es.json"),
            Lang::It => include_str!("../locales/it.json"),
        }
    }

    /// Whether amounts have a comma before the cents (`18,50`).
    pub fn decimal_comma(self) -> bool {
        self != Lang::En
    }
}

/// German until the app sets the language.
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Makes `lang` the active language.
pub fn set_language(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::SeqCst);
}

/// The active language.
pub fn language() -> Lang {
    let nr = usize::from(CURRENT.load(Ordering::SeqCst));
    Lang::ALL.get(nr).copied().unwrap_or(Lang::De)
}

/// The texts of one language file as written (empty if the file is broken; a test checks them).
pub fn table(lang: Lang) -> &'static Map<String, Value> {
    static TABLES: OnceLock<HashMap<Lang, Map<String, Value>>> = OnceLock::new();
    let tables = TABLES.get_or_init(|| {
        Lang::ALL
            .iter()
            .map(|&l| {
                let map = match serde_json::from_str(l.file()) {
                    Ok(Value::Object(m)) => m,
                    _ => Map::new(),
                };
                (l, map)
            })
            .collect()
    });
    &tables[&lang]
}

/// The suffixes of the per-system variants of a text (see the module documentation).
pub const VARIANTS: [&str; 2] = ["mac", "linux"];

/// This system's variant suffix: `mac` on macOS, `linux` on Linux, `None` on Windows (whose
/// texts are the base keys).
pub const PLATFORM: Option<&str> = if cfg!(target_os = "macos") {
    Some("mac")
} else if cfg!(target_os = "linux") {
    Some("linux")
} else {
    None
};

/// The text for `key` in `lang`: English if `lang` lacks it, then German, then the key itself;
/// in each language this system's variant first.
pub fn text(lang: Lang, key: &str) -> String {
    text_in(&[table(lang), table(Lang::En), table(Lang::De)], key)
}

/// The text for `key` from the first of `tables` that has it (this system's variant first),
/// else the key itself.
pub fn text_in(tables: &[&Map<String, Value>], key: &str) -> String {
    text_on(tables, key, PLATFORM)
}

/// Like [`text_in`] for the system with the variant suffix `platform` (`None`: Windows).
pub fn text_on(tables: &[&Map<String, Value>], key: &str, platform: Option<&str>) -> String {
    let variant = platform.map(|p| format!("{key}.{p}"));
    tables
        .iter()
        .find_map(|t| {
            variant
                .as_ref()
                .and_then(|v| t.get(v))
                .or_else(|| t.get(key))
                .and_then(Value::as_str)
        })
        .unwrap_or(key)
        .to_owned()
}

/// Whether `key` is a per-system variant (`….mac`, `….linux`); its base key is the rest.
pub fn variant_base(key: &str) -> Option<&str> {
    VARIANTS
        .iter()
        .find_map(|v| key.strip_suffix(v).and_then(|k| k.strip_suffix('.')))
}

/// Like [`text`], with the `{name}` placeholders filled from `args`.
pub fn text_f(lang: Lang, key: &str, args: &[(&str, &str)]) -> String {
    fill(&text(lang, key), args)
}

/// The text for `key` in the active language.
pub fn t(key: &str) -> String {
    text(language(), key)
}

/// The text for `key` in the active language with its placeholders filled, e.g.
/// `tf("update.available", &[("version", "0.2.0")])`.
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    text_f(language(), key, args)
}

/// Replaces each `{name}` in `template` whose name is in `args`, in one pass (a value that
/// contains braces stays as it is). Unknown placeholders are left alone.
pub fn fill(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let value = after.find('}').and_then(|close| {
            let name = &after[..close];
            args.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v, close))
        });
        match value {
            Some((v, close)) => {
                out.push_str(v);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Every text of `lang` for the windows, with the fallbacks of [`text`] already applied and
/// this system's variants in place of their base keys (the variants themselves left out).
pub fn strings(lang: Lang) -> Map<String, Value> {
    strings_on(lang, PLATFORM)
}

/// Like [`strings`] for the system with the variant suffix `platform` (`None`: Windows).
pub fn strings_on(lang: Lang, platform: Option<&str>) -> Map<String, Value> {
    let tables = [table(lang), table(Lang::En), table(Lang::De)];
    let mut keys: Vec<&String> = tables.iter().flat_map(|t| t.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|k| variant_base(k).is_none())
        .map(|k| (k.clone(), Value::String(text_on(&tables, k, platform))))
        .collect()
}

/// The language a system locale such as `de-DE`, `de_AT.UTF-8` or `en-US` asks for: German for
/// any German locale, the same for the other languages of the app, English for everything else (and when the locale
/// is unknown).
pub fn from_locale(locale: Option<&str>) -> Lang {
    let Some(l) = locale else { return Lang::En };
    let l = l.trim().to_ascii_lowercase();
    let primary = l.split(['-', '_', '.', '@']).next().unwrap_or("");
    match primary {
        "de" => Lang::De,
        "fr" => Lang::Fr,
        "es" => Lang::Es,
        "it" => Lang::It,
        _ => Lang::En,
    }
}

/// The system's language (see [`from_locale`]).
pub fn detect() -> Lang {
    from_locale(sys_locale::get_locale().as_deref())
}
