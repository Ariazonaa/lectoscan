//! Times a scan with the test scanner: how long until the pages are cut, checked for blank
//! sides and turned upright (the same work as after a real scan, text recognition included).
//! Run with
//! `cargo run --release -p lectoscan-app --example prepare_speed -- <folder> [pages] [feed-ms]`.
//!
//! `<folder>` holds JPEGs at 150 dpi, such as the made-up scans of
//! `cargo run -p lectoscan-cli --example test-pages -- scans <folder>`. Each is drawn twice as
//! large onto the grey feeder of an A4 page at 300 dpi (every second sheet upside down);
//! `pages` (default 32) sides are scanned
//! both-sided, the pictures cycling. `feed-ms` holds every sheet back that long, like the paper
//! running through the scanner (default 0: the preparation alone). Nothing leaves the PC: the
//! test scanner listens on 127.0.0.1 and the app folder is a temporary one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use image::{Rgb, RgbImage, imageops};
use lectoscan_app::core::{AppDirs, Core};
use lectoscan_net::Trigger;
use lectoscan_net::fake::FakeScanner;

/// A4 at 300 dpi on the feeder: its full width (about 221 mm) and the page's height.
const W: u32 = 2608;
const H: u32 = 3508;

/// A made-up identity for the test scanner.
const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

/// The JPEGs in `dir`, each enlarged to 300 dpi on a feeder-sized page.
fn load_pages(dir: &Path) -> Result<Vec<Vec<u8>>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("jpg") || x.eq_ignore_ascii_case("jpeg"))
        })
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(format!("no JPEGs in {}", dir.display()));
    }
    files
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let mut img = image::open(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .to_rgb8();
            if (i / 2) % 2 == 1 {
                // every second sheet goes in upside down, both its sides
                img = imageops::rotate180(&img);
            }
            let big = imageops::resize(
                &img,
                img.width() * 2,
                img.height() * 2,
                imageops::FilterType::Triangle,
            );
            // the feeder's grey as the scan shows it in its corner
            let feeder = *img.get_pixel(0, 0);
            let mut page = RgbImage::from_pixel(W, H, Rgb(feeder.0));
            imageops::replace(&mut page, &big, 0, 0);
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
                .encode_image(&page)
                .map_err(|e| e.to_string())?;
            Ok(out)
        })
        .collect()
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(dir) = args.first() else {
        eprintln!("usage: prepare_speed <folder> [pages] [feed-ms]");
        std::process::exit(2);
    };
    let pages: u32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(32);
    let feed_ms: u64 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(0);
    let images = match load_pages(Path::new(dir)) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };

    let base = std::env::temp_dir().join(format!("lectoscan-speed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).expect("temporary app folder");
    std::fs::write(base.join("identity.json"), IDENTITY).expect("identity");
    let (ep, fake) = FakeScanner::start().await;
    fake.images(images, W, H);
    fake.pages(pages.div_ceil(2));
    if feed_ms > 0 {
        fake.feed_delay(Duration::from_millis(feed_ms));
    }
    let core = Arc::new(Core::with_endpoint(AppDirs { base: base.clone() }, ep));
    let mut s = core.settings();
    s.folder = base.join("out");
    s.dpi = 300;
    s.color = true;
    s.duplex = true;
    s.crop = true;
    s.auto_rotate = true;
    core.set_settings(s).expect("settings");

    let start = Instant::now();
    let r = core.scan(Trigger::Pc).await;
    let took = start.elapsed();
    let turned = r.pages.iter().filter(|p| p.rotate != 0).count();
    let blank = r.pages.iter().filter(|p| p.blank).count();
    println!(
        "{} pages ({} blank, {} turned) in {:.1} s{}",
        r.pages.len(),
        blank,
        turned,
        took.as_secs_f64(),
        r.error.map(|e| format!(", error: {e}")).unwrap_or_default()
    );
    drop(core);
    let _ = std::fs::remove_dir_all(&base);
}
