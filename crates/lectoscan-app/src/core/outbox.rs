//! Sending finished documents again that a place did not take (see [`crate::outbox`]): the server
//! or the NAS was away, a token was refused. What the user gets at once stays as it is (the copy
//! in the folder, the message); this comes on top.
//!
//! A document leaves the disk only when the place has it for certain. Before each new try Lectoscan
//! looks whether an earlier one arrived after all (its answer got lost, or Lectoscan ended right
//! after it): a file of that name with exactly this content counts as arrived. So nothing is sent
//! twice, except to Paperless-ngx while it still reads the first copy; it refuses the second one
//! itself, unless it is set to keep duplicates.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use lectoscan_doc::ocr::TextLine;
use serde::Serialize;

use super::{
    Core, Entry, Saved, Target, now_local, read_card, read_receipt, review, save_error,
    short_folder,
};
use crate::diag::folder_name;
use crate::files::{NumberedName, unique_stems, write_again};
use crate::history::Extras;
use crate::i18n::{Lang, language, t};
use crate::outbox::{Beside, Doc, Outbox, Piece, Waiting};
use crate::profiles::SaveTarget;
use crate::{extract, paperless, s3, webdav};

/// Longest sleep between two looks at what is due.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// One place of one document.
type Key = (u64, u32);

/// What sends them.
pub(super) struct Sender {
    store: Outbox,
    /// Keep also what only the user can put right when no place at all took a document: nobody
    /// sits in front of the service. The app says why instead, and the pages stay in its window.
    always: bool,
    /// Being sent right now.
    busy: Mutex<HashSet<Key>>,
    /// One round at a time.
    round: tokio::sync::Mutex<()>,
    wake: tokio::sync::Notify,
}

/// Why a place did not take a document.
#[derive(Debug, Clone)]
pub(super) struct Fault {
    to: SaveTarget,
    /// In the user's language.
    pub(super) shown: String,
    /// For the log: names no address and no folder.
    log: String,
    /// Trying again alone may help.
    temporary: bool,
    /// It does not answer at all: no use trying the next document there right now.
    away: bool,
}

impl Fault {
    pub(super) fn paperless(e: &paperless::Error) -> Fault {
        Fault {
            to: SaveTarget::Paperless,
            shown: paperless::error_message(e),
            log: e.to_string(),
            temporary: e.temporary(),
            away: e.away(),
        }
    }

    pub(super) fn webdav(e: &webdav::Error) -> Fault {
        Fault {
            to: SaveTarget::Webdav,
            shown: webdav::error_message(e),
            log: e.to_string(),
            temporary: e.temporary(),
            away: e.away(),
        }
    }

    pub(super) fn s3(e: &s3::Error) -> Fault {
        Fault {
            to: SaveTarget::S3,
            shown: s3::error_message(e),
            log: e.to_string(),
            temporary: e.temporary(),
            away: e.away(),
        }
    }

    pub(super) fn folder(dir: &Path, e: &std::io::Error) -> Fault {
        let temporary = folder_may_come_back(e);
        Fault {
            to: SaveTarget::folder(dir),
            shown: save_error(dir, e),
            log: e.kind().to_string(),
            temporary,
            away: temporary,
        }
    }

    /// Something the user has to put right.
    fn asks(to: &SaveTarget, shown: String, log: &str) -> Fault {
        Fault {
            to: to.clone(),
            shown,
            log: log.to_owned(),
            temporary: false,
            away: false,
        }
    }
}

/// Whether a folder that failed with `e` may work later by itself. A NAS that is away says all
/// kinds of things (also "File exists"), so only what is certain to stay counts as such.
fn folder_may_come_back(e: &std::io::Error) -> bool {
    use std::io::ErrorKind as K;
    // the NAS refuses the user name or the password, or the account; a name that cannot be
    let refused = cfg!(windows)
        && matches!(
            e.raw_os_error(),
            Some(5 | 86 | 123 | 1326 | 1327 | 1330 | 1331 | 1907 | 1909)
        );
    !refused
        && !matches!(
            e.kind(),
            K::PermissionDenied | K::ReadOnlyFilesystem | K::InvalidInput | K::InvalidFilename
        )
}

