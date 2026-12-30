//! The app with a network scanner of another maker, from the choice to the saved PDF. The scanner
//! is Lectoscan's own AirScan server with a simulated ScanSnap behind it.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lectoscan_airscan::fake::State;
use lectoscan_app::core::{AppDirs, Connection, Core, Poll, save_order};
use lectoscan_app::i18n::{t, tf};
use lectoscan_app::secrets::MemoryStore;
use lectoscan_app::settings::SaneScanner;
use lectoscan_escl::{Config, Running};
use lectoscan_net::Trigger;
use lectoscan_net::fake::{FakeHandle, FakeScanner};

const IDENTITY: &str = r#"{"host_id":"1122334455667788","host_mac":"020000000001","host_port":0,
  "json_calls":[{"sub":"0x0410","request":{"current_user_id":"user-1"}},{"sub":"0x0610","request":{"prof_id":"prof-1"}}]}"#;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-other-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The scanner in the network.
struct Printer {
    core: Arc<Core>,
    h: FakeHandle,
    server: Running,
    dir: PathBuf,
}

impl Printer {
    async fn start(name: &str) -> Printer {
        let dir = temp(&format!("{name}-printer"));
        std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
        let (ep, h) = FakeScanner::start().await;
        let core = Arc::new(
            Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
                .with_secret_store(Arc::new(MemoryStore::default())),
        );
        core.connect().await;
        let cfg = Config {
            bind: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            port: Some(0),
            announce: false,
            ..Config::default()
        };
        let server = lectoscan_escl::start(core.clone(), &dir, &cfg)
            .await
            .unwrap();
        Printer {
            core,
            h,
            server,
            dir,
        }
    }

    fn entry(&self) -> SaneScanner {
        let address = format!("http://127.0.0.1:{}/eSCL", self.server.port);
        SaneScanner::in_network(&address, "", "Made-up Jet")
    }

