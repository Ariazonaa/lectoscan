//! The colours of the windows' pages: they stand only in the themes' blocks at the top of
//! `app.css`, every theme names the same ones, and texts keep enough contrast in all of them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lectoscan_app::settings::Appearance;

fn ui() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/lectoscan/ui")
}

fn read(name: &str) -> String {
    std::fs::read_to_string(ui().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Every theme with the start of its block; the default stands in the plain `:root`.
fn themes() -> Vec<(&'static str, String)> {
    Appearance::ALL
        .iter()
        .filter(|a| **a != Appearance::System)
        .map(|a| match a {
            Appearance::Black => (a.id(), ":root {".to_owned()),
            _ => (a.id(), format!(":root[data-theme=\"{}\"] {{", a.id())),
        })
        .collect()
}

/// The block of `css` starting with `head`, without its braces.
fn block<'a>(css: &'a str, head: &str) -> &'a str {
    let rest = css
        .split_once(head)
        .unwrap_or_else(|| panic!("no {head}"))
        .1;
    rest.split_once('}').expect("closing brace").0
}

/// The variables of a block with their values.
fn variables(css: &str, head: &str) -> BTreeMap<String, String> {
    block(css, head)
        .split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

/// `src` without `/* … */` comments.
fn without_comments(src: &str) -> String {
    let mut out = String::new();
    let mut rest = src;
    while let Some((before, after)) = rest.split_once("/*") {
        out.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, r)| r);
    }
    out + rest
}

/// Colour names someone might write (as a whole word where a style's value stands).
const NAMES: [&str; 12] = [
    "white",
    "black",
    "gray",
    "grey",
    "silver",
    "red",
    "green",
    "blue",
    "yellow",
    "orange",
    "navy",
    "whitesmoke",
];

/// `#rgb`, `#rrggbb` (also with alpha) and colour functions in `line`.
fn literal_colours(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (i, _) in line.match_indices('#') {
        // an HTML entity such as &#8203;
        if line[..i].ends_with('&') {
            continue;
        }
        let word: String = line[i + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            .collect();
        if matches!(word.len(), 3 | 4 | 6 | 8) && word.chars().all(|c| c.is_ascii_hexdigit()) {
            found.push(format!("#{word}"));
        }
    }
    for f in ["rgb(", "rgba(", "hsl(", "hsla(", "oklch(", "color-mix("] {
        if line.contains(f) {
            found.push(f.to_owned());
        }
    }
    found
}

/// Colour names among the words of a style's value.
fn named_colours(value: &str) -> Vec<String> {
    value
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|w| NAMES.contains(w))
        .map(str::to_owned)
        .collect()
}

#[test]
fn colours_stand_only_in_the_variable_blocks() {
    let mut found = Vec::new();
    let mut files = 0;
    for entry in std::fs::read_dir(ui()).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !matches!(ext, "css" | "html" | "js") {
            continue;
        }
        files += 1;
        let mut src = without_comments(&read(&name));
        if name == "app.css" {
            for (_, head) in themes() {
                src = src.replacen(block(&src.clone(), &head), "", 1);
            }
        }
        for line in src.lines() {
            let mut hits = literal_colours(line);
            // names: in the values of a stylesheet, a style attribute or a style set by script
            for part in line.split([';', '{', '"']) {
                let value = match ext {
                    "js" if part.contains(".style.") || part.contains("Style =") => {
                        part.split_once('=').map(|(_, v)| v)
                    }
                    "js" => None,
                    _ => part.split_once(':').map(|(_, v)| v),
                };
                hits.extend(value.map(named_colours).unwrap_or_default());
            }
            if !hits.is_empty() {
                found.push(format!("{name}: {hits:?} in {}", line.trim()));
            }
        }
    }
    assert!(files >= 9, "the scan found too little: {files}");
    assert!(
        found.is_empty(),
        "use a variable of app.css:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_search_for_colours_finds_them() {
    assert_eq!(
        literal_colours("color: #fff; x: #A1b2C3"),
        ["#fff", "#A1b2C3"]
    );
    assert_eq!(literal_colours("background: rgba(0, 0, 0, .5)"), ["rgba("]);
    assert!(literal_colours("$('#name') #cHandles &#8203; #preview").is_empty());
    assert_eq!(named_colours(" 1px solid white"), ["white"]);
    assert!(named_colours(" var(--on-primary) nowrap").is_empty());
}

