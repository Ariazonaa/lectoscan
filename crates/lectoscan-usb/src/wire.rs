//! One command over USB: envelope out, data out or in, status in.

use std::io;
use std::time::{Duration, Instant};

use lectoscan_net::{Error, Step};
use lectoscan_proto::classic::{STATUS_LEN, cdb, command_envelope, incorrect_length, status_byte};
use lectoscan_proto::scsi::{Sense, parse_sense};

/// The two bulk endpoints of a scanner.
pub trait Pipe {
    /// Sends `data` as one transfer.
    fn write(&mut self, data: &[u8], limit: Duration) -> io::Result<()>;
    /// Receives one transfer, `len` bytes expected; fewer is no error.
    fn read(&mut self, len: usize, limit: Duration) -> io::Result<Vec<u8>>;
}

impl<P: Pipe + ?Sized> Pipe for Box<P> {
    fn write(&mut self, data: &[u8], limit: Duration) -> io::Result<()> {
        (**self).write(data, limit)
    }

    fn read(&mut self, len: usize, limit: Duration) -> io::Result<Vec<u8>> {
        (**self).read(len, limit)
    }
}

/// Limit for each part of a command, as the SANE backend has it.
const LIMIT: Duration = Duration::from_secs(30);

/// Nothing came for this long: nothing is left to read.
const QUIET: Duration = Duration::from_millis(300);
/// For reading what is left, in all.
const DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// How the scanner answered a command.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Good,
    /// Try again later.
    Busy,
    /// It has something to say; `short`: the read brought fewer bytes than asked.
    Check {
        sense: Sense,
        short: bool,
    },
}

#[derive(Debug)]
pub(crate) struct Reply {
    pub status: Status,
    pub data: Vec<u8>,
}

/// Sends commands. After a failed transfer nobody knows which part of a command the scanner is
/// in, so nothing more is sent.
pub(crate) struct Wire<P> {
    pipe: P,
    broken: bool,
}

impl<P: Pipe> Wire<P> {
    pub fn new(pipe: P) -> Self {
        Wire {
            pipe,
            broken: false,
        }
    }

    /// Reads and drops what the scanner still wants to send, then starts afresh.
    pub fn drain(&mut self) -> Result<(), Error> {
        let start = Instant::now();
        while start.elapsed() < DRAIN_LIMIT {
            match self.pipe.read(64 << 10, QUIET) {
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::TimedOut => break,
                Err(e) => return Err(failed(e, Step::ScsiReply)),
            }
        }
        self.broken = false;
        Ok(())
    }

    pub fn is_broken(&self) -> bool {
        self.broken
    }

    /// A command that reads `len` bytes (0: none).
    pub fn get(&mut self, cdb: &[u8], len: usize) -> Result<Reply, Error> {
        self.command(cdb, &[], len)
    }

    /// A command with parameters (or none).
    pub fn put(&mut self, cdb: &[u8], out: &[u8]) -> Result<Reply, Error> {
        self.command(cdb, out, 0)
    }

    fn command(&mut self, cdb: &[u8], out: &[u8], len: usize) -> Result<Reply, Error> {
        if self.broken {
            return Err(Error::Protocol(
                "the USB connection failed before: connect again".into(),
            ));
        }
        self.broken = true;
        let reply = self.exchange(cdb, out, len)?;
        self.broken = false;
        Ok(reply)
    }

    fn exchange(&mut self, cdb: &[u8], out: &[u8], len: usize) -> Result<Reply, Error> {
        let (status, mut data) = self.transfer(cdb, out, len)?;
        let status = match status {
            0 => Status::Good,
            8 => Status::Busy,
            _ => {
                let (code, raw) = self.transfer(&cdb::request_sense(), &[], 18)?;
                let sense = parse_sense(&raw).filter(|_| code == 0).ok_or_else(|| {
                    Error::Protocol(format!("status {status:02x} without sense data"))
                })?;
                let short = incorrect_length(&raw);
                if short && len > 0 {
                    // the scanner may fill up the transfer: only this many bytes are real
                    let real = len.saturating_sub(sense.info as usize);
                    if data.len() < real {
                        return Err(Error::Protocol(format!(
                            "image data lost: {} of {real} bytes",
                            data.len()
                        )));
                    }
                    data.truncate(real);
                }
                return Ok(Reply {
                    status: Status::Check { sense, short },
                    data,
                });
            }
        };
        Ok(Reply { status, data })
    }

    fn transfer(&mut self, cdb: &[u8], out: &[u8], len: usize) -> Result<(u8, Vec<u8>), Error> {
        let envelope = command_envelope(cdb)
            .ok_or_else(|| Error::Protocol("command too long for USB".into()))?;
        let sent = |e| failed(e, Step::SendScsi);
        self.pipe.write(&envelope, LIMIT).map_err(sent)?;
        if !out.is_empty() {
            self.pipe.write(out, LIMIT).map_err(sent)?;
        }
        let answer = |e| failed(e, Step::ScsiReply);
        let mut data = Vec::new();
        if len > 0 {
            data = self.pipe.read(len, LIMIT).map_err(answer)?;
            if data.len() > len {
                return Err(Error::Protocol(format!(
                    "{} bytes instead of {len}",
                    data.len()
                )));
            }
        }
        let status = self.pipe.read(STATUS_LEN, LIMIT).map_err(answer)?;
        let code = status_byte(&status)
            .ok_or_else(|| Error::Protocol(format!("no status: {} bytes", status.len())))?;
        Ok((code, data))
    }
}

fn failed(e: io::Error, step: Step) -> Error {
    if e.kind() == io::ErrorKind::TimedOut {
        Error::Timeout(step)
    } else {
        Error::Unreachable(e)
    }
}
