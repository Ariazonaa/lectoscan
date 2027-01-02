//! The documents saved last ("Zuletzt gespeichert"): the newest [`MAX_ENTRIES`] in
//! `history.json` in the app folder, with where each went, never with page images.
//!
//! The files stay the user's: they may be deleted, moved or renamed outside Lectoscan. Such an
//! entry shows as missing (see [`is_missing`]) and can be removed from the list. From the list a
//! file can be renamed (see [`rename`]) or moved into another profile's folder (see
//! [`move_to`]); both never overwrite anything. Its line in the receipts list and its contact
//! (see [`Extras`]) follow.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::files::{is_device, numbered_stems};
use crate::i18n::{t, tf};
use crate::profiles::Destination;

/// How many saved documents the list keeps.
pub const MAX_ENTRIES: usize = 50;
/// How many names given to documents without a file here are remembered (see [`History::name_given`]).
const MAX_NAMES: usize = 1000;

/// The list's file in the app folder.
const FILE: &str = "history.json";

/// Longest file name (without extension) a rename takes: room for `_01` and the extension
/// within the 255 characters most file systems allow.
pub const MAX_NAME: usize = 200;

/// Characters Windows does not allow in file names (besides control characters).
const NOT_IN_NAMES: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// What was written for a document besides its files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Extras {
    /// The receipts list its profile enters it into, whether or not a line came of it.
    pub list: Option<PathBuf>,
    /// What the line there calls the document (see [`crate::extract::list_name`]). Another name
    /// than its file has now: the list could not follow yet.
    pub row: String,
    /// The contact written for it.
    pub vcard: Option<PathBuf>,
}

/// One saved document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Entry {
    /// Unique in the list; given when added.
    pub id: u64,
    /// When it was saved, in seconds since 1970-01-01 UTC.
    pub time: i64,
    /// The document's name as saved (for a PDF sent to Paperless-ngx only: its title there).
    pub title: String,
    /// Id and name of the profile it was saved with.
    pub profile: String,
    pub profile_name: String,
    /// How many pages it has.
    pub pages: usize,
    /// The files on this PC: one PDF, or one JPEG per page; empty when the PDF went to
    /// Paperless-ngx only.
    pub files: Vec<PathBuf>,
    /// The copies written into the profile's other folders (see
    /// [`crate::profiles::Profile::targets`]); renaming and moving change only `files`.
    pub copies: Vec<PathBuf>,
    /// Where the profile sends it (JPEGs: always the folder).
    pub destination: Destination,
    /// The task Paperless-ngx consumes it with, when it took it.
    pub paperless_task: Option<String>,
    /// Where it lies on the WebDAV server, below the profile's address (the first of several
    /// JPEGs), when it was uploaded.
    pub webdav: Option<String>,
    /// Where it lies in the S3 bucket (the first of several JPEGs), when it was uploaded.
    pub s3: Option<String>,
    /// What else was written for it; `None` for a document saved before this was kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extras: Option<Extras>,
    /// Its file was gone and a newer document has the name now: that one is no longer in `files`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub replaced: bool,
}

/// What is kept of a name given (see [`History::name_given`]).
fn name_key(profile: &str, name: &str) -> String {
    let hash = Sha256::digest(format!("{profile}\n{name}"));
    hash[..8].iter().map(|b| format!("{b:02x}")).collect()
}

impl Entry {
    /// Gives up the paths of `taken`: another document's files are there now.
    fn give_up(&mut self, taken: &[PathBuf]) {
        let before = self.files.len();
        self.files.retain(|f| !taken.contains(f));
        self.copies.retain(|f| !taken.contains(f));
        self.replaced |= self.files.len() < before;
    }

    fn paths(&self) -> Vec<PathBuf> {
        self.files.iter().chain(&self.copies).cloned().collect()
    }
}

/// The list, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    entries: Vec<Entry>,
    /// The last id given: none is given twice, a window may still show the entry that had it.
    last: u64,
    /// See [`History::name_given`], the newest last. Hashes: what is taken off the list leaves no
    /// name behind.
    names: Vec<String>,
}

