//! An open connection to a scanner, whatever it is.

use std::pin::Pin;

use lectoscan_net::{
    Counters, DEFAULT_POLL, Error, Inquiry, Model, Page, ScanSettings, Session, Stop, Trigger,
};
use lectoscan_proto::status::Status;
use lectoscan_usb::link::{POLL, UsbLink};

use crate::Abilities;

/// An open connection to the scanner.
pub enum Link {
    /// Over the network.
    Net(Session),
    /// Over a USB cable.
    Usb(Box<UsbLink>),
    /// Another maker's.
    Other(Box<dyn Other>),
}

/// Takes the pages of a scan as they come.
pub type OnPage<'a> = &'a mut (dyn FnMut(Page) + Send);
/// A scan that runs.
pub type Scanning<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + Send + 'a>>;

/// Waiting until the scanner let go of a scan.
pub type Releasing<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// Whether paper is in, when the scanner says so.
pub type Telling<'a> = Pin<Box<dyn Future<Output = Result<Option<bool>, Error>> + Send + 'a>>;

/// A scanner of another maker. Nothing is paired and it has no panel; what else it can do its
/// [`Abilities`] say.
pub trait Other: Send + Sync {
    /// Its name for people, with what the rest of Lectoscan reads from a [`Model`].
    fn model(&self) -> &'static Model;
    /// Its name and firmware as it gives them.
    fn device(&self) -> &Inquiry;
    fn abilities(&self) -> Abilities;
    /// Scans the feeder, or the glass when there is no feeder or no paper in it. Once `stop` is
    /// asked for, the sheet being read is finished and the scan ends with [`Error::Cancelled`].
    /// A scan nobody waits for any more stops at once.
    fn scan_until<'a>(
        &'a mut self,
        settings: ScanSettings,
        stop: &'a Stop,
        on_page: OnPage<'a>,
    ) -> Scanning<'a>;
    /// Waits until the scanner let go of a scan nobody waited for.
    fn release(&mut self) -> Releasing<'_> {
        Box::pin(async {})
    }
    /// Whether paper is in the feeder; `None` when it does not tell.
    fn paper_loaded(&mut self) -> Telling<'_> {
        Box::pin(async { Ok(None) })
    }
    /// What it says about itself, for a bug report: in English, without anything that tells one
    /// device from another of its kind.
    fn tells(&self) -> Vec<String> {
        Vec::new()
    }
    /// Whether the last scan was the page on the glass: the next one has to be laid on.
    fn on_glass(&self) -> bool {
        false
    }
}

fn unknown(s: &dyn Other, what: &'static str) -> Error {
    Error::NotSupported {
        model: s.model().name,
        what,
    }
}

impl Link {
    /// Whether it is on USB.
    pub fn is_usb(&self) -> bool {
        matches!(self, Link::Usb(_))
    }

    /// Whether it is another maker's, not a ScanSnap.
    pub fn is_other(&self) -> bool {
        matches!(self, Link::Other(_))
    }

    /// What another maker's scanner says about itself (see [`Other::tells`]).
    pub fn tells(&self) -> Vec<String> {
        match self {
            Link::Other(s) => s.tells(),
            Link::Net(_) | Link::Usb(_) => Vec::new(),
        }
    }

    /// Whether the last scan was a page on the glass.
    pub fn on_glass(&self) -> bool {
        match self {
            Link::Other(s) => s.on_glass(),
            Link::Net(_) | Link::Usb(_) => false,
        }
    }

    /// What it can do.
    pub fn abilities(&self) -> Abilities {
        match self {
            Link::Net(_) | Link::Usb(_) => Abilities::of(self.model()),
            Link::Other(s) => s.abilities(),
        }
    }

