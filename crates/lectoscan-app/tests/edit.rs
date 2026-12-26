//! Changing held pages by hand, end to end with the test scanner: a frame of the user's own
//! (size, content, turn), two pages joined both ways, pages added from files, a page moved to
//! another document of a split scan. The pages are made-up A6 sheets at 300 dpi.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{Rgb, RgbImage};
use lectoscan_app::core::{AppDirs, Core, save_order};
use lectoscan_app::profiles::{ColorMode, Format, Split};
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

/// The scan: the feeder's width at 300 dpi for an A6 sheet with some feeder around it.
const W: u32 = 1400;
const H: u32 = 1900;

/// A core talking to the test scanner; the active profile saves colour PDFs without text
/// recognition and without turning pages by their text, splitting as `split` says.
async fn setup(name: &str, split: Split) -> (Arc<Core>, FakeHandle, PathBuf) {
    let dir = std::env::temp_dir().join(format!("lectoscan-edit-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let mut p = core.settings().active().cloned().unwrap();
    p.folder = dir.join("out");
    p.name_pattern = "Scan {nr}".into();
    p.ocr = false;
    p.auto_rotate = false;
    p.crop = true;
    p.dpi = 300;
    p.color = ColorMode::Color;
    p.format = Format::Pdf;
    p.duplex = true;
    p.split = split;
    core.save_profile(p).unwrap();
    (core, h, dir)
}

fn jpeg(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(img)
        .unwrap();
    out
}

/// An A6 sheet (1240 x 1748) on the grey feeder, straight, its top left corner at (80, 76),
/// with a blue square of 200 px at (400, 400) on the sheet and lines of print below it.
fn sheet() -> RgbImage {
    RgbImage::from_fn(W, H, |x, y| {
        let (u, v) = (x as i64 - 80, y as i64 - 76);
        let on = (0..1240).contains(&u) && (0..1748).contains(&v);
        let edge = on && (u < 3 || v < 3 || u > 1236 || v > 1744);
        if !on {
            Rgb([236, 236, 236])
        } else if edge {
            Rgb([185, 185, 185])
        } else if (400..600).contains(&u) && (400..600).contains(&v) {
            Rgb([20, 40, 200])
        } else if (150..1100).contains(&u) && (800..1400).contains(&v) && (v / 18) % 3 == 0 {
            Rgb([30, 30, 30])
        } else {
            Rgb([250, 250, 250])
        }
    })
}

/// A sheet side filling the scan: slightly uneven white paper, with `text` lines of print.
fn paper(text: bool) -> Vec<u8> {
    jpeg(&RgbImage::from_fn(W, H, |x, y| {
        let shade = 240 + ((x / 40 + y / 60) % 9) as u8;
        let print = text && (200..1000).contains(&x) && y > 300 && y < 900 && (y / 18) % 3 == 0;
        let g = if print { 30 } else { shade };
        Rgb([g, g, g])
    }))
}

fn plain() -> Vec<u8> {
    paper(true)
}

/// Scans `sides` (front and back of each sheet); returns the pages to save, blank ones left
/// out.
async fn scan(core: &Core, h: &FakeHandle, sides: Vec<Vec<u8>>) -> Vec<(u64, u16)> {
    h.pages((sides.len() / 2) as u32);
    h.images(sides, W, H);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    save_order(&r.pages, true)
}

fn decode(jpeg: &[u8]) -> RgbImage {
    image::load_from_memory(jpeg).unwrap().to_rgb8()
}

/// The page `id` as it is saved as JPEG (turned upright as saving turns it).
async fn saved_image(core: &Core, id: u64, turn: u16) -> RgbImage {
    let files = core
        .render(&[(id, turn)], Format::Jpeg, false)
        .await
        .unwrap();
    decode(&files[0])
}

fn blue(p: &Rgb<u8>) -> bool {
    p.0[2] > 150 && p.0[0] < 100
}

#[tokio::test]
async fn a_frame_of_my_own_cuts_that_part_and_the_old_page_stays() {
    let (core, h, dir) = setup("frame", Split::Off).await;
    let order = scan(&core, &h, vec![jpeg(&sheet()), plain()]).await;
    let id = order[0].0;
    // the automatic frame: the sheet, straight, with its margin
    let auto = core.page_frame(id).unwrap();
    assert!(auto.automatic);
    assert_eq!((auto.width, auto.height), (W, H));
    assert!(auto.angle.abs() < 0.2, "{auto:?}");
    let [tl, _, br, _] = auto.quad;
    assert!(
        (tl[0] - 80.0).abs() < 25.0 && (tl[1] - 76.0).abs() < 25.0,
        "{auto:?}"
    );
    assert!(
        (br[0] - 1320.0).abs() < 25.0 && (br[1] - 1824.0).abs() < 25.0,
        "{auto:?}"
    );
    // my frame: 300 x 300 around the blue square, which sits at (480..680, 476..676) in the scan
    let mine = Frame {
        angle: 0.0,
        quad: [
            [430.0, 426.0],
            [730.0, 426.0],
            [730.0, 726.0],
            [430.0, 726.0],
        ],
    };
    let held = core.held_pages();
    let cut = core.recrop(id, mine).unwrap();
    assert_ne!(cut.id, id);
    assert_eq!((cut.width, cut.height), (300, 300));
    assert_eq!(core.held_pages(), held + 1, "the old page stays for undo");
    let img = decode(&core.page_jpeg(cut.id).unwrap());
    assert_eq!(img.dimensions(), (300, 300));
    assert!(blue(img.get_pixel(150, 150)));
    assert!(!blue(img.get_pixel(20, 20)));
    // the frame editor shows my frame next time
    let again = core.page_frame(cut.id).unwrap();
    assert!(!again.automatic);
    assert_eq!(again.quad, mine.quad);
    // the old page is untouched
    assert!(decode(&core.page_jpeg(id).unwrap()).width() > 1200);
    // saved, the PDF page has the frame's size: 300 px at 300 dpi are one inch, 72 points
    let saved = core
        .save_pdf(&[(cut.id, 0)], Some("Rahmen"))
        .await
        .unwrap()
        .path
        .unwrap();
    let pdf = String::from_utf8_lossy(&std::fs::read(saved).unwrap()).into_owned();
    assert!(
        pdf.contains("/MediaBox [0 0 72 72]"),
        "{}",
        &pdf[..pdf.len().min(600)]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_automatic_profile_keeps_my_frame_when_it_prepares_the_page_again() {
    let (core, h, dir) = setup("auto", Split::Off).await;
    // the automatic profile scans in colour; its documents profile saves grey (chosen first:
    // the settings' scan values go into the active profile)
    let auto = core
        .settings()
        .profiles
        .iter()
        .find(|p| p.automatic)
        .cloned()
        .unwrap();
    core.select_profile(&auto.id).unwrap();
    let mut s = core.settings();
    for p in s.profiles.iter_mut().filter(|p| !p.automatic) {
        p.color = ColorMode::Gray;
        p.folder = dir.join("out");
        p.ocr = false;
        p.auto_rotate = false;
    }
    core.set_settings(s).unwrap();
    let order = scan(&core, &h, vec![jpeg(&sheet()), plain()]).await;
    let mine = Frame {
        angle: 0.0,
        quad: [
            [430.0, 426.0],
            [730.0, 426.0],
            [730.0, 726.0],
            [430.0, 726.0],
        ],
    };
    let cut = core.recrop(order[0].0, mine).unwrap();
    let saved = core.save_auto(&[(cut.id, 0)], auto, &[]).await.unwrap();
    let path = saved.parts[0].path.clone().unwrap();
    let pdf = String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned();
    assert!(pdf.contains("/MediaBox [0 0 72 72]"), "the frame stays");
    assert!(pdf.contains("/DeviceGray"), "prepared again in grey");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_turned_frame_turns_the_page_and_odd_frames_are_refused() {
    let (core, h, dir) = setup("angle", Split::Off).await;
    let order = scan(&core, &h, vec![jpeg(&sheet()), plain()]).await;
    let id = order[0].0;
    // the whole scan turned by 5 degrees: the size stays, the square moves
    let turned = Frame {
        angle: 5.0,
        ..Frame::whole(W, H)
    };
    let p = core.recrop(id, turned).unwrap();
    assert_eq!((p.width, p.height), (W, H));
    let img = decode(&core.page_jpeg(p.id).unwrap());
    // the square's middle (580, 576) turns around (700, 950) by 5 degrees clockwise
    let (dx, dy) = (580.0f32 - 700.0, 576.0f32 - 950.0);
    let (s, c) = 5f32.to_radians().sin_cos();
    let (x, y) = (700.0 + dx * c - dy * s, 950.0 + dx * s + dy * c);
    assert!(blue(img.get_pixel(x as u32, y as u32)), "({x}, {y})");
    assert!(!blue(img.get_pixel(560, 380)));
    // the original, uncut: the whole scan unturned
    let whole = core.recrop(id, Frame::whole(W, H)).unwrap();
    assert_eq!((whole.width, whole.height), (W, H));
    // crossed corners
    let crossed = Frame {
        angle: 0.0,
        quad: [[10.0, 10.0], [500.0, 500.0], [500.0, 10.0], [10.0, 500.0]],
    };
    let e = core.recrop(id, crossed).unwrap_err();
    assert!(e.contains("Rahmen"), "{e}");
    let steep = Frame {
        angle: 80.0,
        ..Frame::whole(W, H)
    };
    assert!(core.recrop(id, steep).is_err());
    assert!(core.recrop(999_999, Frame::whole(W, H)).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn two_pages_join_side_by_side_and_one_above_the_other() {
    let (core, h, dir) = setup("join", Split::Off).await;
    let order = scan(
        &core,
        &h,
        vec![jpeg(&sheet()), plain(), jpeg(&sheet()), plain()],
    )
    .await;
    let (a, b) = (order[0].0, order[2].0);
    let (pa, pb) = (
        decode(&core.page_jpeg(a).unwrap()),
        decode(&core.page_jpeg(b).unwrap()),
    );
    let side = core.join_pages((a, 0), (b, 0), true).unwrap();
    assert_eq!(side.width, pa.width() + pb.width());
    assert_eq!(side.height, pa.height().max(pb.height()));
    assert_eq!(side.rotate, 0);
    let img = saved_image(&core, side.id, 0).await;
    assert_eq!(img.dimensions(), (side.width, side.height));
    // both squares: one in each half
    let sq = |img: &RgbImage, x0: u32| {
        (x0..x0 + img.width() / 2)
            .step_by(10)
            .any(|x| blue(img.get_pixel(x, 400 + 76)))
    };
    assert!(sq(&img, 0) && sq(&img, img.width() / 2));
    let stacked = core.join_pages((a, 0), (b, 0), false).unwrap();
    assert_eq!(stacked.width, pa.width().max(pb.width()));
    assert_eq!(stacked.height, pa.height() + pb.height());
    // turned as shown: the second page lies on its side
    let mixed = core.join_pages((a, 0), (b, 90), true).unwrap();
    assert_eq!(mixed.width, pa.width() + pb.height());
    assert_eq!(mixed.height, pa.height().max(pb.width()));
    // a joined page can be cut again: its frame is the whole joined page
    let f = core.page_frame(side.id).unwrap();
    assert_eq!((f.width, f.height), (side.width, side.height));
    assert!(core.join_pages((a, 0), (a, 0), true).is_err());
    // both pages stay held for "split again"
    assert!(core.page_jpeg(a).is_some() && core.page_jpeg(b).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

fn png(img: &RgbImage) -> Vec<u8> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    out
}

/// A made-up page 600 x 850 with a blue bar across its top.
fn picture() -> RgbImage {
    RgbImage::from_fn(600, 850, |_, y| {
        if (100..200).contains(&y) {
            Rgb([20, 40, 200])
        } else {
            Rgb([255, 255, 255])
        }
    })
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

#[tokio::test]
async fn pages_come_from_jpeg_png_and_pdf_files() {
    let (core, h, dir) = setup("files", Split::Off).await;
    let order = scan(&core, &h, vec![jpeg(&sheet()), plain()]).await;
    let first = order[0].0;
    let a = write(&dir, "a.jpg", &jpeg(&picture()));
    let b = write(&dir, "b.png", &png(&picture()));
    let pages = core.add_files(&[a, b], Some(first)).unwrap();
    assert_eq!(pages.len(), 2);
    for p in &pages {
        assert_eq!((p.width, p.height), (600, 850));
        let img = decode(&core.page_jpeg(p.id).unwrap());
        assert!(blue(img.get_pixel(300, 150)));
    }
    // saved like scanned pages, in the order given
    let saved = core
        .save_pdf(
            &[(first, 0), (pages[0].id, 0), (pages[1].id, 90)],
            Some("Mit Dateien"),
        )
        .await
        .unwrap()
        .path
        .unwrap();
    let pdf = String::from_utf8_lossy(&std::fs::read(saved).unwrap()).into_owned();
    assert!(pdf.contains("/Count 3"));
    if lectoscan_doc::pdf_pages::supported() {
        let doc = std::fs::read(dir.join("out").join("Mit Dateien.pdf")).unwrap();
        let c = write(&dir, "c.pdf", &doc);
        let pages = core.add_files(&[c], None).unwrap();
        assert_eq!(pages.len(), 3);
        // the PDF's pages at the profile's 300 dpi: the scan's page as it was saved
        let scanned = decode(&core.page_jpeg(first).unwrap());
        assert!(pages[0].width.abs_diff(scanned.width()) <= 3, "{pages:?}");
        // the picture without a resolution counted as A4 (73 dpi): drawn at 300 dpi now
        let big = 600 * 300 / 73;
        assert!(pages[1].width.abs_diff(big) <= 6, "{pages:?}");
        // the third was saved turned: it comes back on its side
        assert!(pages[2].height.abs_diff(big) <= 6, "{pages:?}");
        assert!(pages[2].width > pages[2].height, "{pages:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_file_that_is_no_picture_adds_nothing_and_says_which_it_was() {
    let (core, _h, dir) = setup("badfile", Split::Off).await;
    let good = write(&dir, "gut.jpg", &jpeg(&picture()));
    let mut broken = jpeg(&picture());
    broken.truncate(200);
    let broken = write(&dir, "kaputt.jpg", &broken);
    let text = write(&dir, "notiz.txt", b"just some text");
    let held = core.held_pages();
    let e = core.add_files(&[good.clone(), broken], None).unwrap_err();
    assert!(e.contains("kaputt.jpg"), "{e}");
    assert_eq!(core.held_pages(), held, "all files or none");
    let e = core.add_files(&[text], None).unwrap_err();
    assert!(e.contains("notiz.txt") && e.contains("PNG"), "{e}");
    let e = core.add_files(&[dir.join("fehlt.png")], None).unwrap_err();
    assert!(e.contains("fehlt.png"), "{e}");
    if !lectoscan_doc::pdf_pages::supported() {
        let pdf = write(&dir, "x.pdf", b"%PDF-1.7\n");
        let e = core.add_files(&[pdf], None).unwrap_err();
        assert!(e.contains("Poppler"), "{e}");
    }
    assert_eq!(core.held_pages(), held);
    assert_eq!(core.add_files(&[good], None).unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_page_moves_to_another_document_of_a_split_scan() {
    let (core, h, dir) = setup("move", Split::Separator).await;
    let blank = paper(false);
    // documents of 2 and 1 pages between a blank separator sheet (blank backs left out)
    let order = scan(
        &core,
        &h,
        vec![
            plain(),
            blank.clone(),
            plain(),
            blank.clone(),
            blank.clone(),
            blank.clone(),
            plain(),
            blank,
        ],
    )
    .await;
    let ids: Vec<u64> = order.iter().map(|(id, _)| *id).collect();
    assert_eq!(core.part_sizes(&ids), [2, 1]);
    // the second page of the first document goes to the end of the second one
    let moved = core.move_to_document(ids[1], ids[2]).unwrap();
    assert_ne!(moved.id, ids[1]);
    let now = [ids[0], ids[2], moved.id];
    assert_eq!(core.part_sizes(&now), [1, 2]);
    // undone: the old page is still there and still in its document
    assert_eq!(core.part_sizes(&ids), [2, 1]);
    let saved = core
        .save_parts(&now.iter().map(|id| (*id, 0)).collect::<Vec<_>>(), None)
        .await
        .unwrap();
    assert_eq!(saved.parts.len(), 2);
    assert!(core.move_to_document(ids[0], 999_999).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// How much memory a stack of 50 colour pages at 300 dpi holds (A4 on the feeder, with paper
/// grain and print like a letter): run with `--ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn memory_of_fifty_held_pages() {
    let (core, h, dir) = setup("memory", Split::Off).await;
    let (w, h_px) = (2592u32, 3508u32);
    let page = |seed: u32| {
        let img = RgbImage::from_fn(w, h_px, |x, y| {
            let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503) ^ seed) >> 27;
            let grain = 240 + (n % 8) as u8;
            let (u, v) = (x as i64 - 66, y as i64);
            let on = (0..2480).contains(&u);
            let print = on
                && (250..2200).contains(&u)
                && (400..3200).contains(&v)
                && (v / 25) % 3 == 0
                && ((u / 17) % 7 != 0);
            if !on {
                Rgb([232, 232, 232])
            } else if print {
                Rgb([35, 35, 40])
            } else {
                Rgb([grain, grain, grain - 2])
            }
        });
        let mut out = Vec::new();
        // about the scanner's own quality
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 75)
            .encode_image(&img)
            .unwrap();
        out
    };
    let sides: Vec<Vec<u8>> = (0..50).map(page).collect();
    let sent: usize = sides.iter().map(Vec::len).sum();
    h.pages(25);
    h.images(sides, w, h_px);
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.pages.len(), 50, "{:?}", r.error);
    println!(
        "50 pages: {:.1} MB as sent by the scanner, {:.1} MB held with the pages as scanned",
        sent as f64 / 1e6,
        core.held_bytes() as f64 / 1e6
    );
    let _ = std::fs::remove_dir_all(&dir);
}
