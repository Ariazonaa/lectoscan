//! SANE in a process of its own.
//!
//! The drivers are the system's and come from many hands: one that crashes would take Lectoscan
//! with it, and one that hangs could never be stopped. So the program starts itself once more as
//! the helper (see [`start`]), which alone loads `libsane`. Both talk over a socket that is the
//! helper's standard input: a frame is its length and JSON, a page is followed by its JPEG. The
//! helper runs until Lectoscan ends, since starting SANE takes some drivers seconds.

use std::io::{self, BufReader, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use lectoscan_net::{Error, Page, ScanSettings, Stop};
use lectoscan_proto::scsi::{Sense, Side};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::scan::Part;
use crate::{Abilities, End, Found, Paper, direct};

const ARG: &str = "--sane-helper";
/// No frame is longer; one that says so is broken.
const MAX_FRAME: u32 = 1 << 20;
/// No page is larger.
const MAX_JPEG: u32 = 1 << 30;
/// How long a driver may take to stop.
const STOP_WAIT: Duration = Duration::from_secs(20);
/// How long a search or asking a scanner may take.
const ASK_WAIT: Duration = Duration::from_secs(120);
/// How often the helper tells that it reads a page.
const READING: Duration = Duration::from_millis(500);

/// Set by [`start`]; without it everything runs in this process.
static USED: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Deserialize)]
enum Ask {
    Devices,
    Open(String),
    Scan {
        name: String,
        color: bool,
        dpi: u16,
        duplex: bool,
        double_feed: bool,
        paper: Paper,
    },
    /// Stops the running scan after its sheet.
    Stop,
    /// Stops it at once.
    Abort,
}

#[derive(Serialize, Deserialize)]
enum Answer {
    Devices(Vec<(String, String)>),
    Opened(Abilities),
    /// A page is being read.
    Reading,
    Page {
        back: bool,
        sheet: u32,
        width: u32,
        height: u32,
        bytes: u32,
    },
    Ended(End),
    Failed(Fault),
}

/// An [`Error`] as this crate makes them.
#[derive(Serialize, Deserialize)]
enum Fault {
    FeederEmpty,
    Sense(u8, u8, u8),
    Io(Io, String),
    Other(String),
}

#[derive(Serialize, Deserialize)]
enum Io {
    Busy,
    Denied,
    NotInstalled,
    Other,
}

impl From<Error> for Fault {
    fn from(e: Error) -> Fault {
        match e {
            Error::FeederEmpty => Fault::FeederEmpty,
            Error::Scanner(s) => Fault::Sense(s.key, s.asc, s.ascq),
            Error::Unreachable(e) => {
                let kind = match e.kind() {
                    io::ErrorKind::ResourceBusy => Io::Busy,
                    io::ErrorKind::PermissionDenied => Io::Denied,
                    io::ErrorKind::Unsupported => Io::NotInstalled,
                    _ => Io::Other,
                };
                Fault::Io(kind, e.to_string())
            }
            Error::Protocol(text) => Fault::Other(text),
            e => Fault::Other(e.to_string()),
        }
    }
}

impl From<Fault> for Error {
    fn from(f: Fault) -> Error {
        match f {
            Fault::FeederEmpty => Error::FeederEmpty,
            Fault::Sense(key, asc, ascq) => Error::Scanner(Sense {
                key,
                asc,
                ascq,
                eom: false,
                info: 0,
            }),
            Fault::Io(kind, text) => {
                let kind = match kind {
                    Io::Busy => io::ErrorKind::ResourceBusy,
                    Io::Denied => io::ErrorKind::PermissionDenied,
                    Io::NotInstalled => io::ErrorKind::Unsupported,
                    Io::Other => io::ErrorKind::Other,
                };
                Error::Unreachable(io::Error::new(kind, text))
            }
            Fault::Other(text) => Error::Protocol(text),
        }
    }
}

