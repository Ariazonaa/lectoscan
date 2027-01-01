//! A made-up printer that behaves as difficult ones are reported to.

use lectoscan_airscan::fake::{Printer, State};
use lectoscan_airscan::{Area, Scanner, Source};
use lectoscan_net::{Error, Page, ScanSettings, Stop};

/// Smallest JPEG with a size: 8 x 8.
fn jpeg(n: u8) -> Vec<u8> {
    let img = image::GrayImage::from_pixel(8, 8, image::Luma([n * 20]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut out)
        .encode_image(&img)
        .unwrap();
    out
}

fn loaded(pages: u8) -> State {
    State {
        feeder: Some("ScannerAdfLoaded"),
        pages: (1..=pages).map(jpeg).collect(),
        ..State::default()
    }
}

async fn start(s: State) -> (Printer, Scanner) {
    let p = Printer::start(s).await;
    let s = Scanner::open(&p.address()).await.unwrap();
    (p, s)
}

async fn scan(s: &Scanner) -> (Result<Source, Error>, Vec<Page>) {
    let mut pages = Vec::new();
    let r = s.scan_each(ScanSettings::DEFAULT, Area::A4, |p| pages.push(p));
    (r.await, pages)
}

#[tokio::test]
async fn it_waits_asks_again_and_tidies_up() {
    let (p, s) = start(State {
        slow: true,
        breaks: 2,
        ..loaded(3)
    })
    .await;
    let (r, pages) = scan(&s).await;
    assert_eq!(r.unwrap(), Source::Feeder { both_sides: false });
    let sheets: Vec<u32> = pages.iter().map(|p| p.sheet).collect();
    assert_eq!(sheets, [1, 2, 3]);
    let got: Vec<Vec<u8>> = pages.into_iter().map(|p| p.jpeg).collect();
    assert_eq!(got, [jpeg(1), jpeg(2), jpeg(3)], "nothing missing or twice");
    assert!(p.tidied().await, "some stay busy without it");
}

#[tokio::test]
async fn the_glass_when_there_is_no_paper_in_the_feeder() {
    for feeder in [None, Some("ScannerAdfEmpty")] {
        let (_, s) = start(State {
            feeder,
            ..loaded(2)
        })
        .await;
        // a page at a time, as they are laid on
        for n in 1..=2 {
            let (r, pages) = scan(&s).await;
            assert_eq!(r.unwrap(), Source::Glass, "{feeder:?}");
            assert_eq!(pages.len(), 1);
            assert_eq!(pages[0].jpeg, jpeg(n));
        }
    }
}

#[tokio::test]
async fn a_jam_keeps_the_pages_before_it() {
    let (p, s) = start(State {
        jams: true,
        ..loaded(2)
    })
    .await;
    let (r, pages) = scan(&s).await;
    assert!(matches!(r, Err(Error::Scanner(s)) if s.is_paper_jam()));
    assert_eq!(pages.len(), 2);
    assert!(p.tidied().await);
}

#[tokio::test]
async fn a_scan_nobody_waits_for_is_taken_back() {
    let (p, s) = start(State {
        breaks: 3,
        ..loaded(9)
    })
    .await;
    let short = std::time::Duration::from_millis(600);
    assert!(tokio::time::timeout(short, scan(&s)).await.is_err());
    assert!(p.tidied().await);
}

#[tokio::test]
async fn the_person_stops_between_two_pages() {
    let (p, s) = start(State {
        strict: true,
        ..loaded(5)
    })
    .await;
    let stop = Stop::default();
    let mut pages = 0;
    let r = s.scan_until(ScanSettings::DEFAULT, Area::A4, &stop, |_| {
        pages += 1;
        if pages == 2 {
            stop.ask();
        }
    });
    assert!(matches!(r.await, Err(Error::Cancelled)));
    assert_eq!(pages, 2);
    assert!(!p.state().job, "the job is taken back");
    let (r, pages) = scan(&s).await;
    r.unwrap();
    assert_eq!(pages.len(), 3, "the next scan");
}

#[tokio::test]
async fn stopped_before_the_job_there_is_none() {
    let (p, s) = start(loaded(2)).await;
    let stop = Stop::default();
    stop.ask();
    let r = s.scan_until(ScanSettings::DEFAULT, Area::A4, &stop, |_| panic!("a page"));
    assert!(matches!(r.await, Err(Error::Cancelled)));
    assert!(!p.state().asked.iter().any(|a| a.starts_with("POST")));
}

/// Who waits for a silent printer gives up: the job is taken back before the next scan asks.
#[tokio::test]
async fn the_next_scan_waits_until_the_job_is_taken_back() {
    let (p, s) = start(State {
        strict: true,
        silent: true,
        ..loaded(2)
    })
    .await;
    let short = std::time::Duration::from_millis(400);
    assert!(tokio::time::timeout(short, scan(&s)).await.is_err());
    p.state().silent = false;
    let (r, pages) = scan(&s).await;
    r.unwrap();
    assert!(!pages.is_empty());
    s.release().await;
    assert!(!p.state().job);
}
