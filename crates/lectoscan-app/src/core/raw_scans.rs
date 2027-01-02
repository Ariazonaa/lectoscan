//! Keeping the pages of saved documents as scanned and working on such a document again (see
//! [`crate::raw_scans`]). Whatever goes wrong here is only logged: the document is saved by then.

use std::sync::Arc;

use lectoscan_doc::edit::Frame;
use lectoscan_doc::page::by_hand;
use lectoscan_net::Page;
use lectoscan_proto::scsi::Side;

use super::{
    Core, PageInfo, Prep, Raw, StoredScan, ToPrepare, Tracker, free_memory, known_model, now_local,
    page_hints, prep_threads, prepare_all,
};
use crate::i18n::t;
use crate::raw_scans::{Info, PageNote, RawPage, RawScans, folder_of};

const MB: u64 = 1_000_000;

impl Core {
    /// Lets the user keep raw scans (see [`Settings::raw_keep`](crate::settings::Settings)):
    /// only where they can also see, reopen and delete them, which is the desktop app.
    pub fn with_raw_scans(mut self) -> Core {
        self.raw_scans = Some(Arc::new(RawScans::new(&self.dirs.base)));
        self
    }

    /// The held pages of `order` to be kept once they are saved; `None` when that is off.
    pub(super) fn raw_pages(&self, order: &[(u64, u16)]) -> Option<Vec<RawPage>> {
        if self.raw_scans.is_none() || !self.settings().raw_keep {
            return None;
        }
        let map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        // the document's own sheets, counted from 1: its pages may come from several scans
        let mut sheets = Vec::new();
        order
            .iter()
            .map(|(id, turn)| {
                let p = map.get(id)?;
                let at = sheets.iter().position(|s| *s == p.sheet);
                let at = at.unwrap_or_else(|| {
                    sheets.push(p.sheet);
                    sheets.len() - 1
                });
                // a page whose preparation crashed is still as scanned
                let jpeg = p.raw.as_ref().map_or(&p.jpeg, |r| &r.jpeg).clone();
                let frame = p.raw.as_ref().and_then(|r| r.frame);
                Some(RawPage {
                    note: PageNote {
                        bytes: jpeg.len() as u64,
                        dpi: p.dpi,
                        sheet: at as u32 + 1,
                        back: p.side == "back",
                        turn: *turn,
                        scanned: p.scanned.unix_timestamp(),
                        scanner: p.scanner.map(|m| m.short.to_owned()),
                        frame: frame.map(|f| (f.angle, f.quad)),
                    },
                    jpeg,
                })
            })
            .collect()
    }

    /// Keeps `pages` for the document `id` just added to the recently saved list.
    pub(super) async fn keep_raw(&self, id: Option<u64>, pages: Option<Vec<RawPage>>) {
        let (Some(store), Some(pages)) = (self.raw_scans.clone(), pages) else {
            return;
        };
        let Some(name) = id
            .and_then(|id| self.recent_entry(id))
            .map(|e| folder_of(&e))
        else {
            return;
        };
        let limit = u64::from(self.settings().raw_limit_mb) * MB;
        // the switch may go off, or the entry off the list, while the pages are written
        let (settings, history) = (self.settings.clone(), self.history.clone());
        let kept = tokio::task::spawn_blocking(move || {
            store.keep(&name, &pages, limit, || {
                let on = settings.lock().unwrap_or_else(|p| p.into_inner()).raw_keep;
                let list = history.lock().unwrap_or_else(|p| p.into_inner());
                on && list.entries().iter().any(|e| folder_of(e) == name)
            })
        })
        .await;
        match kept {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => self
                .log
                .info("raw scans: not kept (over the size limit or no longer wanted)"),
            Ok(Err(e)) => self.log.warn(format!("raw scans: not kept: {e}")),
            Err(e) => self.log.warn(format!("raw scans: not kept: {e}")),
        }
        self.tidy_raw_scans();
        // the list shows now which documents can be worked on again
        self.tell_history();
    }

    /// Deletes the raw scans that are no longer to be kept: all of them when that is off, else
    /// those too old, over the size limit or of documents that left the recently saved list. The
    /// app calls it at its start and every hour.
    pub fn tidy_raw_scans(&self) {
        let Some(store) = &self.raw_scans else {
            return;
        };
        let s = self.settings();
        let done = if s.raw_keep {
            store.tidy(
                || self.recent_entries().iter().map(folder_of).collect(),
                s.raw_days,
                u64::from(s.raw_limit_mb) * MB,
                now_local().unix_timestamp(),
            )
        } else {
            store.clear().map(|()| 0)
        };
        match done {
            Ok(0) => {}
            Ok(n) => self.log.info(format!("raw scans: {n} documents deleted")),
            Err(e) => self.log.warn(format!("raw scans: not all deleted: {e}")),
        }
    }

