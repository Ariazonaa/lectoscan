//! Scanned pages kept on the disk until they are saved or discarded, and those an earlier run
//! left opened again (see [`crate::rescue`]). Nothing here ever stops a scan: what goes wrong is
//! logged.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc;

use lectoscan_net::Page;
use lectoscan_proto::model::{Api, Model};
use lectoscan_proto::scsi::Side;
use serde::Serialize;
use time::OffsetDateTime;

use super::{
    Core, PageInfo, Prep, ScanResult, StoredPage, ToPrepare, Tracker, VALUES_PROFILE, known_model,
    now_local, prep_threads, prepare_all,
};
use crate::i18n::t;
use crate::rescue::{Key, Lost, Note, Rescue};
use crate::settings::Settings;

/// The files of a scan's pages, by sheet and side.
pub(super) type Kept = HashMap<(u32, bool), Key>;

/// What an earlier run left, for the window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RescueInfo {
    pub pages: usize,
    /// When the last of them was scanned, in seconds since 1970-01-01 UTC.
    pub scanned: Option<i64>,
    /// Lectoscan ended in the middle of a scan: sheets may be missing.
    pub cut: bool,
}

/// Writes a scan's pages while the scanner feeds.
pub(super) struct Keeper {
    tx: mpsc::Sender<(Note, Vec<u8>)>,
    task: tokio::task::JoinHandle<Kept>,
    store: Arc<Rescue>,
    /// The scan's part of each page's note.
    note: Note,
}

impl Keeper {
    pub(super) fn page(&mut self, page: &Page) {
        self.note.page += 1;
        let note = Note {
            bytes: page.jpeg.len() as u64,
            sheet: page.sheet,
            back: page.side == Side::Back,
            scanned: now_local().unix_timestamp(),
            ..self.note.clone()
        };
        let _ = self.tx.send((note, page.jpeg.clone()));
    }

    /// Waits until every page is written. `whole`: the scan came to its end.
    pub(super) async fn done(self, whole: bool) -> Kept {
        drop(self.tx);
        let kept = self.task.await.unwrap_or_default();
        if whole {
            self.store.whole(self.note.scan);
        }
        kept
    }
}

impl Core {
    /// Keeps scanned pages on the disk until they are saved or discarded: where an earlier run's
    /// pages are opened again, which are the desktop app and the service.
    pub fn with_rescue(mut self) -> Core {
        self.rescue = Some(Arc::new(Rescue::new(&self.dirs.base)));
        self
    }

    /// What writes the pages of the scan starting now.
    pub(super) fn keeper(&self, s: &Settings, dpi: u16, model: &Model) -> Option<Keeper> {
        if s.profile == VALUES_PROFILE {
            // another device asked for it (AirScan) and gets the pages: no copy stays here
            return None;
        }
        let store = self.rescue.clone()?;
        let note = Note {
            bytes: 0,
            scan: self
                .rescue_scans
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1,
            page: 0,
            sheet: 0,
            back: false,
            dpi,
            scanned: 0,
            profile: s.profile.clone(),
            scanner: Some(model.short.to_owned()),
            sane: model.api == Api::Sane,
        };
        let log = self.log.clone();
        let (tx, rx) = mpsc::channel::<(Note, Vec<u8>)>();
        let writer = store.clone();
        let task = tokio::task::spawn_blocking(move || {
            let mut kept = Kept::new();
            let mut failed = false;
            for (note, jpeg) in rx {
                match writer.put(&note, &jpeg) {
                    Ok(key) => {
                        kept.insert((note.sheet, note.back), key);
                    }
                    // the scan goes on; once is enough in the log
                    Err(e) if !failed => {
                        failed = true;
                        log.warn(format!(
                            "rescue: a page is not kept on the disk until it is saved: {e}"
                        ));
                    }
                    Err(_) => {}
                }
            }
            kept
        });
        Some(Keeper {
            tx,
            task,
            store,
            note,
        })
    }

    /// Deletes the files of pages that are not needed any more.
    pub(super) fn forget_files(&self, keys: Vec<Key>) {
        if let Some(store) = &self.rescue
            && !keys.is_empty()
        {
            store.remove(&keys);
        }
    }

    /// Takes `ids` out of the held pages; returns the files that no other held page was made
    /// from.
    pub(super) fn let_go(&self, ids: &[u64]) -> Vec<Key> {
        let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        let gone: Vec<StoredPage> = ids.iter().filter_map(|id| map.remove(id)).collect();
        let mut keys: Vec<Key> = gone.into_iter().flat_map(|p| p.kept).collect();
        keys.sort();
        keys.dedup();
        keys.retain(|k| !map.values().any(|p| p.kept.contains(k)));
        keys
    }

    /// Forgets pages that could be saved nowhere, but leaves them on the disk: they are there
    /// again at the next start. Returns those that are not on the disk (it is full): they stay
    /// held, nothing else has them.
    #[must_use]
    pub fn leave_for_rescue(&self, ids: &[u64]) -> Vec<u64> {
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        let (safe, held): (Vec<u64>, Vec<u64>) = ids
            .iter()
            .filter(|id| map.contains_key(id))
            .partition(|id| map.get(id).is_some_and(|p| !p.kept.is_empty()));
        drop(map);
        let left = self.let_go(&safe).len();
        if left > 0 {
            self.log.warn(format!(
                "rescue: {left} pages stay on the disk until the next start"
            ));
        }
        held
    }

    /// The pages an earlier run left that nobody opened or threw away yet. Reads the disk the
    /// first time.
    pub fn rescue_info(&self) -> RescueInfo {
        let lost = self.lost();
        RescueInfo {
            pages: lost.len(),
            scanned: lost.iter().map(|l| l.note.scanned).max(),
            cut: lost.iter().any(|l| l.cut),
        }
    }

