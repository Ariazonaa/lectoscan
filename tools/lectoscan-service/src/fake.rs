//! Built-in test scanner (cargo feature `fake`), for trying the service without a scanner, such
//! as the container smoke test: with `LECTOSCAN_FAKE=1` the service talks to an in-process fake.
//!
//! - `LECTOSCAN_FAKE_IMAGES`: a folder of JPEGs delivered as pages (otherwise small grey pages).
//! - `LECTOSCAN_FAKE_BUTTON=<s>`: every this many seconds two sheets are loaded and the Scan
//!   button is pressed.
//! - `LECTOSCAN_FAKE_DROP=<n>`: the n-th of those scans loses the connection after its first sheet.
//! - `LECTOSCAN_FAKE_PAPER=<n>`: after every scan the feeder is loaded with n sheets again (for
//!   scanning from AirScan clients; 0 leaves it empty).
//! - `LECTOSCAN_FAKE_SLOW=<ms>`: how long a sheet takes (for cancelling a scan).
//!
//! - `LECTOSCAN_FAKE_MODEL=ix2500`: it plays an iX2500 (HTTPS with a test certificate; the
//!   "touch panel" approves pairing at once).
//! - `LECTOSCAN_FAKE_MODEL=ix1300`: it plays an iX1300 (the newer `VENS` layout; the Scan button
//!   arrives as trigger datagrams).
//!
//! The fake makes Lectoscan the user selected on the panel, so the profiles are written there.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use lectoscan_net::Endpoint;
use lectoscan_net::fake::FakeScanner;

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

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.trim().parse().ok()
}

/// Starts the fake if `LECTOSCAN_FAKE` is set; it runs as long as the process.
pub async fn start(config: &Path) -> Option<Endpoint> {
    std::env::var_os("LECTOSCAN_FAKE")?;
    let (ep, h) = FakeScanner::start().await;
    let h = Arc::new(h);
    h.pages(2);
    if std::env::var("LECTOSCAN_FAKE_MODEL").is_ok_and(|m| m.eq_ignore_ascii_case("ix2500")) {
        h.model(lectoscan_net::fake::FakeModel::Ix2500);
        h.ix2500_approval(lectoscan_net::fake::FakeApproval::After(0));
    }
    // the older VENS dialect: with its factory password, ScanSnap Home's host ID known
    match std::env::var("LECTOSCAN_FAKE_MODEL")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "ix500" => h.model(lectoscan_net::fake::FakeModel::Ix500),
        "ix100" => h.model(lectoscan_net::fake::FakeModel::Ix100),
        _ => {}
    }
    if std::env::var("LECTOSCAN_FAKE_MODEL").is_ok_and(|m| m.eq_ignore_ascii_case("ix1300")) {
        h.model(lectoscan_net::fake::FakeModel::Ix1300);
    }
    if let Some(dir) = std::env::var_os("LECTOSCAN_FAKE_IMAGES")
        && let Some((images, w, hgt)) = load_images(Path::new(&dir))
    {
        h.images(images, w, hgt);
    }
    if let Ok(id) = lectoscan_net::Identity::load(config.join("identity.json")) {
        h.set_selected(&id.host_id_hex());
    }
    if let Some(n) = number("LECTOSCAN_FAKE_PAPER") {
        h.refill(&[u32::try_from(n).unwrap_or(u32::MAX)]);
    }
    if let Some(ms) = number("LECTOSCAN_FAKE_SLOW") {
        h.feed_delay(Duration::from_millis(ms));
    }
    let every = number("LECTOSCAN_FAKE_BUTTON").filter(|s| *s > 0);
    let drop_on = number("LECTOSCAN_FAKE_DROP");
    let driver = h.clone();
    tokio::spawn(async move {
        let Some(every) = every else {
            // keep the fake alive without pressing anything
            std::future::pending::<()>().await;
            return;
        };
        let mut n = 0u64;
        loop {
            tokio::time::sleep(Duration::from_secs(every)).await;
            n += 1;
            driver.pages(2);
            if drop_on == Some(n) {
                driver.drop_connection_after(1);
            }
            driver.button_after(Duration::ZERO);
        }
    });
    eprintln!("Test scanner on (LECTOSCAN_FAKE): no real scanner is used.");
    Some(ep)
}