    /// Whether the raw scans of the recently saved document `e` are there.
    pub(super) fn has_raw(&self, e: &crate::history::Entry) -> bool {
        self.raw_scans
            .as_ref()
            .is_some_and(|store| store.has(&folder_of(e)))
    }

    /// The raw scans kept now, for the settings.
    pub fn raw_scans_info(&self) -> Info {
        self.raw_scans
            .as_ref()
            .map(|store| store.info())
            .unwrap_or_default()
    }

    /// Deletes all raw scans now; the switch stays as it is.
    pub fn delete_raw_scans(&self) -> Result<Info, String> {
        if let Some(store) = &self.raw_scans {
            let done = store.clear();
            self.tell_history();
            done.map_err(|e| {
                self.log.warn(format!("raw scans: not all deleted: {e}"));
                t("settings.raw.delete_failed")
            })?;
            self.log.info("raw scans: all deleted by hand");
        }
        Ok(self.raw_scans_info())
    }

    /// The pages of the recently saved document `id` held once more, prepared from the raw
    /// scans as the active profile prepares a scan; turns, order and frames drawn by hand stay
    /// as they were saved. Saving them makes a new document. Blocks while it prepares: call it
    /// off the async threads.
    pub fn recent_again(&self, id: u64) -> Result<Vec<PageInfo>, String> {
        let entry = self.recent_known(id)?;
        let gone = |why: String| {
            self.log.warn(format!("raw scans: not readable: {why}"));
            t("recent.raw_gone")
        };
        let store = self.raw_scans.as_ref();
        let kept = store
            .ok_or_else(|| gone("not kept here".into()))?
            .read(&folder_of(&entry))
            .map_err(|e| gone(e.to_string()))?;
        let s = self.settings();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut preps = Vec::new();
        for (i, RawPage { jpeg, note }) in kept.iter().enumerate() {
            let mut opt = Prep::of(&s, note.dpi);
            // the separator sheets are gone already
            opt.separators = false;
            let frame = note.frame.map(|(angle, quad)| Frame { angle, quad });
            if frame.is_some() {
                let by_hand = by_hand(opt.page_options());
                opt.crop = by_hand.crop;
                opt.straighten_text = by_hand.straighten_text;
            }
            let (width, height) = image::ImageReader::with_format(
                std::io::Cursor::new(&jpeg[..]),
                image::ImageFormat::Jpeg,
            )
            .into_dimensions()
            .map_err(|e| gone(e.to_string()))?;
            let page = Page {
                side: if note.back { Side::Back } else { Side::Front },
                sheet: note.sheet,
                jpeg: jpeg.to_vec(),
                width,
                height,
            };
            preps.push((opt, frame));
            let _ = tx.send((i, ToPrepare { page, opt, frame }));
        }
        drop(tx);
        let dpi = kept.iter().map(|p| p.note.dpi).max().unwrap_or(s.dpi);
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let prepared = prepare_all(
            rx,
            preps.iter().any(|(opt, _)| opt.doc_text),
            prep_threads(cores, dpi, free_memory()),
            &Tracker::new(|_| {}),
            &self.log,
        );
        let turns: Vec<u16> = kept.iter().map(|p| p.note.turn).collect();
        let hints = page_hints(&prepared, &turns, &Prep::of(&s, dpi));
        let pages = prepared
            .into_iter()
            .zip(turns)
            .zip(hints)
            .zip(preps)
            .map(|(((p, turn), marks), (opt, frame))| StoredScan {
                page: p.page,
                turn,
                blank: p.blank,
                fields: p.fields,
                ccitt: p.ccitt,
                // a document of its own, not a part of the one scanned last
                part: 1,
                part_name: None,
                kind: p.kind,
                raw: p.raw.map(|jpeg| Raw {
                    jpeg: jpeg.into(),
                    made_with: opt.page_options(),
                    frame,
                }),
                card: p.card,
                marks,
                own: None,
                kept: Vec::new(),
            })
            .collect();
        let infos = self.store(pages, dpi);
        let mut map = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        for (info, p) in infos.iter().zip(&kept) {
            if let Some(held) = map.get_mut(&info.id) {
                held.dpi = p.note.dpi;
                // not the scanner connected now
                held.scanner = p.note.scanner.as_deref().and_then(known_model);
                if let Ok(at) = time::OffsetDateTime::from_unix_timestamp(p.note.scanned) {
                    held.scanned = at.to_offset(held.scanned.offset());
                }
            }
        }
        self.log.info(format!(
            "raw scans: {} pages of a saved document opened again",
            infos.len()
        ));
        Ok(infos)
    }
}