    fn lost(&self) -> Vec<Lost> {
        self.rescue.as_ref().map(|r| r.lost()).unwrap_or_default()
    }

    /// Opens all of them, prepared with the active profile, as pages held like a scan's. They stay
    /// on the disk until they are discarded. Blocks while it prepares: call it off the async
    /// threads.
    pub fn rescue_open(&self) -> ScanResult {
        let s = self.settings();
        let mut lost = self.lost();
        let error = cut_short(&lost);
        let mut pages = Vec::new();
        while !lost.is_empty() {
            let rest = lost.split_off(scan_len(&lost));
            pages.extend(self.rescue_scan(&lost, &s));
            lost = rest;
        }
        ScanResult {
            pages,
            error,
            profile: s.profile,
        }
    }

    /// Opens the oldest scan of them, prepared with the profile it was made with (the active one
    /// when that is gone), for saving it by itself; `None` when there is none. Pages that made
    /// Lectoscan crash before are left where they are; call [`rescue_done`](Self::rescue_done) when
    /// all are saved. Blocks while it prepares.
    pub fn rescue_next(&self) -> Option<ScanResult> {
        let store = self.rescue.as_ref()?;
        for tried in self.scans_lost() {
            let key = &tried[0].key;
            if !store.try_folder(key) {
                continue;
            }
            let mut s = self.settings();
            s.select(&tried[0].note.profile);
            let pages = self.rescue_scan(&tried, &s);
            if !pages.is_empty() {
                return Some(ScanResult {
                    pages,
                    error: cut_short(&tried),
                    profile: s.profile,
                });
            }
        }
        None
    }

    /// The pages of [`rescue_next`](Self::rescue_next) were saved, or not, but without a crash.
    pub fn rescue_done(&self) {
        if let Some(store) = &self.rescue {
            store.tried();
        }
    }

    fn scans_lost(&self) -> Vec<Vec<Lost>> {
        let mut lost = self.lost();
        let mut scans = Vec::new();
        while !lost.is_empty() {
            let rest = lost.split_off(scan_len(&lost));
            scans.push(std::mem::replace(&mut lost, rest));
        }
        scans
    }

    /// Throws them away.
    pub fn rescue_drop(&self) {
        let lost = self.lost();
        if !lost.is_empty() {
            self.log
                .info(format!("rescue: {} pages thrown away", lost.len()));
        }
        self.forget_files(lost.into_iter().map(|l| l.key).collect());
    }

    /// The pages of one scan prepared as they were when they came, with `s`.
    fn rescue_scan(&self, lost: &[Lost], s: &Settings) -> Vec<PageInfo> {
        let (Some(store), Some(first)) = (&self.rescue, lost.first()) else {
            return Vec::new();
        };
        let scanner = first.note.scanner.as_deref().and_then(known_model);
        let dpi = first.note.dpi;
        let mut prep = Prep::of(s, dpi);
        prep.crop &= !first.note.sane;
        if let Some(m) = scanner {
            prep.upside_down = m.upside_down;
            prep.feeder_after_paper = m.feeder_after_paper;
        }
        let (tx, rx) = mpsc::channel();
        let mut kept = Kept::new();
        let mut unread = 0;
        for l in lost {
            let page = store.open(l).ok().and_then(|jpeg| page_of(&l.note, jpeg));
            let Some(page) = page else {
                unread += 1;
                continue;
            };
            let i = kept.len();
            kept.insert((l.note.sheet, l.note.back), l.key.clone());
            let _ = tx.send((
                i,
                ToPrepare {
                    page,
                    opt: prep,
                    frame: None,
                },
            ));
        }
        drop(tx);
        if unread > 0 {
            self.log
                .warn(format!("rescue: {unread} pages cannot be read"));
        }
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let prepared = prepare_all(
            rx,
            prep.doc_text,
            prep_threads(cores, dpi),
            &Tracker::new(|_| {}),
            &self.log,
        );
        let pages = self.hold_scan(prepared, &prep, dpi, kept);
        let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        for info in &pages {
            if let Some(held) = map.get_mut(&info.id) {
                // not the scanner connected now, and not now
                held.scanner = scanner;
                if let Ok(at) = OffsetDateTime::from_unix_timestamp(first.note.scanned) {
                    held.scanned = at.to_offset(held.scanned.offset());
                }
            }
        }
        drop(map);
        self.log.info(format!(
            "rescue: {} pages of a scan opened that were not saved when Lectoscan ended",
            pages.len()
        ));
        pages
    }
}

/// What to say with pages of a scan that did not come to its end.
fn cut_short(lost: &[Lost]) -> Option<String> {
    lost.iter().any(|l| l.cut).then(|| t("rescue.cut"))
}

/// How many pages at the start of `lost` are of one scan.
fn scan_len(lost: &[Lost]) -> usize {
    let of = |l: &Lost| (l.key.parent().map(ToOwned::to_owned), l.note.scan);
    let first = lost.first().map(of);
    lost.iter().take_while(|l| Some(of(l)) == first).count()
}

fn page_of(note: &Note, jpeg: Vec<u8>) -> Option<Page> {
    let (width, height) =
        image::ImageReader::with_format(std::io::Cursor::new(&jpeg[..]), image::ImageFormat::Jpeg)
            .into_dimensions()
            .ok()?;
    Some(Page {
        side: if note.back { Side::Back } else { Side::Front },
        sheet: note.sheet,
        jpeg,
        width,
        height,
    })
}
