//! The website's model list (`site/models.json`) and the support table in README.md name the same
//! models with the same status, so the two cannot drift apart; the sitemap lists every page.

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

/// The status of a table row: its status cell's first word, lower case ("**Supported** (tested
/// on the device)" gives supported, "Planned; very similar protocol" gives planned).
fn status_in(cell: &str) -> String {
    cell.trim_start_matches(|c: char| !c.is_ascii_alphabetic())
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// Model -> status from the table below "## Supported scanners" in README.md.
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
        assert_eq!(cells.len(), 2, "README table row with two cells: {row}");
        let status = status_in(cells[1]);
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

/// Model -> status from site/models.json, checking the shape of every entry.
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
        assert!(
            STATUSES.contains(&status.as_str()),
            "{model}: status \"{status}\" is not one of {STATUSES:?}"
        );
        assert_eq!(
            models_in(&model),
            std::slice::from_ref(&model),
            "model name \"{model}\""
        );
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

#[test]
fn every_site_page_is_in_the_sitemap_with_its_canonical_address() {
    const BASE: &str = "https://ariazonaa.github.io/onyxscan/";
    let sitemap = read("site/sitemap.xml");
    let mut pages: Vec<String> = std::fs::read_dir(repo().join("site"))
        .expect("site/")
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".html"))
        .collect();
    pages.sort();
    assert!(pages.contains(&"index.html".to_string()), "site/index.html");
    for page in &pages {
        let url = if page == "index.html" {
            BASE.to_string()
        } else {
            format!("{BASE}{page}")
        };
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
fn readme_table_parsing() {
    let readme = "# X\n\n## Supported scanners\n\n| Model | Status |\n| --- | --- |\n\
        | ScanSnap iX1600 | **Supported** (tested) |\n\
        | ScanSnap iX1300, iX500 | Planned; need captures |\n\
        | USB-only models (iX1400, S1300i, SV600) | Later, with a USB transport |\n\nMore text\n";
    let table = readme_table(readme);
    let expect: BTreeMap<String, String> = [
        ("iX1600", "supported"),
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
