//! The pages of saved documents as the scanner sent them, kept for a while when the user wants
//! it ([`Settings::raw_keep`](crate::settings::Settings::raw_keep), off by default), so that a
//! document can be worked on again without scanning it again.
//!
//! They lie in `raw-scans` in the app folder, a folder per document of the recently saved list
//! (see [`folder_of`]): `001.jpg`, `002.jpg` … and, written last, `pages.json` with what belongs
//! to each page. A folder without a readable `pages.json` counts as not there (a crash or a full
//! disk while writing). The scans are private: they never go into backups, exports or the
//! diagnostics, and the log only counts them.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::history::Entry;

/// Their folder in the app folder.
pub const DIR: &str = "raw-scans";

const PAGES: &str = "pages.json";

/// What belongs to a kept page besides its JPEG.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageNote {
    /// The JPEG's size in bytes.
    pub bytes: u64,
    pub dpi: u16,
    /// The sheet of the document it is on (from 1), and whether it is the back.
    pub sheet: u32,
    pub back: bool,
    /// The clockwise turn it was saved with.
    pub turn: u16,
    /// When it was scanned, in seconds since 1970-01-01 UTC.
    pub scanned: i64,
    /// The scanner's short name ("iX1600"), when known.
    #[serde(default)]
    pub scanner: Option<String>,
    /// The frame the user cut it with: angle and corners (see `lectoscan_doc::edit::Frame`).
    pub frame: Option<(f32, [[f32; 2]; 4])>,
}

/// A page to keep, or one read again.
#[derive(Debug, Clone, PartialEq)]
pub struct RawPage {
    pub jpeg: Arc<[u8]>,
    pub note: PageNote,
}

/// What is kept now, for the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Info {
    pub folder: String,
    pub documents: usize,
    pub bytes: u64,
}

/// The name of the folder of the recently saved document `e`. With its time: an id is given
/// again once the newest document was taken off the list.
pub fn folder_of(e: &Entry) -> String {
    format!("{}-{}", e.id, e.time)
}

/// When the document of the folder `name` was saved.
fn time_of(name: &str) -> Option<i64> {
    name.split_once('-')?.1.parse().ok()
}

#[derive(Default)]
struct State {
    /// How often everything was deleted: what was being written then is not kept.
    cleared: u64,
    /// The folders being written.
    writing: Vec<String>,
}

pub struct RawScans {
    dir: PathBuf,
    state: Mutex<State>,
}

