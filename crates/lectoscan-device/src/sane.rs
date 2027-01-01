//! A scanner of another maker through SANE, used like a ScanSnap: no pairing, no panel, no Scan
//! button. It is asked once when the connection "opens" and is then held only while it scans.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lectoscan_net::{Error, Inquiry, Model, ScanSettings, Stop};
use lectoscan_proto::model;
use lectoscan_sane::{End, Paper, Scanner};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::{Abilities, Background, OnPage, Other, Releasing, Scanning};

/// Sets the flag when dropped: a scan nobody waits for any more stops.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn gone() -> Error {
    Error::Unreachable(std::io::ErrorKind::NotConnected.into())
}

/// The scanner's [`Model`]. Models live as long as the program; there is one for each scanner
/// ever chosen, so they are made once and kept.
pub(crate) fn model_of(label: &str, both_sides: bool) -> &'static Model {
    static MODELS: Mutex<Vec<&'static Model>> = Mutex::new(Vec::new());
    let mut models = MODELS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(m) = models
        .iter()
        .find(|m| m.name == label && m.duplex == both_sides)
    {
        return m;
    }
    let name: &'static str = Box::leak(label.to_owned().into_boxed_str());
    let m: &'static Model = Box::leak(Box::new(model::other_maker(name, both_sides)));
    models.push(m);
    m
}

/// A scanner SANE knows.
pub struct SaneLink {
    scanner: Scanner,
    paper: Paper,
    model: &'static Model,
    device: Inquiry,
    on_glass: bool,
    /// The scan that runs, or that nobody waited for to the end.
    running: Option<JoinHandle<()>>,
}

impl SaneLink {
    /// Asks the scanner `name` (SANE's name for it) what it can do; `label` is what people see.
    pub async fn open(name: &str, label: &str, paper: Paper) -> Result<SaneLink, Error> {
        let n = name.to_owned();
        let scanner = tokio::task::spawn_blocking(move || Scanner::open(&n))
            .await
            .map_err(|_| gone())??;
        Ok(SaneLink {
            paper,
            model: model_of(label, scanner.abilities().both_sides),
            device: Inquiry {
                vendor: String::new(),
                product: label.to_owned(),
                revision: String::new(),
            },
            scanner,
            on_glass: false,
            running: None,
        })
    }

    /// Waits for the scan nobody waited for.
    async fn back(&mut self) {
        if let Some(job) = &mut self.running {
            let _ = job.await;
            self.running = None;
        }
    }

    async fn scan(
        &mut self,
        settings: ScanSettings,
        stop: &Stop,
        on_page: OnPage<'_>,
    ) -> Result<(), Error> {
        self.back().await;
        let dropped = StopOnDrop(Arc::default());
        let (cancel, scanner, paper) = (dropped.0.clone(), self.scanner.clone(), self.paper);
        let stop = stop.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (end, ended) = oneshot::channel();
        self.running = Some(tokio::task::spawn_blocking(move || {
            let r = scanner.scan_until(settings, paper, &stop, &cancel, |p| {
                let _ = tx.send(p);
            });
            let _ = end.send(r);
        }));
        // ends when the scan has: the sender goes with it
        while let Some(p) = rx.recv().await {
            on_page(p);
        }
        let end = ended.await;
        self.back().await;
        match end.map_err(|_| gone())?? {
            End::Cancelled => return Err(Error::Cancelled),
            end => self.on_glass = end == End::Glass,
        }
        Ok(())
    }
}

impl Other for SaneLink {
    fn tells(&self) -> Vec<String> {
        let a = self.abilities();
        let has = |b: bool| if b { "yes" } else { "no" };
        vec![format!(
            "SANE: glass {}, feeder {}, both sides {}, {:?} dpi",
            has(a.glass),
            has(a.feeder),
            has(a.both_sides),
            a.dpis
        )]
    }

    fn model(&self) -> &'static Model {
        self.model
    }

    fn device(&self) -> &Inquiry {
        &self.device
    }

    /// SANE has no common way to ask for the button, paper in the feeder or counters.
    fn abilities(&self) -> Abilities {
        let a = self.scanner.abilities();
        Abilities {
            glass: a.glass,
            feeder: a.feeder,
            both_sides: a.both_sides,
            dpis: self.model.dpis.into(),
            button: false,
            tells_paper: false,
            counters: false,
            background: Background::Unknown,
        }
    }

    fn on_glass(&self) -> bool {
        self.on_glass
    }

    fn scan_until<'a>(
        &'a mut self,
        settings: ScanSettings,
        stop: &'a Stop,
        on_page: OnPage<'a>,
    ) -> Scanning<'a> {
        Box::pin(self.scan(settings, stop, on_page))
    }

    fn release(&mut self) -> Releasing<'_> {
        Box::pin(self.back())
    }
}
