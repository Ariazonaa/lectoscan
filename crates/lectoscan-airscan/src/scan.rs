//! A scan: one job, then page after page until the scanner says there are no more.

use std::io::ErrorKind;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lectoscan_net::{Error, Page, ScanSettings, Stop};
use lectoscan_proto::image::jpeg_size;
use lectoscan_proto::scsi::{Sense, Side};
use reqwest::header::LOCATION;
use reqwest::{Method, StatusCode};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::caps::{self, Capabilities, Feeder, Input, Status};
use crate::http::{PAGE, Root, body};

/// Between two questions for a page that is not ready, or after an error.
const AGAIN: Duration = Duration::from_secs(1);
/// How long a page may take to come once the person cancelled: most scanners read one at 300 dpi
/// in less.
const READS: Duration = Duration::from_secs(20);
/// A page takes no longer: a slow scanner reads one at 1200 dpi in about a minute.
const LONGEST: Duration = Duration::from_secs(180);
/// So often a page is asked for again when the connection breaks.
const TRIES: usize = 5;

/// The part of the glass or feeder that is read, in 1/300 inch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub width: u32,
    pub height: u32,
}

impl Area {
    pub const A4: Area = Area {
        width: 2480,
        height: 3508,
    };
    pub const LETTER: Area = Area {
        width: 2550,
        height: 3300,
    };
    pub const LEGAL: Area = Area {
        width: 2550,
        height: 4200,
    };
    /// As far as the scanner goes.
    pub const FULL: Area = Area {
        width: u32::MAX,
        height: u32::MAX,
    };
}

/// Where a scan's pages come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Glass,
    Feeder { both_sides: bool },
}

/// A scanner that was asked what it can do. Nothing is held open between two scans.
#[derive(Debug, Clone)]
pub struct Scanner {
    root: Root,
    capabilities: Capabilities,
    taking_back: TakingBack,
}

/// The last job while it is taken back.
type TakingBack = Arc<Mutex<Option<JoinHandle<()>>>>;

/// What asking for a page gave.
enum Next {
    Page(Vec<u8>),
    End,
}

/// Takes the job back when dropped, also when nobody waits for the scan any more: some scanners
/// stay busy with it otherwise, even after the last page.
struct Job {
    root: Root,
    path: String,
    taking_back: TakingBack,
}

impl Drop for Job {
    fn drop(&mut self) {
        let (root, path) = (self.root.clone(), std::mem::take(&mut self.path));
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let task = rt.spawn(async move { root.delete(&path).await });
            *self.taking_back.lock().unwrap_or_else(|p| p.into_inner()) = Some(task);
        }
    }
}

/// Starts a job.
async fn start(root: Root, xml: String, taking_back: TakingBack) -> Result<Job, Error> {
    let r = root.post("ScanJobs", xml).await?;
    match r.status() {
        StatusCode::CREATED | StatusCode::OK => {}
        StatusCode::SERVICE_UNAVAILABLE => {
            return Err(Error::Unreachable(ErrorKind::ResourceBusy.into()));
        }
        StatusCode::CONFLICT => {
            return Err(Error::Rejected("the scanner refuses these settings".into()));
        }
        s => return Err(Error::Rejected(format!("HTTP {}", s.as_u16()))),
    }
    let path = r
        .headers()
        .get(LOCATION)
        .and_then(|l| l.to_str().ok())
        .map(|l| l.trim_end_matches('/').to_owned())
        .ok_or_else(|| Error::Protocol("the scan job has no address".into()))?;
    Ok(Job {
        root,
        path,
        taking_back,
    })
}

fn sense(ascq: u8) -> Error {
    Error::Scanner(Sense {
        key: 3,
        asc: 0x80,
        ascq,
        eom: false,
        info: 0,
    })
}

/// The feeder's trouble as an error, in the words a ScanSnap has for it.
fn trouble(f: Feeder) -> Option<Error> {
    match f {
        Feeder::Jam => Some(sense(0x01)),
        Feeder::Open => Some(sense(0x02)),
        Feeder::DoubleFeed => Some(sense(0x07)),
        Feeder::Loaded | Feeder::Empty | Feeder::Unknown => None,
    }
}

