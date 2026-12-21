//! The keyboard shortcut that starts a scan from anywhere, also with the window hidden (desktop
//! app, see [`crate::settings::Settings::scan_hotkey`]).
//!
//! A shortcut is written `Ctrl+Alt+S`: the modifiers in the order Ctrl, Alt, Shift, Win, then one
//! key. Keys: the letters, the digits, F1 to F24, the number pad's digits and a few named keys
//! (the names of the web's `KeyboardEvent.code`, which the shortcut plugin understands too). It
//! needs Ctrl, Alt or Win, so that ordinary typing never starts a scan; only F13 to F24, which no
//! keyboard program uses for typing, may stand alone or with Shift.

/// The shortcut offered until another is chosen.
pub const DEFAULT: &str = "Ctrl+Alt+S";

/// Named keys besides letters, digits and F-keys.
const NAMED: &[&str] = &[
    "Space",
    "Insert",
    "Delete",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "Pause",
];

/// The modifiers in their written order, each with the spellings accepted for it. On a Mac `Win`
/// is the Command key and `Alt` the Option key (the windows show them as ⌘ and ⌥).
const MODIFIERS: [(&str, &[&str]); 4] = [
    ("Ctrl", &["ctrl", "control", "strg", "⌃"]),
    ("Alt", &["alt", "option", "opt", "⌥"]),
    ("Shift", &["shift", "umschalt", "⇧"]),
    (
        "Win",
        &["win", "super", "meta", "windows", "cmd", "command", "⌘"],
    ),
];

/// The key's written name, if it is one a shortcut may use.
fn key_name(key: &str) -> Option<String> {
    let k = key.trim();
    let upper = k.to_ascii_uppercase();
    if upper.len() == 1 && upper.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Some(upper);
    }
    if let Some(n) = upper.strip_prefix('F')
        && !n.starts_with('0')
        && n.chars().all(|c| c.is_ascii_digit())
        && n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n))
    {
        return Some(format!("F{n}"));
    }
    if let Some(d) = upper.strip_prefix("NUMPAD")
        && d.len() == 1
        && d.chars().all(|c| c.is_ascii_digit())
    {
        return Some(format!("Numpad{d}"));
    }
    NAMED
        .iter()
        .find(|n| n.eq_ignore_ascii_case(k))
        .map(|n| (*n).to_owned())
}

/// Whether `key` (as written by [`key_name`]) is F13 to F24.
fn is_spare_f_key(key: &str) -> bool {
    key.strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (13..=24).contains(&n))
}

/// The shortcut in its written form (see the module documentation), or `None` when it is not one
/// a scan may start with: no key, two keys, an unknown key or modifier, a modifier twice, or no
/// Ctrl, Alt or Win (except F13 to F24).
pub fn normalize(text: &str) -> Option<String> {
    let mut mods = [false; 4];
    let mut key = None;
    for token in text.split('+') {
        let token = token.trim();
        if token.is_empty() {
            return None;
        }
        let lower = token.to_ascii_lowercase();
        if let Some(i) = MODIFIERS
            .iter()
            .position(|(_, names)| names.contains(&lower.as_str()))
        {
            if mods[i] || key.is_some() {
                // twice, or after the key
                return None;
            }
            mods[i] = true;
            continue;
        }
        if key.is_some() {
            return None;
        }
        key = Some(key_name(token)?);
    }
    let key = key?;
    let [ctrl, alt, _, win] = mods;
    if !(ctrl || alt || win || is_spare_f_key(&key)) {
        return None;
    }
    let mut parts: Vec<&str> = MODIFIERS
        .iter()
        .zip(mods)
        .filter(|(_, on)| *on)
        .map(|((name, _), _)| *name)
        .collect();
    parts.push(&key);
    Some(parts.join("+"))
}

/// The written shortcut as the shortcut plugin reads it (`Win` is its `Super`).
pub fn plugin_form(written: &str) -> String {
    written
        .split('+')
        .map(|p| if p == "Win" { "Super" } else { p })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_written_as_it_is() {
        assert_eq!(normalize(DEFAULT).as_deref(), Some(DEFAULT));
    }

    #[test]
    fn modifiers_are_put_in_order_and_spelled_one_way() {
        assert_eq!(normalize("alt+ctrl+s").as_deref(), Some("Ctrl+Alt+S"));
        assert_eq!(
            normalize(" Strg + Umschalt + F5 ").as_deref(),
            Some("Ctrl+Shift+F5")
        );
        assert_eq!(normalize("Super+Shift+7").as_deref(), Some("Shift+Win+7"));
        assert_eq!(
            normalize("Control+Alt+pageup").as_deref(),
            Some("Ctrl+Alt+PageUp")
        );
        assert_eq!(
            normalize("Ctrl+Alt+numpad3").as_deref(),
            Some("Ctrl+Alt+Numpad3")
        );
        // the Mac's names and symbols
        assert_eq!(normalize("Cmd+Option+S").as_deref(), Some("Alt+Win+S"));
        assert_eq!(
            normalize("⌃+⌥+⇧+⌘+K").as_deref(),
            Some("Ctrl+Alt+Shift+Win+K")
        );
    }

    #[test]
    fn plain_typing_never_starts_a_scan() {
        for t in ["S", "Shift+S", "Shift+5", "F5", "Shift+F1", "Space"] {
            assert_eq!(normalize(t), None, "{t}");
        }
        // keys no keyboard types with
        assert_eq!(normalize("F13").as_deref(), Some("F13"));
        assert_eq!(normalize("Shift+F24").as_deref(), Some("Shift+F24"));
    }

    #[test]
    fn broken_shortcuts_are_refused() {
        for t in [
            "",
            "Ctrl+",
            "Ctrl+Alt",
            "Ctrl+Ctrl+S",
            "Ctrl+S+Alt",
            "Ctrl+S+T",
            "Ctrl+Hyper+S",
            "Ctrl+F25",
            "Ctrl+F0",
            "Ctrl+F05",
            "Ctrl+Enter",
            "Ctrl+Numpad10",
            "Ctrl+ß",
        ] {
            assert_eq!(normalize(t), None, "{t:?}");
        }
    }

    #[test]
    fn win_is_super_for_the_plugin() {
        assert_eq!(plugin_form("Ctrl+Win+S"), "Ctrl+Super+S");
        assert_eq!(plugin_form("Ctrl+Alt+S"), "Ctrl+Alt+S");
    }
}
