//! Software centres and the AppImage catalog show our own description and picture from the
//! AppStream file in the Linux packages.

use std::path::Path;

const FILE: &str = "packaging/linux/com.lectoscan.Lectoscan.metainfo.xml";

fn read(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn every_linux_package_brings_the_description() {
    let conf: serde_json::Value =
        serde_json::from_str(&read("apps/lectoscan/src-tauri/tauri.conf.json")).unwrap();
    for package in ["deb", "rpm", "appimage"] {
        let files = &conf["bundle"]["linux"][package]["files"];
        assert_eq!(
            files["/usr/share/metainfo/com.lectoscan.Lectoscan.metainfo.xml"],
            format!("../../../{FILE}"),
            "{package}"
        );
    }
    // the bundler names the desktop file after the product
    let desktop = format!("{}.desktop", conf["productName"].as_str().unwrap());
    let launchable = format!("<launchable type=\"desktop-id\">{desktop}</launchable>");
    assert!(read(FILE).contains(&launchable));
}

#[test]
fn its_picture_is_in_the_repository() {
    let text = read(FILE);
    let address = "https://raw.githubusercontent.com/Ariazonaa/lectoscan/main/";
    let (_, rest) = text.split_once(&format!("<image>{address}")).unwrap();
    let (picture, _) = rest.split_once("</image>").unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(root.join(picture).is_file(), "{picture}");
}