impl History {
    /// Reads `history.json` from `dir`. Tolerant: a missing or broken file is an empty list,
    /// entries that cannot be read are left out, the rest stays.
    pub fn load(dir: &Path) -> History {
        let Some(list) = std::fs::read_to_string(dir.join(FILE))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|mut v| match v.get_mut("entries").map(Value::take) {
                Some(Value::Array(list)) => Some((
                    list,
                    v["last"].as_u64().unwrap_or(0),
                    serde_json::from_value(v["names"].take()).unwrap_or_default(),
                )),
                _ => None,
            })
        else {
            return History::default();
        };
        let (list, last, names) = list;
        let mut h = History {
            entries: Vec::new(),
            last,
            names,
        };
        for v in list {
            let Ok(mut e) = serde_json::from_value::<Entry>(v) else {
                continue;
            };
            if e.files.is_empty()
                && e.paperless_task.is_none()
                && e.webdav.is_none()
                && e.s3.is_none()
                && !e.replaced
            {
                // nothing to show or open
                continue;
            }
            if e.id == 0 || h.entries.iter().any(|o| o.id == e.id) {
                e.id = h.next_id();
            }
            // as an older version kept them: the newest one has the file
            for newer in &h.entries {
                e.give_up(&newer.paths());
            }
            h.last = h.last.max(e.id);
            h.entries.push(e);
            if h.entries.len() == MAX_ENTRIES {
                break;
            }
        }
        h
    }

    /// Writes `history.json` into `dir` (creates it); through a temporary file, so a crash never
    /// leaves half a list.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let json = serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "last": self.last,
            "entries": self.entries,
            "names": self.names,
        }))
        .map_err(std::io::Error::other)?;
        let tmp = dir.join(format!("{FILE}.tmp"));
        // on the disk before it takes the old one's place, or a power cut leaves an empty list
        let mut f = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, json.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, dir.join(FILE))
    }

    /// A document of `profile` was sent off as `name` and no file of it is here: a number in the
    /// name counts past it, also when the document is taken off the list.
    pub fn name_given(&mut self, profile: &str, name: &str) {
        if self.was_given(profile, name) {
            return;
        }
        self.names.push(name_key(profile, name));
        let over = self.names.len().saturating_sub(MAX_NAMES);
        self.names.drain(..over);
    }

    /// See [`name_given`](Self::name_given).
    pub fn was_given(&self, profile: &str, name: &str) -> bool {
        let key = name_key(profile, name);
        self.names.contains(&key)
    }

    /// The entries, newest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    fn next_id(&self) -> u64 {
        self.entries
            .iter()
            .map(|e| e.id)
            .max()
            .unwrap_or(0)
            .max(self.last)
            + 1
    }

    /// Puts `entry` first under a new id (returned); the oldest beyond [`MAX_ENTRIES`] go.
    pub fn add(&mut self, mut entry: Entry) -> u64 {
        entry.id = self.next_id();
        self.last = entry.id;
        self.taken(entry.id, &entry.paths());
        // a contact written anew under the name of one that is gone is this document's alone
        if let Some(vcard) = entry.extras.as_ref().and_then(|x| x.vcard.as_ref()) {
            for x in self.entries.iter_mut().filter_map(|e| e.extras.as_mut()) {
                if x.vcard.as_ref() == Some(vcard) {
                    x.vcard = None;
                }
            }
        }
        let id = entry.id;
        self.entries.insert(0, entry);
        self.entries.truncate(MAX_ENTRIES);
        id
    }

    /// `paths` are the files of the entry `id` now: another one that had them lost its own before.
    fn taken(&mut self, id: u64, paths: &[PathBuf]) {
        for e in self.entries.iter_mut().filter(|e| e.id != id) {
            e.give_up(paths);
        }
    }

    /// Takes the entry `id` out of the list (the files stay); `false` if there is none.
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    /// Changes what is noted about the extras of entry `id`, if there is anything.
    pub fn change_extras(&mut self, id: u64, f: impl FnOnce(&mut Extras)) {
        let entry = self.entries.iter_mut().find(|e| e.id == id);
        if let Some(x) = entry.and_then(|e| e.extras.as_mut()) {
            f(x);
        }
    }

    /// Changes entry `id` with `f` when it is the one of `time` (an older version gave a number
    /// again after the newest entry was taken out). `false` if it is gone.
    pub fn arrived(&mut self, id: u64, time: i64, f: impl FnOnce(&mut Entry)) -> bool {
        let entry = self.entries.iter_mut().find(|e| e.id == id);
        let Some(e) = entry.filter(|e| e.time == time) else {
            return false;
        };
        f(e);
        let paths = e.paths();
        self.taken(id, &paths);
        true
    }

    /// The files of entry `id` were renamed or moved to `files`; its `extras` as they were
    /// before, to follow (see [`Extras`]).
    pub fn set_files(&mut self, id: u64, files: Vec<PathBuf>, extras: Extras) -> bool {
        self.taken(id, &files);
        match self.entries.iter_mut().find(|e| e.id == id) {
            Some(e) => {
                e.files = files;
                e.extras = Some(extras);
                true
            }
            None => false,
        }
    }
}

