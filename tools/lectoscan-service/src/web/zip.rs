//! Several files as one ZIP, written while it is sent: one file at a time is in memory, so a
//! small machine can hand out a long list. Nothing is packed, scans are packed already.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};

use hyper::body::{Body, Bytes, Frame};
use time::{OffsetDateTime, UtcOffset};
use tokio::sync::mpsc;

/// The largest ZIP the plain format can describe.
const MOST: u64 = u32::MAX as u64;
/// Names are UTF-8.
const UTF8: u16 = 1 << 11;
const VERSION: u16 = 20;
const LOCAL: usize = 30;
const CENTRAL: usize = 46;
const END: usize = 22;

struct File {
    path: PathBuf,
    name: String,
    size: u32,
    /// Date and time as DOS has them.
    stamp: u32,
}

/// Files that fit into one ZIP.
pub struct Plan {
    files: Vec<File>,
    /// The ZIP's size.
    pub size: u64,
}

/// Why there is no ZIP.
#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    /// A file is not there.
    Missing,
    TooBig,
}

/// Looks at `paths`, of which each comes under its own file name (a second one of the same name
/// with a number).
pub fn plan(paths: Vec<PathBuf>) -> Result<Plan, Fault> {
    if paths.is_empty() {
        return Err(Fault::Missing);
    }
    let mut taken = HashSet::new();
    let mut files = Vec::new();
    let mut size = END as u64;
    for path in paths {
        let meta = std::fs::metadata(&path).map_err(|_| Fault::Missing)?;
        if !meta.is_file() {
            return Err(Fault::Missing);
        }
        let name = free_name(&path, &mut taken);
        size += meta.len() + (LOCAL + CENTRAL + 2 * name.len()) as u64;
        if size > MOST || files.len() >= usize::from(u16::MAX) {
            return Err(Fault::TooBig);
        }
        files.push(File {
            size: meta.len() as u32,
            stamp: meta.modified().map_or(EPOCH, |t| stamp(t.into())),
            path,
            name,
        });
    }
    Ok(Plan { files, size })
}

fn free_name(path: &std::path::Path, taken: &mut HashSet<String>) -> String {
    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, ext) = (part(path.file_stem()), part(path.extension()));
    let mut name = part(path.file_name());
    let mut n = 2;
    // Windows and macOS take no two names that differ in case only
    while !taken.insert(name.to_lowercase()) {
        name = format!("{stem} ({n}).{ext}");
        n += 1;
    }
    name
}

/// 1980-01-01, the first day DOS knows.
const EPOCH: u32 = (1 << 21) | (1 << 16);

fn stamp(t: OffsetDateTime) -> u32 {
    // DOS times are local ones
    let t = t.to_offset(UtcOffset::local_offset_at(t).unwrap_or(UtcOffset::UTC));
    let year = t.year() - 1980;
    if !(0..128).contains(&year) {
        return EPOCH;
    }
    let date = (year as u32) << 9 | u32::from(u8::from(t.month())) << 5 | u32::from(t.day());
    let clock =
        u32::from(t.hour()) << 11 | u32::from(t.minute()) << 5 | (u32::from(t.second()) / 2);
    date << 16 | clock
}

/// What a file's two headers share: from the version needed to the length of the extra field.
fn common(f: &File, crc: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity(26);
    for n in [VERSION, UTF8, 0] {
        v.extend(n.to_le_bytes());
    }
    for n in [f.stamp, crc, f.size, f.size] {
        v.extend(n.to_le_bytes());
    }
    v.extend((f.name.len() as u16).to_le_bytes());
    v.extend([0; 2]);
    v
}

/// The ZIP as the body of an answer.
pub struct Sent(mpsc::Receiver<io::Result<Bytes>>);

impl Body for Sent {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        self.0.poll_recv(cx).map(|o| o.map(|r| r.map(Frame::data)))
    }
}

