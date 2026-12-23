//! The hint that the scanner's glass may be dirty, through the core with a fake scanner.

use image::{Rgb, RgbImage};
use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::profiles::Format;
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

/// Sheet `n` at 150 dpi, a little further aside than the one before, with rows of print and a
/// printed line in its margin; with `dirt` a dark streak at the same place on each.
fn sheet(n: u32, dirt: bool) -> Vec<u8> {
    let left = 20 + 7 * (n * 5 % 9);
    let img = RgbImage::from_fn(1304, 1800, |x, y| {
        let u = x as i64 - i64::from(left);
        let mut g: u8 = match u {
            _ if !(0..1200).contains(&u) || !(20..1780).contains(&y) => 238,
            60..63 => 60,
            120..1100 if y % 34 < 10 && x % 14 < 8 => 50,
            _ => 248,
        };
        if dirt && (640..643).contains(&x) && u >= 0 {
            g = g.saturating_sub(30);
        }
        Rgb([g; 3])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

/// Scans `n` sheets one by one, the first of them number `first`.
async fn scan(core: &Core, h: &FakeHandle, dirt: bool, first: u32, n: u32) {
    core.connect().await;
    for i in first..first + n {
        h.pages(1);
        h.images(vec![sheet(i, dirt)], 1304, 1800);
        let r = core.scan(Trigger::Pc).await;
        assert!(r.error.is_none(), "{:?}", r.error);
        assert_eq!(r.pages.len(), 1);
    }
}

#[tokio::test]
async fn the_same_streak_on_several_sheets_gives_a_hint_until_it_is_gone() {
    let dir = std::env::temp_dir().join(format!("lectoscan-glass-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep);
    let mut s = core.settings();
    assert!(!s.glass_check, "off until switched on");
    s.dpi = 150;
    s.duplex = false;
    s.auto_rotate = false;
    s.crop = false;
    s.name_pattern = "Scan".into();
    core.set_settings(s).unwrap();
    let change = |f: &dyn Fn(&mut lectoscan_app::settings::Settings)| {
        let mut s = core.settings();
        f(&mut s);
        core.set_settings(s).unwrap();
    };

    scan(&core, &h, true, 0, 5).await;
    assert!(!core.glass_dirty(), "not looked at while off");

    change(&|s| s.glass_check = true);
    scan(&core, &h, false, 0, 5).await;
    assert!(!core.glass_dirty(), "the printed line moves with its sheet");
    // over several scans
    scan(&core, &h, true, 5, 2).await;
    assert!(!core.glass_dirty(), "two sheets are not enough");
    scan(&core, &h, true, 7, 2).await;
    assert!(core.glass_dirty());
    let log = std::fs::read_dir(dir.join("logs"))
        .unwrap()
        .map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap())
        .collect::<String>();
    assert_eq!(log.matches("glass may be dirty").count(), 1);

    // photos are not looked at: neither dirt nor proof that it is gone
    let format = |f: Format| {
        let mut p = core.settings().active().unwrap().clone();
        p.format = f;
        core.save_profile_secrets(p, None, None).unwrap();
        assert_eq!(core.settings().active().unwrap().format, f);
    };
    format(Format::Jpeg);
    scan(&core, &h, false, 9, 3).await;
    assert!(core.glass_dirty());
    format(Format::Pdf);
    scan(&core, &h, false, 12, 3).await;
    assert!(!core.glass_dirty(), "wiped");
    let _ = std::fs::remove_dir_all(&dir);
}
