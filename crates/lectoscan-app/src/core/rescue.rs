//! Scanned pages kept on the disk until they are saved or discarded, and those an earlier run
//! left opened again (see [`crate::rescue`]). Nothing here ever stops a scan: what goes wrong is
//! logged.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc;

use lectoscan_net::Page;
use lectoscan_proto::model::{Api, Model};
use lectoscan_proto::scsi::Side;
use serde::Serialize;
use time::OffsetDateTime;

use super::{
    Core, PageInfo, Prep, ScanResult, StoredPage, ToPrepare, Tracker, VALUES_PROFILE, free_memory,
    known_model, now_local, prep_threads, prepare_all,
};
use crate::i18n::t;
use crate::rescue::{Edit, Key, Lost, Note, Piece, Rescue, name};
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

/// A page as somebody sees it before saving (see [`Core::keep_edits`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub struct Shown {
    pub id: u64,
    /// The clockwise turn in degrees.
    pub turn: u16,
    /// Whether it is saved.
    pub keep: bool,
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

impl StoredPage {
    /// How it was made, to make it again.
    pub(super) fn piece(&self) -> Piece {
        let frame = self.raw.as_ref().and_then(|r| r.frame);
        Piece {
            file: match self.joint {
                Some(_) => None,
                None => self.own.first().map(|k| name(k)),
            },
            of: self.joint.as_deref().cloned().map(Box::new),
            frame: frame.map(|f| (f.angle, f.quad)),
        }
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
            sane: model.api == Api::Other,
            added: false,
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

    /// Keeps a page added from a file on the disk too, as a scan of its own.
    pub(super) fn keep_added(&self, jpeg: &[u8], dpi: u16, profile: &str) -> Option<Key> {
        let store = self.rescue.as_ref()?;
        let scans = &self.rescue_scans;
        let note = Note {
            bytes: jpeg.len() as u64,
            scan: scans.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1,
            page: 1,
            sheet: 1,
            back: false,
            dpi,
            scanned: now_local().unix_timestamp(),
            profile: profile.to_owned(),
            scanner: None,
            sane: false,
            added: true,
        };
        match store.put(&note, jpeg) {
            Ok(key) => {
                store.whole(note.scan);
                Some(key)
            }
            Err(e) => {
                self.log.warn(format!(
                    "rescue: an added page is not kept on the disk until it is saved: {e}"
                ));
                None
            }
        }
    }

    /// Keeps on the disk what somebody did with the pages they look at: `shown` in their order,
    /// `away` those taken out that could still come back. After a crash the pages are opened like
    /// that. `set` is the same for all changes to one pile and higher for a later one.
    pub fn keep_edits(&self, set: u64, shown: &[Shown], away: &[u64]) {
        let Some(store) = &self.rescue else { return };
        let gone = away.iter().map(|id| Shown {
            id: *id,
            turn: 0,
            keep: false,
        });
        let all = shown.iter().copied().map(|s| (s, false));
        let mut seen = HashSet::new();
        let mut edits = Vec::new();
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        for (s, away) in all.chain(gone.map(|s| (s, true))) {
            let Some(p) = map.get(&s.id) else { continue };
            let whole = p.own.len() == 1;
            for (i, key) in p.own.iter().enumerate() {
                // the same page before it was cut
                if !seen.insert(key.clone()) {
                    continue;
                }
                let frame = p.raw.as_ref().and_then(|r| r.frame).filter(|_| whole);
                edits.push((
                    key.clone(),
                    Edit {
                        set,
                        pos: edits.len() as u32,
                        joined: (!whole && i == 0).then(|| p.piece()),
                        turn: ((whole || i == 0) && !away).then_some(s.turn),
                        keep: s.keep,
                        away,
                        frame: frame.map(|f| (f.angle, f.quad)),
                        sheet: p.sheet,
                        back: p.side == "back",
                        part: p.part,
                        part_name: p.part_name.as_deref().map(str::to_owned),
                    },
                ));
            }
        }
        drop(map);
        if let Err(e) = store.put_edits(edits) {
            self.log.warn(format!(
                "rescue: the order of the pages is not kept on the disk: {e}"
            ));
        }
    }

    /// `pages`, just opened from `lost`, as they were when Lectoscan ended: in their order,
    /// turned, cut and put together as somebody did. Those nobody touched come last.
    fn redo(&self, pages: Vec<PageInfo>, lost: &[Lost]) -> Vec<PageInfo> {
        let edits: HashMap<&Key, &Edit> = lost
            .iter()
            .filter_map(|l| Some((&l.key, l.edit.as_ref()?)))
            .collect();
        if edits.is_empty() {
            return pages;
        }
        let key_of = |id: u64| {
            let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            map.get(&id)?.own.first().cloned()
        };
        let edit_of = |id: u64| edits.get(&key_of(id)?).copied();
        let pages = self.rejoin(pages, &edit_of, &key_of);
        let mut pages: Vec<(Option<&Edit>, PageInfo)> = pages
            .into_iter()
            .map(|p| match edit_of(p.id) {
                Some(e) => (Some(e), self.redo_page(p, e)),
                None => (None, p),
            })
            .collect();
        pages.sort_by_key(|(e, _)| e.map_or((u64::MAX, 0), |e| (e.set, e.pos)));
        // nothing chosen to be saved is no choice: a page is never lost by it
        if !pages.iter().any(|(_, p)| p.keep.unwrap_or(true)) {
            pages.iter_mut().for_each(|(_, p)| p.keep = None);
        }

        // which pages are one sheet and one document, in numbers of this run
        let scan = self.scans.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let mut sheets = HashMap::new();
        let mut parts = HashMap::new();
        let mut numbers = self.parts.lock().unwrap_or_else(|p| p.into_inner());
        let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        for (e, info) in &mut pages {
            let (Some(e), Some(held)) = (*e, map.get_mut(&info.id)) else {
                continue;
            };
            let next = sheets.len() as u32 + 1;
            let sheet = *sheets.entry((e.set, e.sheet)).or_insert(next);
            let part = *parts.entry((e.set, e.part)).or_insert_with(|| {
                numbers.1 += 1;
                numbers.1
            });
            numbers.0 = part;
            held.sheet = (scan, sheet);
            held.side = if e.back { "back" } else { "front" };
            held.part = part;
            held.part_name = e.part_name.as_deref().map(Arc::from);
            info.sheet = sheet;
            info.side = held.side;
        }
        pages.into_iter().map(|(_, p)| p).collect()
    }

    /// `pages` with those joined again that were joined.
    fn rejoin<'a>(
        &self,
        mut pages: Vec<PageInfo>,
        edit_of: &dyn Fn(u64) -> Option<&'a Edit>,
        key_of: &dyn Fn(u64) -> Option<Key>,
    ) -> Vec<PageInfo> {
        let files: HashMap<String, PageInfo> = pages
            .iter()
            .filter_map(|p| Some((name(&key_of(p.id)?), p.clone())))
            .collect();
        for page in &mut pages {
            let Some(piece) = edit_of(page.id).and_then(|e| e.joined.as_ref()) else {
                continue;
            };
            let mut used = Vec::new();
            let made = self.make(piece, &files, &mut used);
            let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
            match made {
                Some(new) => {
                    // their files belong to the new page
                    used.retain(|id| *id != new.id);
                    used.iter().for_each(|id| drop(map.remove(id)));
                    *page = new;
                }
                None => {
                    let scanned = |id: &u64| files.values().any(|p| p.id == *id);
                    used.retain(|id| !scanned(id));
                    used.iter().for_each(|id| drop(map.remove(id)));
                    self.log
                        .warn("rescue: two pages could not be joined again, they come one by one");
                }
            }
        }
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        pages.retain(|p| map.contains_key(&p.id));
        pages
    }