fn settings_xml(
    version: &str,
    source: Source,
    input: &Input,
    s: ScanSettings,
    area: Area,
) -> String {
    let dpi = input.resolutions.nearest(s.dpi);
    let mode = if input.color && (s.color || !input.gray) {
        "RGB24"
    } else {
        "Grayscale8"
    };
    let (from, duplex) = match source {
        Source::Glass => ("Platen", ""),
        Source::Feeder { both_sides } => (
            "Feeder",
            if both_sides {
                "  <scan:Duplex>true</scan:Duplex>\n"
            } else {
                "  <scan:Duplex>false</scan:Duplex>\n"
            },
        ),
    };
    let version: String = version
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let (w, h) = (
        area.width.min(input.max_width),
        area.height.min(input.max_height),
    );
    // the order is the schema's: some scanners read it in order
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <scan:ScanSettings xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" \
         xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\">\n  \
         <pwg:Version>{version}</pwg:Version>\n  \
         <pwg:ScanRegions>\n    <pwg:ScanRegion>\n      \
         <pwg:ContentRegionUnits>escl:ThreeHundredthsOfInches</pwg:ContentRegionUnits>\n      \
         <pwg:XOffset>0</pwg:XOffset>\n      <pwg:YOffset>0</pwg:YOffset>\n      \
         <pwg:Width>{w}</pwg:Width>\n      <pwg:Height>{h}</pwg:Height>\n    \
         </pwg:ScanRegion>\n  </pwg:ScanRegions>\n  \
         <pwg:InputSource>{from}</pwg:InputSource>\n  \
         <scan:ColorMode>{mode}</scan:ColorMode>\n  \
         <scan:XResolution>{dpi}</scan:XResolution>\n  \
         <scan:YResolution>{dpi}</scan:YResolution>\n  \
         <pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat>\n  \
         <scan:DocumentFormatExt>image/jpeg</scan:DocumentFormatExt>\n\
         {duplex}</scan:ScanSettings>\n"
    )
}

impl Scanner {
    /// Asks the scanner at `address` (see [`crate::Found`]) what it can do.
    pub async fn open(address: &str) -> Result<Scanner, Error> {
        let root = Root::new(address)?;
        let xml = root.text("ScannerCapabilities").await?;
        let capabilities = caps::capabilities(&xml).map_err(Error::Protocol)?;
        Ok(Scanner {
            root,
            capabilities,
            taking_back: TakingBack::default(),
        })
    }

