//! The website's model list (`site/models.json`) and the support table in README.md name the same
//! models with the same status, so the two cannot drift apart; the sitemap lists every page, and
//! the German pages in `site/de/` and their English originals point to each other.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

const STATUSES: [&str; 3] = ["supported", "planned", "later"];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Model names in a table cell: every word that starts with a letter and contains a digit
/// ("ScanSnap iX1300, iX500" gives iX1300 and iX500; "USB-only models (S1300i, SV600)" gives
/// S1300i and SV600).
fn models_in(cell: &str) -> Vec<String> {
    cell.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| {
            w.starts_with(|c: char| c.is_ascii_alphabetic())
                && w.contains(|c: char| c.is_ascii_digit())
        })
        .map(str::to_string)
        .collect()
}

/// The status of a table row: its status cell's first word, lower case ("Supported" gives
/// supported, "Later, with a USB transport" gives later).
fn status_in(cell: &str) -> String {
    cell.trim_start_matches(|c: char| !c.is_ascii_alphabetic())
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// Model -> status from the table below "## Supported scanners" in README.md: the support cell's
/// first word, and for supported models "/tested" or "/untested" from the last cell ("Yes" or
/// "Not yet, ...").
fn readme_table(readme: &str) -> BTreeMap<String, String> {
    let section = readme
        .split("\n## Supported scanners")
        .nth(1)
        .expect("README.md has a section \"## Supported scanners\"");
    let rows: Vec<&str> = section
        .lines()
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .collect();
    assert!(rows.len() > 2, "no table under \"## Supported scanners\"");
    let mut out = BTreeMap::new();
    // header and separator rows first
    for row in &rows[2..] {
        let cells: Vec<&str> = row.trim().trim_matches('|').split('|').collect();
        assert_eq!(cells.len(), 3, "README table row with three cells: {row}");
        let mut status = status_in(cells[1]);
        let tested = cells[2].trim();
        if status == "supported" {
            status += if tested == "Yes" || tested.starts_with("Yes, ") {
                "/tested"
            } else if tested.starts_with("Not yet") {
                "/untested"
            } else {
                panic!("README: tested cell is \"Yes\" or \"Not yet, ...\": {row}")
            };
        } else {
            assert!(
                tested.is_empty(),
                "README: tested cell of a model that is not supported: {row}"
            );
        }
        let models = models_in(cells[0]);
        assert!(
            !models.is_empty(),
            "README table row without a model: {row}"
        );
        for model in models {
            let before = out.insert(model.clone(), status.clone());
            assert!(before.is_none(), "{model} appears twice in README's table");
        }
    }
    out
}

/// Model -> status from site/models.json (as in `readme_table`), checking the shape of every entry.
fn site_models(json: &str) -> BTreeMap<String, String> {
    let list: Value = serde_json::from_str(json).expect("site/models.json is valid JSON");
    let list = list.as_array().expect("site/models.json is a list");
    let mut out = BTreeMap::new();
    for entry in list {
        let field = |name: &str| {
            entry[name]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| panic!("models.json entry without \"{name}\": {entry}"))
                .to_string()
        };
        let model = field("model");
        let status = field("status");
        field("dialect");
        field("note");
        // optional: a supported model nobody tried on a real device yet says so
        if let Some(t) = entry.get("tested") {
            assert!(
                t.is_boolean() && status == "supported",
                "{model}: \"tested\" is a yes or no, for supported models only"
            );
        }
        assert!(
            STATUSES.contains(&status.as_str()),
            "{model}: status \"{status}\" is not one of {STATUSES:?}"
        );
        assert_eq!(
            models_in(&model),
            std::slice::from_ref(&model),
            "model name \"{model}\""
        );
        let status = match (
            status.as_str(),
            entry.get("tested").and_then(Value::as_bool),
        ) {
            ("supported", Some(false)) => "supported/untested".to_string(),
            ("supported", _) => "supported/tested".to_string(),
            _ => status,
        };
        let before = out.insert(model.clone(), status);
        assert!(
            before.is_none(),
            "{model} appears twice in site/models.json"
        );
    }
    out
}

#[test]
fn readme_and_site_list_the_same_models_with_the_same_status() {
    let readme = readme_table(&read("README.md"));
    let site = site_models(&read("site/models.json"));
    for (model, status) in &readme {
        match site.get(model) {
            Some(s) => assert_eq!(
                s, status,
                "{model}: README says \"{status}\", site/models.json says \"{s}\""
            ),
            None => panic!("{model} is in README's table but not in site/models.json"),
        }
    }
    for model in site.keys() {
        assert!(
            readme.contains_key(model),
            "{model} is in site/models.json but not in README's table"
        );
    }
}

/// The pages in `site/` and `site/de/`, with their path below `site/`.
fn site_pages() -> Vec<String> {
    let mut pages = Vec::new();
    for dir in ["", "de/"] {
        for entry in std::fs::read_dir(repo().join("site").join(dir)).expect(dir) {
            let name = entry.expect(dir).file_name().to_string_lossy().into_owned();
            if name.ends_with(".html") {
                pages.push(format!("{dir}{name}"));
            }
        }
    }
    pages.sort();
    assert!(pages.contains(&"index.html".to_string()), "site/index.html");
    pages
}