/// Whether a file of the entry is gone: deleted, moved or renamed outside Lectoscan (or on a
/// drive that is not connected). An entry sent to Paperless-ngx only has no file to miss.
pub fn is_missing(e: &Entry) -> bool {
    e.replaced || e.files.iter().any(|f| !f.is_file())
}

/// Deletes the files and copies of `e` with `remove`. One that is gone already is fine, but not
/// one whose folder is away: a drive that is not connected still has it.
pub fn delete(e: &Entry, remove: impl Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    let all = || e.copies.iter().chain(&e.files);
    // first, so that nothing is deleted when a part would stay
    for f in all() {
        let folder = f.parent().unwrap_or(f);
        if !folder.is_dir() {
            let folder = folder.display().to_string();
            return Err(tf("recent.folder_away", &[("folder", &folder)]));
        }
    }
    for f in all().filter(|f| f.is_file()) {
        remove(f).map_err(|error| {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            tf(
                "recent.delete_failed",
                &[("name", &name), ("error", &error)],
            )
        })?;
    }
    Ok(())
}

/// An entry as the windows show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    #[serde(flatten)]
    pub entry: Entry,
    /// The (first) file's name, or the title for a PDF sent to Paperless-ngx only.
    pub name: String,
    /// The folder of the files; empty without files.
    pub folder: String,
    /// See [`is_missing`].
    pub missing: bool,
    /// Its pages are kept as scanned: it can be worked on again (see [`crate::raw_scans`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub raw: bool,
    /// After renaming or moving: what could not follow, in the user's language.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `e` for the windows; looks on the disk whether its files are there.
pub fn view(e: &Entry) -> View {
    let first = e.files.first();
    View {
        name: first
            .and_then(|f| f.file_name())
            .map_or_else(|| e.title.clone(), |n| n.to_string_lossy().into_owned()),
        folder: first
            .and_then(|f| f.parent())
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        missing: is_missing(e),
        raw: false,
        note: None,
        // only for Lectoscan itself
        entry: Entry {
            extras: None,
            ..e.clone()
        },
    }
}

/// The file name (without extension) `name` stands for, or why it cannot be one, in the
/// user's language. An extension `ext` typed along is dropped; the end spaces go. Refused:
/// nothing, characters Windows does not allow, a dot at the end, Windows device names (`CON`,
/// `nul.txt`) and names longer than [`MAX_NAME`]. The same rules on every system, so the files
/// can be copied to Windows later.
pub fn check_name(name: &str, ext: &str) -> Result<String, String> {
    let mut name = name.trim();
    if let Some((stem, typed)) = name.rsplit_once('.')
        && !ext.is_empty()
        && typed.eq_ignore_ascii_case(ext)
    {
        name = stem.trim_end();
    }
    if name.is_empty() {
        return Err(t("recent.name_empty"));
    }
    if name.contains(NOT_IN_NAMES) || name.chars().any(char::is_control) {
        return Err(t("recent.name_chars"));
    }
    if name.ends_with('.') {
        return Err(t("recent.name_dot"));
    }
    if is_device(name) {
        return Err(tf("recent.name_reserved", &[("name", name)]));
    }
    if name.chars().count() > MAX_NAME {
        return Err(tf("recent.name_long", &[("max", &MAX_NAME.to_string())]));
    }
    Ok(name.to_owned())
}

