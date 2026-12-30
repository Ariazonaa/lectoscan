//! Scanned pages on the disk until they are saved or thrown away, so that a crash or a power cut
//! loses none of them.
//!
//! They lie in `rescue` in the app folder, a folder per run of Lectoscan. Each page is written as
//! soon as the scanner has sent it: `0001-0001.json` (scan and page) with what belongs to it,
//! then the JPEG as scanned beside it. Until the scan is over, `0001.cut` lies there too: sheets
//! may be missing when it is still there. What somebody did with the pages since (their order, a
//! turn, a cut) lies beside them as `0001-0001.edit`. A run holds a lock on its folder, so the pages of a
//! Lectoscan that is still running are never taken for lost ones; the system lets go of it
//! however the run ends. Like the raw scans they are private: they never go into backups or the
//! diagnostics, and the log only counts them.

use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::raw_scans::create_private;

/// Their folder in the app folder.
pub const DIR: &str = "rescue";

const LOCK: &str = "lock";
/// How often Lectoscan ended while it saved a folder's pages by itself.
const TRIES: &str = "tries";
/// After that many times they are only kept (see [`Rescue::try_folder`]).
const MOST_TRIES: usize = 3;

/// A page's files without their ending.
pub type Key = Arc<Path>;

/// What belongs to a page besides its JPEG.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// The JPEG's size in bytes: a smaller file was cut short.
    pub bytes: u64,
    /// The scan in its run, and the page in it.
    pub scan: u64,
    pub page: u32,
    pub sheet: u32,
    pub back: bool,
    pub dpi: u16,
    /// When it was scanned, in seconds since 1970-01-01 UTC.
    pub scanned: i64,
    /// The id of the profile it was scanned with.
    pub profile: String,
    /// The scanner's short name ("iX1600"), when known.
    #[serde(default)]
    pub scanner: Option<String>,
    /// It came through SANE: not cut like a ScanSnap's pages.
    #[serde(default)]
    pub sane: bool,
    /// It was added from a file: neither cut nor turned.
    #[serde(default)]
    pub added: bool,
}

/// What somebody did with a page before it was saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// The pages looked at together have the same number, a later pile has a higher one.
    pub set: u64,
    /// Its place among them.
    pub pos: u32,
    /// The clockwise turn; `None` when it was a part of a joined page.
    pub turn: Option<u16>,
    /// Whether it was to be saved.
    pub keep: bool,
    /// It was taken out of them.
    pub away: bool,
    /// The frame it was cut with by hand: the angle and the corners.
    pub frame: Option<(f32, [[f32; 2]; 4])>,
    /// The sheet and the document it belonged to. The numbers are of the run that wrote them:
    /// only which pages share one counts.
    pub sheet: (u64, u32),
    pub back: bool,
    pub part: u64,
    pub part_name: Option<String>,
    /// The page it was joined into, at the first of its parts. Where that cannot be done again
    /// the parts come back one by one.
    #[serde(default)]
    pub joined: Option<Piece>,
}

/// How a page was made: from a file, or of two others.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    /// The file it was made from (see [`name`]).
    pub file: Option<String>,
    pub of: Option<Box<Joint>>,
    /// The frame it was cut with by hand after that.
    pub frame: Option<(f32, [[f32; 2]; 4])>,
}

/// Two pages put together, each with its clockwise turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Joint {
    pub first: (Piece, u16),
    pub second: (Piece, u16),
    pub side_by_side: bool,
}

/// What a page's file is called in a [`Piece`]: its run's folder and its own name.
pub fn name(key: &Path) -> String {
    let last = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    format!(
        "{}/{}",
        key.parent().map(last).unwrap_or_default(),
        last(key)
    )
}

/// A page an earlier run left.
#[derive(Debug, Clone)]
pub struct Lost {
    pub key: Key,
    pub note: Note,
    pub edit: Option<Edit>,
    /// Its scan did not come to its end.
    pub cut: bool,
}

#[derive(Default)]
struct State {
    /// This run's folder with its lock, once a page was written.
    own: Option<(PathBuf, File)>,
    /// The folders of earlier runs, with their locks.
    taken: HashMap<PathBuf, Option<File>>,
    /// Their pages not opened yet, oldest first; `None` before anyone looked.
    lost: Option<Vec<Lost>>,
    /// The folders whose pages this run saves by itself.
    tried: Vec<PathBuf>,
    /// The edits written last.
    edits: HashMap<Key, Edit>,
}

pub struct Rescue {
    dir: PathBuf,
    state: Mutex<State>,
}