/// A finished document that did not arrive everywhere.
pub(super) struct Undelivered {
    pub(super) ext: &'static str,
    /// The files' names without extension.
    pub(super) stems: Vec<String>,
    pub(super) files: Vec<Vec<u8>>,
    /// Its name was made from this pattern, and no folder has it yet.
    pub(super) pattern: Option<String>,
    pub(super) created: Option<(i32, u8, u8)>,
    pub(super) beside: Option<Beside>,
    pub(super) faults: Vec<Fault>,
    /// What to say when no place took it and it cannot be kept either.
    pub(super) error: String,
    pub(super) title: String,
    pub(super) pages: usize,
}

/// A document that waits for a place, for the windows and the web interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unsent {
    /// The document and the place.
    pub id: String,
    /// Its file name (the first of several JPEGs).
    pub name: String,
    pub files: usize,
    pub pages: usize,
    /// When it was to be saved, in seconds since 1970-01-01 UTC.
    pub time: i64,
    /// The place in the user's language, a folder by its name…
    pub target: String,
    /// …and a folder in full.
    pub folder: String,
    pub reason: String,
    /// When it is tried again, in seconds since 1970-01-01 UTC; `None`: when the user says so
    /// (or at the next start).
    pub next: Option<i64>,
    /// It is being sent right now.
    pub sending: bool,
}

/// What a place took.
enum Arrived {
    Files(Vec<PathBuf>),
    /// The task; empty when the document was there already.
    Paperless(String),
    Webdav(Vec<String>),
    S3(Vec<String>),
}

fn now() -> i64 {
    now_local().unix_timestamp()
}

/// The place in the log.
fn place(to: &SaveTarget) -> String {
    match to {
        SaveTarget::Folder { path } => format!("the folder \"{}\"", folder_name(path)),
        SaveTarget::Paperless => "Paperless-ngx".to_owned(),
        SaveTarget::Webdav => "the WebDAV server".to_owned(),
        SaveTarget::S3 => "the S3 storage".to_owned(),
    }
}

fn key_of(id: &str) -> Option<Key> {
    let (doc, nr) = id.split_once('-')?;
    Some((doc.parse().ok()?, nr.parse().ok()?))
}

/// Writes the files of `doc` into `dir`, never over another file. A name from a pattern counts its
/// number on, as saving there would have done.
fn write_files(dir: &Path, doc: &Doc, files: &[Vec<u8>]) -> std::io::Result<Vec<PathBuf>> {
    let numbered = doc
        .pattern
        .as_deref()
        .and_then(|p| NumberedName::parse(p, &doc.title));
    let mut done: Vec<PathBuf> = Vec::new();
    for (piece, data) in doc.files.iter().zip(files) {
        let path = match &numbered {
            Some(n) => {
                let stems = (n.number()..n.number().saturating_add(10_000)).map(|i| n.with(i));
                write_again(dir, stems, &doc.ext, data, &done)?
            }
            None => write_again(dir, unique_stems(&piece.stem), &doc.ext, data, &done)?,
        };
        done.push(path);
    }
    Ok(done)
}

/// Runs `f` in a thread of its own: a drive that hangs must not keep Lectoscan from ending.
async fn apart<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("outbox".into())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .ok()?;
    rx.await.ok()
}

impl Core {
    /// Keeps documents a place did not take and sends them again (see [`Core::send_unsent`]):
    /// where the user sees what waits, which are the desktop app and the service. `always`: see
    /// `Sender::always`.
    pub fn with_outbox(mut self, always: bool) -> Core {
        self.outbox = Some(Sender {
            store: Outbox::new(&self.dirs.base),
            always,
            busy: Mutex::default(),
            round: tokio::sync::Mutex::new(()),
            wake: tokio::sync::Notify::new(),
        });
        self
    }

    /// See `Sender::always`.
    pub(super) fn keeps_always(&self) -> bool {
        self.outbox.as_ref().is_some_and(|s| s.always)
    }

    /// What still has to be written next to a document that no folder took yet.
    pub(super) fn beside(
        &self,
        saved: &Saved,
        target: &Target,
        faults: &[Fault],
        texts: &[Vec<TextLine>],
        shown: &review::Shown,
    ) -> Option<Beside> {
        if saved.path.is_some()
            || !target.extracts()
            || !faults.iter().any(|f| f.to.path().is_some())
        {
            return None;
        }
        let receipt = target.receipt_csv.then(|| read_receipt(texts, shown));
        let card = target.card_vcard.then(|| read_card(texts, shown));
        let lang = language();
        Some(Beside {
            receipt: receipt
                .filter(|r| !r.is_empty())
                .map(|r| (lang.code().to_owned(), extract::row("", &r, lang))),
            card: card.filter(|c| !c.is_empty()).map(|c| c.to_vcard()),
        })
    }