fn send(to: &mut impl Write, what: &impl Serialize, jpeg: &[u8]) -> io::Result<()> {
    let text = serde_json::to_vec(what)?;
    let mut frame = (text.len() as u32).to_be_bytes().to_vec();
    frame.extend(text);
    to.write_all(&frame)?;
    to.write_all(jpeg)
}

fn receive<T: DeserializeOwned>(from: &mut impl Read) -> io::Result<T> {
    let mut n = [0; 4];
    from.read_exact(&mut n)?;
    let n = u32::from_be_bytes(n);
    if n > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut text = vec![0; n as usize];
    from.read_exact(&mut text)?;
    Ok(serde_json::from_slice(&text)?)
}

/// Call it first in `main`. `true`: this run was the helper, which is done now; end the program.
/// Else SANE runs in a helper from now on.
pub fn start() -> bool {
    if std::env::args_os().nth(1).is_some_and(|a| a == ARG) {
        serve();
        return true;
    }
    USED.store(true, Ordering::SeqCst);
    false
}

pub(crate) fn used() -> bool {
    USED.load(Ordering::SeqCst)
}

/// The helper: answers until Lectoscan is gone.
fn serve() {
    // the scan running is finished when the service is asked to stop, which systemd tells every
    // process; the helper ends with Lectoscan
    // SAFETY: ignoring a signal runs no code of ours.
    unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
    let Ok(socket) = io::stdin().as_fd().try_clone_to_owned() else {
        return;
    };
    let socket = UnixStream::from(socket);
    let Ok(mut out) = socket.try_clone() else {
        return;
    };
    let (tx, rx) = mpsc::channel::<(Ask, Stop, Arc<AtomicBool>)>();
    std::thread::spawn(move || {
        let mut from = BufReader::new(socket);
        let mut stop = Stop::default();
        let mut abort = Arc::new(AtomicBool::new(false));
        while let Ok(ask) = receive::<Ask>(&mut from) {
            match ask {
                Ask::Stop => {
                    stop.ask();
                }
                Ask::Abort => abort.store(true, Ordering::SeqCst),
                ask => {
                    stop = Stop::default();
                    abort = Arc::default();
                    if tx.send((ask, stop.clone(), abort.clone())).is_err() {
                        return;
                    }
                }
            }
        }
        // Lectoscan is gone: the scanner is let go of, unless its driver hangs
        abort.store(true, Ordering::SeqCst);
        drop(tx);
        std::thread::sleep(STOP_WAIT);
        std::process::exit(0);
    });
    for (ask, stop, abort) in rx {
        let answer = answer(ask, &stop, &abort, &mut out);
        if send(&mut out, &answer, &[]).is_err() {
            return;
        }
    }
}

fn answer(ask: Ask, stop: &Stop, abort: &AtomicBool, out: &mut UnixStream) -> Answer {
    let r = match ask {
        Ask::Devices => direct::devices()
            .map(|l| Answer::Devices(l.into_iter().map(|f| (f.name, f.label)).collect())),
        Ask::Open(name) => direct::abilities_of(&name).map(Answer::Opened),
        Ask::Scan {
            name,
            color,
            dpi,
            duplex,
            double_feed,
            paper,
        } => {
            let settings = ScanSettings {
                color,
                dpi,
                duplex,
                double_feed,
            };
            let mut told: Option<Instant> = None;
            direct::scan(&name, settings, paper, stop, abort, &mut |part| {
                let sent = match part {
                    Part::Reading if told.is_some_and(|t| t.elapsed() < READING) => return,
                    Part::Reading => {
                        told = Some(Instant::now());
                        send(out, &Answer::Reading, &[])
                    }
                    Part::Page(p) => {
                        let page = Answer::Page {
                            back: p.side == Side::Back,
                            sheet: p.sheet,
                            width: p.width,
                            height: p.height,
                            bytes: p.jpeg.len() as u32,
                        };
                        send(out, &page, &p.jpeg)
                    }
                };
                if sent.is_err() {
                    abort.store(true, Ordering::SeqCst);
                }
            })
            .map(Answer::Ended)
        }
        Ask::Stop | Ask::Abort => return Answer::Ended(End::Cancelled),
    };
    r.unwrap_or_else(|e| Answer::Failed(e.into()))
}