    /// What differs for this scanner.
    pub fn model(&self) -> &'static Model {
        match self {
            Link::Net(s) => s.model(),
            Link::Usb(u) => u.model(),
            Link::Other(s) => s.model(),
        }
    }

    /// Model and firmware as the scanner names them.
    pub fn device(&self) -> Option<&Inquiry> {
        match self {
            Link::Net(s) => s.device(),
            Link::Usb(u) => Some(u.device()),
            Link::Other(s) => Some(s.device()),
        }
    }

    /// Paper, button and errors.
    pub async fn status(&mut self) -> Result<Status, Error> {
        match self {
            Link::Net(s) => s.status().await,
            Link::Usb(u) => u.status().await,
            Link::Other(s) => Err(unknown(&**s, "the status")),
        }
    }

    /// Whether paper is in the feeder and whether the Scan button was pressed.
    pub async fn look(&mut self) -> Result<(bool, bool), Error> {
        match self {
            Link::Other(s) => Ok((s.paper_loaded().await?.unwrap_or(false), false)),
            _ => {
                let st = self.status().await?;
                Ok((st.paper_loaded(), st.button_requested()))
            }
        }
    }

    /// See [`Session::take_button_press`]; over USB the button is in the status.
    pub fn take_button_press(&self) -> bool {
        match self {
            Link::Net(s) => s.take_button_press(),
            Link::Usb(_) | Link::Other(_) => false,
        }
    }

    /// See [`Session::take_notices`].
    pub fn take_notices(&self) -> Option<Vec<u32>> {
        match self {
            Link::Net(s) => s.take_notices(),
            Link::Usb(_) | Link::Other(_) => None,
        }
    }

    /// See [`Session::rest`].
    pub fn rest(&self, on: bool) {
        if let Link::Net(s) = self {
            s.rest(on);
        }
    }

    /// See [`Session::silent_for`].
    pub fn silent_for(&self) -> std::time::Duration {
        match self {
            Link::Net(s) => s.silent_for(),
            Link::Usb(_) | Link::Other(_) => std::time::Duration::ZERO,
        }
    }

    /// Waits until the Scan button is pressed.
    pub async fn wait_for_button(&mut self) -> Result<(), Error> {
        let pause = if self.is_usb() { POLL } else { DEFAULT_POLL };
        while !(self.status().await?.button_requested() || self.take_button_press()) {
            tokio::time::sleep(pause).await;
        }
        Ok(())
    }

    /// The page counters; not known over USB.
    pub async fn read_counters(&mut self) -> Result<Counters, Error> {
        match self {
            Link::Net(s) => s.read_counters().await,
            Link::Usb(u) => Err(Error::NotSupported {
                model: u.model().name,
                what: "page counters over USB",
            }),
            Link::Other(s) => Err(unknown(&**s, "page counters")),
        }
    }

    /// Scans every sheet in the feeder, see [`Session::scan`].
    pub async fn scan(
        &mut self,
        settings: ScanSettings,
        trigger: Trigger,
    ) -> Result<Vec<Page>, Error> {
        let mut pages = Vec::new();
        match self.scan_each(settings, trigger, |p| pages.push(p)).await {
            Ok(()) => Ok(pages),
            Err(cause) if pages.is_empty() => Err(cause),
            Err(cause) => Err(Error::Partial {
                pages,
                cause: Box::new(cause),
            }),
        }
    }

    /// Like [`Link::scan`], but hands on each page as soon as its sheet is read.
    pub async fn scan_each(
        &mut self,
        settings: ScanSettings,
        trigger: Trigger,
        on_page: impl FnMut(Page) + Send,
    ) -> Result<(), Error> {
        self.scan_until(settings, trigger, &Stop::default(), on_page)
            .await
    }

    /// Like [`scan_each`](Self::scan_each), until `stop` is asked for: the sheet being read is
    /// finished, no other one is fed, and the scan ends with [`Error::Cancelled`]. After dropping
    /// this future call [`release`](Self::release).
    pub async fn scan_until(
        &mut self,
        settings: ScanSettings,
        trigger: Trigger,
        stop: &Stop,
        mut on_page: impl FnMut(Page) + Send,
    ) -> Result<(), Error> {
        match self {
            Link::Net(s) => s.scan_until(settings, trigger, stop, on_page).await,
            Link::Usb(u) => u.scan_until(settings, stop, on_page).await,
            Link::Other(s) => s.scan_until(settings, stop, &mut on_page).await,
        }
    }

    /// Makes the scanner let go of a scan whose future was dropped, and waits for that.
    pub async fn release(&mut self) -> Result<(), Error> {
        match self {
            Link::Net(s) => s.release().await,
            Link::Usb(u) => u.release().await,
            Link::Other(s) => {
                s.release().await;
                Ok(())
            }
        }
    }

    /// What did not go as asked since the last call, for the log.
    pub fn take_warnings(&mut self) -> Vec<String> {
        match self {
            Link::Net(_) | Link::Other(_) => Vec::new(),
            Link::Usb(u) => u.take_warnings(),
        }
    }

    /// Ends the connection.
    pub async fn close(self) -> Result<(), Error> {
        match self {
            Link::Net(s) => s.close().await,
            // the device is free again once it is dropped
            Link::Usb(_) | Link::Other(_) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use lectoscan_proto::model;
    use lectoscan_proto::scsi::Side;

    use super::*;
    use crate::Background;

    /// A made-up printer with a glass and a feeder for one side.
    struct Printer {
        model: &'static Model,
        device: Inquiry,
        sheets: u32,
    }

    impl Other for Printer {
        fn model(&self) -> &'static Model {
            self.model
        }
        fn device(&self) -> &Inquiry {
            &self.device
        }
        fn abilities(&self) -> Abilities {
            Abilities {
                glass: true,
                feeder: true,
                both_sides: false,
                dpis: vec![300, 600, 1200].into(),
                button: false,
                tells_paper: true,
                counters: false,
                background: Background::Unknown,
            }
        }
        fn scan_until<'a>(
            &'a mut self,
            _: ScanSettings,
            _: &'a Stop,
            on_page: OnPage<'a>,
        ) -> Scanning<'a> {
            Box::pin(async move {
                if self.sheets == 0 {
                    return Err(Error::FeederEmpty);
                }
                for sheet in 1..=std::mem::take(&mut self.sheets) {
                    on_page(Page {
                        side: Side::Front,
                        sheet,
                        jpeg: Vec::new(),
                        width: 1,
                        height: 1,
                    });
                    tokio::task::yield_now().await;
                }
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn another_makers_scanner_is_used_like_a_scansnap() {
        let mut link = Link::Other(Box::new(Printer {
            model: Box::leak(Box::new(model::other_maker("Made-up 1", false))),
            device: Inquiry {
                vendor: String::new(),
                product: "Made-up 1".into(),
                revision: String::new(),
            },
            sheets: 3,
        }));
        assert!(link.is_other() && !link.is_usb());
        assert_eq!(link.model().name, "Made-up 1");
        assert_eq!(link.device().unwrap().product, "Made-up 1");
        let a = link.abilities();
        assert!(a.glass && a.dpis.contains(&1200) && a.worth_asking());
        let pages = link.scan(ScanSettings::DEFAULT, Trigger::Pc).await.unwrap();
        let sheets: Vec<u32> = pages.iter().map(|p| p.sheet).collect();
        assert_eq!(sheets, [1, 2, 3]);
        let again = link.scan(ScanSettings::DEFAULT, Trigger::Pc).await;
        assert!(matches!(again, Err(Error::FeederEmpty)));
        // what only a ScanSnap has is refused, nothing waits
        assert!(!link.take_button_press() && link.take_notices().is_none());
        for e in [link.status().await.err(), link.read_counters().await.err()] {
            let e = e.unwrap();
            assert!(
                matches!(
                    e,
                    Error::NotSupported {
                        model: "Made-up 1",
                        ..
                    }
                ),
                "{e}"
            );
        }
        link.close().await.unwrap();
    }
}
