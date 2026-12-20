//! TCP transport of the older `VENS` dialect: one-shot control calls and the scan channel, as
//! [`crate::transport`] does for `ssNR`, with the `VENS` magic and no host address in the
//! header's extra field (scansnack `docs/protocol-ix500.md`, "TCP framing").

use std::net::Ipv4Addr;
use std::time::Duration;

use lectoscan_proto::ix500::{FrameReader, SERVER_HEADER, client_frame};
use lectoscan_proto::scsi::{ScsiReply, parse_scsi_reply, scsi_request};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::error::Step;
use crate::{Endpoint, Error};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const GREETING_TIMEOUT: Duration = Duration::from_secs(5);
/// Smallest scan-channel reply: 16-byte header plus 24 zero bytes.
const SCAN_REPLY_MIN: usize = 40;

async fn connect(ip: Ipv4Addr, port: u16) -> Result<TcpStream, Error> {
    let s = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((ip, port)))
        .await
        .map_err(|_| Error::Timeout(Step::Connect))?
        .map_err(Error::Unreachable)?;
    s.set_nodelay(true).map_err(Error::Unreachable)?;
    Ok(s)
}

enum Read {
    Frame(Vec<u8>),
    Eof,
    TimedOut,
}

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
            let n = s.read(&mut buf).await.map_err(Error::Unreachable)?;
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
        .map_err(Error::Unreachable)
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

/// One control call on TCP 53219 (one connection per call): greeting, `frame`, reply; `None`
/// when the scanner sends no reply within `timeout` or closes without one.
pub(crate) async fn control(
    ep: &Endpoint,
    command: u32,
    body: &[u8],
    mac: [u8; 6],
    extra: [u8; 4],
    timeout: Duration,
) -> Result<Option<Vec<u8>>, Error> {
    let mut s = connect(ep.ip, ep.control_port).await?;
    let mut r = FrameReader::default();
    read_greeting(&mut s, &mut r).await?;
    let frame = client_frame(command, body, mac, extra);
    write_limited(&mut s, &frame, timeout, Step::SendControl).await?;
    match read_frame(&mut s, &mut r, timeout).await? {
        Read::Frame(f) if f.len() >= 12 => Ok(Some(f)),
        Read::Frame(_) => Err(Error::Protocol("reply too short".into())),
        Read::Eof | Read::TimedOut => Ok(None),
    }
}

/// The scan channel on TCP 53218. The scanner serves one connection at a time and answers only
/// frames carrying the MAC that registered (scansnack `protocol-ix500.md`, "TCP framing").
#[derive(Debug)]
pub(crate) struct Channel {
    stream: TcpStream,
    reader: FrameReader,
    mac: [u8; 6],
    poisoned: bool,
}

impl Channel {
    /// Connects and reads the greeting.
    pub(crate) async fn connect(ep: &Endpoint, mac: [u8; 6]) -> Result<Channel, Error> {
        let mut stream = connect(ep.ip, ep.scan_port).await?;
        let mut reader = FrameReader::default();
        read_greeting(&mut stream, &mut reader).await?;
        Ok(Channel {
            stream,
            reader,
            mac,
            poisoned: false,
        })
    }

    /// True once a command failed or was cancelled midway: the channel must be rebuilt.
    pub(crate) fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Sends one SCSI command and waits for its reply.
    pub(crate) async fn cmd(
        &mut self,
        cdb: &[u8],
        in_len: u32,
        out: &[u8],
        timeout: Duration,
    ) -> Result<ScsiReply, Error> {
        if self.poisoned {
            return Err(Error::Protocol("channel unusable after a timeout".into()));
        }
        self.poisoned = true;
        let frame = client_frame(1, &scsi_request(cdb, in_len, out), self.mac, [0; 4]);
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
