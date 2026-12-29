//! A made-up printer that behaves as difficult ones are reported to.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use lectoscan_airscan::{Area, Scanner, Source};
use lectoscan_net::{Error, Page, ScanSettings};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const CAPS: &str = r#"<scan:ScannerCapabilities xmlns:scan="s" xmlns:pwg="p"><pwg:Version>2.0</pwg:Version>
<pwg:MakeAndModel>Made-up Jet</pwg:MakeAndModel><scan:Platen><scan:PlatenInputCaps><scan:MaxWidth>2550</scan:MaxWidth>
<scan:MaxHeight>3508</scan:MaxHeight><scan:SettingProfiles><scan:SettingProfile><scan:ColorModes><scan:ColorMode>RGB24</scan:ColorMode>
</scan:ColorModes><pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat><scan:DiscreteResolution><scan:XResolution>300</scan:XResolution>
<scan:YResolution>300</scan:YResolution></scan:DiscreteResolution></scan:SettingProfile></scan:SettingProfiles></scan:PlatenInputCaps>
</scan:Platen>ADF</scan:ScannerCapabilities>"#;

#[derive(Default)]
struct Printer {
    /// Requests as `GET /path`.
    asked: Mutex<Vec<String>>,
    /// What the feeder says; none: no feeder.
    feeder: Mutex<Option<&'static str>>,
    pages: usize,
    given: AtomicUsize,
    /// The connection breaks this often in the middle of the first page.
    breaks: AtomicUsize,
    /// The feeder jams after the last page.
    jams: bool,
}

