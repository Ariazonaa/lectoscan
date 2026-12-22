//! Continuous scanning against the fake scanner: paper put into the feeder starts a scan once
//! it rested (once per insertion, never during a scan, not after a jam until the paper left),
//! and the pages of several scans become one document in their order.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lectoscan_app::core::{AppDirs, Core, Poll};
use lectoscan_app::feeder;
use lectoscan_app::profiles::{ColorMode, Format, Profile};
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner, page_tags};

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

const SETTLE: Duration = Duration::from_secs(1);

/// A 150 dpi A6 sheet with some dark lines of print.
fn sheet() -> Vec<u8> {
    use image::{Rgb, RgbImage};
    let img = RgbImage::from_fn(620, 874, |x, y| {
        let print = (100..500).contains(&x) && y > 150 && y < 450 && (y / 9) % 3 == 0;
        let g = if print { 30 } else { 245 };
        Rgb([g, g, g])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&img)
        .unwrap();
    out
}

struct Rig {
    core: Arc<Core>,
    h: FakeHandle,
    dir: PathBuf,
    out: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// A connected core with one active profile that scans as soon as paper is in (when `paper`)
/// and continues scanning, at 150 dpi without anything that re-encodes the pages (so the fake's
/// tags stay in the saved PDF). The feeder is empty.
async fn rig(name: &str, paper: bool) -> Rig {
    let dir = std::env::temp_dir().join(format!("lectoscan-feeder-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let out = dir.join("out");
    let (ep, h) = FakeScanner::start().await;
    h.tag_pages();
    h.images(vec![sheet()], 620, 874);
    h.pages(0);
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let s = core
        .save_profile(Profile {
            name: "Stapel".into(),
            folder: out.clone(),
            dpi: 150,
            color: ColorMode::Color,
            duplex: true,
            format: Format::Pdf,
            ocr: false,
            drop_blank: false,
            auto_rotate: false,
            crop: false,
            clean_background: Some(false),
            continue_scanning: true,
            scan_on_paper: paper,
            ..Profile::default()
        })
        .unwrap();
    let id = s
        .profiles
        .iter()
        .find(|p| p.name == "Stapel")
        .unwrap()
        .id
        .clone();
    let mut s = core.select_profile(&id).unwrap();
    s.paper_settle_secs = 1;
    core.set_settings(s).unwrap();
    core.connect().await;
    Rig { core, h, dir, out }
}

/// Polls every 50 ms for `d`; every answer that was not `Idle`, with when it came.
async fn polls(core: &Core, d: Duration) -> Vec<(Poll, Duration)> {
    let start = Instant::now();
    let mut seen = Vec::new();
    while start.elapsed() < d {
        let p = core.poll().await.unwrap();
        if p != Poll::Idle {
            seen.push((p, start.elapsed()));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    seen
}

fn log(core: &Core) -> String {
    core.log().lines().join("\n")
}

#[tokio::test]
async fn paper_put_in_starts_one_scan_after_resting() {
    let rig = rig("start", true).await;
    let core = &rig.core;
    assert!(polls(core, Duration::from_millis(300)).await.is_empty());
    rig.h.pages(2);
    let seen = polls(core, Duration::from_millis(2500)).await;
    assert_eq!(seen.len(), 1, "once per insertion: {seen:?}");
    assert_eq!(seen[0].0, Poll::Paper);
    assert!(seen[0].1 >= SETTLE, "after resting: {:?}", seen[0].1);
    let p = core
        .paper_profile()
        .expect("the active profile starts on paper");
    assert_eq!(p.name, "Stapel");
    let r = core.scan_paper(|_| {}).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.pages.len(), 4);
    assert_eq!(r.profile, p.id);
    assert!(log(core).contains("scan started (paper in the feeder)"));
    // the feeder is empty now; the next sheet is a new insertion
    assert!(polls(core, Duration::from_millis(300)).await.is_empty());
    rig.h.pages(1);
    let seen = polls(core, Duration::from_millis(1800)).await;
    assert_eq!(
        seen.iter().map(|s| s.0).collect::<Vec<_>>(),
        vec![Poll::Paper]
    );
}

#[tokio::test]
async fn paper_put_in_for_a_network_client_is_left_to_it() {
    let rig = rig("client", true).await;
    let core = &rig.core;
    assert!(polls(core, Duration::from_millis(200)).await.is_empty());
    core.network_client_used();
    rig.h.pages(2);
    assert!(polls(core, Duration::from_millis(1800)).await.is_empty());
    let l = log(core);
    let said = "paper in the feeder, not scanning: an AirScan device is using the scanner";
    assert_eq!(l.matches(said).count(), 1, "{l}");
    // the Scan button still works
    rig.h.button_after(Duration::ZERO);
    let seen = polls(core, Duration::from_millis(400)).await;
    assert!(seen.iter().any(|s| s.0 == Poll::Button), "{seen:?}");
}

#[tokio::test]
async fn paper_that_was_there_at_the_start_does_not_scan() {
    let rig = rig("there", true).await;
    rig.h.pages(2);
    let core = &rig.core;
    assert!(polls(core, Duration::from_millis(1800)).await.is_empty());
    // taken out and put back: now it counts
    rig.h.pages(0);
    assert!(polls(core, Duration::from_millis(200)).await.is_empty());
    rig.h.pages(2);
    assert_eq!(polls(core, Duration::from_millis(1800)).await.len(), 1);
}

#[tokio::test]
async fn without_a_profile_that_starts_on_paper_nothing_starts() {
    let rig = rig("off", false).await;
    let core = &rig.core;
    polls(core, Duration::from_millis(200)).await;
    rig.h.pages(2);
    assert!(polls(core, Duration::from_millis(1800)).await.is_empty());
    assert!(core.paper_profile().is_none());
}

#[tokio::test]
async fn the_active_profile_decides() {
    let rig = rig("active", true).await;
    let core = &rig.core;
    // another profile is chosen: paper still wakes the poll (some profile starts on paper), but
    // the chosen one does not
    let other = core
        .settings()
        .profiles
        .iter()
        .find(|p| !p.scan_on_paper && !p.automatic)
        .unwrap()
        .id
        .clone();
    core.select_profile(&other).unwrap();
    polls(core, Duration::from_millis(200)).await;
    rig.h.pages(1);
    assert_eq!(polls(core, Duration::from_millis(1500)).await.len(), 1);
    assert!(core.paper_profile().is_none());
    assert!(log(core).contains("does not scan on its own"));
}

#[tokio::test]
async fn nothing_starts_while_a_scan_runs() {
    let rig = rig("busy", true).await;
    let core = rig.core.clone();
    polls(&core, Duration::from_millis(200)).await;
    rig.h.pages(1);
    rig.h.stall_on(0xE0);
    let running = {
        let core = core.clone();
        tokio::spawn(async move { core.scan(Trigger::Pc).await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(core.is_scanning());
    assert!(polls(&core, Duration::from_millis(1500)).await.is_empty());
    running.abort();
}

#[tokio::test]
async fn after_a_jam_the_paper_must_leave_the_feeder_first() {
    let rig = rig("jam", true).await;
    let core = &rig.core;
    polls(core, Duration::from_millis(200)).await;
    rig.h.pages(2);
    assert_eq!(polls(core, Duration::from_millis(1500)).await.len(), 1);
    rig.h.jam_on_sheet(1);
    let r = core.scan_paper(|_| {}).await;
    assert!(r.error.is_some());
    assert!(r.pages.is_empty());
    // the stack is still in the feeder: no second try on its own
    assert!(polls(core, Duration::from_millis(2000)).await.is_empty());
    rig.h.pages(0);
    polls(core, Duration::from_millis(200)).await;
    rig.h.pages(2);
    assert_eq!(polls(core, Duration::from_millis(1500)).await.len(), 1);
}

#[tokio::test]
async fn three_scans_continued_become_one_document_in_order() {
    let rig = rig("three", false).await;
    let core = &rig.core;
    let mut doc = None;
    for sheets in [1, 2, 1] {
        rig.h.pages(sheets);
        let r = core.scan(Trigger::Pc).await;
        assert!(r.error.is_none(), "{:?}", r.error);
        match &mut doc {
            None => doc = Some(r),
            Some(d) => feeder::append(d, r),
        }
    }
    let doc = doc.unwrap();
    let sheets: Vec<u32> = doc.pages.iter().map(|p| p.sheet).collect();
    assert_eq!(sheets, vec![1, 1, 2, 2, 3, 3, 4, 4], "sheets counted on");
    let (profile, _) = core.bound_profile(&doc.profile);
    let order: Vec<(u64, u16)> = doc.pages.iter().map(|p| (p.id, p.rotate)).collect();
    let saved = core.save_parts_as(&order, None, &profile).await.unwrap();
    assert!(saved.error.is_none());
    assert_eq!(saved.parts.len(), 1, "one document");
    let path = saved.parts[0].path.clone().unwrap();
    assert!(path.starts_with(&rig.out));
    let tags = page_tags(&std::fs::read(&path).unwrap());
    let want: Vec<(u32, bool)> = (1..=4).flat_map(|s| [(s, false), (s, true)]).collect();
    assert_eq!(tags, want, "every page once, in scan order");
}