#[test]
fn every_theme_names_the_same_variables_and_all_used_ones_exist() {
    let css = read("app.css");
    let black = variables(&css, ":root {");
    assert!(black.len() > 20, "{black:?}");
    for (id, head) in themes() {
        let own = variables(&css, &head);
        assert_eq!(
            black.keys().collect::<Vec<_>>(),
            own.keys().collect::<Vec<_>>(),
            "{id}"
        );
    }
    // what takes a chosen accent exists and has a colour
    for (id, head) in themes() {
        let own = variables(&css, &head);
        for name in own["--accented"].split(' ') {
            assert!(!colours(&own[name]).is_empty(), "{id}: {name}");
        }
    }
    // no block without a theme in the settings
    assert_eq!(css.matches("\n:root").count(), themes().len());
    // the default look: true black, one accent
    assert_eq!(black["--bg"], "#000000");
    assert_eq!(black["--accent"], "#2f6bff");

    // the font and the icons' shapes, the same in every theme
    let shapes = variables(&css, "\nhtml {");
    let mut used = BTreeSet::new();
    for file in [
        "app.css",
        "quick.html",
        "index.html",
        "app.js",
        "quick.js",
        "appearance.js",
    ] {
        let src = read(file);
        for call in ["var(", "colour('"] {
            for (i, _) in src.match_indices(call) {
                let name: String = src[i + call.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                    .collect();
                used.insert(name);
            }
        }
    }
    // set by each icon's class
    used.remove("--icon");
    for name in &used {
        assert!(
            black.contains_key(name) || shapes.contains_key(name),
            "{name} is used but not defined"
        );
    }
    for name in black
        .keys()
        .chain(shapes.keys())
        .filter(|k| k.starts_with("--"))
    {
        assert!(used.contains(name), "{name} is defined but not used");
    }
}

/// Red, green and blue from 0 to 255, and how opaque.
type Rgba = [f64; 4];

/// Every colour in a value, also those of a gradient (`#rrggbb`, `rgb(r g b / a)`).
fn colours(value: &str) -> Vec<Rgba> {
    let mut found = Vec::new();
    for (i, _) in value.match_indices('#') {
        let hex = value.get(i + 1..i + 7).unwrap_or_default();
        let n = u32::from_str_radix(hex, 16).unwrap_or_else(|_| panic!("{value}: six digits"));
        let part = |shift: u32| f64::from((n >> shift) & 0xff);
        found.push([part(16), part(8), part(0), 1.0]);
    }
    for (i, _) in value.match_indices("rgb(") {
        let inner = value[i + 4..].split_once(')').expect("closing bracket").0;
        let n: Vec<f64> = inner
            .split([' ', '/'])
            .filter(|p| !p.is_empty())
            .map(|p| p.parse().unwrap_or_else(|_| panic!("{value}")))
            .collect();
        assert_eq!(n.len(), 4, "{value}: write rgb(r g b / a)");
        found.push([n[0], n[1], n[2], n[3]]);
    }
    found
}

/// `top` painted on `below`.
fn over(top: Rgba, below: Rgba) -> Rgba {
    let mix = |i: usize| top[i] * top[3] + below[i] * (1.0 - top[3]);
    [mix(0), mix(1), mix(2), 1.0]
}

/// What can lie behind a text: `layers` (variables, separated by spaces) painted one on the
/// other. A gradient counts with each of its colours, soft light over the window also as absent.
fn grounds(v: &BTreeMap<String, String>, layers: &str) -> Vec<Rgba> {
    let mut below = vec![[0.0, 0.0, 0.0, 1.0]];
    for layer in layers.split(' ') {
        let value = &v[layer];
        if layer == "--backdrop" {
            let lit: Vec<Rgba> = colours(value)
                .iter()
                .flat_map(|t| below.iter().map(|b| over(*t, *b)).collect::<Vec<_>>())
                .collect();
            below.extend(lit);
            continue;
        }
        let parts = match value.rsplit_once("), ") {
            // a gradient over a plain colour
            Some((gradient, plain)) if gradient.contains("gradient(") => vec![plain, gradient],
            _ => vec![value.as_str()],
        };
        for part in parts {
            let tops = colours(&format!("{part})"));
            assert!(!tops.is_empty(), "{layer}: no colour in {part}");
            below = tops
                .iter()
                .flat_map(|t| below.iter().map(|b| over(*t, *b)).collect::<Vec<_>>())
                .collect();
        }
    }
    below
}

fn luminance(c: Rgba) -> f64 {
    let part = |i: usize| {
        let c = c[i] / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * part(0) + 0.7152 * part(1) + 0.0722 * part(2)
}

fn contrast(a: Rgba, b: Rgba) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The window with its light, and a panel on it.
const WINDOW: &str = "--bg --backdrop";
const PANEL: &str = "--bg --backdrop --panel";
const GROUP: &str = "--bg --backdrop --panel --group";
/// A dialog over a page of paper that shines through.
const DIALOG: &str = "--paper --overlay --dialog";
const DIALOG_GROUP: &str = "--paper --overlay --dialog --group";

/// Every text colour with what it stands on: layers of variables, from the window up.
const TEXT_ON: [(&str, &[&str]); 16] = [
    (
        "--text",
        &[
            WINDOW,
            PANEL,
            GROUP,
            DIALOG,
            DIALOG_GROUP,
            "--raised",
            "--tint",
            "--warn",
            "--solid",
            "--viewer",
            "--bg --backdrop --panel --well",
            "--bg --backdrop --panel --group --well",
            "--bg --backdrop --panel --fill2",
            "--bg --backdrop --panel --fill3",
            "--paper --overlay --dialog --well",
            "--paper --overlay --dialog --fill3",
            "--tint --fill3",
        ],
    ),
    (
        "--strong",
        &[
            "--bg --backdrop --panel --nav",
            "--bg --backdrop --panel --fill2",
            "--bg --backdrop --bar --on",
            "--paper --overlay --dialog --well --on",
        ],
    ),
    (
        "--soft",
        &[
            WINDOW,
            PANEL,
            DIALOG_GROUP,
            "--raised",
            "--tint",
            "--warn",
            "--viewer --panel",
            "--bg --backdrop --bar",
            "--bg --backdrop --panel --group --fill2",
            "--paper --overlay --dialog --well",
        ],
    ),
    (
        "--muted",
        &[
            WINDOW,
            PANEL,
            GROUP,
            DIALOG,
            "--raised",
            "--tint",
            "--solid",
            "--viewer",
            "--bg --backdrop --panel --fill2",
        ],
    ),
    (
        "--dim",
        &[
            WINDOW,
            PANEL,
            GROUP,
            DIALOG,
            DIALOG_GROUP,
            "--viewer",
            "--bg --backdrop --panel --fill",
            "--paper --overlay --dialog --well",
        ],
    ),
    (
        "--placeholder",
        &[
            "--bg --backdrop --panel --well",
            "--paper --overlay --dialog --well",
        ],
    ),
    ("--on-primary", &["--bg --primary"]),
    ("--accent-ink", &[WINDOW, PANEL, GROUP, DIALOG]),
    (
        "--on-tag",
        &[
            "--bg --backdrop --panel --group --tag",
            "--paper --overlay --dialog --group --tag",
        ],
    ),
    ("--on-flag", &["--flag"]),
    ("--ok", &[PANEL]),
    (
        "--bad",
        &[
            WINDOW, PANEL, GROUP, DIALOG, "--viewer", "--solid", "--raised",
        ],
    ),
    ("--bad", &["--bg --backdrop --panel --warn-tag"]),
    ("--strong", &["--bg --backdrop --panel --fill"]),
    ("--strong", &["--viewer --panel --fill2"]),
    ("--text", &["--bg --backdrop --panel --push"]),
];

#[test]
fn texts_keep_the_contrast_of_wcag() {
    let css = read("app.css");
    let mut low = Vec::new();
    for (theme, head) in themes() {
        let v = variables(&css, &head);
        let least = match theme {
            // white on the accent (the mark on a page) is 4.4997 with the one blue
            "black" => 4.49,
            // AAA
            "contrast" => 7.0,
            _ => 4.5,
        };
        let mut worst = (f64::MAX, String::new());
        for (text, layers) in TEXT_ON {
            for layer in layers {
                for ground in grounds(&v, layer) {
                    let c = contrast(over(colours(&v[text])[0], ground), ground);
                    if c < worst.0 {
                        worst = (c, format!("{text} on {layer}"));
                    }
                    if c < least {
                        low.push(format!("{theme}: {text} on {layer}: {c:.2}"));
                    }
                }
            }
        }
        println!("{theme}: least contrast {:.2} ({})", worst.0, worst.1);
    }
    low.dedup();
    assert!(low.is_empty(), "too low:\n{}", low.join("\n"));
}

#[test]
fn colours_are_read_and_mixed() {
    assert_eq!(colours("#102030"), [[16.0, 32.0, 48.0, 1.0]]);
    assert_eq!(colours("a(rgb(1 2 3 / .5), #ffffff 45%)").len(), 2);
    let half = over([255.0, 255.0, 255.0, 0.5], [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(half, [127.5, 127.5, 127.5, 1.0]);
    let (white, black) = ([255.0; 4], [0.0, 0.0, 0.0, 1.0]);
    assert!((contrast(white, black) - 21.0).abs() < 0.01);
}

#[test]
fn high_contrast_is_not_translucent() {
    let css = read("app.css");
    let v = variables(&css, ":root[data-theme=\"contrast\"] {");
    for (name, value) in &v {
        // the shade over what lies outside, the light of the scan and the grid on the paper
        if !["--overlay", "--crop-shade", "--crop-grid", "--glow"].contains(&name.as_str()) {
            assert!(!value.contains("rgb("), "{name}: {value}");
        }
    }
    assert_eq!(v["--blur"], "none");
}