/// Smallest JPEG with a size: 8 x 8.
fn jpeg(n: usize) -> Vec<u8> {
    let img = image::GrayImage::from_pixel(8, 8, image::Luma([n as u8 * 40]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut out)
        .encode_image(&img)
        .unwrap();
    out
}

impl Printer {
    async fn start(self) -> (Arc<Printer>, Scanner) {
        let me = Arc::new(self);
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let p = me.clone();
        tokio::spawn(async move {
            loop {
                let (s, _) = l.accept().await.unwrap();
                tokio::spawn(p.clone().serve(s));
            }
        });
        let s = Scanner::open(&format!("http://127.0.0.1:{port}/eSCL/")).await;
        (me, s.unwrap())
    }

    async fn serve(self: Arc<Self>, mut s: tokio::net::TcpStream) {
        let mut head = Vec::new();
        let mut buf = [0; 4096];
        let end = loop {
            let n = s.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                return;
            }
            head.extend_from_slice(&buf[..n]);
            if let Some(i) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
        };
        let text = String::from_utf8_lossy(&head[..end]).into_owned();
        let len = text
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|v| v.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        while head.len() < end + len {
            let n = s.read(&mut buf).await.unwrap();
            head.extend_from_slice(&buf[..n]);
        }
        let line: Vec<&str> = text.split(' ').take(2).collect();
        let line = line.join(" ");
        self.asked.lock().unwrap().push(line.clone());
        let feeder = *self.feeder.lock().unwrap();
        let (status, extra, body): (&str, &str, Vec<u8>) = match line.as_str() {
            "GET /eSCL/ScannerCapabilities" => {
                let adf = CAPS.split("<scan:Platen>").nth(1).unwrap();
                let adf = adf.split("</scan:Platen>").next().unwrap();
                let adf = format!(
                    "<scan:Adf>{}</scan:Adf>",
                    adf.replace("PlatenInputCaps", "AdfSimplexInputCaps")
                );
                let adf = if feeder.is_some() { adf } else { String::new() };
                ("200 OK", "", CAPS.replace("ADF", &adf).into_bytes())
            }
            "GET /eSCL/ScannerStatus" => {
                let gone = self.given.load(Ordering::SeqCst) >= self.pages;
                let f = if self.jams && gone {
                    Some("ScannerAdfJam")
                } else {
                    feeder
                };
                let f = f
                    .map(|f| format!("<s:AdfState>{f}</s:AdfState>"))
                    .unwrap_or_default();
                let xml = format!(
                    "<s:ScannerStatus xmlns:s='s'><s:State>Idle</s:State>{f}</s:ScannerStatus>"
                );
                ("200 OK", "", xml.into_bytes())
            }
            // the job's address names a host nobody else knows
            "POST /eSCL/ScanJobs" => (
                "201 Created",
                "Location: http://printer.invalid/eSCL/ScanJobs/77/\r\n",
                Vec::new(),
            ),
            "GET /eSCL/ScanJobs/77/NextDocument" => {
                let asked = self
                    .asked
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|a| a.ends_with("NextDocument"))
                    .count();
                let n = self.given.load(Ordering::SeqCst);
                if asked == 1 {
                    ("503 Service Unavailable", "", Vec::new())
                } else if self.breaks.load(Ordering::SeqCst) > 0 {
                    self.breaks.fetch_sub(1, Ordering::SeqCst);
                    let _ = s
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9000\r\n\r\nhalf")
                        .await;
                    return;
                } else if n < self.pages {
                    self.given.fetch_add(1, Ordering::SeqCst);
                    ("200 OK", "", jpeg(n + 1))
                } else {
                    ("404 Not Found", "", Vec::new())
                }
            }
            "DELETE /eSCL/ScanJobs/77" => ("200 OK", "", Vec::new()),
            _ => ("404 Not Found", "", b"<html>?</html>".to_vec()),
        };
        let head = format!(
            "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = s.write_all(head.as_bytes()).await;
        let _ = s.write_all(&body).await;
    }

    async fn deleted(&self) -> bool {
        for _ in 0..40 {
            if self
                .asked
                .lock()
                .unwrap()
                .iter()
                .any(|a| a == "DELETE /eSCL/ScanJobs/77")
            {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        false
    }
}

async fn scan(s: &Scanner) -> (Result<Source, Error>, Vec<Page>) {
    let mut pages = Vec::new();
    let r = s.scan_each(ScanSettings::DEFAULT, Area::A4, |p| pages.push(p));
    (r.await, pages)
}

#[tokio::test]
async fn it_waits_asks_again_and_tidies_up() {
    let (p, s) = Printer {
        feeder: Mutex::new(Some("ScannerAdfLoaded")),
        pages: 3,
        breaks: AtomicUsize::new(2),
        ..Printer::default()
    }
    .start()
    .await;
    let (r, pages) = scan(&s).await;
    assert_eq!(r.unwrap(), Source::Feeder { both_sides: false });
    let sheets: Vec<u32> = pages.iter().map(|p| p.sheet).collect();
    assert_eq!(sheets, [1, 2, 3], "nothing missing, nothing twice");
    assert_eq!((pages[0].width, pages[0].height), (8, 8));
    assert!(p.deleted().await, "some stay busy without it");
}

#[tokio::test]
async fn the_glass_when_there_is_no_paper_in_the_feeder() {
    for feeder in [None, Some("ScannerAdfEmpty")] {
        let (_, s) = Printer {
            feeder: Mutex::new(feeder),
            pages: 1,
            ..Printer::default()
        }
        .start()
        .await;
        let (r, pages) = scan(&s).await;
        assert_eq!(r.unwrap(), Source::Glass, "{feeder:?}");
        assert_eq!(pages.len(), 1);
    }
}

#[tokio::test]
async fn a_jam_keeps_the_pages_before_it() {
    let (p, s) = Printer {
        feeder: Mutex::new(Some("ScannerAdfLoaded")),
        pages: 2,
        jams: true,
        ..Printer::default()
    }
    .start()
    .await;
    let (r, pages) = scan(&s).await;
    assert!(matches!(r, Err(Error::Scanner(s)) if s.is_paper_jam()));
    assert_eq!(pages.len(), 2);
    assert!(p.deleted().await);
}

#[tokio::test]
async fn a_scan_nobody_waits_for_is_taken_back() {
    let (p, s) = Printer {
        feeder: Mutex::new(Some("ScannerAdfLoaded")),
        pages: 9,
        breaks: AtomicUsize::new(3),
        ..Printer::default()
    }
    .start()
    .await;
    let short = std::time::Duration::from_millis(600);
    assert!(tokio::time::timeout(short, scan(&s)).await.is_err());
    assert!(p.deleted().await);
}
