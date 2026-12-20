//! TCP transport: one-shot control connections and the persistent scan channel.

use std::net::Ipv4Addr;
use std::time::Duration;

use lectoscan_proto::frame::{FrameReader, SERVER_HEADER, client_frame};
use lectoscan_proto::scsi::{ScsiReply, parse_scsi_reply, scsi_request};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::Error;
use crate::error::Step;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const GREETING_TIMEOUT: Duration = Duration::from_secs(5);
/// Smallest scan-channel reply: 16-byte header plus 24 zero bytes.
const SCAN_REPLY_MIN: usize = 40;

/// Where the scanner (or the fake) listens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    /// Scanner address.
    pub ip: Ipv4Addr,
    /// Control channel TCP port.
    pub control_port: u16,
    /// Scan channel TCP port.
    pub scan_port: u16,
    /// Discovery UDP port.
    pub discovery_port: u16,
    /// HTTPS port of the iX2500's API (443).
    pub https_port: u16,
}

impl Endpoint {
    /// A real scanner at `ip` with its standard ports.
    pub fn scanner(ip: Ipv4Addr) -> Self {
        Endpoint {
            ip,
            control_port: 53219,
            scan_port: 53218,
            discovery_port: 52217,
            https_port: 443,
        }
    }
}

/// Whether something accepts TCP connections at `ip:port` within `wait`. Connects and closes
/// at once. A quick look before a full session: a sleeping scanner is off the network, and the
/// full open (discovery replies, then registration) would wait several seconds to find out.
pub async fn reachable(ip: Ipv4Addr, port: u16, wait: Duration) -> bool {
    match tokio::time::timeout(wait, TcpStream::connect((ip, port))).await {
        Ok(r) => {
            crate::lan::note(&r);
            r.is_ok()
        }
        Err(_) => false,
    }
}

fn io_err(e: std::io::Error) -> Error {
    Error::Unreachable(e)
}

async fn connect(ip: Ipv4Addr, port: u16) -> Result<TcpStream, Error> {
    let s = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((ip, port)))
        .await
        .map_err(|_| Error::Timeout(Step::Connect))?;
    crate::lan::note(&s);
    let s = s.map_err(io_err)?;
    s.set_nodelay(true).map_err(io_err)?;
    Ok(s)
}

enum Read {
    Frame(Vec<u8>),
    Eof,
    TimedOut,
}

/// Reads the next complete frame, giving up after `timeout`.
async fn read_frame(
    s: &mut TcpStream,
    r: &mut FrameReader,
    timeout: Duration,
) -> Result<Read, Error> {
    let inner = async {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            if let Some(f) = r.next_frame().map_err(|e| Error::Protocol(e.to_string()))? {
                return Ok(Read::Frame(f));
            }
            let n = s.read(&mut buf).await.map_err(io_err)?;
            if n == 0 {
                return Ok(Read::Eof);
            }
            r.push(&buf[..n]);
        }
    };
    tokio::time::timeout(timeout, inner)
        .await
        .unwrap_or(Ok(Read::TimedOut))
}

async fn write_limited(
    s: &mut TcpStream,
    bytes: &[u8],
    timeout: Duration,
    what: Step,
) -> Result<(), Error> {
    tokio::time::timeout(timeout, s.write_all(bytes))
        .await
        .map_err(|_| Error::Timeout(what))?
        .map_err(io_err)
}

async fn read_greeting(s: &mut TcpStream, r: &mut FrameReader) -> Result<(), Error> {
    match read_frame(s, r, GREETING_TIMEOUT).await? {
        Read::Frame(f) if f.len() >= SERVER_HEADER => Ok(()),
        Read::Frame(_) => Err(Error::Protocol("greeting too short".into())),
        Read::Eof => Err(Error::Protocol(
            "scanner closed the connection before the greeting".into(),
        )),
        Read::TimedOut => Err(Error::Timeout(Step::Greeting)),
    }
}

/// One control command: connects, reads the greeting, sends `frame`, and returns the reply,
/// or `None` if the scanner sends none within `timeout` (or closes without a reply).
pub async fn control(
    ep: &Endpoint,
    frame: &[u8],
    timeout: Duration,
) -> Result<Option<Vec<u8>>, Error> {
    let mut s = connect(ep.ip, ep.control_port).await?;
    let mut r = FrameReader::default();
    read_greeting(&mut s, &mut r).await?;
    write_limited(&mut s, frame, timeout, Step::SendControl).await?;
    match read_frame(&mut s, &mut r, timeout).await? {
        Read::Frame(f) if f.len() >= SERVER_HEADER => Ok(Some(f)),
        Read::Frame(_) => Err(Error::Protocol("reply too short".into())),
        Read::Eof | Read::TimedOut => Ok(None),
    }
}

/// The persistent scan channel (SCSI tunnel).
#[derive(Debug)]
pub struct ScanChannel {
    stream: TcpStream,
    reader: FrameReader,
    mac: [u8; 6],
    host_ip: Ipv4Addr,
    poisoned: bool,
}

impl ScanChannel {
    /// Connects and reads the greeting.
    pub async fn connect(ep: &Endpoint, mac: [u8; 6], host_ip: Ipv4Addr) -> Result<Self, Error> {
        let mut stream = connect(ep.ip, ep.scan_port).await?;
        let mut reader = FrameReader::default();
        read_greeting(&mut stream, &mut reader).await?;
        Ok(ScanChannel {
            stream,
            reader,
            mac,
            host_ip,
            poisoned: false,
        })
    }

    /// True once a command failed or was cancelled midway: a late reply may still be on its
    /// way, so the channel must be rebuilt.
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Sends one SCSI command and waits for its reply.
    pub async fn cmd(
        &mut self,
        cdb: &[u8],
        in_len: u32,
        out: &[u8],
        timeout: Duration,
    ) -> Result<ScsiReply, Error> {
        if self.poisoned {
            return Err(Error::Protocol("channel unusable after a timeout".into()));
        }
        // Stays set if this future is dropped or fails before a full reply is read.
        self.poisoned = true;
        let frame = client_frame(
            1,
            &scsi_request(cdb, in_len, out),
            self.mac,
            self.host_ip.octets(),
        );
        write_limited(&mut self.stream, &frame, timeout, Step::SendScsi).await?;
        match read_frame(&mut self.stream, &mut self.reader, timeout).await? {
            Read::Frame(f) if f.len() >= SCAN_REPLY_MIN => {
                self.poisoned = false;
                Ok(parse_scsi_reply(&f))
            }
            Read::Frame(_) => Err(Error::Protocol("reply too short".into())),
            Read::Eof => Err(Error::Protocol("scanner closed the connection".into())),
            Read::TimedOut => Err(Error::Timeout(Step::ScsiReply)),
        }
    }
}
