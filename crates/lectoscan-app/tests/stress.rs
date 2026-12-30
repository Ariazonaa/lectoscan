//! Stress tests of the core with the test scanner: many scans of one to five sheets with blank
//! back sides, saved as PDF or JPEG or discarded, with profile switches, paper jams, a connection
//! that drops in the middle of a scan, and button scans while a PC scan runs.
//!
//! Every page the scanner delivers must be saved once (in the right file, in the right order) or
//! stay held until it is discarded; after saving and discarding the core holds no page. The short
//! variants run with the normal suite, the long ones with
//! `cargo test -p lectoscan-app --test stress -- --ignored`.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lectoscan_app::core::{AppDirs, Core, PageInfo, ScanResult, save_order};
use lectoscan_app::files::numbered_stems;
use lectoscan_app::i18n::t;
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

/// A page as the fake tagged it: sheet number since the fake started, and whether it is the back.
type Tag = (u32, bool);

/// Small deterministic random numbers (xorshift), so a failing run can be repeated.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % u64::from(n.max(1))) as u32
    }
}

/// A 150 dpi A6 sheet: with `text` some lines of dark print, else plain shaded paper.
fn sheet(text: bool) -> Vec<u8> {
    use image::{Rgb, RgbImage};
    let img = RgbImage::from_fn(620, 874, |x, y| {
        let shade = 240 + ((x / 20 + y / 30) % 9) as u8;
        let print = text && (100..500).contains(&x) && y > 150 && y < 450 && (y / 9) % 3 == 0;
        let g = if print { 30 } else { shade };
        Rgb([g, g, g])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&img)
        .unwrap();
    out
}

/// A core talking to a fake scanner whose pages are tagged: fronts with print, blank backs. Three
/// profiles at 150 dpi without cropping, cleaning, turning or text recognition (they would
/// re-encode the pages and lose the tags): PDF both sides, JPEG both sides, PDF front side only.
struct Rig {
    core: Arc<Core>,
    h: FakeHandle,
    dir: PathBuf,
    out: PathBuf,
    /// Profile ids: PDF duplex, JPEG duplex, PDF simplex.
    profiles: [String; 3],
}

impl Rig {
    async fn new(name: &str) -> Rig {
        let dir =
            std::env::temp_dir().join(format!("lectoscan-stress-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
        let out = dir.join("out");
        let (ep, h) = FakeScanner::start().await;
        h.tag_pages();
        h.images(vec![sheet(true), sheet(false)], 620, 874);
        let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
        let mut ids = Vec::new();
        for (name, format, duplex) in [
            ("pdf", Format::Pdf, true),
            ("jpeg", Format::Jpeg, true),
            ("simplex", Format::Pdf, false),
        ] {
            let s = core
                .save_profile(Profile {
                    name: name.into(),
                    folder: out.clone(),
                    dpi: 150,
                    color: ColorMode::Color,
                    duplex,
                    format,
                    ocr: false,
                    drop_blank: true,
                    auto_rotate: false,
                    crop: false,
                    clean_background: Some(false),
                    ..Profile::default()
                })
                .unwrap();
            ids.push(
                s.profiles
                    .iter()
                    .find(|p| p.name == name)
                    .unwrap()
                    .id
                    .clone(),
            );
        }
        core.select_profile(&ids[0]).unwrap();
        Rig {
            core,
            h,
            dir,
            out,
            profiles: ids.try_into().unwrap(),
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// What the test knows about every page.
#[derive(Default)]
struct Ledger {
    /// Pages the core should hold: id, tag, in document order.
    held: Vec<(u64, Tag)>,
    delivered: HashSet<Tag>,
    saved: HashSet<Tag>,
    saves: usize,
}

/// The tag of a held page, read from its JPEG.
fn tag_of(core: &Core, id: u64) -> Tag {
    let jpeg = core.page_jpeg(id).expect("page held");
    let tags = page_tags(&jpeg);
    assert_eq!(tags.len(), 1, "page {id}: {tags:?}");
    tags[0]
}

/// The pages of sheets `from..=to` as the scanner sends them.
fn expected(from: u32, to: u32, duplex: bool) -> Vec<Tag> {
    (from..=to)
        .flat_map(|s| {
            let back = duplex.then_some((s, true));
            std::iter::once((s, false)).chain(back)
        })
        .collect()
}

/// Checks a scan's pages against the sheets fed (`from..=to`) and books them as held.
fn book(core: &Core, l: &mut Ledger, r: &ScanResult, from: u32, to: u32, duplex: bool) {
    let tags: Vec<Tag> = r.pages.iter().map(|p| tag_of(core, p.id)).collect();
    assert_eq!(tags, expected(from, to, duplex), "error: {:?}", r.error);
    for (p, tag) in r.pages.iter().zip(&tags) {
        assert_eq!(p.side == "back", tag.1, "{p:?}");
        assert_eq!(p.blank, tag.1, "backs are blank, fronts are not: {p:?}");
        assert!(l.delivered.insert(*tag), "{tag:?} delivered twice");
        l.held.push((p.id, *tag));
    }
}

/// Saves `order` with the active profile's format and checks the files: one PDF with the pages
/// in this order, or one JPEG per page named in this order.
async fn save_and_check(rig: &Rig, l: &mut Ledger, order: &[(u64, u16)]) {
    l.saves += 1;
    let name = format!("save{:05}", l.saves);
    let format = rig.core.settings().format();
    let path = rig
        .core
        .save_pdf(order, Some(&name))
        .await
        .unwrap_or_else(|e| panic!("save {name}: {e}"))
        .path
        .expect("a file in the folder");
    let tags: BTreeMap<u64, Tag> = l.held.iter().copied().collect();
    let want: Vec<Tag> = order.iter().map(|(id, _)| tags[id]).collect();
    let got: Vec<Tag> = match format {
        Format::Pdf => {
            assert_eq!(path, rig.out.join(format!("{name}.pdf")));
            page_tags(&std::fs::read(&path).unwrap())
        }
        Format::Jpeg => {
            let files: Vec<PathBuf> = numbered_stems(&name, order.len())
                .iter()
                .map(|stem| rig.out.join(format!("{stem}.jpg")))
                .collect();
            assert_eq!(path, files[0]);
            files
                .iter()
                .flat_map(|f| {
                    let tags = page_tags(&std::fs::read(f).unwrap());
                    assert_eq!(tags.len(), 1, "{f:?}");
                    tags
                })
                .collect()
        }
    };
    assert_eq!(got, want, "{path:?}");
    for tag in want {
        assert!(l.saved.insert(tag), "{tag:?} saved twice");
    }
}

/// Discards every held page, as the window does after saving or on "discard".
fn discard_all(rig: &Rig, l: &mut Ledger) {
    let ids: Vec<u64> = l.held.drain(..).map(|(id, _)| id).collect();
    rig.core.discard(&ids);
    assert_eq!(rig.core.held_pages(), 0);
}

/// Every page in the output folder, from all files.
fn pages_on_disk(out: &Path) -> Vec<Tag> {
    let Ok(entries) = std::fs::read_dir(out) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .flat_map(|e| page_tags(&std::fs::read(e.path()).unwrap()))
        .collect()
}

/// `scans` scans of one to five sheets with random profiles, triggers, jams, dropped connections
/// and what is done with the pages afterwards.
async fn mixed(scans: usize, seed: u64) {
    let rig = Rig::new(&format!("mixed-{scans}")).await;
    let core = &rig.core;
    let mut rng = Rng(seed);
    let mut l = Ledger::default();
    let (mut jams, mut drops) = (0, 0);
    let started = Instant::now();
    for i in 0..scans {
        let which = rng.below(3) as usize;
        core.select_profile(&rig.profiles[which]).unwrap();
        let duplex = which != 2;
        let sheets = 1 + rng.below(5);
        rig.h.pages(sheets);
        // now and then the paper jams or the connection drops at a random sheet
        let trouble = rng.below(12);
        let at = 1 + rng.below(sheets);
        match trouble {
            0 => rig.h.jam_after(at),
            1 => rig.h.drop_connection_after(at),
            _ => {}
        }
        let trigger = if rng.below(4) == 0 {
            Trigger::Button
        } else {
            Trigger::Pc
        };
        let before = rig.h.sheets_fed();
        let r = core.scan(trigger).await;
        let after = rig.h.sheets_fed();
        let complete = match trouble {
            0 => {
                jams += 1;
                assert_eq!(
                    after,
                    before + at - 1,
                    "scan {i}: jam stops before sheet {at}"
                );
                assert!(r.error.is_some(), "scan {i}: jam not reported");
                after
            }
            1 => {
                drops += 1;
                assert_eq!(
                    after,
                    before + at,
                    "scan {i}: drop while reading sheet {at}"
                );
                assert!(
                    r.error.is_some(),
                    "scan {i}: dropped connection not reported"
                );
                after - 1
            }
            _ => {
                assert_eq!(r.error, None, "scan {i}");
                assert_eq!(after, before + sheets, "scan {i}");
                after
            }
        };
        book(core, &mut l, &r, before + 1, complete, duplex);
        assert_eq!(core.held_pages(), l.held.len(), "scan {i}");

        // what the user does with the document now; at most 40 pages pile up
        let choice = if l.held.len() > 40 { 0 } else { rng.below(5) };
        match choice {
            // save all, blank pages left out or not, then discard everything
            0 | 1 if !l.held.is_empty() => {
                let pages: Vec<PageInfo> = l
                    .held
                    .iter()
                    .map(|(id, tag)| PageInfo {
                        keep: None,
                        id: *id,
                        sheet: tag.0,
                        side: if tag.1 { "back" } else { "front" },
                        width: 620,
                        height: 874,
                        rotate: 0,
                        blank: tag.1,
                    })
                    .collect();
                let order = save_order(&pages, choice == 0);
                save_and_check(&rig, &mut l, &order).await;
                discard_all(&rig, &mut l);
            }
            // pages taken out and moved around before saving
            2 if !l.held.is_empty() => {
                let mut order: Vec<(u64, u16)> = l
                    .held
                    .iter()
                    .filter(|_| rng.below(3) != 0)
                    .map(|(id, _)| (*id, 0))
                    .collect();
                for k in (1..order.len()).rev() {
                    order.swap(k, rng.below(k as u32 + 1) as usize);
                }
                if !order.is_empty() {
                    save_and_check(&rig, &mut l, &order).await;
                }
                discard_all(&rig, &mut l);
            }
            // thrown away
            3 => discard_all(&rig, &mut l),
            // kept: the next scan adds to the document
            _ => {}
        }
        assert_eq!(core.held_pages(), l.held.len(), "scan {i}");
    }
    discard_all(&rig, &mut l);
    let on_disk = pages_on_disk(&rig.out);
    assert_eq!(on_disk.len(), l.saved.len(), "no page twice on disk");
    assert_eq!(on_disk.iter().copied().collect::<HashSet<_>>(), l.saved);
    assert!(l.saved.is_subset(&l.delivered));
    println!(
        "{scans} scans, {} pages delivered, {} saved in {} files, {jams} jams, {drops} drops, {:?}",
        l.delivered.len(),
        l.saved.len(),
        l.saves,
        started.elapsed()
    );
}

#[tokio::test]
async fn many_scans_lose_and_duplicate_no_page() {
    mixed(40, 0x5eed_0001).await;
}

#[tokio::test]
#[ignore = "long: run with --ignored"]
async fn many_scans_lose_and_duplicate_no_page_long() {
    mixed(600, 0x5eed_0002).await;
}

/// A button scan (and the button poll) while a PC scan runs is refused without touching the
/// running scan; afterwards the button scan works.
async fn button_while_scanning(rounds: usize, seed: u64) {
    let rig = Rig::new(&format!("button-{rounds}")).await;
    let core = &rig.core;
    let mut rng = Rng(seed);
    let mut l = Ledger::default();
    rig.h.feed_delay(Duration::from_millis(15));
    for i in 0..rounds {
        let sheets = 2 + rng.below(4);
        rig.h.pages(sheets);
        let before = rig.h.sheets_fed();
        let c = core.clone();
        let pc = tokio::spawn(async move { c.scan(Trigger::Pc).await });
        let deadline = Instant::now() + Duration::from_secs(10);
        while rig.h.sheets_fed() == before {
            assert!(
                Instant::now() < deadline,
                "round {i}: the PC scan never fed"
            );
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        rig.h.button_after(Duration::ZERO);
        let refused = core.scan(Trigger::Button).await;
        assert!(refused.pages.is_empty(), "round {i}");
        assert_eq!(refused.error, Some(t("error.scan_running")), "round {i}");
        assert_eq!(core.button_pressed().await, Ok(false), "round {i}");
        let r = pc.await.unwrap();
        assert_eq!(r.error, None, "round {i}");
        assert_eq!(rig.h.sheets_fed(), before + sheets, "round {i}");
        book(core, &mut l, &r, before + 1, before + sheets, true);

        // the button again, now that the scanner is free
        rig.h.pages(1);
        rig.h.button_after(Duration::ZERO);
        assert_eq!(core.button_pressed().await, Ok(true), "round {i}");
        let before = rig.h.sheets_fed();
        let r = core.scan(Trigger::Button).await;
        assert_eq!(r.error, None, "round {i}");
        book(core, &mut l, &r, before + 1, before + 1, true);
        assert_eq!(core.held_pages(), l.held.len());
        discard_all(&rig, &mut l);
    }
}

#[tokio::test]
async fn button_scans_while_a_pc_scan_runs_are_refused() {
    button_while_scanning(5, 0x5eed_0003).await;
}

#[tokio::test]
#[ignore = "long: run with --ignored"]
async fn button_scans_while_a_pc_scan_runs_are_refused_long() {
    button_while_scanning(60, 0x5eed_0004).await;
}

/// Several tasks scan at the same time (PC and button), refilling the feeder: one scan runs at a
/// time, the others are refused, and every sheet fed arrives once.
async fn concurrent(tasks: u64, attempts: usize) {
    let rig = Arc::new(Rig::new(&format!("concurrent-{attempts}")).await);
    rig.h.feed_delay(Duration::from_millis(3));
    let mut jobs = Vec::new();
    for task in 0..tasks {
        let rig = rig.clone();
        jobs.push(tokio::spawn(async move {
            let mut rng = Rng(0x5eed_1000 + task);
            let mut results = Vec::new();
            for _ in 0..attempts {
                if rng.below(2) == 0 {
                    rig.h.pages(1 + rng.below(3));
                }
                let trigger = if task % 2 == 0 {
                    Trigger::Pc
                } else {
                    Trigger::Button
                };
                results.push(rig.core.scan(trigger).await);
                tokio::time::sleep(Duration::from_millis(u64::from(rng.below(8)))).await;
            }
            results
        }));
    }
    let mut seen = Vec::new();
    let mut refused = 0;
    for job in jobs {
        for r in job.await.unwrap() {
            if r.error.as_deref() == Some(t("error.scan_running").as_str()) {
                assert!(r.pages.is_empty());
                refused += 1;
                continue;
            }
            for p in &r.pages {
                seen.push((p.id, tag_of(&rig.core, p.id)));
            }
        }
    }
    let tags: Vec<Tag> = seen.iter().map(|(_, tag)| *tag).collect();
    let unique: HashSet<Tag> = tags.iter().copied().collect();
    assert_eq!(unique.len(), tags.len(), "a page arrived twice");
    assert_eq!(
        unique,
        expected(1, rig.h.sheets_fed(), true)
            .into_iter()
            .collect::<HashSet<_>>(),
        "every sheet fed arrives"
    );
    assert!(refused > 0, "the scans never overlapped");
    assert_eq!(rig.core.held_pages(), seen.len());
    rig.core
        .discard(&seen.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    assert_eq!(rig.core.held_pages(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_scans_never_mix_or_lose_pages() {
    concurrent(4, 15).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "long: run with --ignored"]
async fn concurrent_scans_never_mix_or_lose_pages_long() {
    concurrent(4, 200).await;
}