impl Rescue {
    /// The pages in the app folder `base`.
    pub fn new(base: &Path) -> Rescue {
        Rescue {
            dir: base.join(DIR),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Writes a page; it is on the disk when this returns.
    pub fn put(&self, note: &Note, jpeg: &[u8]) -> std::io::Result<Key> {
        let dir = self.own_dir()?;
        if note.page == 1 {
            // the page counts for more than the marker
            let _ = write(&cut(&dir, note.scan), b"");
        }
        let key: Key = dir
            .join(format!("{:04}-{:04}", note.scan, note.page))
            .into();
        let written =
            write(&json(&key), &serde_json::to_vec(note)?).and_then(|()| write(&jpg(&key), jpeg));
        if let Err(e) = written {
            self.remove(std::slice::from_ref(&key));
            return Err(e);
        }
        names_to_disk(&dir);
        Ok(key)
    }

    /// Writes what somebody did with the pages, where it changed. Not worth waiting for the disk:
    /// the pages themselves are there.
    pub fn put_edits(&self, edits: Vec<(Key, Edit)>) -> std::io::Result<()> {
        let mut st = self.state();
        for (key, e) in edits {
            if st.edits.get(&key) == Some(&e) || !json(&key).exists() {
                continue;
            }
            // whole or not at all
            let new = key.with_extension("new");
            std::fs::write(&new, serde_json::to_vec(&e)?)?;
            std::fs::rename(&new, edit(&key))?;
            st.edits.insert(key, e);
        }
        Ok(())
    }

    /// The scan came to its end, and all its pages are written.
    pub fn whole(&self, scan: u64) {
        if let Some((dir, _)) = &self.state().own {
            let _ = std::fs::remove_file(cut(dir, scan));
        }
    }

    fn own_dir(&self) -> std::io::Result<PathBuf> {
        let mut st = self.state();
        if let Some((dir, _)) = &st.own {
            return Ok(dir.clone());
        }
        create_private(&self.dir)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        // named by the time, so the folders sort by age
        let dir = self
            .dir
            .join(format!("{:015}-{}", now.as_millis(), std::process::id()));
        std::fs::create_dir(&dir)?;
        names_to_disk(&self.dir);
        let lock = File::create(dir.join(LOCK))?;
        // some network drives know no locks: the pages are worth more than the lock
        let _ = lock.try_lock();
        st.own = Some((dir.clone(), lock));
        Ok(dir)
    }

    /// Deletes pages, and the folders of earlier runs that are empty then.
    pub fn remove(&self, keys: &[Key]) {
        for key in keys {
            // without its note a page no longer counts, should the JPEG be locked
            let _ = std::fs::remove_file(json(key));
            let _ = std::fs::remove_file(jpg(key));
            let _ = std::fs::remove_file(edit(key));
        }
        let mut st = self.state();
        let State {
            taken, lost, edits, ..
        } = &mut *st;
        edits.retain(|k, _| !keys.contains(k));
        if let Some(lost) = lost {
            lost.retain(|l| !keys.contains(&l.key));
        }
        taken.retain(|dir, lock| {
            if !keys.iter().any(|k| k.parent() == Some(dir)) || has_pages(dir) {
                return true;
            }
            // Windows deletes no file that is open
            *lock = None;
            let _ = std::fs::remove_dir_all(dir);
            false
        });
    }

    /// The pages earlier runs left and nobody opened yet, oldest first.
    pub fn lost(&self) -> Vec<Lost> {
        let mut st = self.state();
        if st.lost.is_none() {
            let own = st.own.as_ref().map(|(dir, _)| dir.clone());
            let mut found = Vec::new();
            for dir in self.folders() {
                if Some(&dir) == own.as_ref() {
                    continue;
                }
                let lock = OpenOptions::new().write(true).open(dir.join(LOCK));
                let lock = match lock.map(|f| (f.try_lock(), f)) {
                    // a Lectoscan that still runs
                    Ok((Err(TryLockError::WouldBlock), _)) => continue,
                    Ok((_, f)) => Some(f),
                    Err(_) => None,
                };
                let pages = pages_of(&dir);
                if pages.is_empty() {
                    drop(lock);
                    let _ = std::fs::remove_dir_all(&dir);
                    continue;
                }
                found.extend(pages);
                st.taken.insert(dir, lock);
            }
            st.lost = Some(found);
        }
        st.lost.clone().unwrap_or_default()
    }

    /// The JPEG of `lost`, which is opened now and no longer among [`lost`](Self::lost). It stays
    /// on the disk.
    pub fn open(&self, lost: &Lost) -> std::io::Result<Vec<u8>> {
        if let Some(all) = &mut self.state().lost {
            all.retain(|l| l.key != lost.key);
        }
        std::fs::read(jpg(&lost.key))
    }

    /// Notes that this run saves the pages in the folder of `key` by itself, so that a page which
    /// makes Lectoscan crash does not do so for ever; `false` when that happened too often.
    /// [`tried`](Self::tried) takes the note back.
    pub fn try_folder(&self, key: &Key) -> bool {
        let Some(dir) = key.parent() else {
            return false;
        };
        let mut st = self.state();
        if st.tried.iter().any(|d| d == dir) {
            return true;
        }
        let file = dir.join(TRIES);
        let before = std::fs::read(&file).map_or(0, |b| b.len());
        if before >= MOST_TRIES {
            return false;
        }
        let _ = write(&file, &vec![b'x'; before + 1]);
        st.tried.push(dir.to_owned());
        true
    }

    /// Everything was tried and nothing crashed.
    pub fn tried(&self) {
        for dir in std::mem::take(&mut self.state().tried) {
            let _ = std::fs::remove_file(dir.join(TRIES));
        }
    }

    fn folders(&self) -> Vec<PathBuf> {
        let list = std::fs::read_dir(&self.dir).into_iter().flatten();
        let mut all: Vec<PathBuf> = list
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.is_dir())
            .collect();
        all.sort();
        all
    }
}

/// Lies in a run's folder until the scan is over.
fn cut(dir: &Path, scan: u64) -> PathBuf {
    dir.join(format!("{scan:04}.cut"))
}

fn json(key: &Path) -> PathBuf {
    key.with_extension("json")
}

fn jpg(key: &Path) -> PathBuf {
    key.with_extension("jpg")
}

fn edit(key: &Path) -> PathBuf {
    key.with_extension("edit")
}

/// Writes a file and waits until it is on the disk.
fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut f = File::create(path)?;
    f.write_all(data)?;
    f.sync_all()
}

