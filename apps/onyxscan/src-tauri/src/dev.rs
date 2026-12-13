//! Built-in test scanner (cargo feature `fake`): with `ONYXSCAN_FAKE=1` the app talks to an
//! in-process fake instead of the iX1600. `ONYXSCAN_FAKE_IMAGES` names a folder of JPEGs
//! delivered as pages. The window can steer it through the `dev_fake` command.

use std::path::{Path, PathBuf};

use onyxscan_net::Endpoint;
use onyxscan_net::fake::{FakeHandle, FakeScanner};

/// The fake, kept for the `dev_fake` command.
pub struct Dev(pub std::sync::Arc<FakeHandle>);

fn load_images(dir: &Path) -> Option<(Vec<Vec<u8>>, u32, u32)> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")))
        .collect();
    files.sort();
    let images: Vec<Vec<u8>> = files.iter().filter_map(|p| std::fs::read(p).ok()).collect();
    let (w, h) = onyxscan_proto::image::jpeg_size(images.first()?)?;
    Some((images, w, h))
}

/// `ONYXSCAN_FAKE_SSHOME_DIR`: folder whose programs count as ScanSnap Home (only with the
/// test scanner on), so ending it can be tried on a harmless dummy program.
pub fn scansnap_home_dir() -> Option<PathBuf> {
    std::env::var_os("ONYXSCAN_FAKE")?;
    std::env::var_os("ONYXSCAN_FAKE_SSHOME_DIR").map(PathBuf::from)
}

/// `ONYXSCAN_FAKE_SSHOME_PROFILES`: a ScanSnap Home profile file (`PfuSsHome.xml`) the import
/// reads instead of the installed ScanSnap Home's (only with the test scanner on).
pub fn scansnap_profiles_file() -> Option<PathBuf> {
    std::env::var_os("ONYXSCAN_FAKE")?;
    std::env::var_os("ONYXSCAN_FAKE_SSHOME_PROFILES").map(PathBuf::from)
}

fn own_host() -> Result<String, String> {
    let path = onyxscan_app::core::AppDirs::standard()
        .base
        .join("identity.json");
    Ok(onyxscan_net::Identity::load(path)
        .map_err(|e| e.to_string())?
        .host_id_hex())
}

/// Starts the fake if `ONYXSCAN_FAKE` is set.
pub fn start() -> Option<(Endpoint, Dev)> {
    std::env::var_os("ONYXSCAN_FAKE")?;
    let (ep, h) = tauri::async_runtime::block_on(FakeScanner::start());
    let h = std::sync::Arc::new(h);
    h.pages(2);
    if let Some(dir) = std::env::var_os("ONYXSCAN_FAKE_IMAGES")
        && let Some((images, w, hgt)) = load_images(Path::new(&dir))
    {
        h.images(images, w, hgt);
    }
    // like a scanner where another PC is the selected user
    h.initial_list(serde_json::json!({
        "conn_user": {"select": {"id": "aaaaaaaaaaaaaaaa", "kind": 1},
            "users": [{"app_ver": 1, "host_id": "aaaaaaaaaaaaaaaa", "name": "ANDERER-PC"}]},
        "profiles": [{"prof_id": "p1", "prof_name": "Dokument", "user_id": "ua",
            "disp_order": 1, "scan_info": [{"color_mode": "auto"}]}],
        "version": 3}));
    if std::env::var_os("ONYXSCAN_FAKE_PAIRED").is_none() {
        h.not_selected();
    }
    if std::env::var_os("ONYXSCAN_FAKE_AUTOSELECT").is_some() {
        // plays the person at the scanner: 3 s after Onyxscan appears in the user list,
        // it gets picked on the panel
        let h2 = std::sync::Arc::clone(&h);
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let list = h2.list();
                let me = list["conn_user"]["users"].as_array().and_then(|u| {
                    u.iter()
                        .find(|x| x["name"] == "Onyxscan")
                        .and_then(|x| x["host_id"].as_str().map(str::to_owned))
                });
                if let Some(host) = me {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                    h2.set_selected(&host);
                    break;
                }
            }
        });
    }
    Some((ep, Dev(h)))
}

/// Steers the fake: `pages n`, `button`, `jam k` (the k-th next sheet jams), `slow ms` (each
/// sheet is fed only after this long), `drop k` (the connection drops while the k-th next sheet
/// is read), `select <host id>`, `deselect`, `busy` / `free` (registration refused as with
/// ScanSnap Home, or accepted again), `noprofile` (Onyxscan selected, its profile list empty).
/// The app notices `busy` and `noprofile` at its next connect (e.g. `test_connection`).
pub fn command(dev: &Dev, action: &str, n: u32, text: &str) -> Result<(), String> {
    let h = &dev.0;
    match action {
        "pages" => h.pages(n),
        "button" => h.button_after(std::time::Duration::ZERO),
        "jam" => h.jam_after(n),
        "slow" => h.feed_delay(std::time::Duration::from_millis(u64::from(n))),
        "drop" => h.drop_connection_after(n),
        "select" => {
            let host = if text.is_empty() {
                own_host()?
            } else {
                text.to_owned()
            };
            h.set_selected(&host);
        }
        "deselect" => h.not_selected(),
        "busy" => h.reject_registration(),
        "free" => h.accept_registration(),
        "noprofile" => {
            h.set_selected(&own_host()?);
            h.set_profiles(serde_json::json!([]));
        }
        other => return Err(format!("unknown action: {other}")),
    }
    Ok(())
}
