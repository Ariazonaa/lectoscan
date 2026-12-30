//! Pages that were scanned but not saved when Lectoscan ended (a crash, a power cut), end to end
//! with the test scanner. The crash: the core goes away without discarding anything, and another
//! one starts on the same folder. The pages are made up.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{Rgb, RgbImage};
use lectoscan_app::core::{AppDirs, Core, ScanValues, Shown, save_order};
use lectoscan_app::i18n::t;
use lectoscan_app::profiles::{ColorMode, Format};
use lectoscan_app::rescue::DIR;
use lectoscan_doc::edit::Frame;
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner};

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

const W: u32 = 1400;
const H: u32 = 1900;

/// A core at a new test scanner on `dir`, as the app starts it.
async fn start(dir: &Path) -> (Arc<Core>, FakeHandle) {
    let (ep, h) = FakeScanner::start().await;
    let dirs = AppDirs {
        base: dir.to_path_buf(),
    };
    (Arc::new(Core::with_endpoint(dirs, ep).with_rescue()), h)
}

async fn setup(name: &str) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = std::env::temp_dir().join(format!("lectoscan-rescue-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (core, h) = start(&dir).await;
    let mut p = core.settings().active().cloned().unwrap();
    p.folder = dir.join("out");
    p.name_pattern = "Scan {nr}".into();
    p.ocr = false;
    p.auto_rotate = false;
    p.crop = true;
    p.dpi = 300;
    p.color = ColorMode::Color;
    p.format = Format::Jpeg;
    p.duplex = false;
    core.save_profile(p).unwrap();
    (core, h, dir)
}

/// An A6 sheet on the grey feeder with a square in `mark` and some print.
fn sheet(mark: [u8; 3]) -> Vec<u8> {
    let img = RgbImage::from_fn(W, H, |x, y| {
        let (u, v) = (x as i64 - 80, y as i64 - 76);
        if !(0..1240).contains(&u) || !(0..1748).contains(&v) {
            Rgb([236, 236, 236])
        } else if u < 3 || v < 3 || u > 1236 || v > 1744 {
            Rgb([185, 185, 185])
        } else if (400..600).contains(&u) && (400..600).contains(&v) {
            Rgb(mark)
        } else if (150..1100).contains(&u) && (800..1400).contains(&v) && (v / 18) % 3 == 0 {
            Rgb([30, 30, 30])
        } else {
            Rgb([250, 250, 250])
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

const BLUE: [u8; 3] = [20, 40, 200];
const RED: [u8; 3] = [200, 30, 30];

/// Scans a sheet per mark; returns the pages to save.
async fn scan(core: &Core, h: &FakeHandle, marks: &[[u8; 3]]) -> Vec<(u64, u16)> {
    h.pages(marks.len() as u32);
    let sides = marks.iter().flat_map(|m| [sheet(*m), sheet(*m)]).collect();
    h.images(sides, W, H);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    save_order(&r.pages, true)
}

/// The JPEGs lying in the rescue folder.
fn on_disk(dir: &Path) -> Vec<PathBuf> {
    let folders = std::fs::read_dir(dir.join(DIR)).into_iter().flatten();
    let mut all: Vec<PathBuf> = folders
        .filter_map(|f| std::fs::read_dir(f.ok()?.path()).ok())
        .flatten()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "jpg"))
        .collect();
    all.sort();
    all
}

/// The colour in the middle of the mark of the held page `id`, cut to the sheet.
fn mark(core: &Core, id: u64) -> [u8; 3] {
    let img = image::load_from_memory(&core.page_jpeg(id).unwrap())
        .unwrap()
        .to_rgb8();
    assert!(img.width().abs_diff(1240) < 20, "{}", img.width());
    img.get_pixel(500, 500).0
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) < 40)
}

#[tokio::test(flavor = "multi_thread")]
async fn unsaved_pages_come_back_after_a_crash_and_can_be_saved() {
    let (core, h, dir) = setup("back").await;
    let mut before = scan(&core, &h, &[BLUE]).await;
    before.extend(scan(&core, &h, &[RED, BLUE]).await);
    let before: Vec<[u8; 3]> = before.iter().map(|(id, _)| mark(&core, *id)).collect();
    assert_eq!(on_disk(&dir).len(), 3);
    assert_eq!(core.rescue_info().pages, 0, "they are in the window");
    drop(core);

    let (core, _h) = start(&dir).await;
    let info = core.rescue_info();
    assert_eq!(info.pages, 3);
    assert!(info.scanned.is_some());
    let r = core.rescue_open();
    assert_eq!(core.rescue_info().pages, 0);
    let order = save_order(&r.pages, true);
    let marks: Vec<[u8; 3]> = order.iter().map(|(id, _)| mark(&core, *id)).collect();
    assert_eq!(marks, before, "the same pages in the same order");
    core.save_pdf(&order, None).await.unwrap();
    assert_eq!(
        on_disk(&dir).len(),
        3,
        "kept until the window lets go of them"
    );
    core.discard(&order.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    assert!(on_disk(&dir).is_empty());
    drop(core);
    let (core, _h) = start(&dir).await;
    assert_eq!(core.rescue_info().pages, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_cut_short_by_the_crash_says_that_sheets_may_be_missing() {
    let (core, h, dir) = setup("cut").await;
    h.pages(4);
    h.images(vec![sheet(BLUE), sheet(BLUE)], W, H);
    h.feed_delay(std::time::Duration::from_millis(400));
    core.connect().await;
    let c = core.clone();
    let scan_task = tokio::spawn(async move { c.scan(Trigger::Pc).await });
    while on_disk(&dir).is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    scan_task.abort();
    assert!(scan_task.await.is_err(), "the scan was over already");
    drop(core);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let (core, _h) = start(&dir).await;
    let info = core.rescue_info();
    assert!((1..4).contains(&info.pages) && info.cut, "{info:?}");
    let r = core.rescue_open();
    assert_eq!(r.pages.len(), info.pages);
    assert_eq!(r.error, Some(t("rescue.cut")), "said beside the pages too");
    drop(core);
    // opened, but not saved: still true at the next start, also when they are saved by themselves
    let (core, h) = start(&dir).await;
    assert!(core.rescue_info().cut);
    let r = core.rescue_next().unwrap();
    assert_eq!(r.error, Some(t("rescue.cut")));
    core.discard(&r.pages.iter().map(|p| p.id).collect::<Vec<_>>());

    // a scan that ended by itself says nothing of the kind
    scan(&core, &h, &[RED]).await;
    drop(core);
    let (core, _h) = start(&dir).await;
    let info = core.rescue_info();
    assert_eq!((info.pages, info.cut), (1, false));
    assert_eq!(core.rescue_open().error, None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_and_discarded_pages_are_not_offered() {
    let (core, h, dir) = setup("saved").await;
    let one = scan(&core, &h, &[BLUE]).await;
    core.save_pdf(&one, None).await.unwrap();
    core.discard(&[one[0].0]);
    let two = scan(&core, &h, &[RED]).await;
    core.discard(&[two[0].0]);
    assert!(on_disk(&dir).is_empty());
    drop(core);
    let (core, _h) = start(&dir).await;
    assert_eq!(core.rescue_info().pages, 0);
    assert!(core.rescue_open().pages.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_crash_loses_nothing_either() {
    let (core, h, dir) = setup("twice").await;
    scan(&core, &h, &[BLUE]).await;
    drop(core);
    let (core, _h) = start(&dir).await;
    assert_eq!(core.rescue_open().pages.len(), 1);
    drop(core);
    let (core, _h) = start(&dir).await;
    assert_eq!(core.rescue_info().pages, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn joined_and_cut_pages_keep_what_they_were_made_from() {
    let (core, h, dir) = setup("joined").await;
    let p = scan(&core, &h, &[BLUE, RED]).await;
    let both = core.join_pages(p[0], p[1], true).unwrap();
    core.discard(&[p[0].0, p[1].0]);
    assert_eq!(on_disk(&dir).len(), 2, "the joined page is not saved yet");
    core.discard(&[both.id]);
    assert!(on_disk(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_pages_of_a_running_lectoscan_are_left_alone() {
    let (core, h, dir) = setup("running").await;
    scan(&core, &h, &[BLUE]).await;
    let (second, _h) = start(&dir).await;
    assert_eq!(second.rescue_info().pages, 0);
    assert!(second.rescue_open().pages.is_empty());
    second.rescue_drop();
    assert_eq!(on_disk(&dir).len(), 1);
    drop(second);
    drop(core);
    let (third, _h) = start(&dir).await;
    assert_eq!(third.rescue_info().pages, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_cut_short_by_the_crash_does_not_hide_the_others() {
    let (core, h, dir) = setup("half").await;
    scan(&core, &h, &[BLUE, RED]).await;
    drop(core);
    let page = &on_disk(&dir)[0];
    let half = std::fs::read(page).unwrap();
    std::fs::write(page, &half[..half.len() / 2]).unwrap();
    let (core, _h) = start(&dir).await;
    assert_eq!(core.rescue_info().pages, 1);
    let r = core.rescue_open();
    assert!(near(mark(&core, r.pages[0].id), RED));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn they_can_be_thrown_away() {
    let (core, h, dir) = setup("drop").await;
    scan(&core, &h, &[BLUE]).await;
    drop(core);
    let (core, _h) = start(&dir).await;
    core.rescue_drop();
    assert_eq!(core.rescue_info().pages, 0);
    assert!(on_disk(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_no_place_took_stay_for_the_next_start() {
    let (core, h, dir) = setup("left").await;
    let p = scan(&core, &h, &[BLUE]).await;
    assert!(core.leave_for_rescue(&[p[0].0]).is_empty());
    assert_eq!(core.held_pages(), 0);
    drop(core);
    let (core, _h) = start(&dir).await;
    assert_eq!(core.rescue_info().pages, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_disk_never_stops_the_scan() {
    let (core, h, dir) = setup("full").await;
    // a file in the folder's place: every write there fails
    std::fs::write(dir.join(DIR), b"x").unwrap();
    let p = scan(&core, &h, &[BLUE]).await;
    core.save_pdf(&p, None).await.unwrap();
    core.discard(&[p[0].0]);
    assert!(core.log().lines().iter().any(|l| l.contains("rescue")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_scan_is_opened_with_the_profile_it_was_made_with() {
    let (core, h, dir) = setup("profiles").await;
    let first = core.settings().profile;
    scan(&core, &h, &[BLUE]).await;
    let mut p = core.settings().active().cloned().unwrap();
    p.id = String::new();
    p.name = "Zweite".into();
    core.save_profile(p).unwrap();
    let id = core
        .settings()
        .profiles
        .iter()
        .find(|p| p.name == "Zweite")
        .unwrap()
        .id
        .clone();
    core.select_profile(&id).unwrap();
    scan(&core, &h, &[RED]).await;
    drop(core);
    let (core, _h) = start(&dir).await;
    let one = core.rescue_next().unwrap();
    assert_eq!((one.pages.len(), one.profile), (1, first));
    let two = core.rescue_next().unwrap();
    assert_eq!((two.pages.len(), two.profile), (1, id));
    assert!(core.rescue_next().is_none());
    core.rescue_done();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_while_saving_by_itself_is_not_repeated_for_ever() {
    let (core, h, dir) = setup("loop").await;
    scan(&core, &h, &[BLUE]).await;
    scan(&core, &h, &[RED]).await;
    drop(core);
    for _ in 0..3 {
        // ends before `rescue_done`
        let (core, _h) = start(&dir).await;
        assert!(core.rescue_next().is_some());
        assert!(core.rescue_next().is_some(), "both scans count as one try");
    }
    let (core, _h) = start(&dir).await;
    assert!(core.rescue_next().is_none());
    assert_eq!(core.rescue_info().pages, 2, "still there");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_that_are_not_on_the_disk_are_never_let_go() {
    let (core, h, dir) = setup("no-room").await;
    // no room at first
    let folder = dir.join(DIR);
    std::fs::write(&folder, b"full").unwrap();
    let off = scan(&core, &h, &[RED]).await;
    std::fs::remove_file(&folder).unwrap();
    let on = scan(&core, &h, &[BLUE]).await;
    let ids: Vec<u64> = on.iter().chain(&off).map(|p| p.0).collect();
    let left: Vec<u64> = off.iter().map(|p| p.0).collect();
    assert_eq!(core.leave_for_rescue(&ids), left);
    assert_eq!(core.held_pages(), left.len(), "nothing else has them");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_for_another_device_leaves_no_copy() {
    let (core, h, dir) = setup("airscan").await;
    h.pages(1);
    h.images(vec![sheet(BLUE), sheet(BLUE)], W, H);
    core.connect().await;
    let values = ScanValues {
        dpi: 300,
        mode: ColorMode::Color,
        duplex: false,
        photo: false,
    };
    assert_eq!(core.scan_values(values).await.pages.len(), 1);
    assert!(on_disk(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_of_a_separator_sheet_does_not_stand_for_the_page_after_it() {
    let (core, h, dir) = setup("separator").await;
    let mut p = core.settings().active().cloned().unwrap();
    p.format = Format::Pdf;
    p.split = lectoscan_app::profiles::Split::Separator;
    core.save_profile(p).unwrap();
    // the folder of this run is there after the first scan
    let first = scan(&core, &h, &[BLUE]).await;
    let folder = on_disk(&dir)[0].parent().unwrap().to_path_buf();
    // letter, separator (blank), letter: the last one finds no room
    for name in ["0002-0003.jpg", "0002-0003.json"] {
        std::fs::create_dir(folder.join(name)).unwrap();
    }
    let blank = {
        let mut out = Vec::new();
        let img = RgbImage::from_pixel(W, H, Rgb([250, 250, 250]));
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&img)
            .unwrap();
        out
    };
    h.pages(3);
    let sides = [sheet(RED), blank, sheet(BLUE)];
    h.images(
        sides.iter().flat_map(|s| [s.clone(), s.clone()]).collect(),
        W,
        H,
    );
    let r = core.scan(Trigger::Pc).await;
    let ids: Vec<u64> = r.pages.iter().map(|p| p.id).collect();
    assert_eq!(ids.len(), 2, "without the separator");
    assert_eq!(
        core.leave_for_rescue(&ids),
        [ids[1]],
        "only the separator's file is there"
    );
    assert_eq!(core.held_pages(), first.len() + 1);
    let _ = std::fs::remove_dir_all(&dir);
}

fn shown(id: u64, turn: u16, keep: bool) -> Shown {
    Shown { id, turn, keep }
}

const GREEN: [u8; 3] = [20, 150, 40];

#[tokio::test(flavor = "multi_thread")]
async fn what_was_done_with_the_pages_survives_the_crash() {
    let (core, h, dir) = setup("edits").await;
    let p = scan(&core, &h, &[BLUE, RED, GREEN, BLUE, RED]).await;
    let id = |i: usize| p[i].0;
    let green = mark(&core, id(2));
    // the third cut by hand to a small piece, the first deleted, the fifth left out
    let quad = [[480., 476.], [880., 476.], [880., 876.], [480., 876.]];
    let cut = core.recrop(id(2), Frame { angle: 0.0, quad }).unwrap();
    let file = dir.join("dazu.png");
    RgbImage::from_pixel(900, 700, Rgb([200, 200, 40]))
        .save(&file)
        .unwrap();
    let added = core.add_files(&[file], None).unwrap()[0].clone();
    let order = [
        shown(id(3), 90, true),
        shown(added.id, 180, true),
        shown(cut.id, 0, true),
        shown(id(1), 0, true),
        shown(id(4), 270, false),
    ];
    core.keep_edits(1, &order, &[id(0), id(2)]);
    // and once more with something else: the last word counts
    core.keep_edits(1, &order[..], &[id(0)]);
    drop(core);

    for again in 0..2 {
        let (core, _h) = start(&dir).await;
        assert_eq!(core.rescue_info().pages, 6);
        let r = core.rescue_open();
        let turns: Vec<_> = r.pages.iter().map(|p| (p.rotate, p.keep)).collect();
        let want = [(90, true), (180, true), (0, true), (0, true), (270, false)];
        assert_eq!(turns[..5], want.map(|(t, k)| (t, Some(k))), "{again}");
        assert_eq!(r.pages[5].keep, Some(false), "the deleted page is there");
        let kept = save_order(&r.pages, true);
        assert_eq!(kept.len(), 4);
        assert!(near(mark(&core, r.pages[0].id), BLUE));
        assert_eq!((r.pages[1].width, r.pages[1].height), (900, 700));
        assert_eq!((r.pages[2].width, r.pages[2].height), (400, 400));
        let img = image::load_from_memory(&core.page_jpeg(r.pages[2].id).unwrap());
        assert!(near(img.unwrap().to_rgb8().get_pixel(60, 60).0, green));
        assert!(near(mark(&core, r.pages[3].id), RED));
        assert_eq!(core.held_pages(), 6, "nothing is held twice");
        if again == 1 {
            core.discard(&r.pages.iter().map(|p| p.id).collect::<Vec<_>>());
            assert!(on_disk(&dir).is_empty());
        }
    }
    let (core, _h) = start(&dir).await;
    assert_eq!(core.rescue_info().pages, 0);
    assert_eq!(std::fs::read_dir(dir.join(DIR)).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn scans_looked_at_together_are_saved_together_after_the_crash() {
    let (core, h, dir) = setup("together").await;
    let mut ids: Vec<u64> = Vec::new();
    for marks in [&[BLUE, RED][..], &[GREEN, BLUE]] {
        ids.extend(scan(&core, &h, marks).await.iter().map(|p| p.0));
    }
    // the second scan were the backs of the first
    let order = core.pair_backs(&ids[..2], &ids[2..]).unwrap();
    core.keep_edits(
        7,
        &order
            .iter()
            .map(|id| shown(*id, 0, true))
            .collect::<Vec<_>>(),
        &[],
    );
    // a scan nobody looked at
    scan(&core, &h, &[RED]).await;
    drop(core);

    let (core, _h) = start(&dir).await;
    let r = core.rescue_next().unwrap();
    let marks: Vec<_> = r.pages.iter().map(|p| mark(&core, p.id)).collect();
    for (m, want) in marks.iter().zip([BLUE, BLUE, RED, GREEN]) {
        assert!(near(*m, want), "{marks:?}");
    }
    assert_eq!(marks.len(), 4);
    let mut s = core.settings();
    let at = s.profiles.iter().position(|p| p.id == s.profile).unwrap();
    s.profiles[at].split = lectoscan_app::profiles::Split::Sheet;
    s.profiles[at].format = Format::Pdf;
    core.set_settings(s).unwrap();
    let all: Vec<u64> = r.pages.iter().map(|p| p.id).collect();
    assert_eq!(
        core.part_sizes(&all),
        [2, 2],
        "front and back are one sheet"
    );
    assert_eq!(core.rescue_next().unwrap().pages.len(), 1);
    assert!(core.rescue_next().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_come_back_when_all_were_left_out_or_the_note_is_broken() {
    let (core, h, dir) = setup("broken").await;
    let p = scan(&core, &h, &[BLUE, RED]).await;
    core.keep_edits(1, &[shown(p[1].0, 0, false), shown(p[0].0, 0, false)], &[]);
    drop(core);
    let (core, _h) = start(&dir).await;
    let r = core.rescue_next().unwrap();
    assert_eq!(save_order(&r.pages, true).len(), 2);
    drop(core);
    for e in std::fs::read_dir(dir.join(DIR)).unwrap() {
        for f in std::fs::read_dir(e.unwrap().path()).unwrap() {
            let f = f.unwrap().path();
            if f.extension().is_some_and(|e| e == "edit") {
                std::fs::write(f, b"{\"set\":").unwrap();
            }
        }
    }
    let (core, _h) = start(&dir).await;
    let r = core.rescue_open();
    assert!(near(mark(&core, r.pages[0].id), BLUE), "as scanned");
    assert_eq!(r.pages.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn joined_pages_come_back_joined() {
    let (core, h, dir) = setup("rejoin").await;
    let p = scan(&core, &h, &[BLUE, RED, GREEN]).await;
    let id = |i: usize| p[i].0;
    // the first cut, joined with the second turned, that with the third, and all of it cut
    let quad = [[80., 76.], [680., 76.], [680., 876.], [80., 876.]];
    let cut = core.recrop(id(0), Frame { angle: 0.0, quad }).unwrap();
    let two = core.join_pages((cut.id, 0), (id(1), 180), true).unwrap();
    let three = core.join_pages((two.id, 0), (id(2), 0), false).unwrap();
    let (w, h_all) = (three.width as f32, three.height as f32);
    let quad = [[0., 0.], [w - 100., 0.], [w - 100., h_all], [0., h_all]];
    let all = core.recrop(three.id, Frame { angle: 0.0, quad }).unwrap();
    core.keep_edits(1, &[shown(all.id, 90, true)], &[]);
    let before = core.page_jpeg(all.id).unwrap();
    drop(core);

    let (core, _h) = start(&dir).await;
    let r = core.rescue_open();
    assert_eq!(r.pages.len(), 1);
    let back = &r.pages[0];
    assert_eq!(
        (back.width, back.height, back.rotate, back.keep),
        (all.width, all.height, 90, Some(true))
    );
    let open = |j: &[u8]| image::load_from_memory(j).unwrap().to_rgb8();
    let (a, b) = (open(&before), open(&core.page_jpeg(back.id).unwrap()));
    for at in [(200, 200), (500, 450), (1200, 900), (450, 2300)] {
        assert!(
            near(a.get_pixel(at.0, at.1).0, b.get_pixel(at.0, at.1).0),
            "{at:?}"
        );
    }
    assert_eq!(core.held_pages(), 1, "its parts are no pages of their own");
    core.keep_edits(2, &[shown(back.id, 0, true)], &[]);
    drop(core);

    // one of its files is gone: the others come one by one
    std::fs::remove_file(&on_disk(&dir)[1]).unwrap();
    let (core, _h) = start(&dir).await;
    let r = core.rescue_open();
    assert_eq!((r.pages.len(), core.held_pages()), (2, 2));
    core.discard(&r.pages.iter().map(|p| p.id).collect::<Vec<_>>());
    drop(core);
    let (core, _h) = start(&dir).await;
    assert_eq!(core.rescue_info().pages, 0);
    let _ = std::fs::remove_dir_all(&dir);
}
