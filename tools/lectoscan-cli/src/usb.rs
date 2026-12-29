//! The scanner on a USB cable.

use std::fmt;
use std::io::ErrorKind;
use std::sync::Arc;

use lectoscan_device::Link;
use lectoscan_net::Error;
pub use lectoscan_usb::link::plugged_in;
use lectoscan_usb::link::{Port, SUPPORTED, System, UsbLink};

/// Why there is no scanner over USB.
#[derive(Debug)]
pub enum Problem {
    /// None is plugged in, or USB is not looked at.
    None,
    /// Its Wi-Fi is on: it scans over Wi-Fi only.
    WifiOn,
    /// This user may not use it.
    NoAccess,
    /// Another program uses it.
    Busy,
    /// It does not answer as it should.
    Failed(Error),
}

impl Problem {
    /// Whether there simply is no scanner.
    pub fn is_none(&self) -> bool {
        matches!(self, Problem::None)
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::None => f.write_str(
                "no scanner on USB: plugged in and switched on? (USB works on Windows, Linux and macOS)",
            ),
            Problem::WifiOn => f.write_str(
                "the scanner's Wi-Fi is on, so it does not scan over USB: switch Wi-Fi off on the scanner, or pair and scan over Wi-Fi",
            ),
            Problem::NoAccess => f.write_str(
                "no permission to use the scanner on USB: see docs/usb.md for the udev rule",
            ),
            Problem::Busy => f.write_str(
                "another program uses the scanner on USB: quit Lectoscan and ScanSnap Home",
            ),
            Problem::Failed(e) => write!(f, "scanner on USB: {e}"),
        }
    }
}

impl From<Error> for Problem {
    fn from(e: Error) -> Problem {
        match e {
            Error::Unreachable(e) if e.kind() == ErrorKind::PermissionDenied => Problem::NoAccess,
            Error::Unreachable(e) if e.kind() == ErrorKind::ResourceBusy => Problem::Busy,
            e => Problem::Failed(e),
        }
    }
}

/// This computer's USB ports, if `wanted` and possible here.
pub fn port(wanted: bool) -> Option<Arc<dyn Port>> {
    (wanted && SUPPORTED).then(|| Arc::new(System) as Arc<dyn Port>)
}

/// Connects to the scanner at `port`.
pub async fn open(port: Option<Arc<dyn Port>>) -> Result<Link, Problem> {
    let port = port.ok_or(Problem::None)?;
    let (link, wifi) = UsbLink::open(port, None).await.ok_or(Problem::None)??;
    if wifi {
        return Err(Problem::WifiOn);
    }
    let mut link = Link::Usb(Box::new(link));
    let model = link.model();
    eprintln!("Connected over USB: {}", model.name);
    if !model.tested {
        eprintln!(
            "Note: {} over USB is not tested on a real device yet.",
            model.name
        );
    }
    for w in link.take_warnings() {
        eprintln!("Note: {w}");
    }
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;
    use lectoscan_usb::UsbScanner;
    use lectoscan_usb::fake::{Fake, State};
    use std::path::{Path, PathBuf};

    /// A port with the simulated scanner, or with one that cannot be opened.
    struct Plug(Result<Fake, ErrorKind>);

    impl Port for Plug {
        fn present(&self) -> bool {
            true
        }

        fn open(&self) -> Option<Result<UsbScanner, Error>> {
            Some(match &self.0 {
                Ok(s) => s.connect(),
                Err(e) => Err(Error::Unreachable((*e).into())),
            })
        }
    }

    fn plug(scanner: &Fake) -> Option<Arc<dyn Port>> {
        Some(Arc::new(Plug(Ok(scanner.clone()))))
    }

    fn temp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("lectoscan-cli-usb-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn cli(out: &Path, args: &[&str]) -> crate::Cli {
        let start = ["lectoscan", "--usb", "--out", out.to_str().unwrap()];
        crate::Cli::parse_from(start.iter().chain(args))
    }

    fn files(dir: &Path) -> usize {
        std::fs::read_dir(dir).map_or(0, Iterator::count)
    }

    fn with_sheets(n: usize) -> Fake {
        Fake::new(State {
            sheets: std::iter::repeat_n((3508, 3508), n).collect(),
            ..State::default()
        })
    }

    #[tokio::test]
    async fn scans_both_sides_without_pairing() {
        let scanner = with_sheets(2);
        let out = temp("scan");
        let mut link = open(plug(&scanner)).await.unwrap();
        crate::run(&mut link, &cli(&out, &["scan"])).await.unwrap();
        assert_eq!(files(&out), 4);
        let empty = crate::run(&mut link, &cli(&out, &["scan"])).await;
        assert_eq!(empty.unwrap_err().exit_code(), 2);
        let _ = std::fs::remove_dir_all(&out);
    }

    #[tokio::test]
    async fn listen_scans_once_for_a_press() {
        let scanner = with_sheets(1);
        let out = temp("listen");
        let mut link = open(plug(&scanner)).await.unwrap();
        let args = cli(&out, &["listen", "--front-only"]);
        let press = async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            assert_eq!(files(&out), 0, "no scan before the press");
            scanner.state().button = true;
            while files(&out) == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            // held on: still the same press
            scanner.state().sheets.push_back((3508, 3508));
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        };
        tokio::select! {
            r = crate::run(&mut link, &args) => panic!("ended: {r:?}"),
            r = tokio::time::timeout(std::time::Duration::from_secs(20), press) => r.unwrap(),
        }
        assert_eq!(files(&out), 1);
        let _ = std::fs::remove_dir_all(&out);
    }

    #[tokio::test]
    async fn status_and_info_need_no_counters() {
        let mut link = open(plug(&with_sheets(1))).await.unwrap();
        let out = temp("status");
        crate::run(&mut link, &cli(&out, &["status"]))
            .await
            .unwrap();
        crate::run(&mut link, &cli(&out, &["info"])).await.unwrap();
    }

    #[tokio::test]
    async fn says_why_the_scanner_cannot_be_used() {
        assert!(matches!(open(None).await, Err(Problem::None)));
        let scanner = with_sheets(1);
        scanner.state().wifi = 0xd0;
        assert!(matches!(open(plug(&scanner)).await, Err(Problem::WifiOn)));
        let denied = |k| Some(Arc::new(Plug(Err(k))) as Arc<dyn Port>);
        let e = open(denied(ErrorKind::PermissionDenied)).await;
        assert!(matches!(e, Err(Problem::NoAccess)));
        let e = open(denied(ErrorKind::ResourceBusy)).await;
        assert!(matches!(e, Err(Problem::Busy)));
        assert_eq!(crate::Failure::Usb(Problem::WifiOn).exit_code(), 3);
    }

    #[tokio::test]
    async fn pairing_over_usb_is_refused() {
        assert_eq!(crate::real_main(&cli(&temp("pair"), &["pair"])).await, 4);
    }

    #[test]
    fn an_address_and_usb_exclude_each_other() {
        let both = ["lectoscan", "--usb", "--ip", "192.0.2.1", "scan"];
        assert!(crate::Cli::try_parse_from(both).is_err());
    }
}
