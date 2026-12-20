//! ScanSnap Home for macOS: which programs count as its own. No test makes an app bundle:
//! macOS could hand it to Gatekeeper and show a dialog. Ending a program is tried in the
//! module's own test on the system's `sleep`.

use std::path::{Path, PathBuf};

use lectoscan_app::scansnap_home::{MAC_BUNDLE, in_mac_bundle, parse_ps};

#[test]
fn programs_inside_the_bundle_count() {
    let apps = Path::new("/Applications");
    for inside in [
        "/Applications/ScanSnap Home.app/Contents/MacOS/ScanSnap Home",
        "/Applications/ScanSnap Home/ScanSnap Home.app/Contents/MacOS/ScanSnap Home",
        "/Applications/ScanSnap Home.app/Contents/Library/LoginItems/Helper.app/Contents/MacOS/Helper",
    ] {
        assert!(in_mac_bundle(Path::new(inside), apps), "{inside}");
    }
    for outside in [
        "/Applications/ScanSnap Home.app",
        "/Applications/ScanSnap Home 2.app/Contents/MacOS/ScanSnap Home",
        "/Applications/Lectoscan.app/Contents/MacOS/lectoscan-app",
        "/Users/x/Applications/ScanSnap Home.app/Contents/MacOS/ScanSnap Home",
        "/usr/libexec/logd",
    ] {
        assert!(!in_mac_bundle(Path::new(outside), apps), "{outside}");
    }
    assert_eq!(MAC_BUNDLE, "ScanSnap Home.app");
}

#[test]
fn ps_lines_give_pid_and_program() {
    let out = "    1 /sbin/launchd\n  412 /Applications/ScanSnap Home.app/Contents/MacOS/ScanSnap Home\n\
               77 (kernel_task)\n  bad line\n";
    assert_eq!(
        parse_ps(out),
        [
            (1, PathBuf::from("/sbin/launchd")),
            (
                412,
                PathBuf::from("/Applications/ScanSnap Home.app/Contents/MacOS/ScanSnap Home")
            ),
        ]
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_standard_folder_is_applications() {
    assert_eq!(
        lectoscan_app::scansnap_home::default_dir(),
        Path::new("/Applications")
    );
}
