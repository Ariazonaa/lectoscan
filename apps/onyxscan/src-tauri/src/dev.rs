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

/// `ONYXSCAN_FAKE_REFILL=1,2,3`: the sheet counts, comma-separated; anything else is skipped.
fn refill_counts(text: &str) -> Vec<u32> {
    text.split(',')
        .filter_map(|n| n.trim().parse().ok())
        .collect()
}

/// Starts the fake if `ONYXSCAN_FAKE` is set.
pub fn start() -> Option<(Endpoint, Dev)> {
    std::env::var_os("ONYXSCAN_FAKE")?;
    let (ep, h) = tauri::async_runtime::block_on(FakeScanner::start());
    let h = std::sync::Arc::new(h);
    h.pages(2);
    if let Ok(counts) = std::env::var("ONYXSCAN_FAKE_REFILL") {
        // a load test without the `dev_fake` command (e.g. in Windows Sandbox, no debug port):
        // after every scan the feeder holds the next of these sheet counts
        h.refill(&refill_counts(&counts));
    }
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

/// The tray menu's texts. On Windows read back from the menu Windows shows (its popup `HMENU`),
/// so a test sees what the user would see after a language switch.
pub fn tray_texts(menu: &tauri::menu::Menu<tauri::Wry>) -> Result<Vec<String>, String> {
    #[cfg(windows)]
    {
        use tauri::menu::ContextMenu;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetMenuItemCount, GetMenuStringW, HMENU, MF_BYPOSITION,
        };
        let hmenu = HMENU(menu.hpopupmenu().map_err(|e| e.to_string())? as _);
        // SAFETY: `hmenu` is the live popup menu of `menu`, which outlives this call; the
        // buffer is a valid slice whose length is passed along.
        let count = unsafe { GetMenuItemCount(Some(hmenu)) };
        let mut texts = Vec::new();
        for i in 0..u32::try_from(count).map_err(|_| "no menu".to_owned())? {
            let mut buf = [0u16; 256];
            // SAFETY: as above.
            let len = unsafe { GetMenuStringW(hmenu, i, Some(&mut buf), MF_BYPOSITION) };
            let len = usize::try_from(len).unwrap_or(0).min(buf.len());
            texts.push(String::from_utf16_lossy(&buf[..len]));
        }
        Ok(texts)
    }
    #[cfg(not(windows))]
    {
        menu.items()
            .map_err(|e| e.to_string())?
            .iter()
            .filter_map(|i| i.as_menuitem().map(|m| m.text().map_err(|e| e.to_string())))
            .collect()
    }
}

/// `ONYXSCAN_FAKE_OCR_MISSING=<tag>,<tag>`: languages the settings report as without text
/// recognition (only with the test scanner on), so the hint can be seen on any machine.
pub fn ocr_missing() -> Option<Vec<onyxscan_app::core::MissingOcrLanguage>> {
    std::env::var_os("ONYXSCAN_FAKE")?;
    let tags = std::env::var("ONYXSCAN_FAKE_OCR_MISSING").ok()?;
    Some(
        tags.split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| onyxscan_app::core::MissingOcrLanguage {
                tag: t.to_owned(),
                name: format!("Test ({t})"),
            })
            .collect(),
    )
}

/// With the test scanner on, PDF passwords stay in memory: a test build never writes into the
/// system's credential store. `ONYXSCAN_FAKE_KEYRING_BROKEN=1`: the store is not reachable (as
/// on Linux without a Secret Service), to see the messages.
pub fn secret_store() -> Option<std::sync::Arc<dyn onyxscan_app::secrets::SecretStore>> {
    use onyxscan_app::secrets::MemoryStore;
    std::env::var_os("ONYXSCAN_FAKE")?;
    Some(
        if std::env::var_os("ONYXSCAN_FAKE_KEYRING_BROKEN").is_some() {
            std::sync::Arc::new(MemoryStore::broken("test: no credential store"))
        } else {
            std::sync::Arc::new(MemoryStore::default())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::refill_counts;

    #[test]
    fn refill_counts_skip_what_is_no_number() {
        assert_eq!(refill_counts("1,2, 3,x,,5"), [1, 2, 3, 5]);
        assert!(refill_counts("").is_empty());
    }
}