    /// Keeps `u` for the places that did not take it; `saved` says for how many. `id`: its entry
    /// in the list of recently saved documents, when another place has it.
    pub(super) async fn keep_undelivered(
        &self,
        saved: &mut Saved,
        u: Undelivered,
        id: Option<u64>,
        target: &Target,
    ) {
        let Some(sender) = self.outbox.as_ref().filter(|_| target.keep) else {
            return;
        };
        if saved.nowhere && !sender.always && !u.faults.iter().any(|f| f.temporary) {
            // the user is there and the pages are too: nothing would change by waiting
            return;
        }
        let at = now();
        let entry = id.and_then(|id| self.recent_entry(id));
        let waiting: Vec<Waiting> = u
            .faults
            .iter()
            .zip(1..)
            .map(|(f, nr)| {
                let mut w = Waiting {
                    nr,
                    to: f.to.clone(),
                    tries: 0,
                    next: None,
                    reason: String::new(),
                };
                w.failed(at, f.temporary, f.shown.clone());
                w
            })
            .collect();
        let alone = waiting.iter().filter(|w| w.next.is_some()).count();
        let asks = waiting.len() - alone;
        let doc = Doc {
            id: 0,
            time: at,
            title: u.title,
            profile: target.profile.clone(),
            profile_name: target.profile_name.clone(),
            pages: u.pages,
            destination: target.destination(),
            ext: u.ext.to_owned(),
            files: u
                .stems
                .into_iter()
                .zip(&u.files)
                .map(|(stem, data)| Piece {
                    stem,
                    bytes: data.len() as u64,
                })
                .collect(),
            pattern: u.pattern,
            correspondent: target.paperless_correspondent.clone(),
            document_type: target.paperless_document_type.clone(),
            tags: target.paperless_tags.clone(),
            created: u.created,
            history: entry.map(|e| (e.id, e.time)),
            beside: u.beside,
            waiting,
        };
        let files: Vec<&[u8]> = u.files.iter().map(Vec::as_slice).collect();
        match sender.store.add(doc, &files) {
            Ok(_) => {
                (saved.waiting, saved.asks) = (alone, asks);
                self.log.info(format!(
                    "not sent yet: the document is kept for {} places ({alone} are tried again, \
                     {asks} need the user)",
                    alone + asks
                ));
                sender.wake.notify_one();
                self.tell_history();
            }
            Err(e) => self.log.error(format!(
                "not sent yet: the document cannot be kept to be sent again: {e}"
            )),
        }
    }

    /// The documents that wait for a place, oldest first; one entry per place.
    pub fn unsent(&self) -> Vec<Unsent> {
        let Some(sender) = &self.outbox else {
            return Vec::new();
        };
        let busy = sender
            .busy
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let mut out = Vec::new();
        for doc in sender.store.docs() {
            for w in &doc.waiting {
                out.push(Unsent {
                    id: format!("{}-{}", doc.id, w.nr),
                    name: doc
                        .files
                        .first()
                        .map_or_else(|| doc.title.clone(), |f| format!("{}.{}", f.stem, doc.ext)),
                    files: doc.files.len(),
                    pages: doc.pages,
                    time: doc.time,
                    target: match &w.to {
                        SaveTarget::Folder { path } => short_folder(path),
                        SaveTarget::Paperless => t("targets.paperless"),
                        SaveTarget::Webdav => t("targets.webdav"),
                        SaveTarget::S3 => t("targets.s3"),
                    },
                    folder: w
                        .to
                        .path()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    reason: w.reason.clone(),
                    next: w.next,
                    sending: busy.contains(&(doc.id, w.nr)),
                });
            }
        }
        out
    }

    /// How many wait, for the diagnostics.
    pub(super) fn unsent_counts(&self) -> String {
        let Some(sender) = &self.outbox else {
            return "not kept here".to_owned();
        };
        let docs = sender.store.docs();
        let all: Vec<&Waiting> = docs.iter().flat_map(|d| &d.waiting).collect();
        let of = |f: fn(&SaveTarget) -> bool| all.iter().filter(|w| f(&w.to)).count();
        let mut text = format!(
            "{} documents (folders {}, Paperless-ngx {}, WebDAV {}, S3 {}; {} need the user)",
            docs.len(),
            of(|t| t.path().is_some()),
            of(|t| *t == SaveTarget::Paperless),
            of(|t| *t == SaveTarget::Webdav),
            of(|t| *t == SaveTarget::S3),
            all.iter().filter(|w| w.next.is_none()).count()
        );
        let unread = sender.store.unread();
        if unread > 0 {
            text.push_str(&format!(", {unread} cannot be read"));
        }
        text
    }

