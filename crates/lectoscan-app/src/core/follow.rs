//! What belongs to a recently saved document follows when it is renamed or moved: its line in
//! the receipts list and its contact (see [`crate::extract`]).
//!
//! The line stays in the list it was written into, also when the document moves to another
//! folder: it then names the file with its path. The contact lies next to the document and goes
//! along. What cannot follow now (the list is open in Excel, read-only or on a drive that is
//! away) never stops the document; it is tried again the next time the document is renamed or
//! moved, the line also before the next receipt goes into that list.

use std::path::Path;

use super::Core;
use crate::extract;
use crate::history::{Entry, Extras};
use crate::i18n::tf;

/// What to note about the document before its files get other names. One saved before Lectoscan
/// kept [`Extras`] is looked up once, by its name.
pub(super) fn extras_of(e: &Entry) -> Extras {
    if let Some(extras) = &e.extras {
        return extras.clone();
    }
    let Some(file) = e.files.first() else {
        return Extras::default();
    };
    let list = extract::find_list(file);
    Extras {
        row: list
            .as_deref()
            .map(|l| extract::list_name(l, file))
            .unwrap_or_default(),
        list,
        vcard: extract::find_vcard(file),
    }
}

/// The list's name for the document now, when its line may still have another one.
fn waiting(e: &Entry, list: &Path) -> Option<(String, String)> {
    let x = e.extras.as_ref()?;
    if x.list.as_deref() != Some(list) {
        return None;
    }
    let now = extract::list_name(list, e.files.first()?);
    (x.row != now).then(|| (x.row.clone(), now))
}

impl Core {
    /// Brings the lines of `list` up to date for every document renamed or moved since. Only
    /// while holding `receipts_lock`. When it fails, gives the names still waiting too.
    pub(super) fn update_list(&self, list: &Path) -> Result<(), (Vec<String>, std::io::Error)> {
        // the oldest first: of two documents that had the same name, the line is the older one's
        let (ids, names): (Vec<u64>, Vec<(String, String)>) = self
            .recent_entries()
            .iter()
            .rev()
            .filter_map(|e| waiting(e, list).map(|names| (e.id, names)))
            .unzip();
        if ids.is_empty() {
            return Ok(());
        }
        if let Err(e) = extract::rename_rows(list, &names) {
            self.log.warn(format!(
                "receipt: the list could not follow a renamed document: {e}"
            ));
            return Err((names.into_iter().map(|(from, _)| from).collect(), e));
        }
        self.store_history(|h| {
            for (id, (_, now)) in ids.iter().zip(names) {
                h.change_extras(*id, |x| x.row = now);
            }
        });
        Ok(())
    }

    /// The document `id` has its new files already: its line and its contact follow. Returns
    /// what could not, in the user's language.
    pub(super) fn follow(&self, id: u64) -> Option<String> {
        let e = self.recent_entry(id)?;
        let (file, extras) = (e.files.first()?, e.extras.as_ref()?);
        let shown = |p: &Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let mut notes = Vec::new();
        if let Some(list) = &extras.list {
            let _one_at_a_time = self.receipts_lock.lock().unwrap_or_else(|p| p.into_inner());
            if waiting(&e, list).is_some() && self.update_list(list).is_err() {
                notes.push(tf("recent.list_kept", &[("file", &shown(list))]));
            }
        }
        if let Some(old) = &extras.vcard {
            match extract::follow_vcard(old, file) {
                Ok(new) if new.as_ref() == Some(old) => {}
                Ok(new) => self.store_history(|h| h.change_extras(id, |x| x.vcard = new)),
                Err(e) => {
                    self.log.warn(format!(
                        "business card: the contact could not follow its document: {e}"
                    ));
                    notes.push(tf("recent.contact_kept", &[("file", &shown(old))]));
                }
            }
        }
        (!notes.is_empty()).then(|| notes.join(" "))
    }
}