/// The running helper.
struct Running {
    child: Child,
    socket: UnixStream,
}

/// One at a time, as SANE wants it.
static HELPER: Mutex<Option<Running>> = Mutex::new(None);

impl Running {
    fn new() -> io::Result<Running> {
        let (ours, theirs) = UnixStream::pair()?;
        // this very program, also when an update has replaced its file meanwhile
        let child = Command::new("/proc/self/exe")
            .arg(ARG)
            .stdin(Stdio::from(OwnedFd::from(theirs)))
            // Ctrl+C in a terminal is for Lectoscan, which stops the scan itself
            .process_group(0)
            .spawn()?;
        Ok(Running {
            child,
            socket: ours,
        })
    }

    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Why the connection ended, after it did.
    fn end(mut self, hung: bool) -> Error {
        let _ = self.child.kill();
        let how = match self.child.wait() {
            _ if hung => "does not answer and was stopped".to_owned(),
            Ok(s) => match s.signal() {
                Some(n) => format!("crashed (signal {n})"),
                None => format!("ended ({s})"),
            },
            Err(e) => format!("ended ({e})"),
        };
        Error::Unreachable(io::Error::new(
            io::ErrorKind::BrokenPipe,
            format!("SANE: the scanner's driver {how}"),
        ))
    }
}

/// Asks the helper; `on` gets the pages of a scan, which ends after its sheet once the [`Stop`] is
/// asked for, at once when the flag is set. `None`: no helper can be started.
fn ask(
    what: &Ask,
    ends: Option<(&Stop, &AtomicBool)>,
    on: &mut dyn FnMut(Part),
) -> Option<Result<Answer, Error>> {
    let mut slot = HELPER.lock().unwrap_or_else(|p| p.into_inner());
    // one that died while nobody used it does not count
    if !slot.as_mut().is_some_and(Running::alive) {
        *slot = Some(Running::new().ok()?);
    }
    let h = slot.take()?;
    let (Ok(reader), Ok(mut writer), Ok(killer)) = (
        h.socket.try_clone(),
        h.socket.try_clone(),
        h.socket.try_clone(),
    ) else {
        return Some(Err(h.end(false)));
    };
    let over = AtomicBool::new(false);
    // a wish to stop that came before the question would count for the one before
    let asked = AtomicBool::new(false);
    let hung = AtomicBool::new(false);
    let answer = std::thread::scope(|s| {
        s.spawn(|| {
            // a scan takes as long as it takes, until somebody stops it
            let mut limit = ends.is_none().then(|| Instant::now() + ASK_WAIT);
            let (mut stopped, mut aborted) = (false, false);
            while !over.load(Ordering::SeqCst) {
                let sent = asked.load(Ordering::SeqCst);
                if sent && !stopped && ends.is_some_and(|(s, _)| s.asked()) {
                    stopped = true;
                    let _ = send(&mut &killer, &Ask::Stop, &[]);
                }
                if sent && !aborted && ends.is_some_and(|(_, a)| a.load(Ordering::SeqCst)) {
                    aborted = true;
                    limit = Some(Instant::now() + STOP_WAIT);
                    let _ = send(&mut &killer, &Ask::Abort, &[]);
                }
                if limit.is_some_and(|l| Instant::now() > l) {
                    hung.store(true, Ordering::SeqCst);
                    let _ = killer.shutdown(std::net::Shutdown::Both);
                    return;
                }
                std::thread::park_timeout(Duration::from_millis(50));
            }
        });
        let r = send(&mut writer, what, &[]).and_then(|()| {
            asked.store(true, Ordering::SeqCst);
            read(reader, on)
        });
        over.store(true, Ordering::SeqCst);
        r
    });
    Some(match answer {
        Ok(a) => {
            *slot = Some(h);
            match a {
                Answer::Failed(f) => Err(f.into()),
                a => Ok(a),
            }
        }
        Err(_) => Err(h.end(hung.into_inner())),
    })
}