    /// The first file of the document `id` (see [`Unsent::id`]) and the name it is to get, to look
    /// at it.
    pub fn unsent_file(&self, id: &str) -> Option<(PathBuf, String)> {
        let (id, _) = key_of(id)?;
        let sender = self.outbox.as_ref()?;
        let doc = sender.store.docs().into_iter().find(|d| d.id == id)?;
        let name = format!("{}.{}", doc.files.first()?.stem, doc.ext);
        Some((sender.store.file(&doc, 0), name))
    }

    /// Tries `id` (see [`Unsent::id`]) at once; `false` when it is gone.
    pub fn unsent_now(&self, id: &str) -> bool {
        self.set_due(|doc, w| key_of(id) == Some((doc.id, w.nr))) > 0
    }

    /// The profile `id` was saved: what waits because of its address or its token may work now.
    pub(super) fn unsent_profile(&self, id: &str) {
        self.set_due(|doc, w| doc.profile == id && w.to.path().is_none());
    }

    /// Makes the places `which` names due now; returns how many.
    fn set_due(&self, which: impl Fn(&Doc, &Waiting) -> bool) -> usize {
        let Some(sender) = &self.outbox else {
            return 0;
        };
        let mut n = 0;
        for doc in sender.store.docs() {
            let nrs: Vec<u32> = doc
                .waiting
                .iter()
                .filter(|w| which(&doc, w))
                .map(|w| w.nr)
                .collect();
            if nrs.is_empty() {
                continue;
            }
            n += nrs.len();
            let at = now();
            // not on the disk (it is full): then it is tried now all the same
            let _ = sender.store.change(doc.id, |d| {
                for w in d.waiting.iter_mut().filter(|w| nrs.contains(&w.nr)) {
                    w.next = Some(at);
                }
            });
        }
        if n > 0 {
            sender.wake.notify_one();
        }
        n
    }

    /// Throws `id` (see [`Unsent::id`]) away: the place never gets the document. `false` when it
    /// is gone already.
    pub fn unsent_drop(&self, id: &str) -> bool {
        let (Some(sender), Some((doc, nr))) = (&self.outbox, key_of(id)) else {
            return false;
        };
        let gone = sender.store.change(doc, |d| {
            let to = d.waiting.iter().find(|w| w.nr == nr).map(|w| place(&w.to));
            d.waiting.retain(|w| w.nr != nr);
            to
        });
        let Some(Ok(Some(to))) = gone else {
            return false;
        };
        self.log
            .info(format!("not sent yet: thrown away by the user, for {to}"));
        self.tell_history();
        true
    }

    /// Sends what waits, each when it is due and all of it once at the start; runs until it is
    /// dropped, which is safe at any time. The desktop app and the service run it beside
    /// everything else.
    pub async fn send_unsent(&self) {
        let Some(sender) = &self.outbox else {
            return std::future::pending().await;
        };
        let n = self.set_due(|_, _| true);
        if n > 0 {
            self.log
                .info(format!("not sent yet: {n} from earlier, trying again"));
        }
        let unread = sender.store.unread();
        if unread > 0 {
            self.log.error(format!(
                "not sent yet: {unread} notes in the folder \"{}\" cannot be read, their files stay",
                crate::outbox::DIR
            ));
        }
        loop {
            self.unsent_round().await;
            let at = now();
            let docs = sender.store.docs();
            let next = docs.iter().flat_map(|d| &d.waiting).filter_map(|w| w.next);
            let wait = next.min().map_or(LOOK_EVERY, |n| {
                Duration::from_secs((n - at).clamp(1, 60) as u64)
            });
            tokio::select! {
                () = sender.wake.notified() => {}
                () = tokio::time::sleep(wait.min(LOOK_EVERY)) => {}
            }
        }
    }