    /// The page `piece` made again from the opened `files`; every page it took or made is in
    /// `used`.
    fn make(
        &self,
        piece: &Piece,
        files: &HashMap<String, PageInfo>,
        used: &mut Vec<u64>,
    ) -> Option<PageInfo> {
        let mut page = match &piece.of {
            Some(j) => {
                let first = self.make(&j.first.0, files, used)?;
                let second = self.make(&j.second.0, files, used)?;
                let (first, second) = ((first.id, j.first.1), (second.id, j.second.1));
                self.join_pages(first, second, j.side_by_side).ok()?
            }
            None => files.get(piece.file.as_ref()?)?.clone(),
        };
        used.push(page.id);
        if let Some((angle, quad)) = piece.frame {
            let frame = lectoscan_doc::edit::Frame { angle, quad };
            page = self.recrop(page.id, frame).ok()?;
            used.push(page.id);
        }
        Some(page)
    }

    fn redo_page(&self, p: PageInfo, e: &Edit) -> PageInfo {
        let mut new = p.clone();
        if let Some((angle, quad)) = e.frame {
            match self.recrop(p.id, lectoscan_doc::edit::Frame { angle, quad }) {
                Ok(cut) => {
                    // its file belongs to the new page
                    let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
                    map.remove(&p.id);
                    new = PageInfo {
                        rotate: p.rotate,
                        blank: p.blank,
                        ..cut
                    };
                }
                Err(e) => self
                    .log
                    .warn(format!("rescue: a page could not be cut again: {e}")),
            }
        }
        new.rotate = e.turn.unwrap_or(new.rotate);
        new.keep = Some(e.keep);
        new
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
            .partition(|id| map.get(id).is_some_and(|p| p.on_disk));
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
        let all = lost.clone();
        let mut pages = Vec::new();
        while !lost.is_empty() {
            let rest = lost.split_off(scan_len(&lost));
            pages.extend(self.rescue_scan(&lost, &s));
            lost = rest;
        }
        ScanResult {
            pages: self.redo(pages, &all),
            error,
            profile: s.profile,
            cancelled: false,
        }
    }

