//! Built-in test scanner (cargo feature `fake`): with `LECTOSCAN_FAKE=1` the app talks to an
//! in-process fake instead of the iX1600 (`LECTOSCAN_FAKE_MODEL=ix1500`: it plays an iX1500,
//! `ix2500`: an iX2500 with its HTTPS API and a test certificate; the "touch panel" approves the
//! pairing after two seconds, `LECTOSCAN_FAKE_APPROVAL=deny` denies it; `ix1300`: an iX1300 in
//! the newer `VENS` layout, `LECTOSCAN_FAKE_NO_HOST_ID=1` as one never set up with ScanSnap Home;
//! `ix500` and `ix100`: the older `VENS` layout, `LECTOSCAN_FAKE_PASSWORD` sets another Wi-Fi
//! password than the factory one).
//! `LECTOSCAN_FAKE_IMAGES` names a folder of JPEGs delivered as pages. The window can steer it
//! through the `dev_fake` command.

use std::path::{Path, PathBuf};

use lectoscan_net::Endpoint;
use lectoscan_net::fake::{FakeHandle, FakeModel, FakeScanner};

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
    let (w, h) = lectoscan_proto::image::jpeg_size(images.first()?)?;
    Some((images, w, h))
}

/// `LECTOSCAN_FAKE_SSHOME_DIR`: folder whose programs count as ScanSnap Home (only with the
/// test scanner on), so ending it can be tried on a harmless dummy program.
pub fn scansnap_home_dir() -> Option<PathBuf> {
    std::env::var_os("LECTOSCAN_FAKE")?;
    std::env::var_os("LECTOSCAN_FAKE_SSHOME_DIR").map(PathBuf::from)
}

/// `LECTOSCAN_FAKE_SSHOME_PROFILES`: a ScanSnap Home profile file (`PfuSsHome.xml`) the import
/// reads instead of the installed ScanSnap Home's (only with the test scanner on).
pub fn scansnap_profiles_file() -> Option<PathBuf> {
    std::env::var_os("LECTOSCAN_FAKE")?;
    std::env::var_os("LECTOSCAN_FAKE_SSHOME_PROFILES").map(PathBuf::from)
}

fn own_host() -> Result<String, String> {
    let path = lectoscan_app::core::AppDirs::standard()
        .base
        .join("identity.json");
    Ok(lectoscan_net::Identity::load(path)
        .map_err(|e| e.to_string())?
        .host_id_hex())
}

/// The iX2500 `local_id` of this computer's identity, upper-case hex.
fn own_local_id() -> Option<String> {
    let path = lectoscan_app::core::AppDirs::standard()
        .base
        .join("identity.json");
    let id = lectoscan_net::Identity::load(path).ok()?;
    Some(lectoscan_proto::ix2500::upper_hex(
        &lectoscan_net::ix2500::local_id(&id),
    ))
}

/// `LECTOSCAN_FAKE_REFILL=1,2,3`: the sheet counts, comma-separated; anything else is skipped.
fn refill_counts(text: &str) -> Vec<u32> {
    text.split(',')
        .filter_map(|n| n.trim().parse().ok())
        .collect()
}

/// With the test scanner on, AirScan stays on this computer: it listens on 127.0.0.1 only and
/// announces nothing, so neither the network nor the firewall hears of a test.
pub fn keep_airscan_here(cfg: &mut lectoscan_escl::Config) {
    if std::env::var_os("LECTOSCAN_FAKE").is_some() {
        cfg.bind = Some(std::net::Ipv4Addr::LOCALHOST.into());
        cfg.announce = false;
    }
}