    /// Tries everything that is due once. Folders and servers do not wait for each other: a dead
    /// drive may take minutes to say so.
    pub async fn unsent_round(&self) {
        let Some(sender) = &self.outbox else { return };
        let _one = sender.round.lock().await;
        let at = now();
        let due: Vec<(u64, Waiting)> = sender
            .store
            .docs()
            .into_iter()
            .flat_map(|d| {
                let id = d.id;
                d.waiting.into_iter().map(move |w| (id, w))
            })
            .filter(|(_, w)| w.due(at))
            .collect();
        let (folders, servers): (Vec<_>, Vec<_>) =
            due.into_iter().partition(|(_, w)| w.to.path().is_some());
        tokio::join!(
            self.send_all(sender, folders),
            self.send_all(sender, servers)
        );
    }

    async fn send_all(&self, sender: &Sender, due: Vec<(u64, Waiting)>) {
        // the places that do not answer in this round
        let mut away: Vec<(SaveTarget, String, Fault)> = Vec::new();
        for (id, w) in due {
            let Some(doc) = sender.store.docs().into_iter().find(|d| d.id == id) else {
                continue;
            };
            if !doc.waiting.iter().any(|o| o.nr == w.nr) {
                // thrown away meanwhile
                continue;
            }
            // servers are the profile's own, a folder is the same for all
            let whose = match w.to {
                SaveTarget::Folder { .. } => String::new(),
                _ => doc.profile.clone(),
            };
            let known = away.iter().find(|(to, p, _)| *to == w.to && *p == whose);
            let sent = match known {
                Some((_, _, fault)) => Err(fault.clone()),
                None => {
                    let _busy = Busy::new(sender, (id, w.nr));
                    self.tell_history();
                    self.send_waiting(sender, &doc, &w.to).await
                }
            };
            match sent {
                Ok(arrived) => self.arrived(sender, doc, &w, arrived),
                Err(f) => {
                    let changed = sender.store.change(id, |d| {
                        let w = d.waiting.iter_mut().find(|o| o.nr == w.nr)?;
                        w.failed(now(), f.temporary, f.shown.clone());
                        Some((w.tries, w.next.is_some()))
                    });
                    if let Some(Ok(Some((tries, again)))) = changed {
                        self.log.warn(format!(
                            "not sent yet: {} did not take a document (try {tries}): {}; {}",
                            place(&w.to),
                            f.log,
                            if again {
                                format!("next try in {} min", crate::outbox::pause(tries) / 60)
                            } else {
                                "waiting for the user".to_owned()
                            }
                        ));
                    }
                    if f.away {
                        away.push((w.to.clone(), whose, f));
                    }
                }
            }
            self.tell_history();
        }
    }

    /// Sends `doc` to `to`. A server's address, user and secret are the profile's of now: what was
    /// wrong may have been put right.
    async fn send_waiting(
        &self,
        sender: &Sender,
        doc: &Doc,
        to: &SaveTarget,
    ) -> Result<Arrived, Fault> {
        let files = sender
            .store
            .read(doc)
            .map_err(|_| Fault::asks(to, t("unsent.damaged"), "its kept file is damaged"))?;
        if let SaveTarget::Folder { path } = to {
            let (dir, doc) = (path.clone(), doc.clone());
            let done = apart(move || write_files(&dir, &doc, &files)).await;
            let done = done.unwrap_or_else(|| {
                Err(std::io::Error::other("the thread ended without an answer"))
            });
            return done
                .map(Arrived::Files)
                .map_err(|e| Fault::folder(path, &e));
        }
        let s = self.settings();
        let Some(p) = s.profiles.iter().find(|p| p.id == doc.profile) else {
            return Err(Fault::asks(
                to,
                t("unsent.profile_gone"),
                "its profile is gone",
            ));
        };
        let target = Target {
            paperless_correspondent: doc.correspondent.clone(),
            paperless_document_type: doc.document_type.clone(),
            paperless_tags: doc.tags.clone(),
            ..Target::of(p)
        };
        let list: Vec<(&str, &[u8])> = doc
            .files
            .iter()
            .map(|f| f.stem.as_str())
            .zip(files.iter().map(Vec::as_slice))
            .collect();
        match to {
            SaveTarget::Paperless => {
                let pdf = files.first().map(Vec::as_slice).unwrap_or_default();
                self.send_to_paperless(&target, &doc.title, pdf, doc.created, true)
                    .await
                    .map(|s| Arrived::Paperless(s.task))
                    .map_err(|e| Fault::paperless(&e))
            }
            SaveTarget::Webdav => self
                .send_to_webdav(&target, &doc.ext, &list, true)
                .await
                .map(Arrived::Webdav)
                .map_err(|e| Fault::webdav(&e)),
            SaveTarget::S3 => self
                .send_to_s3(&target, &p.s3, &doc.ext, &list, true)
                .await
                .map(Arrived::S3)
                .map_err(|e| Fault::s3(&e)),
            // written above
            SaveTarget::Folder { .. } => Ok(Arrived::Files(Vec::new())),
        }
    }

