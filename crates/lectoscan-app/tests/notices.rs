//! THIRD_PARTY_NOTICES.md is generated from about.hbs. Credits written only into the generated
//! file are lost when the release workflow regenerates it, so every credit before the crate list of the
//! file has to be in the template too.

use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(name: &str) -> String {
    std::fs::read_to_string(root().join(name))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .replace('\r', "")
}

#[test]
fn every_credit_in_the_notices_is_in_the_template() {
    let notices = read("THIRD_PARTY_NOTICES.md");
    let template = read("about.hbs");
    let credits: Vec<&str> = notices
        .lines()
        .take_while(|l| *l != "## Rust crates")
        .filter(|l| l.starts_with("- **"))
        .collect();
    assert!(
        !credits.is_empty(),
        "no credits found before the crate list of THIRD_PARTY_NOTICES.md"
    );
    let missing: Vec<&&str> = credits.iter().filter(|l| !template.contains(**l)).collect();
    assert!(
        missing.is_empty(),
        "credits only in THIRD_PARTY_NOTICES.md, add them to about.hbs: {missing:#?}"
    );
}
