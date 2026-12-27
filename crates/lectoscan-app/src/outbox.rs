//! Finished documents that a place (Paperless-ngx, a WebDAV server, S3 storage, a folder) has not
//! taken yet, kept on the disk until it does. Sending them is in `core::outbox`.
//!
//! They lie in `outbox` in the app folder: `<id>-1.pdf` (or a JPEG per page) and `<id>.json` with
//! where they go. The files are written first and the note last, each waited for until it is on
//! the disk, so a note stands for whole files. The note never holds a password or a token. Like
//! the pages in [`crate::rescue`] they are private: they never go into backups, and the log and
//! the diagnostics only count them.
//!
//! One running Lectoscan at a time uses the folder (it holds a lock on it); another one on the
//! same app folder works as if there were none.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::profiles::{Destination, SaveTarget};
use crate::raw_scans::create_private;

/// Their folder in the app folder.
pub const DIR: &str = "outbox";

const LOCK: &str = "lock";
const MINUTE: i64 = 60;
/// The pauses after the first tries; from then on an hour.
const PAUSES: [i64; 4] = [MINUTE, 5 * MINUTE, 15 * MINUTE, 60 * MINUTE];
const LONGEST: i64 = 60 * MINUTE;

/// The pause after `tries` tries that failed.
pub fn pause(tries: u32) -> i64 {
    let i = tries.saturating_sub(1) as usize;
    PAUSES.get(i).copied().unwrap_or(LONGEST)
}

/// A place that has not taken a document yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    /// Its number in the document, which stays as it is.
    pub nr: u32,
    pub to: SaveTarget,
    /// How often it failed.
    pub tries: u32,
    /// When it is tried again, in seconds since 1970-01-01 UTC; `None`: only when the user asks
    /// for it, trying alone would not help.
    pub next: Option<i64>,
    /// Why it failed last, in the user's language.
    pub reason: String,
}

impl Waiting {
    /// Whether it is time. A time too far ahead was noted while the clock was wrong.
    pub fn due(&self, now: i64) -> bool {
        self.next.is_some_and(|n| n <= now || n > now + 2 * LONGEST)
    }

    /// Notes another failure at `now`; `again`: trying alone may help.
    pub fn failed(&mut self, now: i64, again: bool, reason: String) {
        self.tries = self.tries.saturating_add(1);
        self.next = again.then(|| now + pause(self.tries));
        self.reason = reason;
    }
}

/// One of a document's files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    /// Its name without extension.
    pub stem: String,
    pub bytes: u64,
}

/// What still has to be written next to the document: its line in the receipts list, its contact.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Beside {
    /// The language of the list, and its line.
    pub receipt: Option<(String, Vec<String>)>,
    /// The contact as a vCard.
    pub card: Option<String>,
}

/// A document that waits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Doc {
    #[serde(skip)]
    pub id: u64,
    /// When it was to be saved, in seconds since 1970-01-01 UTC.
    pub time: i64,
    pub title: String,
    /// The id and the name of its profile.
    pub profile: String,
    pub profile_name: String,
    pub pages: usize,
    pub destination: Destination,
    /// `pdf` or `jpg`.
    pub ext: String,
    pub files: Vec<Piece>,
    /// Its name was made from this pattern and no folder has it yet: there its number counts on.
    pub pattern: Option<String>,
    /// For Paperless-ngx.
    pub correspondent: String,
    pub document_type: String,
    pub tags: Vec<String>,
    pub created: Option<(i32, u8, u8)>,
    /// Its entry in the list of recently saved documents: id and time.
    pub history: Option<(u64, i64)>,
    pub beside: Option<Beside>,
    pub waiting: Vec<Waiting>,
}

#[derive(Default)]
struct State {
    /// Held while this Lectoscan uses the folder.
    lock: Option<File>,
    /// `None` before the folder was read.
    docs: Option<Vec<Doc>>,
    /// Notes that cannot be read.
    unread: usize,
}

/// See the module.
pub struct Outbox {
    dir: PathBuf,
    state: Mutex<State>,
}

impl Outbox {
    /// The documents in the app folder `base`.
    pub fn new(base: &Path) -> Outbox {
        Outbox {
            dir: base.join(DIR),
            state: Mutex::default(),
        }
    }