/// Reads up to the answer that is no page. Nothing comes after it until the next question.
fn read(from: UnixStream, on: &mut dyn FnMut(Part)) -> io::Result<Answer> {
    let mut from = BufReader::new(from);
    loop {
        match receive(&mut from)? {
            Answer::Reading => on(Part::Reading),
            Answer::Page {
                back,
                sheet,
                width,
                height,
                bytes,
            } => {
                if bytes > MAX_JPEG {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let mut jpeg = vec![0; bytes as usize];
                from.read_exact(&mut jpeg)?;
                on(Part::Page(Page {
                    side: if back { Side::Back } else { Side::Front },
                    sheet,
                    jpeg,
                    width,
                    height,
                }));
            }
            a => return Ok(a),
        }
    }
}

fn odd() -> Error {
    Error::Protocol("SANE: the helper answers something else".into())
}

pub(crate) fn devices() -> Option<Result<Vec<Found>, Error>> {
    Some(match ask(&Ask::Devices, None, &mut |_| ())? {
        Ok(Answer::Devices(l)) => Ok(l
            .into_iter()
            .map(|(name, label)| Found { name, label })
            .collect()),
        Ok(_) => Err(odd()),
        Err(e) => Err(e),
    })
}

pub(crate) fn abilities_of(name: &str) -> Option<Result<Abilities, Error>> {
    Some(match ask(&Ask::Open(name.to_owned()), None, &mut |_| ())? {
        Ok(Answer::Opened(a)) => Ok(a),
        Ok(_) => Err(odd()),
        Err(e) => Err(e),
    })
}

pub(crate) fn scan(
    name: &str,
    s: ScanSettings,
    paper: Paper,
    stop: &Stop,
    cancel: &AtomicBool,
    on: &mut dyn FnMut(Part),
) -> Option<Result<End, Error>> {
    let what = Ask::Scan {
        name: name.to_owned(),
        color: s.color,
        dpi: s.dpi,
        duplex: s.duplex,
        double_feed: s.double_feed,
        paper,
    };
    Some(match ask(&what, Some((stop, cancel)), on)? {
        Ok(Answer::Ended(e)) => Ok(e),
        Ok(_) => Err(odd()),
        Err(e) => Err(e),
    })
}

/// The helper's process, for tests.
#[doc(hidden)]
pub fn helper_pid() -> Option<u32> {
    let slot = HELPER.lock().unwrap_or_else(|p| p.into_inner());
    slot.as_ref().map(|h| h.child.id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Failure;

    #[test]
    fn errors_come_through_the_socket_as_they_were() {
        for f in [
            Failure::Busy,
            Failure::AccessDenied,
            Failure::NotInstalled,
            Failure::Jammed,
            Failure::CoverOpen,
            Failure::NoDocs,
            Failure::Io,
        ] {
            let was = f.into_error();
            let mut wire = Vec::new();
            send(&mut wire, &Answer::Failed(f.into_error().into()), &[]).unwrap();
            let Answer::Failed(back) = receive(&mut &wire[..]).unwrap() else {
                panic!("{f:?}");
            };
            let back = Error::from(back);
            assert_eq!(format!("{back:?}"), format!("{was:?}"));
        }
        // a length that cannot be is refused, and half a frame
        assert!(receive::<Answer>(&mut &[0xff; 8][..]).is_err());
        assert!(receive::<Answer>(&mut &[0, 0, 0, 9, b'{'][..]).is_err());
    }
}
