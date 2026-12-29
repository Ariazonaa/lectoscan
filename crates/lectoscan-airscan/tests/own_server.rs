//! Scans through Lectoscan's own eSCL server, with a simulated ScanSnap behind it.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lectoscan_airscan::{Area, Scanner, Source};
use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::secrets::MemoryStore;
use lectoscan_escl::{Config, Running};
use lectoscan_net::fake::{FakeHandle, FakeScanner};
use lectoscan_net::{Error, Page, ScanSettings};
use lectoscan_proto::scsi::Side;

const IDENTITY: &str = r#"{"host_id":"1122334455667788","host_mac":"020000000001","host_port":0,
  "json_calls":[{"sub":"0x0410","request":{"current_user_id":"user-1"}},{"sub":"0x0610","request":{"prof_id":"prof-1"}}]}"#;

struct Rig {
    core: Arc<Core>,
    h: FakeHandle,
    server: Running,
    dir: PathBuf,
    scanner: Scanner,
}

async fn start(name: &str) -> Rig {
    let dir = std::env::temp_dir().join(format!("lectoscan-airscan-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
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
    let scanner = Scanner::open(&format!("http://127.0.0.1:{}/eSCL", server.port))
        .await
        .unwrap();
    Rig {
        core,
        h,
        server,
        dir,
        scanner,
    }
}

impl Rig {
    async fn scan(&self, s: ScanSettings) -> (Result<Source, Error>, Vec<Page>) {
        let mut pages = Vec::new();
        let r = self.scanner.scan_each(s, Area::FULL, |p| pages.push(p));
        (r.await, pages)
    }

    async fn stop(self) {
        self.server.stop().await;
        self.core.shutdown().await;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A grey sheet; its brightness tells which one it is.
fn sheet(level: u8) -> Vec<u8> {
    let img = image::RgbImage::from_fn(1200, 1700, |x, y| {
        let print = (200..1000).contains(&x) && (300..1400).contains(&y) && (y / 20) % 3 == 0;
        image::Rgb([if print { level } else { 250 }; 3])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

fn level(p: &Page) -> u8 {
    let img = image::load_from_memory(&p.jpeg).unwrap().to_luma8();
    assert_eq!((img.width(), img.height()), (p.width, p.height));
    img.pixels().map(|p| p.0[0]).min().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stack_comes_with_fronts_and_backs_in_order() {
    let rig = start("stack").await;
    let c = rig.scanner.capabilities();
    assert!(c.glass.is_none() && c.feeder.is_some() && c.both_sides.is_some());
    assert!(c.name.contains("ScanSnap"), "{}", c.name);
    let levels = [10, 40, 70, 100, 130, 160];
    rig.h.pages(3);
    rig.h
        .images(levels.iter().map(|l| sheet(*l)).collect(), 1200, 1700);
    let (r, pages) = rig.scan(ScanSettings::DEFAULT).await;
    assert_eq!(r.unwrap(), Source::Feeder { both_sides: true });
    let got: Vec<(u32, bool)> = pages
        .iter()
        .map(|p| (p.sheet, p.side == Side::Back))
        .collect();
    let want = [
        (1, false),
        (1, true),
        (2, false),
        (2, true),
        (3, false),
        (3, true),
    ];
    assert_eq!(got, want);
    for (p, l) in pages.iter().zip(levels) {
        assert!(level(p).abs_diff(l) < 15, "{} {l}", level(p));
    }
    // the fronts alone
    rig.h.pages(2);
    let front = ScanSettings {
        duplex: false,
        color: false,
        ..ScanSettings::DEFAULT
    };
    let (r, pages) = rig.scan(front).await;
    assert_eq!(r.unwrap(), Source::Feeder { both_sides: false });
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|p| p.side == Side::Front));
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_feeder_is_said_as_such() {
    let rig = start("empty").await;
    rig.h.pages(0);
    let (r, pages) = rig.scan(ScanSettings::DEFAULT).await;
    assert!(matches!(r, Err(Error::FeederEmpty)), "{r:?}");
    assert!(pages.is_empty());
    // and afterwards a scan works
    rig.h.pages(1);
    rig.core.poll().await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _ = rig.scanner.paper_loaded().await.unwrap();
    rig.stop().await;
}