    /// The state with the folder read; `None` when there is no folder (and `make` is not set) or
    /// another Lectoscan uses it.
    fn open(&self, make: bool) -> std::io::Result<Option<MutexGuard<'_, State>>> {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if st.docs.is_some() {
            return Ok(Some(st));
        }
        if !make && !self.dir.is_dir() {
            return Ok(None);
        }
        create_private(&self.dir)?;
        let lock = File::create(self.dir.join(LOCK))?;
        if let Err(TryLockError::WouldBlock) = lock.try_lock() {
            return Ok(None);
        }
        // some network drives know no locks: then without
        st.lock = Some(lock);
        let (docs, unread) = self.read_all();
        st.docs = Some(docs);
        st.unread = unread;
        Ok(Some(st))
    }

    fn with<R: Default>(&self, f: impl FnOnce(&mut Vec<Doc>) -> R) -> R {
        match self.open(false) {
            Ok(Some(mut st)) => st.docs.as_mut().map(f).unwrap_or_default(),
            _ => R::default(),
        }
    }

    /// The documents that wait, oldest first.
    pub fn docs(&self) -> Vec<Doc> {
        self.with(|d| d.clone())
    }

    /// How many notes cannot be read (they stay where they are).
    pub fn unread(&self) -> usize {
        match self.open(false) {
            Ok(Some(st)) => st.unread,
            _ => 0,
        }
    }

    /// Keeps `doc` with its `files`; both are on the disk when this returns its id.
    pub fn add(&self, mut doc: Doc, files: &[&[u8]]) -> std::io::Result<u64> {
        let Some(mut st) = self.open(true)? else {
            return Err(std::io::Error::new(
                ErrorKind::ResourceBusy,
                "another Lectoscan uses the folder",
            ));
        };
        let docs = st.docs.get_or_insert_default();
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        // by time, so they sort by age
        doc.id = docs.last().map_or(millis, |d| millis.max(d.id + 1));
        let written = (|| {
            for (i, data) in files.iter().enumerate() {
                let mut f = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(self.file(&doc, i))?;
                f.write_all(data)?;
                f.sync_all()?;
            }
            self.write_note(&doc)
        })();
        if let Err(e) = written {
            self.erase(&doc);
            return Err(e);
        }
        let id = doc.id;
        docs.push(doc);
        Ok(id)
    }

    /// Changes the document `id` with `f` and writes its note; without a place left to wait for
    /// it goes. `None` when it is not there (any more).
    pub fn change<R>(&self, id: u64, f: impl FnOnce(&mut Doc) -> R) -> Option<std::io::Result<R>> {
        let mut st = self.open(false).ok()??;
        let docs = st.docs.as_mut()?;
        let i = docs.iter().position(|d| d.id == id)?;
        let r = f(&mut docs[i]);
        if docs[i].waiting.is_empty() {
            let doc = docs.remove(i);
            self.erase(&doc);
            return Some(Ok(r));
        }
        Some(self.write_note(&docs[i]).map(|()| r))
    }

    /// Where file `i` of `doc` lies.
    pub fn file(&self, doc: &Doc, i: usize) -> PathBuf {
        let ext = if doc.ext == "pdf" { "pdf" } else { "jpg" };
        self.dir.join(format!("{:015}-{}.{ext}", doc.id, i + 1))
    }

    fn note(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id:015}.json"))
    }

    /// The files of `doc`: all of them, whole, or an error.
    pub fn read(&self, doc: &Doc) -> std::io::Result<Vec<Vec<u8>>> {
        let read = |(i, p): (usize, &Piece)| {
            let data = std::fs::read(self.file(doc, i))?;
            if data.len() as u64 == p.bytes {
                Ok(data)
            } else {
                Err(ErrorKind::InvalidData.into())
            }
        };
        doc.files.iter().enumerate().map(read).collect()
    }

    /// Writes the note through a temporary file: it is always a whole one.
    fn write_note(&self, doc: &Doc) -> std::io::Result<()> {
        let to = self.note(doc.id);
        let tmp = to.with_extension("tmp");
        let mut f = File::create(&tmp)?;
        f.write_all(&serde_json::to_vec(doc)?)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &to)?;
        // the names are in the folder, which is written apart (Windows does both)
        if cfg!(unix)
            && let Ok(d) = File::open(&self.dir)
        {
            let _ = d.sync_all();
        }
        Ok(())
    }

    /// The note goes first: files without one no longer count.
    fn erase(&self, doc: &Doc) {
        let _ = std::fs::remove_file(self.note(doc.id));
        let _ = std::fs::remove_file(self.note(doc.id).with_extension("tmp"));
        for i in 0..doc.files.len() {
            let _ = std::fs::remove_file(self.file(doc, i));
        }
    }

    /// Reads every note and how many cannot be read; files a crash left without a note go (their
    /// document was not taken over yet, its pages are still kept elsewhere).
    fn read_all(&self) -> (Vec<Doc>, usize) {
        let paths: Vec<PathBuf> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path()))
            .collect();
        let id_of = |p: &Path| -> Option<u64> {
            let stem = p.file_stem()?.to_str()?;
            stem.split('-').next()?.parse().ok()
        };
        let is = |p: &Path, ext: &str| p.extension().is_some_and(|e| e == ext);
        let mut docs = Vec::new();
        let mut noted = Vec::new();
        let mut unread = 0;
        for p in paths.iter().filter(|p| is(p, "json")) {
            let Some(id) = id_of(p) else { continue };
            noted.push(id);
            let doc = std::fs::read(p).map(|b| serde_json::from_slice::<Doc>(&b));
            match doc {
                Ok(Ok(doc)) if !doc.waiting.is_empty() => docs.push(Doc { id, ..doc }),
                _ => unread += 1,
            }
        }
        for p in &paths {
            let ours = is(p, "pdf") || is(p, "jpg") || is(p, "tmp");
            if ours && id_of(p).is_some_and(|id| !noted.contains(&id)) {
                let _ = std::fs::remove_file(p);
            }
        }
        docs.sort_by_key(|d| d.id);
        (docs, unread)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lectoscan-outbox-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn doc(places: u32) -> Doc {
        Doc {
            title: "Brief".into(),
            ext: "pdf".into(),
            files: vec![Piece {
                stem: "Brief".into(),
                bytes: 3,
            }],
            waiting: (1..=places)
                .map(|nr| Waiting {
                    nr,
                    to: SaveTarget::Paperless,
                    tries: 1,
                    next: Some(5),
                    reason: "away".into(),
                })
                .collect(),
            ..Doc::default()
        }
    }

    fn names(base: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(base.join(DIR))
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != LOCK)
            .collect();
        v.sort();
        v
    }

    #[test]
    fn the_pauses_grow_to_an_hour() {
        let mut w = doc(1).waiting.remove(0);
        w.tries = 0;
        let mut now = 1_000_000;
        let mut pauses = Vec::new();
        for _ in 0..6 {
            w.failed(now, true, "away".into());
            let next = w.next.unwrap();
            assert!(!w.due(next - 1) && w.due(next));
            pauses.push((next - now) / MINUTE);
            now = next;
        }
        assert_eq!(pauses, [1, 5, 15, 60, 60, 60]);
        // the clock went back by a year: not a year of waiting
        assert!(w.due(now - 365 * 86_400));
        // only the user can help
        w.failed(now, false, "token".into());
        assert!(w.next.is_none() && !w.due(i64::MAX));
    }

    #[test]
    fn documents_survive_a_restart_and_go_with_their_last_place() {
        let d = base("restart");
        let first = Outbox::new(&d);
        assert!(first.docs().is_empty());
        assert!(!d.join(DIR).exists(), "nothing is made without need");
        let id = first.add(doc(2), &[b"one"]).unwrap();
        let later = first.add(doc(1), &[b"two"]).unwrap();
        assert!(later > id);
        // another running Lectoscan leaves them alone
        let other = Outbox::new(&d);
        assert!(other.docs().is_empty());
        assert!(other.add(doc(1), &[b"new"]).is_err());
        drop((first, other));

        let o = Outbox::new(&d);
        let docs = o.docs();
        assert_eq!(docs.iter().map(|d| d.id).collect::<Vec<_>>(), [id, later]);
        assert_eq!(o.read(&docs[0]).unwrap(), [b"one"]);
        o.change(id, |d| d.waiting.retain(|w| w.nr == 2))
            .unwrap()
            .unwrap();
        assert_eq!(o.docs()[0].waiting.len(), 1);
        o.change(id, |d| d.waiting.clear()).unwrap().unwrap();
        assert!(o.change(id, |_| ()).is_none());
        assert_eq!(names(&d).len(), 2, "{:?}", names(&d));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_crash_while_writing_leaves_nothing_half() {
        let d = base("half");
        let o = Outbox::new(&d);
        let id = o.add(doc(1), &[b"one"]).unwrap();
        drop(o);
        let dir = d.join(DIR);
        // files without their note yet, a note half written, a file cut short
        std::fs::write(dir.join("000000000000007-1.pdf"), b"x").unwrap();
        std::fs::write(dir.join("000000000000007.tmp"), b"{").unwrap();
        std::fs::write(dir.join("000000000000008.json"), b"{").unwrap();
        std::fs::write(dir.join(format!("{id:015}-1.pdf")), b"o").unwrap();
        let o = Outbox::new(&d);
        let docs = o.docs();
        assert_eq!((docs.len(), o.unread()), (1, 1));
        assert!(o.read(&docs[0]).is_err(), "never sent in half");
        assert_eq!(names(&d).len(), 3, "{:?}", names(&d));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_full_disk_keeps_nothing_and_says_so() {
        let d = base("full");
        std::fs::write(d.join(DIR), b"in the way").unwrap();
        assert!(Outbox::new(&d).add(doc(1), &[b"one"]).is_err());
        assert!(Outbox::new(&d).docs().is_empty());
        let _ = std::fs::remove_dir_all(d);
    }
}