    async fn stop(self) {
        self.server.stop().await;
        self.core.shutdown().await;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A printed side, 300 dpi.
fn side(level: u8) -> Vec<u8> {
    let img = image::RgbImage::from_fn(2480, 3508, |x, y| {
        let print = (300..2200).contains(&x) && (400..3000).contains(&y) && (y / 24) % 4 == 0;
        image::Rgb(
            [if print && (x / 14) % 3 != 0 {
                level
            } else {
                250
            }; 3],
        )
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

fn app(name: &str) -> (Core, PathBuf) {
    let dir = temp(name);
    std::fs::write(
        dir.join("settings.json"),
        serde_json::json!({"language": "en", "auto_rotate": false, "ocr": false, "folder": dir.join("out")})
            .to_string(),
    )
    .unwrap();
    (Core::new(AppDirs { base: dir.clone() }), dir)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stack_from_another_makers_scanner_becomes_a_pdf() {
    let printer = Printer::start("pdf").await;
    let (core, dir) = app("pdf");
    assert!(core.sane().is_none());
    core.choose_sane(Some(printer.entry())).await.unwrap();
    assert!(core.is_set_up(), "nothing to pair");
    let c = core.connect().await;
    assert_eq!(c, Connection::Connected);
    let text = tf("status.connected_model", &[("model", "Made-up Jet")]);
    assert_eq!(core.connection_text(&c), text);

    printer
        .h
        .images((0..6).map(|i| side(i * 20)).collect(), 2480, 3508);
    printer.h.pages(3);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.error, None);
    assert_eq!(r.pages.len(), 6, "three sheets, both sides");
    assert!(r.pages.iter().step_by(2).all(|p| p.side == "front"));
    let order = save_order(&r.pages, false);
    core.save_pdf(&order, None).await.unwrap();
    let saved: Vec<_> = std::fs::read_dir(dir.join("out")).unwrap().collect();
    assert_eq!(saved.len(), 1);
    let size = saved[0].as_ref().unwrap().metadata().unwrap().len();
    assert!(size > 100_000, "six printed pages: {size}");
    // a second scan on the same connection
    printer.h.pages(1);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!((r.error, r.pages.len()), (None, 2));

    // no paper: said so, and the scanner stays connected
    printer.h.pages(0);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.error, Some(t("net.feeder_empty")));
    assert_eq!(core.connect().await, Connection::Connected);
    core.shutdown().await;
    printer.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn paper_put_in_starts_a_scan_when_a_profile_wants_it() {
    let printer = Printer::start("paper").await;
    let (core, dir) = app("paper");
    core.choose_sane(Some(printer.entry())).await.unwrap();
    core.connect().await;
    printer.h.pages(1);
    let polls = async |core: &Core, d: Duration| {
        let until = tokio::time::Instant::now() + d;
        while tokio::time::Instant::now() < until {
            printer.core.poll().await.unwrap();
            if core.poll().await.unwrap() == Poll::Paper {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    };
    assert!(
        !polls(&core, Duration::from_secs(3)).await,
        "nobody asked for it"
    );
    printer.h.pages(0);
    let mut s = core.settings();
    s.profiles[0].scan_on_paper = true;
    s.paper_settle_secs = 1;
    core.set_settings(s).unwrap();
    assert!(!polls(&core, Duration::from_secs(3)).await, "nothing is in");
    printer.h.pages(1);
    assert!(polls(&core, Duration::from_secs(12)).await);
    core.shutdown().await;
    printer.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_laid_on_the_glass_one_by_one_become_one_pdf() {
    let printer = lectoscan_airscan::fake::Printer::start(State {
        feeder: Some("ScannerAdfEmpty"),
        pages: [10, 60, 110].map(side).into(),
        ..State::default()
    })
    .await;
    let (core, dir) = app("glass");
    let entry = SaneScanner::in_network(&printer.address(), "", "Made-up Jet");
    core.choose_sane(Some(entry)).await.unwrap();
    core.connect().await;
    assert!(!core.on_glass());
    let mut doc = core.scan(Trigger::Pc).await;
    assert_eq!((doc.error.clone(), doc.pages.len()), (None, 1));
    assert!(core.on_glass());
    for _ in 0..2 {
        let more = core.scan(Trigger::Pc).await;
        lectoscan_app::feeder::append(&mut doc, more);
    }
    let sheets: Vec<u32> = doc.pages.iter().map(|p| p.sheet).collect();
    assert_eq!(sheets, [1, 2, 3]);
    core.save_pdf(&save_order(&doc.pages, false), None)
        .await
        .unwrap();
    assert_eq!(std::fs::read_dir(dir.join("out")).unwrap().count(), 1);

    // an empty feeder does not lock the Scan button: there is the glass
    let mut s = core.settings();
    s.profiles[0].scan_on_paper = true;
    core.set_settings(s).unwrap();
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    assert_eq!(core.paper_loaded(), None);
    // a stack in the feeder is a document of its own again
    {
        let mut st = printer.state();
        st.feeder = Some("ScannerAdfLoaded");
        st.pages = [10, 60].map(side).into();
    }
    let r = core.scan(Trigger::Pc).await;
    assert_eq!((r.error, r.pages.len()), (None, 2));
    assert!(!core.on_glass());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn backs_scanned_after_the_stack_was_turned_over_go_behind_their_fronts() {
    let printer = lectoscan_airscan::fake::Printer::start(State {
        feeder: Some("ScannerAdfLoaded"),
        pages: [10, 20, 30].map(side).into(),
        ..State::default()
    })
    .await;
    let (core, dir) = app("backs");
    let entry = SaneScanner::in_network(&printer.address(), "", "Made-up Jet");
    core.choose_sane(Some(entry)).await.unwrap();
    core.connect().await;
    let ids =
        |r: &lectoscan_app::core::ScanResult| r.pages.iter().map(|p| p.id).collect::<Vec<_>>();
    let fronts = ids(&core.scan(Trigger::Pc).await);
    assert_eq!(fronts.len(), 3);
    assert!(core.one_side());
    // turned over as a whole: the last sheet's back comes first
    printer.state().pages = [31, 21, 11].map(side).into();
    let backs = ids(&core.scan(Trigger::Pc).await);

    let mut s = core.settings();
    s.profiles[0].split = lectoscan_app::profiles::Split::Sheet;
    core.set_settings(s).unwrap();
    let apart = [&fronts[..], &backs[..]].concat();
    assert_eq!(core.part_sizes(&apart).len(), 6, "a sheet each before");
    for (f, b) in [
        (&fronts[..2], &backs[..]),
        (&[], &[]),
        (&fronts[..], &[7, 8, 9]),
    ] {
        assert_eq!(core.pair_backs(f, b), None, "nothing is guessed");
    }
    let order = core.pair_backs(&fronts, &backs).unwrap();
    let want = [
        fronts[0], backs[2], fronts[1], backs[1], fronts[2], backs[0],
    ];
    assert_eq!(order, want);
    assert_eq!(
        core.part_sizes(&order),
        [2, 2, 2],
        "front and back are one sheet"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scanner_with_a_new_address_is_found_by_its_id() {
    use lectoscan_airscan::{Found, fake::Printer};
    let pages = || State {
        pages: [side(10)].into(),
        ..State::default()
    };
    let (other, moved) = (Printer::start(pages()).await, Printer::start(pages()).await);
    let found = |p: &Printer, uuid: &str| Found {
        name: "Made-up Jet".into(),
        uuid: uuid.into(),
        address: p.address(),
    };
    // the same model twice, only the ID tells them apart
    let list = vec![found(&other, "id-2"), found(&moved, "id-1")];
    let (core, dir) = app("moved");
    let core = core.with_network_search(move || list.clone());
    // nobody listens at the old address
    let old = "http://127.0.0.1:9/eSCL";
    core.choose_sane(Some(SaneScanner::in_network(old, "id-1", "Office")))
        .await
        .unwrap();
    assert_eq!(core.connect().await, Connection::Connected);
    let r = core.scan(Trigger::Pc).await;
    assert_eq!((r.error, r.pages.len()), (None, 1));
    assert!(moved.state().pages.is_empty() && !other.state().pages.is_empty());
    // the new address is kept, and the name people gave it
    let kept = lectoscan_app::settings::Settings::load(&dir).sane.unwrap();
    let new = moved.address();
    assert_eq!(
        (kept.network(), kept.label.as_str()),
        (Some((new.as_str(), "id-1")), "Office")
    );

    // another one is never taken for it
    core.choose_sane(Some(SaneScanner::in_network(old, "id-3", "Office")))
        .await
        .unwrap();
    assert_eq!(
        core.connect().await,
        Connection::Failed(tf("sane.not_found", &[("name", "Office")]))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_diagnostics_say_what_the_scanner_can_do_but_not_whose_it_is() {
    let printer = lectoscan_airscan::fake::Printer::start(State {
        feeder: Some("ScannerAdfLoaded"),
        pages: [side(10)].into(),
        ..State::default()
    })
    .await;
    let env = lectoscan_app::diag::Environment {
        os: "Testsystem".into(),
        webview: None,
    };
    let (core, dir) = app("diagnostics");
    let label = "Erikas Drucker";
    let entry = SaneScanner::in_network(&printer.address(), "4509a320-00a0-008f", label);
    core.choose_sane(Some(entry)).await.unwrap();
    core.connect().await;
    core.scan(Trigger::Pc).await;
    let text = core.diagnostics(&env);
    for s in [label, "4509a320", "127.0.0.1"] {
        assert!(!text.contains(s), "{s}:\n{text}");
    }
    for s in [
        "AirScan (eSCL) 2.",
        "glass: 2",
        "both sides: no",
        " dpi",
        "JPEG",
    ] {
        assert!(text.contains(s), "{s}:\n{text}");
    }
    // the model's own name is what a report needs
    let own = text.lines().find(|l| l.contains("AirScan (eSCL)")).unwrap();
    let own = own.trim().split(", AirScan").next().unwrap().to_owned();
    core.choose_sane(Some(SaneScanner::in_network(&printer.address(), "", &own)))
        .await
        .unwrap();
    core.connect().await;
    let text = core.diagnostics(&env);
    assert!(
        text.contains(&format!("connected through AirScan: {own}")),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scanner_that_is_off_is_said_by_its_name() {
    let printer = Printer::start("off").await;
    let entry = printer.entry();
    printer.stop().await;
    let (core, dir) = app("off");
    core.choose_sane(Some(entry)).await.unwrap();
    assert_eq!(
        core.connect().await,
        Connection::Failed(tf("sane.not_found", &[("name", "Made-up Jet")]))
    );
    // back to the ScanSnap
    core.choose_sane(None).await.unwrap();
    assert!(core.sane().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