/// The public address of a page: `index.html` is the folder's own address.
fn address(page: &str) -> String {
    format!(
        "https://lectoscan.com/{}",
        page.strip_suffix("index.html").unwrap_or(page)
    )
}

#[test]
fn every_site_page_is_in_the_sitemap_with_its_canonical_address() {
    let sitemap = read("site/sitemap.xml");
    let mut pages = site_pages();
    // the 404 page is not indexed (noindex) and so not in the sitemap
    pages.retain(|n| n != "404.html");
    for page in &pages {
        let url = address(page);
        assert!(
            sitemap.contains(&format!("<loc>{url}</loc>")),
            "site/sitemap.xml lacks {url}"
        );
        let html = read(&format!("site/{page}"));
        assert!(
            html.contains(&format!("<link rel=\"canonical\" href=\"{url}\">")),
            "site/{page}: canonical link to {url}"
        );
    }
    assert_eq!(
        sitemap.matches("<loc>").count(),
        pages.len(),
        "site/sitemap.xml lists a page that does not exist"
    );
}

#[test]
fn german_pages_and_their_english_originals_point_to_each_other() {
    let pages = site_pages();
    assert!(pages.contains(&"de/index.html".to_string()), "site/de/");
    for page in &pages {
        let html = read(&format!("site/{page}"));
        let english = page.strip_prefix("de/").unwrap_or(page);
        let lang = if english == page { "en" } else { "de" };
        assert!(
            html.contains(&format!("<html lang=\"{lang}\">")),
            "site/{page}: lang=\"{lang}\""
        );
        let german = format!("de/{english}");
        let expect: Vec<String> = if pages.contains(&german) {
            assert!(
                pages.iter().any(|p| p == english),
                "site/{page} has no English original"
            );
            [("en", english), ("de", &german), ("x-default", english)]
                .iter()
                .map(|(l, p)| {
                    let url = address(p);
                    format!("<link rel=\"alternate\" hreflang=\"{l}\" href=\"{url}\">")
                })
                .collect()
        } else {
            Vec::new()
        };
        let found: Vec<&str> = html
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("<link rel=\"alternate\""))
            .collect();
        assert_eq!(found, expect, "site/{page}: hreflang links");
    }
}

/// The `media/...` files a page names (`src="media/demo.mp4"`, below `de/` with `../`); `tools/site/assemble.sh` copies
/// them from `docs/media`.
fn media_in(html: &str) -> Vec<String> {
    html.split("src=\"")
        .skip(1)
        .filter_map(|rest| {
            rest.strip_prefix("../")
                .unwrap_or(rest)
                .strip_prefix("media/")
        })
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_string)
        .collect()
}

#[test]
fn site_media_exist_and_the_pages_may_play_them() {
    let mut shown = 0;
    for page in &site_pages() {
        let html = read(&format!("site/{page}"));
        for file in media_in(&html) {
            shown += 1;
            assert!(
                repo().join("docs/media").join(&file).is_file(),
                "site/{page} shows media/{file}, which is not in docs/media"
            );
        }
        // default-src 'none' blocks a video unless media-src allows it
        if html.contains("<video") {
            assert!(
                html.contains("media-src 'self'"),
                "site/{page} has a video, but its Content-Security-Policy lacks media-src 'self'"
            );
        }
    }
    assert!(shown > 0, "no page shows the demo from docs/media");
    let readme = read("README.md");
    let in_readme: Vec<&str> = readme
        .split("docs/media/")
        .skip(1)
        .filter_map(|rest| {
            rest.split(|c: char| c == ')' || c == '"' || c.is_whitespace())
                .next()
        })
        .collect();
    assert!(
        !in_readme.is_empty(),
        "README.md shows no demo from docs/media"
    );
    for file in in_readme {
        assert!(
            repo().join("docs/media").join(file).is_file(),
            "README.md shows docs/media/{file}, which does not exist"
        );
    }
}

#[test]
fn media_names_in_a_page() {
    let html = r#"<video><source src="media/demo.mp4" type="video/mp4"><img src="media/demo.webp" alt=""></video><img src="x.png"><source src="../media/de.mp4">"#;
    assert_eq!(media_in(html), ["demo.mp4", "demo.webp", "de.mp4"]);
}

#[test]
fn readme_table_parsing() {
    let readme = "# X\n\n## Supported scanners\n\n| Model | Support | Tested |\n| --- | --- | --- |\n\
        | ScanSnap iX1600 | Supported | Yes |\n\
        | ScanSnap iX2500 | Supported | Not yet, [reports welcome](x) |\n\
        | ScanSnap iX1300, iX500 | Planned; need captures | |\n\
        | USB-only models (iX1400, S1300i, SV600) | Later, with a USB transport | |\n\nMore text\n";
    let table = readme_table(readme);
    let expect: BTreeMap<String, String> = [
        ("iX1600", "supported/tested"),
        ("iX2500", "supported/untested"),
        ("iX1300", "planned"),
        ("iX500", "planned"),
        ("iX1400", "later"),
        ("S1300i", "later"),
        ("SV600", "later"),
    ]
    .into_iter()
    .map(|(m, s)| (m.to_string(), s.to_string()))
    .collect();
    assert_eq!(table, expect);
}

#[test]
#[should_panic(expected = "status")]
fn unknown_status_in_models_json_is_refused() {
    site_models(r#"[{"model": "iX1600", "status": "works", "dialect": "ssNR", "note": "x"}]"#);
}