/// Starts the fake if `LECTOSCAN_FAKE` is set.
pub fn start() -> Option<(Endpoint, Dev)> {
    std::env::var_os("LECTOSCAN_FAKE")?;
    let (ep, h) = tauri::async_runtime::block_on(FakeScanner::start());
    let h = std::sync::Arc::new(h);
    let model = std::env::var("LECTOSCAN_FAKE_MODEL").unwrap_or_default();
    if model.eq_ignore_ascii_case("ix1500") {
        h.model(FakeModel::Ix1500);
    }
    for (name, m) in [("ix500", FakeModel::Ix500), ("ix100", FakeModel::Ix100)] {
        if model.eq_ignore_ascii_case(name) {
            h.model(m);
            if let Ok(pw) = std::env::var("LECTOSCAN_FAKE_PASSWORD") {
                // a password changed in ScanSnap Home: the setup has to ask for it
                h.ix500_password(Some(&pw));
            }
        }
    }
    if model.eq_ignore_ascii_case("ix1300") {
        h.model(FakeModel::Ix1300);
        if std::env::var_os("LECTOSCAN_FAKE_NO_HOST_ID").is_some() {
            h.ix1300_host_id(None);
        }
    }
    let ix2500 = model.eq_ignore_ascii_case("ix2500");
    if ix2500 {
        h.model(FakeModel::Ix2500);
        h.ix2500_approval(
            if std::env::var("LECTOSCAN_FAKE_APPROVAL")
                .is_ok_and(|a| a.eq_ignore_ascii_case("deny"))
            {
                lectoscan_net::fake::FakeApproval::Deny
            } else {
                lectoscan_net::fake::FakeApproval::After(2)
            },
        );
        if std::env::var_os("LECTOSCAN_FAKE_PAIRED").is_none() {
            // like a scanner where another PC is selected on the panel
            h.ix2500_select(Some("0123456789ABCDEF0123456789ABCDEF"));
        }
    }
    h.pages(2);
    if let Ok(counts) = std::env::var("LECTOSCAN_FAKE_REFILL") {
        // a load test without the `dev_fake` command (e.g. in Windows Sandbox, no debug port):
        // after every scan the feeder holds the next of these sheet counts
        h.refill(&refill_counts(&counts));
    }
    if let Some(dir) = std::env::var_os("LECTOSCAN_FAKE_IMAGES")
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
    if std::env::var_os("LECTOSCAN_FAKE_PAIRED").is_none() {
        h.not_selected();
    }
    if ix2500 && std::env::var_os("LECTOSCAN_FAKE_AUTOSELECT").is_some() {
        // plays the person at the scanner: 3 s after Lectoscan's profile arrived, Lectoscan is
        // picked on the panel
        let h2 = std::sync::Arc::clone(&h);
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let Some(lid) = own_local_id() else { continue };
                if h2.ix2500_profiles(&lid).is_some() {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                    h2.ix2500_select(Some(&lid));
                    break;
                }
            }
        });
    } else if std::env::var_os("LECTOSCAN_FAKE_AUTOSELECT").is_some() {
        // plays the person at the scanner: 3 s after Lectoscan appears in the user list,
        // it gets picked on the panel
        let h2 = std::sync::Arc::clone(&h);
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let list = h2.list();
                let me = list["conn_user"]["users"].as_array().and_then(|u| {
                    u.iter()
                        .find(|x| x["name"] == "Lectoscan")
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

/// Steers the fake: `pages n`, `button`, `jam k` (the k-th next sheet jams), `double k` (the
/// k-th next sheet is pulled in together with the one behind it), `overlap k` (the k-th next
/// sheet overlaps: read to the end, the status reports it), `slow ms` (each
/// sheet is fed only after this long), `drop k` (the connection drops while the k-th next sheet
/// is read), `select <host id>`, `deselect`, `busy` / `free` (registration refused as with
/// ScanSnap Home, or accepted again), `noprofile` (Lectoscan selected, its profile list empty),
/// `panel <panel id>` (that profile is chosen on the panel), `counters n` (the page counters read
/// next are all `n`; e.g. 190000 for the roller set reminder).
/// iX2500: `select2500` (Lectoscan chosen on the panel), `other2500` (another computer chosen),
/// `cert n` (the scanner presents test certificate `n`, 0 or 1). iX500/iX100: `poweroff500`
/// (the lid is closed), `busy500` / `free500` (another computer holds the scanner, or not).
/// The app notices `busy` and `noprofile` at its next connect (e.g. `test_connection`).
pub fn command(dev: &Dev, action: &str, n: u32, text: &str) -> Result<(), String> {
    let h = &dev.0;
    match action {
        "pages" => h.pages(n),
        "counters" => h.counters(n, n, n),
        "button" => h.button_after(std::time::Duration::ZERO),
        "jam" => h.jam_after(n),
        "double" => h.double_feed_after(n),
        "overlap" => h.overlap_after(n),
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
        // the profile chosen on the panel, by its panel id (`panel_id` of a Lectoscan profile)
        "panel" => h.select_profile(text),
        "busy" => h.reject_registration(),
        "free" => h.accept_registration(),
        "noprofile" => {
            h.set_selected(&own_host()?);
            h.set_profiles(serde_json::json!([]));
        }
        // iX2500: this computer chosen on the panel, another one, or the scanner shows another
        // certificate (`cert 1`; `cert 0` the first one again)
        "select2500" => h.ix2500_select(own_local_id().as_deref()),
        "other2500" => h.ix2500_select(Some("0123456789ABCDEF0123456789ABCDEF")),
        "cert" => h.ix2500_certificate(n as usize),
        // iX500/iX100: the lid closed (power-off notice), another computer holds it
        "poweroff500" => h.ix500_power_off(std::time::Duration::ZERO),
        "busy500" => h.ix500_busy(true),
        "free500" => h.ix500_busy(false),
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
            .filter_map(|i| {
                i.as_menuitem()
                    .map(|m| m.text())
                    .or_else(|| i.as_submenu().map(|m| m.text()))
                    .map(|t| t.map_err(|e| e.to_string()))
            })
            .collect()
    }
}

/// `LECTOSCAN_FAKE_OCR_MISSING=<tag>,<tag>`: languages the settings report as without text
/// recognition (only with the test scanner on), so the hint can be seen on any machine.
pub fn ocr_missing() -> Option<Vec<lectoscan_app::core::MissingOcrLanguage>> {
    std::env::var_os("LECTOSCAN_FAKE")?;
    let tags = std::env::var("LECTOSCAN_FAKE_OCR_MISSING").ok()?;
    Some(
        tags.split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| lectoscan_app::core::MissingOcrLanguage {
                tag: t.to_owned(),
                name: format!("Test ({t})"),
            })
            .collect(),
    )
}

/// With the test scanner on, PDF passwords stay in memory: a test build never writes into the
/// system's credential store. `LECTOSCAN_FAKE_KEYRING_BROKEN=1`: the store is not reachable (as
/// on Linux without a Secret Service), to see the messages.
pub fn secret_store() -> Option<std::sync::Arc<dyn lectoscan_app::secrets::SecretStore>> {
    use lectoscan_app::secrets::MemoryStore;
    std::env::var_os("LECTOSCAN_FAKE")?;
    Some(
        if std::env::var_os("LECTOSCAN_FAKE_KEYRING_BROKEN").is_some() {
            std::sync::Arc::new(MemoryStore::broken("test: no credential store"))
        } else {
            std::sync::Arc::new(MemoryStore::default())
        },
    )
}

/// `LECTOSCAN_FAKE_CONTROL=<folder>`: a test driver without the WebView2 debug port (Windows
/// Sandbox) steers the app through files in this folder (only with the test scanner on), see
/// [`spawn_control`].
pub fn control_dir() -> Option<PathBuf> {
    std::env::var_os("LECTOSCAN_FAKE")?;
    std::env::var_os("LECTOSCAN_FAKE_CONTROL").map(PathBuf::from)
}

/// One line of a control file.
#[derive(Debug, PartialEq, Eq)]
pub enum Control {
    /// `fake <action> [n] [text]`: as the `dev_fake` command.
    Fake {
        action: String,
        n: u32,
        text: String,
    },
    /// `eval <window> <js expression>`: evaluates the expression (awaited if it is a promise)
    /// in the window's page; the answer is its value as JSON.
    Eval { window: String, js: String },
}

/// Reads a control line (see [`Control`]).
pub fn parse_control(line: &str) -> Result<Control, String> {
    let line = line.trim();
    let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
    let rest = rest.trim();
    match cmd {
        "fake" => {
            let mut parts = rest.splitn(3, ' ');
            let action = parts.next().unwrap_or("").to_owned();
            if action.is_empty() {
                return Err("fake: action missing".into());
            }
            let n = match parts.next() {
                Some(n) => n.parse().map_err(|_| format!("fake: not a number: {n}"))?,
                None => 0,
            };
            let text = parts.next().unwrap_or("").to_owned();
            Ok(Control::Fake { action, n, text })
        }
        "eval" => {
            let (window, js) = rest.split_once(' ').unwrap_or((rest, ""));
            if window.is_empty() || js.trim().is_empty() {
                return Err("eval: window and expression needed".into());
            }
            Ok(Control::Eval {
                window: window.to_owned(),
                js: js.trim().to_owned(),
            })
        }
        other => Err(format!("unknown control command: {other}")),
    }
}

/// A request id names the answer file: letters, digits, `-` and `_` only, so it stays inside
/// the control folder.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The script that evaluates `js` in a page and hands the value to `dev_eval_done`.
pub fn eval_script(id: &str, js: &str) -> String {
    let id = serde_json::to_string(id).unwrap_or_default();
    format!(
        "(async () => {{ let v; try {{ v = await ({js}\n); v = JSON.stringify(v === undefined ? null : v); }} \
         catch (e) {{ v = 'error: ' + e; }} \
         window.__TAURI__.core.invoke('dev_eval_done', {{ id: {id}, value: String(v) }}); }})();"
    )
}

/// Writes the answer `<id>.done` into the control folder (written aside and renamed, so the
/// driver never reads half a file).
pub fn answer(id: &str, value: &str) -> Result<(), String> {
    let dir = control_dir().ok_or("no control folder")?;
    if !valid_id(id) {
        return Err(format!("bad id: {id}"));
    }
    note(&dir, &format!("{id} > {value}"));
    let tmp = dir.join(format!("{id}.part"));
    std::fs::write(&tmp, value).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join(format!("{id}.done"))).map_err(|e| e.to_string())
}

/// Appends a line to `control.log` in the control folder (what came in, what went out).
fn note(dir: &Path, line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("control.log"))
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Watches the control folder: every `<id>.cmd` file (one line, see [`Control`]) is read,
/// deleted and carried out; the answer lands in `<id>.done` (`ok`, a JSON value or
/// `error: ...`). For `eval` the page writes it through `dev_eval_done`.
pub fn spawn_control(app: tauri::AppHandle) {
    use tauri::Manager;
    let Some(dir) = control_dir() else { return };
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut files: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "cmd"))
                .collect();
            files.sort();
            for file in files {
                let id = file
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_owned();
                let Ok(line) = std::fs::read_to_string(&file) else {
                    continue;
                };
                let _ = std::fs::remove_file(&file);
                if !valid_id(&id) {
                    continue;
                }
                note(&dir, &format!("{id} < {}", line.trim()));
                let result = match parse_control(&line) {
                    Ok(Control::Fake { action, n, text }) => match app.try_state::<Dev>() {
                        Some(d) => command(&d, &action, n, &text).map(|()| "ok".to_owned()),
                        None => Err("test scanner not active".into()),
                    },
                    Ok(Control::Eval { window, js }) => match app.get_webview_window(&window) {
                        // the page answers through `dev_eval_done`
                        Some(w) => match w.eval(eval_script(&id, &js)) {
                            Ok(()) => {
                                note(&dir, &format!("{id}: sent to {window}"));
                                continue;
                            }
                            Err(e) => Err(e.to_string()),
                        },
                        None => Err(format!("no window {window}")),
                    },
                    Err(e) => Err(e),
                };
                let text = result.unwrap_or_else(|e| format!("error: {e}"));
                let _ = answer(&id, &text);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Control, eval_script, parse_control, refill_counts, valid_id};

    #[test]
    fn refill_counts_skip_what_is_no_number() {
        assert_eq!(refill_counts("1,2, 3,x,,5"), [1, 2, 3, 5]);
        assert!(refill_counts("").is_empty());
    }

    #[test]
    fn control_lines() {
        assert_eq!(
            parse_control("fake pages 4\r\n"),
            Ok(Control::Fake {
                action: "pages".into(),
                n: 4,
                text: String::new()
            })
        );
        assert_eq!(
            parse_control("fake button"),
            Ok(Control::Fake {
                action: "button".into(),
                n: 0,
                text: String::new()
            })
        );
        assert_eq!(
            parse_control("fake select 0 abc def"),
            Ok(Control::Fake {
                action: "select".into(),
                n: 0,
                text: "abc def".into()
            })
        );
        assert_eq!(
            parse_control("eval quick document.title + ' x'"),
            Ok(Control::Eval {
                window: "quick".into(),
                js: "document.title + ' x'".into()
            })
        );
        assert!(parse_control("fake").is_err());
        assert!(parse_control("fake pages many").is_err());
        assert!(parse_control("eval main").is_err());
        assert!(parse_control("click #scanBtn").is_err());
    }

    #[test]
    fn ids_stay_in_the_folder() {
        assert!(valid_id("0001-shot_a"));
        assert!(!valid_id(""));
        assert!(!valid_id("../x"));
        assert!(!valid_id("a.b"));
        assert!(!valid_id(&"a".repeat(65)));
    }

    #[test]
    fn eval_script_quotes_the_id() {
        let s = eval_script("a1", "ui.busy");
        assert!(s.contains("await (ui.busy\n)"));
        assert!(s.contains("id: \"a1\""));
    }
}