    /// The place `w` has `doc`: it is noted in the list of recently saved documents, and the
    /// document no longer waits for it.
    fn arrived(&self, sender: &Sender, mut doc: Doc, w: &Waiting, a: Arrived) {
        self.log.info(format!(
            "not sent yet: {} has the document now (try {})",
            place(&w.to),
            w.tries + 1
        ));
        let extras = match (&a, doc.beside.take()) {
            (Arrived::Files(files), Some(b)) => files.first().map(|f| self.write_beside(f, b)),
            (_, b) => {
                doc.beside = b;
                None
            }
        };
        // another place may have got it while this one was sent to
        if let Some(now) = sender.store.docs().into_iter().find(|d| d.id == doc.id) {
            doc.history = now.history;
        }
        let note = |e: &mut Entry| {
            match a {
                Arrived::Files(files) if e.files.is_empty() => e.files = files,
                Arrived::Files(files) => e.copies.extend(files),
                Arrived::Paperless(task) if task.is_empty() => e.paperless_task = Some("-".into()),
                Arrived::Paperless(task) => e.paperless_task = Some(task),
                Arrived::Webdav(files) => e.webdav = files.into_iter().next(),
                Arrived::S3(files) => e.s3 = files.into_iter().next(),
            }
            if let Some(x) = extras {
                e.extras = Some(x);
            }
        };
        let history = self.store_history(|h| match doc.history {
            // gone when the user took it off the list: then it stays off
            Some((id, time)) => {
                h.arrived(id, time, note);
                doc.history
            }
            None => {
                let mut e = Entry {
                    id: 0,
                    time: now(),
                    title: doc.title.clone(),
                    profile: doc.profile.clone(),
                    profile_name: doc.profile_name.clone(),
                    pages: doc.pages,
                    destination: doc.destination,
                    ..Entry::default()
                };
                note(&mut e);
                let time = e.time;
                Some((h.add(e), time))
            }
        });
        let gone = sender.store.change(doc.id, |d| {
            d.history = history;
            d.beside = doc.beside;
            d.waiting.retain(|o| o.nr != w.nr);
        });
        if let Some(Err(e)) = gone {
            self.log.warn(format!(
                "not sent yet: the note of a document that arrived was not changed: {e}"
            ));
        }
        self.tell_history();
    }

    /// Writes the line in the receipts list and the contact for the document now at `file`.
    fn write_beside(&self, file: &Path, b: Beside) -> Extras {
        let mut extras = Extras::default();
        let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
            return extras;
        };
        if let Some((code, mut row)) = b.receipt {
            let lang = Lang::ALL.into_iter().find(|l| l.code() == code);
            let lang = lang.unwrap_or_else(language);
            if let Some(first) = row.first_mut() {
                *first = extract::list_name(file, file);
            }
            let list = folder.join(extract::receipts_file(lang));
            let _one_at_a_time = self.receipts_lock.lock().unwrap_or_else(|p| p.into_inner());
            extras.row = extract::list_name(&list, file);
            extras.list = Some(list);
            match extract::add_row(folder, row, lang) {
                Ok(_) => self.log.info("receipt: line added to the list"),
                Err(e) => self
                    .log
                    .warn(format!("receipt: adding the line failed: {e}")),
            }
        }
        if let Some(card) = b.card {
            let stem = Path::new(name).file_stem().unwrap_or_default();
            let stem = stem.to_string_lossy();
            match crate::files::write_unique(folder, &stem, "vcf", card.as_bytes()) {
                Ok(p) => extras.vcard = Some(p),
                Err(e) => self
                    .log
                    .warn(format!("business card: writing the contact failed: {e}")),
            }
        }
        extras
    }
}

/// Marks a place as being sent to.
struct Busy<'a>(&'a Sender, Key);

impl<'a> Busy<'a> {
    fn new(sender: &'a Sender, key: Key) -> Busy<'a> {
        sender
            .busy
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key);
        Busy(sender, key)
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        let mut busy = self.0.busy.lock().unwrap_or_else(|p| p.into_inner());
        busy.remove(&self.1);
    }
}