    /// Waits until the scanner was told that the last job is over.
    pub async fn release(&self) {
        let task = self
            .taking_back
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    async fn status(&self) -> Result<Status, Error> {
        let xml = self.root.text("ScannerStatus").await?;
        caps::status(&xml).map_err(Error::Protocol)
    }

    /// Whether paper is in the feeder; `None` when the scanner does not tell.
    pub async fn paper_loaded(&self) -> Result<Option<bool>, Error> {
        Ok(match self.status().await?.feeder {
            Feeder::Loaded => Some(true),
            Feeder::Empty => Some(false),
            _ => None,
        })
    }

    fn input(&self, source: Source) -> Option<&Input> {
        let c = &self.capabilities;
        match source {
            Source::Glass => c.glass.as_ref(),
            Source::Feeder { both_sides: true } => c.both_sides.as_ref(),
            // one that only offers both sides: the backs are left out afterwards
            Source::Feeder { both_sides: false } => c.feeder.as_ref().or(c.both_sides.as_ref()),
        }
    }

    /// Where to scan from: the feeder, unless there is none or it says it is empty and there is a
    /// glass.
    fn source(&self, both_sides: bool, feeder: Feeder) -> Source {
        let c = &self.capabilities;
        let feeds = c.feeder.is_some() || c.both_sides.is_some();
        if !feeds || (feeder == Feeder::Empty && c.glass.is_some()) {
            return Source::Glass;
        }
        Source::Feeder {
            both_sides: c.both_sides.is_some() && (both_sides || c.feeder.is_none()),
        }
    }

    /// Scans every sheet in the feeder, or the page on the glass, and hands on each page as it
    /// arrives. Tells where the pages came from.
    pub async fn scan_each(
        &self,
        settings: ScanSettings,
        area: Area,
        on_page: impl FnMut(Page) + Send,
    ) -> Result<Source, Error> {
        self.scan_until(settings, area, &Stop::default(), on_page)
            .await
    }

    /// Like [`scan_each`](Self::scan_each), until `stop` is asked for: the sheet being sent is
    /// finished, the job is taken back, and the scan ends with [`Error::Cancelled`].
    pub async fn scan_until(
        &self,
        settings: ScanSettings,
        area: Area,
        stop: &Stop,
        mut on_page: impl FnMut(Page) + Send,
    ) -> Result<Source, Error> {
        // some say they are busy until then
        self.release().await;
        let status = self.status().await?;
        if let Some(e) = trouble(status.feeder) {
            return Err(e);
        }
        if status.stopped {
            return Err(Error::Unreachable(ErrorKind::NotConnected.into()));
        }
        if status.busy {
            return Err(Error::Unreachable(ErrorKind::ResourceBusy.into()));
        }
        let source = self.source(settings.duplex, status.feeder);
        if status.feeder == Feeder::Empty && source != Source::Glass {
            return Err(Error::FeederEmpty);
        }
        let input = self.input(source).expect("an input the scanner has");
        let xml = settings_xml(&self.capabilities.version, source, input, settings, area);
        if stop.asked() {
            return Err(Error::Cancelled);
        }
        // in a task of its own: a job the scanner made is taken back also when nobody waits for
        // its answer any more
        let (tx, rx) = oneshot::channel();
        let (root, taking_back) = (self.root.clone(), self.taking_back.clone());
        tokio::spawn(async move {
            let _ = tx.send(start(root, xml, taking_back).await);
        });
        let job = rx
            .await
            .map_err(|_| Error::Protocol("the scan job did not start".into()))??;
        let turns = matches!(source, Source::Feeder { both_sides: true });
        let mut n = 0u32;
        loop {
            // not between the two sides of a sheet
            if stop.asked() && !(turns && n % 2 == 1) {
                drop(job);
                self.release().await;
                return Err(Error::Cancelled);
            }
            match self.next(&job, stop).await {
                Ok(Next::Page(jpeg)) => {
                    let (width, height) = jpeg_size(&jpeg)
                        .ok_or_else(|| Error::Protocol("a page that is no JPEG".into()))?;
                    let back = turns && n % 2 == 1;
                    let sheet = if turns { n / 2 + 1 } else { n + 1 };
                    n += 1;
                    if back && !settings.duplex {
                        continue;
                    }
                    on_page(Page {
                        side: if back { Side::Back } else { Side::Front },
                        sheet,
                        jpeg,
                        width,
                        height,
                    });
                }
                Ok(Next::End) => break,
                Err(e) => return Err(self.why().await.unwrap_or(e)),
            }
        }
        // a jam ends the job as if it were done
        if let Some(e) = self.why().await {
            return Err(e);
        }
        if n == 0 {
            return Err(match source {
                Source::Glass => Error::Protocol("the scan brought no page".into()),
                Source::Feeder { .. } => Error::FeederEmpty,
            });
        }
        Ok(source)
    }

    /// What the feeder says went wrong.
    async fn why(&self) -> Option<Error> {
        trouble(self.status().await.ok()?.feeder)
    }

    /// Whether the job still runs, as far as the scanner tells.
    async fn runs(&self, job: &Job) -> bool {
        let Ok(s) = self.status().await else {
            return true;
        };
        let id = job.path.rsplit('/').next().unwrap_or_default();
        s.jobs
            .iter()
            .find(|(uri, _)| uri.trim_end_matches('/').ends_with(id))
            .is_none_or(|(_, runs)| *runs)
    }

    async fn next(&self, job: &Job, stop: &Stop) -> Result<Next, Error> {
        let path = format!("{}/NextDocument", job.path);
        let until = tokio::time::Instant::now() + LONGEST;
        let mut failed = 0;
        loop {
            let page = self.root.send(Method::GET, &path, None, PAGE);
            let got = match reading(page, stop).await {
                Ok(r) => match r.status() {
                    StatusCode::OK => match body(r, Some(stop)).await {
                        Ok(b) if b.is_empty() => {
                            Err(Error::Protocol("a page without content".into()))
                        }
                        Ok(b) => return Ok(Next::Page(b)),
                        Err(e) => Err(e),
                    },
                    StatusCode::NOT_FOUND | StatusCode::GONE => return Ok(Next::End),
                    StatusCode::SERVICE_UNAVAILABLE => {
                        if tokio::time::Instant::now() > until {
                            return Err(Error::Unreachable(ErrorKind::TimedOut.into()));
                        }
                        // it answers: the page is on its way
                        stop.heard();
                        tokio::time::sleep(AGAIN).await;
                        continue;
                    }
                    s => Err(Error::Rejected(format!("HTTP {}", s.as_u16()))),
                },
                Err(e) => Err(e),
            };
            failed += 1;
            if failed >= TRIES || !self.runs(job).await {
                return got.map(|()| Next::End);
            }
            tokio::time::sleep(AGAIN).await;
        }
    }
}

/// Waits for the answer with a page. A scanner says nothing while it reads the page, which is no
/// reason to give up a cancelled scan at once.
async fn reading<T>(page: impl Future<Output = T>, stop: &Stop) -> T {
    tokio::pin!(page);
    let patient = async {
        stop.wait().await;
        let until = tokio::time::Instant::now() + READS;
        while tokio::time::Instant::now() < until {
            stop.heard();
            tokio::time::sleep(AGAIN).await;
        }
        std::future::pending::<()>().await;
    };
    tokio::select! {
        r = &mut page => r,
        () = patient => unreachable!("it never ends"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Resolutions;

    fn input(color: bool, gray: bool) -> Input {
        Input {
            max_width: 2550,
            max_height: 3508,
            resolutions: Resolutions::List(vec![200, 300]),
            color,
            gray,
            jpeg: true,
        }
    }

    #[test]
    fn a_job_asks_for_what_the_scanner_has() {
        let s = ScanSettings {
            color: false,
            dpi: 600,
            ..ScanSettings::DEFAULT
        };
        let feeder = Source::Feeder { both_sides: false };
        let x = settings_xml("2.6\"<", feeder, &input(true, true), s, Area::LEGAL);
        for part in [
            "<pwg:Version>2.6</pwg:Version>",
            "<pwg:Width>2550</pwg:Width>",
            "<pwg:Height>3508</pwg:Height>",
            "<pwg:InputSource>Feeder</pwg:InputSource>",
            "<scan:ColorMode>Grayscale8</scan:ColorMode>",
            "<scan:XResolution>300</scan:XResolution>",
            "<scan:Duplex>false</scan:Duplex>",
        ] {
            assert!(x.contains(part), "{part}\n{x}");
        }
        let x = settings_xml("2.0", Source::Glass, &input(true, false), s, Area::A4);
        assert!(
            x.contains("Platen") && x.contains("RGB24") && !x.contains("Duplex"),
            "{x}"
        );
        assert!(roxmltree::Document::parse(&x).is_ok());
    }

    #[test]
    fn the_glass_when_the_feeder_is_empty() {
        let has = |b: bool| b.then(|| input(true, true));
        let scanner = |glass, feeder, both| Scanner {
            taking_back: TakingBack::default(),
            root: Root::new("http://192.0.2.7/eSCL").unwrap(),
            capabilities: Capabilities {
                name: String::new(),
                version: "2.6".into(),
                uuid: String::new(),
                glass: has(glass),
                feeder: has(feeder),
                both_sides: has(both),
            },
        };
        let feeder = |both_sides| Source::Feeder { both_sides };
        let mfp = scanner(true, true, false);
        assert_eq!(mfp.source(true, Feeder::Loaded), feeder(false));
        assert_eq!(mfp.source(true, Feeder::Unknown), feeder(false));
        assert_eq!(mfp.source(true, Feeder::Empty), Source::Glass);
        assert_eq!(
            scanner(true, false, false).source(true, Feeder::Unknown),
            Source::Glass
        );
        let document = scanner(false, true, true);
        assert_eq!(document.source(true, Feeder::Empty), feeder(true));
        assert_eq!(document.source(false, Feeder::Loaded), feeder(false));
        assert_eq!(
            scanner(false, false, true).source(false, Feeder::Loaded),
            feeder(true)
        );
    }
}
