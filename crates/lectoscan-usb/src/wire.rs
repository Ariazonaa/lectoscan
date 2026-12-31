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

/// Limit for a question the scanner answers from memory, without moving anything.
const BRIEF: Duration = Duration::from_secs(10);

/// Nothing came for this long: nothing is left to read.
const QUIET: Duration = Duration::from_millis(300);
/// For reading what is left, in all.
const DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// A full packet of USB 2: only one that is not full ends a transfer.
const FULL_PACKET: usize = 512;

/// Takes the status off the end of `data`, if it came in the same read. Windows' scanner driver
/// asks for more than is meant; when the data ends with a full packet (or there is none), nothing
/// ends the read and the status follows in it. `len`: how much data was asked for.
fn cut_status(data: &mut Vec<u8>, len: usize) -> Option<Vec<u8>> {
    let at = data.len().checked_sub(STATUS_LEN)?;
    let code = status_byte(&data[at..])?;
    // too much data is a sure sign; less than asked for, the status has to be a possible one
    let glued = at == len || at < len && at % FULL_PACKET == 0 && matches!(code, 0 | 2 | 8);
    glued.then(|| data.split_off(at))
}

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
    limit: Duration,
}

impl<P: Pipe> Wire<P> {
    pub fn new(pipe: P) -> Self {
        Wire {
            pipe,
            broken: false,
            limit: LIMIT,
        }
    }

    /// Like [`get`](Self::get) for a question that needs no long wait.
    pub fn ask(&mut self, cdb: &[u8], len: usize) -> Result<Reply, Error> {
        self.limit = BRIEF;
        let reply = self.get(cdb, len);
        self.limit = LIMIT;
        reply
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
        self.pipe.write(&envelope, self.limit).map_err(sent)?;
        if !out.is_empty() {
            self.pipe.write(out, self.limit).map_err(sent)?;
        }
        let answer = |e| failed(e, Step::ScsiReply);
        let mut data = Vec::new();
        let mut status = None;
        if len > 0 {
            data = self.pipe.read(len, self.limit).map_err(answer)?;
            status = cut_status(&mut data, len);
            if data.len() > len {
                return Err(Error::Protocol(format!(
                    "{} bytes instead of {len}",
                    data.len()
                )));
            }
        }
        let status = match status {
            Some(s) => s,
            None => self.pipe.read(STATUS_LEN, self.limit).map_err(answer)?,
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    fn status(code: u8) -> Vec<u8> {
        let mut s = vec![0; STATUS_LEN];
        (s[0], s[9]) = (0x53, code);
        s
    }

    #[test]
    fn the_status_is_cut_off_only_where_it_can_be() {
        // as reported: 250381 bytes instead of 250368
        let len = 250_368;
        let mut data = [vec![0x53; len], status(0)].concat();
        assert_eq!(cut_status(&mut data, len), Some(status(0)));
        assert_eq!(data.len(), len);
        // the end of a side with a full packet, and no data at all
        for real in [512, 0] {
            let mut data = [vec![7; real], status(2)].concat();
            assert_eq!(cut_status(&mut data, len), Some(status(2)));
            assert_eq!(data.len(), real);
        }
        // image that looks like it: not after a full packet, or no status there is
        for mut data in [
            [vec![7; 500], status(0)].concat(),
            [vec![7; 512], status(0x53)].concat(),
            vec![0x53; len],
            vec![0x53; 5],
        ] {
            let before = data.clone();
            assert_eq!(cut_status(&mut data, len), None);
            assert_eq!(data, before);
        }
    }
}