/// Reads and sends the files of `plan`; ends when the browser is gone.
pub fn send(plan: Plan) -> Sent {
    let (tx, rx) = mpsc::channel(1);
    tokio::spawn(async move {
        if let Err(e) = write(plan, &tx).await {
            // the answer breaks off, so no browser takes it for whole
            let _ = tx.send(Err(e)).await;
        }
    });
    Sent(rx)
}

async fn write(plan: Plan, tx: &mpsc::Sender<io::Result<Bytes>>) -> io::Result<()> {
    let gone = |_| io::Error::from(io::ErrorKind::BrokenPipe);
    let mut central = Vec::new();
    let mut at = 0u32;
    for f in &plan.files {
        let data = tokio::fs::read(&f.path).await?;
        if data.len() != f.size as usize {
            return Err(io::Error::other("the file changed meanwhile"));
        }
        let (crc, data) = tokio::task::spawn_blocking(move || (crc32fast::hash(&data), data))
            .await
            .map_err(io::Error::other)?;
        let shared = common(f, crc);
        let mut head = b"PK\x03\x04".to_vec();
        head.extend(&shared);
        head.extend(f.name.as_bytes());
        central.extend(b"PK\x01\x02");
        central.extend(VERSION.to_le_bytes());
        central.extend(&shared);
        // no comment, first disk, no attributes
        central.extend([0; 10]);
        central.extend(at.to_le_bytes());
        central.extend(f.name.as_bytes());
        at += head.len() as u32 + f.size;
        tx.send(Ok(head.into())).await.map_err(gone)?;
        tx.send(Ok(data.into())).await.map_err(gone)?;
    }
    let n = (plan.files.len() as u16).to_le_bytes();
    let length = (central.len() as u32).to_le_bytes();
    central.extend(b"PK\x05\x06\0\0\0\0");
    central.extend(n);
    central.extend(n);
    central.extend(length);
    central.extend(at.to_le_bytes());
    central.extend([0; 2]);
    tx.send(Ok(central.into())).await.map_err(gone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;
    use std::io::Read;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lectoscan-zip-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("b")).unwrap();
        d
    }

    #[tokio::test]
    async fn another_program_reads_every_file_with_its_name() {
        let d = dir("read");
        let files = [
            (d.join("Müller & Söhne.pdf"), b"one".to_vec()),
            (d.join("b/müller & söhne.pdf"), vec![7; 300_000]),
            (d.join("empty.pdf"), Vec::new()),
        ];
        for (p, data) in &files {
            std::fs::write(p, data).unwrap();
        }
        let plan = plan(files.iter().map(|f| f.0.clone()).collect()).unwrap();
        let size = plan.size;
        let all = send(plan).collect().await.unwrap().to_bytes();
        assert_eq!(all.len() as u64, size, "the size told beforehand");
        let mut zip = zip::ZipArchive::new(io::Cursor::new(all)).unwrap();
        let names = ["Müller & Söhne.pdf", "müller & söhne (2).pdf", "empty.pdf"];
        assert_eq!(zip.len(), 3);
        for (i, name) in names.iter().enumerate() {
            let mut f = zip.by_index(i).unwrap();
            assert_eq!(f.name().unwrap(), *name);
            assert!(f.last_modified().unwrap().year() >= 2026);
            let mut data = Vec::new();
            // checks the checksum too
            f.read_to_end(&mut data).unwrap();
            assert_eq!(data, files[i].1);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn a_file_that_goes_or_changes_never_makes_a_whole_looking_zip() {
        let d = dir("gone");
        let p = d.join("a.pdf");
        assert!(matches!(plan(vec![p.clone()]), Err(Fault::Missing)));
        assert!(matches!(plan(Vec::new()), Err(Fault::Missing)));
        std::fs::write(&p, b"one").unwrap();
        let ready = plan(vec![p.clone()]).unwrap();
        std::fs::write(&p, b"longer").unwrap();
        assert!(send(ready).collect().await.is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