    /// Opens the oldest scan of them, with the others somebody looked at together with it, prepared with the profile it was made with (the active one
    /// when that is gone), for saving it by itself; `None` when there is none. Pages that made
    /// Lectoscan crash before are left where they are; call [`rescue_done`](Self::rescue_done) when
    /// all are saved. Blocks while it prepares.
    pub fn rescue_next(&self) -> Option<ScanResult> {
        let store = self.rescue.as_ref()?;
        let set_of = |scan: &[Lost]| scan.iter().find_map(|l| Some(l.edit.as_ref()?.set));
        let scans = self.scans_lost();
        for (i, first) in scans.iter().enumerate() {
            let set = set_of(first);
            let mine: Vec<&Vec<Lost>> = match set {
                Some(_) => scans.iter().filter(|s| set_of(s) == set).collect(),
                None => vec![&scans[i]],
            };
            if !mine.iter().all(|s| store.try_folder(&s[0].key)) {
                continue;
            }
            let mut s = self.settings();
            s.select(&first[0].note.profile);
            let pages = mine.iter().flat_map(|l| self.rescue_scan(l, &s)).collect();
            let tried: Vec<Lost> = mine.into_iter().flatten().cloned().collect();
            let pages = self.redo(pages, &tried);
            if !pages.is_empty() {
                return Some(ScanResult {
                    pages,
                    error: cut_short(&tried),
                    profile: s.profile,
                    cancelled: false,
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
        prep.crop &= !first.note.sane && !first.note.added;
        if first.note.added {
            prep.orient = false;
            prep.separators = false;
            prep.documents = false;
        }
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
            prep_threads(cores, dpi, free_memory()),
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
