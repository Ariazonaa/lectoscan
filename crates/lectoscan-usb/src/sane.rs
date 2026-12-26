//! A scanner of another maker through SANE, used like a ScanSnap: no pairing, no panel, no Scan
//! button. It is asked once when the connection "opens" and is then held only while it scans.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lectoscan_net::{Error, Inquiry, Model, Page, ScanSettings};
use lectoscan_proto::model;
use lectoscan_sane::{End, Paper, Scanner};

/// Sets the flag when dropped: a scan nobody waits for any more stops.
pub(crate) struct StopOnDrop(pub(crate) Arc<AtomicBool>);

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
fn model_of(label: &str, both_sides: bool) -> &'static Model {
    static MODELS: Mutex<Vec<&'static Model>> = Mutex::new(Vec::new());
    let mut models = MODELS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(m) = models
        .iter()
        .find(|m| m.name == label && m.duplex == both_sides)
    {
        return m;
    }
    let name: &'static str = Box::leak(label.to_owned().into_boxed_str());
    let m: &'static Model = Box::leak(Box::new(model::through_sane(name, both_sides)));
    models.push(m);
    m
}

/// A scanner SANE knows.
pub struct SaneLink {
    scanner: Scanner,
    paper: Paper,
    pub(crate) model: &'static Model,
    pub(crate) device: Inquiry,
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
        })
    }

    /// SANE has no common way to ask for `what`.
    pub(crate) fn unknown(&self, what: &'static str) -> Error {
        Error::NotSupported {
            model: self.model.name,
            what,
        }
    }

    pub(crate) async fn scan_each(
        &mut self,
        settings: ScanSettings,
        mut on_page: impl FnMut(Page) + Send,
    ) -> Result<(), Error> {
        let stop = StopOnDrop(Arc::default());
        let (cancel, scanner, paper) = (stop.0.clone(), self.scanner.clone(), self.paper);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let job = tokio::task::spawn_blocking(move || {
            scanner.scan_each(settings, paper, &cancel, |p| {
                let _ = tx.send(p);
            })
        });
        // ends when the scan has: the sender goes with it
        while let Some(p) = rx.recv().await {
            on_page(p);
        }
        match job.await.map_err(|_| gone())?? {
            End::FeederEmpty | End::Glass | End::Cancelled => Ok(()),
        }
    }
}