/// Whether `target` is taken by a file other than `source` (a rename that only changes the
/// case of letters finds the file itself on Windows).
pub(crate) fn taken(target: &Path, source: &Path) -> bool {
    if std::fs::symlink_metadata(target).is_err() {
        return false;
    }
    match (std::fs::canonicalize(target), std::fs::canonicalize(source)) {
        (Ok(a), Ok(b)) => a != b,
        _ => true,
    }
}

fn file_name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// An I/O error's text without the "(os error …)" tail.
fn plain(e: &std::io::Error) -> String {
    let text = e.to_string();
    match text.find(" (os error") {
        Some(i) => text[..i].to_owned(),
        None => text,
    }
}

/// Every file is still there; else the message that one is gone.
fn all_there(files: &[PathBuf]) -> Result<(), String> {
    if files.is_empty() {
        return Err(t("recent.no_file"));
    }
    match files.iter().find(|f| !f.is_file()) {
        Some(f) => Err(tf("recent.missing", &[("name", &file_name_of(f))])),
        None => Ok(()),
    }
}

/// Renames `files` (of one entry) to `name` in their folder, each keeping its extension:
/// one file gets the name itself, several (JPEG pages) `<name>_01`, `_02` … Refuses a name
/// [`check_name`] does not take and names another file has already, before renaming anything;
/// when renaming fails midway the files renamed already get their old names back. Returns the
/// new paths.
pub fn rename(files: &[PathBuf], name: &str) -> Result<Vec<PathBuf>, String> {
    all_there(files)?;
    let ext = |p: &Path| {
        p.extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let stem = check_name(name, &ext(&files[0]))?;
    let stems = numbered_stems(&stem, files.len());
    let targets: Vec<PathBuf> = files
        .iter()
        .zip(&stems)
        .map(|(f, s)| {
            let e = ext(f);
            f.with_file_name(if e.is_empty() {
                s.clone()
            } else {
                format!("{s}.{e}")
            })
        })
        .collect();
    for (from, to) in files.iter().zip(&targets) {
        if to != from && taken(to, from) {
            return Err(tf("recent.exists", &[("name", &file_name_of(to))]));
        }
    }
    let mut done: Vec<(&PathBuf, &PathBuf)> = Vec::new();
    for (from, to) in files.iter().zip(&targets) {
        if to == from {
            continue;
        }
        if let Err(e) = std::fs::rename(from, to) {
            for (f, t) in done.iter().rev() {
                let _ = std::fs::rename(t, f);
            }
            return Err(tf("recent.rename_failed", &[("error", &plain(&e))]));
        }
        done.push((from, to));
    }
    Ok(targets)
}

/// Whether `a` and `b` name the same folder (also when written differently).
pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Moves `from` to `to` (which must not exist): renamed when both are on the same drive, else
/// copied (never over an existing file) and the original removed.
pub(crate) fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    // another drive (or a share)
    copy_and_remove(from, to)
}

/// Copies `from` to `to` (never over an existing file), then removes `from`; when that fails,
/// the copy goes again, so there is never a second copy.
fn copy_and_remove(from: &Path, to: &Path) -> std::io::Result<()> {
    let copied = (|| {
        let mut src = std::fs::File::open(from)?;
        let mut dst = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to)?;
        std::io::copy(&mut src, &mut dst)?;
        dst.sync_all()
    })();
    if let Err(e) = copied {
        if e.kind() != ErrorKind::AlreadyExists {
            let _ = std::fs::remove_file(to);
        }
        return Err(e);
    }
    if let Err(e) = std::fs::remove_file(from) {
        // the original stays: no second copy
        let _ = std::fs::remove_file(to);
        return Err(e);
    }
    Ok(())
}