/// Waits until the names of the files in `dir` are on the disk: they are in the folder, which is
/// written apart (Windows does both).
fn names_to_disk(dir: &Path) {
    if cfg!(unix)
        && let Ok(d) = File::open(dir)
    {
        let _ = d.sync_all();
    }
}

/// Whether a note is in the folder: also one whose JPEG was cut short does not keep it.
fn has_pages(dir: &Path) -> bool {
    !pages_of(dir).is_empty()
}

/// The whole pages in a run's folder, in the order they were scanned.
fn pages_of(dir: &Path) -> Vec<Lost> {
    let list = std::fs::read_dir(dir).into_iter().flatten();
    let mut all: Vec<Lost> = list
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| {
            let note: Note = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
            let key: Key = p.with_extension("").into();
            let size = std::fs::metadata(jpg(&key)).ok()?.len();
            let cut = cut(dir, note.scan).exists();
            let edit = std::fs::read(edit(&key)).ok();
            let edit = edit.and_then(|e| serde_json::from_slice(&e).ok());
            (size == note.bytes).then_some(Lost {
                key,
                note,
                edit,
                cut,
            })
        })
        .collect();
    all.sort_by_key(|l| (l.note.scan, l.note.page));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(page: u32) -> Note {
        Note {
            bytes: 4,
            scan: 1,
            page,
            sheet: page,
            back: false,
            dpi: 300,
            scanned: 5,
            profile: "p".into(),
            scanner: None,
            sane: false,
            added: false,
        }
    }

    fn base(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lectoscan-keep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_page_that_crashes_lectoscan_is_not_opened_for_ever() {
        let d = base("tries");
        Rescue::new(&d).put(&note(1), b"page").unwrap();
        for _ in 0..MOST_TRIES {
            let r = Rescue::new(&d);
            let key = r.lost()[0].key.clone();
            assert!(r.try_folder(&key) && r.try_folder(&key));
        }
        let r = Rescue::new(&d);
        let key = r.lost()[0].key.clone();
        assert!(!r.try_folder(&key));
        // the pages can still be thrown away
        r.remove(&[key]);
        assert!(r.folders().is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_try_without_a_crash_does_not_count() {
        let d = base("fine");
        Rescue::new(&d).put(&note(1), b"page").unwrap();
        for _ in 0..=MOST_TRIES {
            let r = Rescue::new(&d);
            let key = r.lost()[0].key.clone();
            assert!(r.try_folder(&key));
            r.tried();
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_folder_goes_with_its_last_page() {
        let d = base("last");
        let run = Rescue::new(&d);
        run.put(&note(1), b"page").unwrap();
        run.put(&note(2), b"page").unwrap();
        drop(run);
        let r = Rescue::new(&d);
        let lost = r.lost();
        r.remove(&[lost[0].key.clone()]);
        assert_eq!((r.lost().len(), r.folders().len()), (1, 1));
        r.remove(&[lost[1].key.clone()]);
        assert_eq!((r.lost().len(), r.folders().len()), (0, 0));
        let _ = std::fs::remove_dir_all(d);
    }
}
