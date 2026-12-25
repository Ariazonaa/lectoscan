//! The shared folders the scanner saves to by itself: storing them and adding them to what the
//! panel shows (see [`crate::scanner_folders`]).

use std::time::Instant;

use lectoscan_proto::network_folder::parse_address;
use lectoscan_proto::users::PanelProfile;
use serde::Serialize;

use super::{Core, diag, panel};
use crate::i18n::{t, tf};
use crate::profiles::new_id;
use crate::scanner_folders::ScannerFolder;
use crate::secrets::Kind;
use crate::settings::Settings;

/// The folders as the settings show them.
#[derive(Debug, Clone, Serialize)]
pub struct ScannerFolders {
    /// The connected scanner can save by itself.
    pub supported: bool,
    /// The folders.
    pub folders: Vec<FolderView>,
    /// Why the scanner did not take them the last time, in the user's language.
    pub error: Option<String>,
}

/// One folder with what the settings need to know besides it.
#[derive(Debug, Clone, Serialize)]
pub struct FolderView {
    /// The folder as stored.
    #[serde(flatten)]
    pub folder: ScannerFolder,
    /// A password is stored; without one the panel does not get the folder.
    pub has_password: bool,
    /// The panel shows it as it is here.
    pub on_panel: bool,
}

impl Core {
    /// What the panel should show with the settings `s`: the profiles, then the shared folders
    /// that have a password, on a scanner that can save by itself.
    pub(super) fn wanted_on_panel(&self, s: &Settings, ident: &str) -> Vec<PanelProfile> {
        let mut all = panel::wanted(s, ident);
        if !self.model().is_some_and(|m| m.network_folder) {
            return all;
        }
        for f in &s.scanner_folders {
            match self.secrets.get(Kind::ScannerFolder, &f.id) {
                Ok(Some(password)) => {
                    self.protect_scanner_folder(f, &password);
                    all.extend(f.panel_profile(ident, &password));
                }
                Ok(None) => {}
                Err(e) => self.log.warn(format!(
                    "a network folder's password not read from the credential store: {e}"
                )),
            }
        }
        all
    }

    /// Keeps the account and the address out of the log, should they ever reach it.
    fn protect_scanner_folder(&self, f: &ScannerFolder, password: &str) {
        self.log.protect(diag::Secret::Id, password);
        self.log.protect(diag::Secret::Id, &f.user);
        if let Ok((server, path)) = parse_address(&f.address) {
            self.log.protect(diag::Secret::Pc, &server);
            self.log.protect(diag::Secret::Id, &path);
        }
    }

    /// The folders for the settings.
    pub fn scanner_folders(&self) -> ScannerFolders {
        let ident = self.identity_prof_id();
        let state = self.panel_state();
        let shown = |f: &ScannerFolder| {
            let (Some(ident), Some(list)) = (&ident, &state.shown) else {
                return false;
            };
            let id = f.panel_id(ident);
            state.changed.is_none() && list.iter().any(|p| p.prof_id == id)
        };
        ScannerFolders {
            supported: self.model().is_some_and(|m| m.network_folder),
            folders: self
                .settings()
                .scanner_folders
                .into_iter()
                .map(|f| FolderView {
                    has_password: matches!(
                        self.secrets.get(Kind::ScannerFolder, &f.id),
                        Ok(Some(_))
                    ),
                    on_panel: shown(&f),
                    folder: f,
                })
                .collect(),
            error: state.folder_error.clone(),
        }
    }

    /// Adds the folder, or replaces the one with its id. `password` empty or `None` keeps the
    /// stored one. The panel gets it soon (see [`sync_panel`](Self::sync_panel)).
    pub fn save_scanner_folder(
        &self,
        mut f: ScannerFolder,
        password: Option<&str>,
    ) -> Result<ScannerFolders, String> {
        f.check()?;
        let mut s = self.settings();
        let place = s.scanner_folders.iter().position(|o| o.id == f.id);
        if place.is_none() {
            f.id = new_id();
        }
        let store = |e: String| tf("error.password_store", &[("error", &e)]);
        let password = password.filter(|p| !p.is_empty());
        match password {
            Some(p) => {
                self.protect_scanner_folder(&f, p);
                self.secrets
                    .set(Kind::ScannerFolder, &f.id, p)
                    .map_err(store)?;
            }
            None => {
                let stored = self.secrets.get(Kind::ScannerFolder, &f.id);
                if stored.map_err(store)?.is_none() {
                    return Err(t("scanfolder.no_password"));
                }
            }
        }
        match place {
            Some(i) => {
                let old = &s.scanner_folders[i];
                let same = password.is_none() && (&old.address, &old.user) == (&f.address, &f.user);
                f.account = old.account.wrapping_add(u32::from(!same));
                s.scanner_folders[i] = f;
            }
            None => s.scanner_folders.push(f),
        }
        self.set_settings(s)?;
        self.panel_changed();
        Ok(self.scanner_folders())
    }

    /// Removes the folder and its password; the panel follows soon.
    pub fn delete_scanner_folder(&self, id: &str) -> Result<ScannerFolders, String> {
        let mut s = self.settings();
        s.scanner_folders.retain(|f| f.id != id);
        self.set_settings(s)?;
        if let Err(e) = self.secrets.delete(Kind::ScannerFolder, id) {
            self.log.warn(format!(
                "removing a network folder's password from the credential store: {e}"
            ));
        }
        self.panel_changed();
        Ok(self.scanner_folders())
    }

    /// Has the panel written again, also after a failure with the same profiles: a new password
    /// changes no setting, and a server that was off may be back.
    fn panel_changed(&self) {
        let mut p = self.panel_state();
        p.changed = Some(Instant::now());
        p.failed = None;
        p.folder_error = None;
    }
}