/// Moves `files` (of one entry) into `folder` under their names; creates the folder if needed.
/// Refuses when they are there already or a file of the same name is, before moving anything;
/// when moving fails midway the files moved already go back. Returns the new paths.
pub fn move_to(files: &[PathBuf], folder: &Path) -> Result<Vec<PathBuf>, String> {
    all_there(files)?;
    if files
        .iter()
        .all(|f| f.parent().is_some_and(|p| same_folder(p, folder)))
    {
        return Err(t("recent.same_folder"));
    }
    let shown = folder.display().to_string();
    let targets: Vec<PathBuf> = files
        .iter()
        .map(|f| folder.join(f.file_name().unwrap_or_default()))
        .collect();
    for (from, to) in files.iter().zip(&targets) {
        if taken(to, from) {
            return Err(tf(
                "recent.exists_in",
                &[("name", &file_name_of(to)), ("folder", &shown)],
            ));
        }
    }
    crate::files::make_folder(folder).map_err(|e| crate::core::save_error(folder, &e))?;
    let mut done: Vec<(&PathBuf, &PathBuf)> = Vec::new();
    for (from, to) in files.iter().zip(&targets) {
        if let Err(e) = move_file(from, to) {
            for (f, t) in done.iter().rev() {
                let _ = move_file(t, f);
            }
            return Err(match e.kind() {
                ErrorKind::PermissionDenied | ErrorKind::NotFound => {
                    crate::core::save_error(folder, &e)
                }
                _ => tf("recent.move_failed", &[("error", &plain(&e))]),
            });
        }
        done.push((from, to));
    }
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("lectoscan-history-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn entry(files: Vec<PathBuf>) -> Entry {
        Entry {
            time: 1_765_000_000,
            title: "Brief".into(),
            profile: "p1".into(),
            profile_name: "Dokument".into(),
            pages: 2,
            files,
            ..Entry::default()
        }
    }

    #[test]
    fn new_entries_come_first_and_the_list_keeps_fifty() {
        let mut h = History::default();
        for n in 0..(MAX_ENTRIES + 7) {
            let mut e = entry(vec![PathBuf::from(format!("/scans/{n}.pdf"))]);
            e.pages = n;
            h.add(e);
        }
        assert_eq!(h.entries().len(), MAX_ENTRIES);
        assert_eq!(h.entries()[0].pages, MAX_ENTRIES + 6, "newest first");
        assert_eq!(h.entries()[MAX_ENTRIES - 1].pages, 7, "the oldest went");
        let ids: std::collections::BTreeSet<u64> = h.entries().iter().map(|e| e.id).collect();
        assert_eq!(ids.len(), MAX_ENTRIES, "ids are unique");
        let first = h.entries()[0].id;
        assert!(h.remove(first));
        assert!(!h.remove(first));
        assert_eq!(h.entries().len(), MAX_ENTRIES - 1);
    }

    #[test]
    fn a_contact_belongs_to_the_document_it_was_written_for_last() {
        let with = |vcard: &str| Entry {
            extras: Some(Extras {
                vcard: Some(vcard.into()),
                ..Extras::default()
            }),
            ..entry(vec!["/scans/a.pdf".into()])
        };
        let mut h = History::default();
        let old = h.add(with("/scans/a.vcf"));
        let other = h.add(with("/scans/b.vcf"));
        // the first contact was deleted, its name used again
        let new = h.add(with("/scans/a.vcf"));
        let vcard = |id| h.get(id).unwrap().extras.clone().unwrap().vcard;
        assert_eq!(vcard(old), None);
        assert_eq!(vcard(other), Some("/scans/b.vcf".into()));
        assert_eq!(vcard(new), Some("/scans/a.vcf".into()));
    }

    #[test]
    fn the_list_survives_a_restart() {
        let dir = tmp("persist");
        let mut h = History::default();
        let a = h.add(entry(vec![dir.join("a.pdf")]));
        let mut sent = entry(Vec::new());
        sent.destination = Destination::Paperless;
        sent.paperless_task = Some("task-0001".into());
        h.add(sent);
        h.save(&dir).unwrap();
        let back = History::load(&dir);
        assert_eq!(back, h);
        assert_eq!(back.get(a).unwrap().files, vec![dir.join("a.pdf")]);
        assert!(!dir.join("history.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_or_odd_list_loads_what_it_can() {
        let dir = tmp("tolerant");
        assert_eq!(History::load(&dir), History::default(), "no file");
        std::fs::write(dir.join("history.json"), "{ not json").unwrap();
        assert_eq!(History::load(&dir), History::default(), "broken file");
        std::fs::write(dir.join("history.json"), "[1, 2]").unwrap();
        assert_eq!(History::load(&dir), History::default(), "no entries list");
        std::fs::write(
            dir.join("history.json"),
            r#"{"version": 9, "entries": [
                {"id": 4, "files": ["/scans/a.pdf"], "pages": 1, "later": "unknown key"},
                "not an entry",
                {"id": "x", "files": ["/scans/b.pdf"]},
                {"id": 4, "files": ["/scans/c.pdf"], "destination": "both"},
                {"files": ["/scans/d.pdf"], "destination": "somewhere new"},
                {"id": 7},
                {"files": [], "paperless_task": "task-1", "destination": "paperless"}
            ]}"#,
        )
        .unwrap();
        let h = History::load(&dir);
        let names: Vec<_> = h
            .entries()
            .iter()
            .map(|e| e.files.first().map(|f| f.display().to_string()))
            .collect();
        assert_eq!(
            names,
            vec![
                Some("/scans/a.pdf".to_owned()),
                Some("/scans/c.pdf".to_owned()),
                None
            ]
        );
        let ids: Vec<u64> = h.entries().iter().map(|e| e.id).collect();
        assert_eq!(ids[0], 4);
        assert_ne!(ids[1], 4, "a second id 4 gets a new one");
        assert_ne!(ids[2], ids[1]);
        assert_eq!(h.entries()[1].destination, Destination::Both);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn more_than_fifty_stored_entries_are_cut_on_loading() {
        let dir = tmp("cut");
        let list: Vec<Value> = (1..=60)
            .map(|n| serde_json::json!({ "id": n, "files": [format!("/s/{n}.pdf")] }))
            .collect();
        std::fs::write(
            dir.join("history.json"),
            serde_json::json!({ "entries": list }).to_string(),
        )
        .unwrap();
        let h = History::load(&dir);
        assert_eq!(h.entries().len(), MAX_ENTRIES);
        assert_eq!(h.entries()[0].id, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_files_are_noticed() {
        let dir = tmp("missing");
        let a = dir.join("a.pdf");
        std::fs::write(&a, b"%PDF-").unwrap();
        let e = entry(vec![a.clone()]);
        assert!(!is_missing(&e));
        let v = view(&e);
        assert_eq!(v.name, "a.pdf");
        assert_eq!(v.folder, dir.display().to_string());
        assert!(!v.missing);
        std::fs::remove_file(&a).unwrap();
        assert!(is_missing(&e));
        assert!(view(&e).missing);
        // one page of several gone is missing too
        let pages = vec![dir.join("p_01.jpg"), dir.join("p_02.jpg")];
        std::fs::write(&pages[0], b"x").unwrap();
        assert!(is_missing(&entry(pages)));
        // sent to Paperless-ngx only: nothing to miss, shown with its title
        let sent = entry(Vec::new());
        assert!(!is_missing(&sent));
        assert_eq!(view(&sent).name, "Brief");
        // renaming or moving a missing file says so
        let err = rename(std::slice::from_ref(&a), "Neu").unwrap_err();
        assert!(err.contains("a.pdf"), "{err}");
        let err = move_to(&[a], &dir.join("other")).unwrap_err();
        assert!(err.contains("a.pdf"), "{err}");
        assert!(rename(&[], "Neu").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_windows_would_refuse_are_refused() {
        assert_eq!(check_name("  Brief  ", "pdf").unwrap(), "Brief");
        assert_eq!(
            check_name("Brief.PDF", "pdf").unwrap(),
            "Brief",
            "extension typed along"
        );
        assert_eq!(
            check_name("Rechnung 03.2026", "pdf").unwrap(),
            "Rechnung 03.2026"
        );
        assert_eq!(check_name("Brief.pdf.jpg", "pdf").unwrap(), "Brief.pdf.jpg");
        for bad in ["", "   ", ".pdf"] {
            assert_eq!(
                check_name(bad, "pdf").unwrap_err(),
                t("recent.name_empty"),
                "{bad:?}"
            );
        }
        for bad in [
            "a/b", "a\\b", "C:Brief", "Wer?", "a*b", "a|b", "\"x\"", "<x>", "a\tb",
        ] {
            assert_eq!(
                check_name(bad, "pdf").unwrap_err(),
                t("recent.name_chars"),
                "{bad:?}"
            );
        }
        assert_eq!(
            check_name("Ende.", "pdf").unwrap_err(),
            t("recent.name_dot")
        );
        for reserved in ["CON", "nul", "Com1", "LPT9", "aux.pdf", "prn.txt", "con .x"] {
            let e = check_name(reserved, "pdf").unwrap_err();
            assert!(
                e.contains(reserved.split('.').next().unwrap().trim()),
                "{e}"
            );
        }
        // only the whole first part counts
        assert!(check_name("Console", "pdf").is_ok());
        assert!(check_name("COM10", "pdf").is_ok());
        assert!(check_name(&"x".repeat(MAX_NAME), "pdf").is_ok());
        assert!(check_name(&"x".repeat(MAX_NAME + 1), "pdf").is_err());
    }

    #[test]
    fn rename_keeps_the_extension_and_never_overwrites() {
        let dir = tmp("rename");
        let a = dir.join("2026-12-01 Scan 1.pdf");
        std::fs::write(&a, b"one").unwrap();
        std::fs::write(dir.join("Belegt.pdf"), b"other").unwrap();
        let new = rename(std::slice::from_ref(&a), "Stromrechnung").unwrap();
        assert_eq!(new, vec![dir.join("Stromrechnung.pdf")]);
        assert!(!a.exists());
        assert_eq!(std::fs::read(&new[0]).unwrap(), b"one");
        // a name another file has: refused, nothing changes
        let err = rename(&new, "Belegt.pdf").unwrap_err();
        assert!(err.contains("Belegt.pdf"), "{err}");
        assert_eq!(std::fs::read(dir.join("Belegt.pdf")).unwrap(), b"other");
        assert!(new[0].exists());
        // illegal and reserved names never reach the disk
        assert!(rename(&new, "a/b").is_err());
        assert!(rename(&new, "NUL").is_err());
        assert!(new[0].exists());
        // the same name again is no conflict, a change of case neither
        assert_eq!(rename(&new, "Stromrechnung").unwrap(), new);
        let cased = rename(&new, "STROMRECHNUNG").unwrap();
        assert_eq!(cased, vec![dir.join("STROMRECHNUNG.pdf")]);
        assert_eq!(std::fs::read(&cased[0]).unwrap(), b"one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn jpeg_pages_are_renamed_together() {
        let dir = tmp("rename-jpeg");
        let pages: Vec<PathBuf> = (1..=3).map(|n| dir.join(format!("Foto {n}.jpg"))).collect();
        for p in &pages {
            std::fs::write(p, b"jpg").unwrap();
        }
        // one page's new name is taken: nothing is renamed
        std::fs::write(dir.join("Urlaub_02.jpg"), b"other").unwrap();
        assert!(rename(&pages, "Urlaub").is_err());
        assert!(pages.iter().all(|p| p.exists()));
        let new = rename(&pages, "Ferien").unwrap();
        let names: Vec<String> = new.iter().map(|p| file_name_of(p)).collect();
        assert_eq!(names, ["Ferien_01.jpg", "Ferien_02.jpg", "Ferien_03.jpg"]);
        assert!(new.iter().all(|p| p.exists()));
        assert!(pages.iter().all(|p| !p.exists()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_move_into_another_folder_without_overwriting() {
        let dir = tmp("move");
        let a = dir.join("Brief.pdf");
        std::fs::write(&a, b"one").unwrap();
        let to = dir.join("Rechnungen").join("2026");
        let moved = move_to(std::slice::from_ref(&a), &to).unwrap();
        assert_eq!(moved, vec![to.join("Brief.pdf")]);
        assert!(!a.exists(), "moved, not copied");
        assert_eq!(std::fs::read(&moved[0]).unwrap(), b"one");
        // into the folder it is in already: refused
        assert_eq!(move_to(&moved, &to).unwrap_err(), t("recent.same_folder"));
        // a file of that name there: refused, both stay
        std::fs::write(&a, b"two").unwrap();
        let err = move_to(std::slice::from_ref(&a), &to).unwrap_err();
        assert!(err.contains("Brief.pdf"), "{err}");
        assert_eq!(std::fs::read(&a).unwrap(), b"two");
        assert_eq!(std::fs::read(&moved[0]).unwrap(), b"one");
        // JPEG pages move together, or none when one is in the way
        let pages: Vec<PathBuf> = (1..=2).map(|n| dir.join(format!("S_0{n}.jpg"))).collect();
        for p in &pages {
            std::fs::write(p, b"jpg").unwrap();
        }
        std::fs::write(to.join("S_02.jpg"), b"other").unwrap();
        assert!(move_to(&pages, &to).is_err());
        assert!(pages.iter().all(|p| p.exists()));
        assert!(!to.join("S_01.jpg").exists());
        std::fs::remove_file(to.join("S_02.jpg")).unwrap();
        let moved = move_to(&pages, &to).unwrap();
        assert!(moved.iter().all(|p| p.exists()));
        assert!(pages.iter().all(|p| !p.exists()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn moving_by_copy_never_overwrites_and_keeps_no_second_copy() {
        // the way across drives, tried directly
        let dir = tmp("copy");
        let a = dir.join("a.pdf");
        let b = dir.join("b.pdf");
        std::fs::write(&a, b"one").unwrap();
        std::fs::write(&b, b"two").unwrap();
        let e = copy_and_remove(&a, &b).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&a).unwrap(), b"one");
        assert_eq!(
            std::fs::read(&b).unwrap(),
            b"two",
            "the other file is untouched"
        );
        let c = dir.join("c.pdf");
        copy_and_remove(&a, &c).unwrap();
        assert!(!a.exists());
        assert_eq!(std::fs::read(&c).unwrap(), b"one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_an_old_entry_leaves_the_newer_document_of_that_name() {
        let d = tmp("reused");
        let (file, copy) = (d.join("Scan 1.pdf"), d.join("copy.pdf"));
        std::fs::write(&file, "new").unwrap();
        std::fs::write(&copy, "old").unwrap();
        let mut h = History::default();
        // moved away by hand, then the name was free for the next scan
        let old = h.add(Entry {
            copies: vec![copy.clone()],
            ..entry(vec![file.clone()])
        });
        let new = h.add(entry(vec![file.clone()]));
        let gone = h.get(old).unwrap();
        assert!(is_missing(gone) && !is_missing(h.get(new).unwrap()));
        let remove = |f: &Path| std::fs::remove_file(f).map_err(|e| e.to_string());
        assert_eq!(delete(gone, remove), Ok(()));
        assert!(file.is_file() && !copy.exists(), "only what is its own");

        // the same for a list an older version wrote, and after renaming onto such a name
        let both = History {
            entries: vec![entry(vec![file.clone()]), entry(vec![file.clone()])],
            ..History::default()
        };
        both.save(&d).unwrap();
        let read = History::load(&d);
        let lost: Vec<bool> = read.entries().iter().map(|e| e.replaced).collect();
        assert_eq!(lost, [false, true]);
        read.save(&d).unwrap();
        assert_eq!(History::load(&d), read, "kept, its raw scans may be left");
        let other = h.add(entry(vec![d.join("b.pdf")]));
        h.set_files(other, vec![file.clone()], Extras::default());
        assert!(h.get(new).unwrap().replaced);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_id_is_never_given_twice() {
        let d = tmp("ids");
        let mut h = History::default();
        let first = h.add(entry(vec![d.join("a.pdf")]));
        h.remove(first);
        h.save(&d).unwrap();
        let mut h = History::load(&d);
        assert!(h.add(entry(vec![d.join("b.pdf")])) > first);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn deleting_takes_the_copies_too_and_nothing_when_a_folder_is_away() {
        let d = std::env::temp_dir().join(format!("lectoscan-delete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("copy")).unwrap();
        let (file, copy) = (d.join("a.pdf"), d.join("copy/a.pdf"));
        std::fs::write(&file, "x").unwrap();
        std::fs::write(&copy, "x").unwrap();
        let remove = |f: &Path| std::fs::remove_file(f).map_err(|e| e.to_string());
        let mut e = Entry {
            files: vec![file.clone()],
            copies: vec![copy.clone(), d.join("nas/a.pdf")],
            ..Entry::default()
        };
        // the NAS is off: its copy would stay
        assert!(delete(&e, remove).unwrap_err().contains("nas"));
        assert!(file.is_file() && copy.is_file());
        e.copies.pop();
        // a file that is open in another program
        let busy = |_: &Path| Err("in use".to_owned());
        assert!(delete(&e, busy).unwrap_err().contains("in use"));
        assert_eq!(delete(&e, remove), Ok(()));
        assert!(!file.exists() && !copy.exists());
        assert_eq!(delete(&e, busy), Ok(()), "gone already");
        let _ = std::fs::remove_dir_all(&d);
    }
}