impl RawScans {
    /// The scans kept in the app folder `base`.
    pub fn new(base: &Path) -> RawScans {
        RawScans {
            dir: base.join(DIR),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keeps `pages` as the folder `name`, unless they alone take more than `limit` bytes.
    /// `wanted` is asked once they are written (the switch may be off by then). Returns whether
    /// they are kept; on an error nothing of them stays.
    pub fn keep(
        &self,
        name: &str,
        pages: &[RawPage],
        limit: u64,
        wanted: impl FnOnce() -> bool,
    ) -> std::io::Result<bool> {
        if pages.iter().map(|p| p.jpeg.len() as u64).sum::<u64>() > limit {
            return Ok(false);
        }
        let cleared = {
            let mut st = self.state();
            st.writing.push(name.to_owned());
            st.cleared
        };
        let dir = self.dir.join(name);
        let written = self.write_pages(&dir, pages);
        let mut st = self.state();
        st.writing.retain(|w| w != name);
        // deleted meanwhile: an error is no surprise then
        let kept = if st.cleared != cleared || !wanted() {
            Ok(false)
        } else {
            written.and_then(|()| {
                let notes: Vec<&PageNote> = pages.iter().map(|p| &p.note).collect();
                std::fs::write(dir.join(PAGES), serde_json::to_vec(&notes)?).map(|()| true)
            })
        };
        if !matches!(kept, Ok(true)) {
            let _ = remove(&dir);
        }
        kept
    }

    fn write_pages(&self, dir: &Path, pages: &[RawPage]) -> std::io::Result<()> {
        create_private(&self.dir)?;
        let _ = remove(dir);
        std::fs::create_dir(dir)?;
        for (i, p) in pages.iter().enumerate() {
            std::fs::write(dir.join(file_name(i)), &p.jpeg)?;
        }
        Ok(())
    }

    /// Whether the document of the folder `name` is kept.
    pub fn has(&self, name: &str) -> bool {
        self.dir.join(name).join(PAGES).is_file()
    }

    /// The pages of the folder `name`: all of them, whole, or an error.
    pub fn read(&self, name: &str) -> std::io::Result<Vec<RawPage>> {
        let dir = self.dir.join(name);
        let notes = notes_of(&dir)?;
        notes
            .into_iter()
            .enumerate()
            .map(|(i, note)| {
                let jpeg = std::fs::read(dir.join(file_name(i)))?;
                if jpeg.len() as u64 != note.bytes || !jpeg.starts_with(&[0xff, 0xd8]) {
                    return Err(ErrorKind::InvalidData.into());
                }
                Ok(RawPage {
                    jpeg: jpeg.into(),
                    note,
                })
            })
            .collect()
    }

    /// Deletes what is no longer to be kept at `now` (seconds since 1970): folders `known` does
    /// not name, unfinished ones, those older than `days`, then the oldest until the rest takes
    /// at most `limit` bytes. Returns how many documents went.
    pub fn tidy(
        &self,
        known: impl FnOnce() -> Vec<String>,
        days: u32,
        limit: u64,
        now: i64,
    ) -> std::io::Result<usize> {
        let st = self.state();
        // asked while nothing can be added: a document enters the list before its pages come
        let known = known();
        let oldest = now - i64::from(days) * 86_400;
        let mut kept: Vec<(i64, PathBuf, u64)> = Vec::new();
        let mut gone = 0;
        let mut failed = None;
        let mut delete = |path: &Path| match remove(path) {
            Ok(()) => gone += 1,
            Err(e) => failed = Some(e),
        };
        for (name, path) in self.folders()? {
            if st.writing.contains(&name) {
                continue;
            }
            match time_of(&name) {
                Some(time) if known.contains(&name) && time > oldest && notes_of(&path).is_ok() => {
                    kept.push((time, path.clone(), size_of(&path)));
                }
                _ => delete(&path),
            }
        }
        kept.sort();
        let mut total: u64 = kept.iter().map(|(_, _, size)| size).sum();
        for (_, path, size) in &kept {
            if total <= limit {
                break;
            }
            delete(path);
            total -= size;
        }
        failed.map_or(Ok(gone), Err)
    }

    /// Deletes everything kept, also what is just being written.
    pub fn clear(&self) -> std::io::Result<()> {
        let mut st = self.state();
        st.cleared += 1;
        // first what makes them readable for Lectoscan, should a file be locked
        for (_, path) in self.folders()? {
            let _ = std::fs::remove_file(path.join(PAGES));
        }
        gone_is_fine(std::fs::remove_dir_all(&self.dir))
    }

    /// What is kept now.
    pub fn info(&self) -> Info {
        let kept: Vec<u64> = self
            .folders()
            .unwrap_or_default()
            .iter()
            .filter(|(name, _)| self.has(name))
            .map(|(_, path)| size_of(path))
            .collect();
        Info {
            folder: self.dir.display().to_string(),
            documents: kept.len(),
            bytes: kept.iter().sum(),
        }
    }

    /// The folders in it, with their names; none when nothing was ever kept.
    fn folders(&self) -> std::io::Result<Vec<(String, PathBuf)>> {
        let list = match std::fs::read_dir(&self.dir) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            list => list?,
        };
        Ok(list
            .filter_map(Result::ok)
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .filter(|(_, path)| path.is_dir())
            .collect())
    }
}

fn file_name(i: usize) -> String {
    format!("{:03}.jpg", i + 1)
}

fn notes_of(dir: &Path) -> std::io::Result<Vec<PageNote>> {
    let notes: Vec<PageNote> = serde_json::from_slice(&std::fs::read(dir.join(PAGES))?)?;
    if notes.is_empty() {
        return Err(Error::from(ErrorKind::InvalidData));
    }
    Ok(notes)
}

fn size_of(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// Removes a document's folder, `pages.json` first: when a file is locked, the rest no longer
/// counts as kept.
fn remove(dir: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_file(dir.join(PAGES));
    gone_is_fine(std::fs::remove_dir_all(dir))
}

fn gone_is_fine(r: std::io::Result<()>) -> std::io::Result<()> {
    match r {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Creates the folder, on Linux and macOS readable for the user only (on Windows the app folder
/// is already).
pub(crate) fn create_private(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;

    fn store(tag: &str) -> (RawScans, PathBuf) {
        let d = std::env::temp_dir().join(format!("lectoscan-raw-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        (RawScans::new(&d), d)
    }

    fn page(size: usize) -> RawPage {
        let mut jpeg = vec![7; size];
        jpeg[..2].copy_from_slice(&[0xff, 0xd8]);
        RawPage {
            note: PageNote {
                bytes: size as u64,
                dpi: 300,
                sheet: 1,
                back: false,
                turn: 90,
                scanned: 5,
                scanner: Some("iX1600".into()),
                frame: Some((1.5, [[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 9.0]])),
            },
            jpeg: jpeg.into(),
        }
    }

    fn keep(s: &RawScans, name: &str, size: usize) {
        assert!(s.keep(name, &[page(size)], 1 << 30, || true).unwrap());
    }

    fn all(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn pages_come_back_as_they_were_kept() {
        let (s, d) = store("back");
        let pages = [page(100), page(300)];
        assert!(s.keep("1-50", &pages, 400, || true).unwrap());
        assert_eq!(s.read("1-50").unwrap(), pages);
        assert_eq!((s.info().documents, s.has("1-50")), (1, true));
        assert!(s.read("2-50").is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_document_over_the_limit_alone_is_not_kept_and_pushes_nothing_out() {
        let (s, d) = store("big");
        keep(&s, "1-50", 100);
        assert!(!s.keep("2-60", &[page(401)], 400, || true).unwrap());
        assert!(s.has("1-50") && !s.has("2-60"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn old_ones_go_then_the_oldest_over_the_limit() {
        let (s, d) = store("tidy");
        let now = 100 * DAY;
        let names = ["1-0", "9-8000000", "10-8100000", "11-8200000"].map(str::to_owned);
        for n in &names {
            keep(&s, n, 10_000);
        }
        // the first is older than 30 days; of the rest two fit
        let gone = s.tidy(|| names.to_vec(), 30, 25_000, now).unwrap();
        assert_eq!(gone, 2);
        assert_eq!(names.map(|n| s.has(&n)), [false, false, true, true]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn what_the_list_does_not_name_and_what_a_crash_left_goes() {
        let (s, d) = store("orphans");
        for n in ["1-50", "2-50", "3-50", "4-50"] {
            keep(&s, n, 100);
        }
        // a crash: pages without the note, or half a note
        std::fs::remove_file(d.join(DIR).join("2-50").join(PAGES)).unwrap();
        std::fs::write(d.join(DIR).join("3-50").join(PAGES), "[{\"wid").unwrap();
        assert!(!s.has("2-50") && s.read("3-50").is_err());
        s.tidy(|| all(&["1-50", "2-50", "3-50"]), 30, 1 << 30, 60)
            .unwrap();
        let left: Vec<String> = s.folders().unwrap().into_iter().map(|(n, _)| n).collect();
        assert_eq!(left, ["1-50"]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_damaged_page_is_an_error_not_a_page() {
        let (s, d) = store("damaged");
        keep(&s, "1-50", 100);
        std::fs::write(d.join(DIR).join("1-50").join("001.jpg"), [0; 100]).unwrap();
        assert!(s.read("1-50").is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn deleting_all_takes_what_is_being_written_too() {
        let (s, d) = store("clear");
        keep(&s, "1-50", 100);
        // the button is pressed while the pages of the next document are written; the switch
        // stays on
        let (before, now) = (s.state().cleared, page(100));
        s.state().writing.push("2-60".into());
        s.write_pages(&d.join(DIR).join("2-60"), &[now]).unwrap();
        // not swept away as unfinished meanwhile
        s.tidy(|| all(&["1-50", "2-60"]), 30, 1 << 30, 70).unwrap();
        assert!(d.join(DIR).join("2-60").is_dir());
        s.clear().unwrap();
        assert_eq!(s.state().cleared, before + 1);
        assert!(!d.join(DIR).exists());
        // switched off while writing: not kept either
        assert!(!s.keep("3-70", &[page(100)], 1000, || false).unwrap());
        assert_eq!(s.folders().unwrap(), []);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_failure_while_writing_leaves_nothing() {
        let (s, d) = store("full");
        // a file where the folder should be: nothing can be written
        std::fs::write(d.join(DIR), b"x").unwrap();
        assert!(s.keep("1-50", &[page(100)], 1000, || true).is_err());
        assert!(!s.has("1-50") && s.state().writing.is_empty());
        let _ = std::fs::remove_dir_all(d);
    }
}
