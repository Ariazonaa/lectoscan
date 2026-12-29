//! Shared folders the scanner saves to by itself (iX1600, iX2500): a press on its panel scans
//! into the folder while the computer is off. Lectoscan only writes them to the panel, next to
//! its profiles; scans made this way have no text recognition and no names from their content.

use lectoscan_proto::network_folder::{AddressError, NetworkFolder, parse_address};
use lectoscan_proto::users::{PanelProfile, panel_prof_id};
use serde::{Deserialize, Serialize};

use crate::i18n::t;

/// One folder. Its password is in the system's credential store
/// ([`crate::secrets::Kind::ScannerFolder`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScannerFolder {
    /// Stable identifier (survives renaming).
    pub id: String,
    /// Name on the panel.
    pub name: String,
    /// `//server/share/folder`.
    pub address: String,
    /// The account's user name.
    pub user: String,
    /// Resolution: 150, 200, 300 or 600.
    pub dpi: u16,
    /// Colour, otherwise grey.
    pub color: bool,
    /// Both sides, otherwise the front only.
    pub duplex: bool,
    /// Leave blank sides out.
    pub drop_blank: bool,
    /// Turn every page by 180°.
    pub turn: bool,
}

impl Default for ScannerFolder {
    fn default() -> ScannerFolder {
        ScannerFolder {
            id: String::new(),
            name: String::new(),
            address: String::new(),
            user: String::new(),
            dpi: 300,
            color: true,
            duplex: true,
            drop_blank: true,
            turn: false,
        }
    }
}

impl ScannerFolder {
    /// The folder's profile ID on the panel.
    pub fn panel_id(&self, identity_prof_id: &str) -> String {
        panel_prof_id(identity_prof_id, &format!("folder:{}", self.id))
    }

    /// Trims the entries and checks them; the message is for the user.
    pub fn check(&mut self) -> Result<(), String> {
        for s in [&mut self.name, &mut self.address, &mut self.user] {
            *s = s.trim().to_owned();
        }
        if self.name.is_empty() {
            return Err(t("scanfolder.no_name"));
        }
        parse_address(&self.address).map_err(|e| match e {
            AddressError::Form => t("scanfolder.address_form"),
            AddressError::Character => t("scanfolder.address_character"),
        })?;
        if self.user.is_empty() {
            return Err(t("scanfolder.no_user"));
        }
        if ![150, 200, 300, 600].contains(&self.dpi) {
            self.dpi = 300;
        }
        Ok(())
    }

    /// The profile for the panel; `None` when the address cannot be read.
    pub fn panel_profile(&self, identity_prof_id: &str, password: &str) -> Option<PanelProfile> {
        let (server, path) = parse_address(&self.address).ok()?;
        Some(PanelProfile {
            folder: Some(NetworkFolder {
                server,
                path,
                user: self.user.clone(),
                password: password.to_owned(),
                drop_blank: self.drop_blank,
                turn: self.turn,
            }),
            ..PanelProfile::new(
                &self.panel_id(identity_prof_id),
                &self.name,
                self.dpi,
                self.color,
                self.duplex,
            )
        })
    }
}
