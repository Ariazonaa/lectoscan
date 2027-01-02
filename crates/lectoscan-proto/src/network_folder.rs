//! Profiles the scanner carries out alone: it saves the scan to a shared folder (SMB) itself, no
//! computer needed. They stand in the user list next to the ordinary ones, with `prof_type` 3
//! and a `network_folder_info`.
//!
//! The scanner crops and saves; it does not read text, name files after their content or turn
//! pages by what is on them. It logs in to the share while it takes the list and refuses a list
//! with a folder it cannot open (see [`folder_refused`]).

use std::fmt;

use aes::Aes256;
use base64::Engine as _;
use cbc::cipher::{BlockModeEncrypt as _, KeyIvInit as _, block_padding::Pkcs7};
use serde_json::{Value, json};

/// `prof_type` of these profiles.
pub const PROF_TYPE: i64 = 3;

/// The key and IV every scanner of this family expects for the account. They are the same
/// everywhere and publicly known, and the scanner hands its list to anyone on the network: the
/// password is hidden from a glance, not from an attacker.
const KEY: &[u8; 32] = b"bU6XU0idLaIUascD74CS25i1qZfmJENj";
const IV: &[u8; 16] = b"X3t1j8XTG08KDhW8";

/// A shared folder and the account the scanner uses there.
#[derive(Clone, PartialEq, Eq)]
pub struct NetworkFolder {
    /// The server's address, best an IP address: a name has to be one the scanner can look up.
    pub server: String,
    /// Share and folder: `/share/folder`.
    pub path: String,
    /// The account; without a user name the scanner is told not to sign in.
    pub user: String,
    /// Its password.
    pub password: String,
    /// Leave blank sides out.
    pub drop_blank: bool,
    /// Turn every page by 180°: paper put in the way the iX1600 wants it arrives upside down.
    pub turn: bool,
}

impl fmt::Debug for NetworkFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // never the account, nor where it leads
        f.write_str("NetworkFolder")
    }
}

/// Why an address is no shared folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    /// Not `//server/share`.
    #[error("the folder is written as //server/share/folder")]
    Form,
    /// A character no share or folder name may have.
    #[error("the folder contains a character that is not allowed")]
    Character,
}

/// Takes `//server/share/folder` apart; `\\server\share` and `smb://server/share` work too.
/// Gives the server and the path `/share/folder`.
pub fn parse_address(text: &str) -> Result<(String, String), AddressError> {
    let text = text.trim().replace('\\', "/");
    let rest = match text.get(..6) {
        Some(p) if p.eq_ignore_ascii_case("smb://") => &text[6..],
        _ => text.strip_prefix("//").ok_or(AddressError::Form)?,
    };
    if rest
        .chars()
        .any(|c| c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|' | '@'))
    {
        return Err(AddressError::Character);
    }
    let mut parts = rest.split('/').map(str::trim);
    let server = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or(AddressError::Form)?;
    let folders: Vec<&str> = parts.filter(|p| !p.is_empty()).collect();
    if folders.is_empty() || folders.iter().any(|f| matches!(*f, "." | "..")) {
        return Err(AddressError::Form);
    }
    Ok((server.to_owned(), format!("/{}", folders.join("/"))))
}

fn sealed(text: &str) -> String {
    let data = cbc::Encryptor::<Aes256>::new(KEY.into(), IV.into())
        .encrypt_padded_vec::<Pkcs7>(text.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(data)
}

impl NetworkFolder {
    /// `network_folder_info` for the profile of the user `host_id`.
    pub(crate) fn info(&self, host_id: &str) -> Value {
        // an address in numbers goes into both fields
        let ip = if self.server.parse::<std::net::Ipv4Addr>().is_ok() {
            self.server.as_str()
        } else {
            ""
        };
        json!({
            "domain": "",
            "folder_path": self.path,
            "host_id": host_id,
            "ip_address": ip,
            // a number: the scanner refuses true and false
            "isRequestAuth": i32::from(!self.user.is_empty()),
            "password": sealed(&self.password),
            "server_host": self.server,
            "user": sealed(&self.user),
        })
    }

    /// `network_folder_info` in the iX2500's shape (see [`crate::ix2500::folder_profile`]): the
    /// account flag is `isAuthUser` there, the rest as in [`info`](Self::info).
    pub(crate) fn info_ix2500(&self, host_id: &str) -> Value {
        let mut v = self.info(host_id);
        if let Some(m) = v.as_object_mut() {
            let auth = m.remove("isRequestAuth").unwrap_or(json!(0));
            m.insert("isAuthUser".into(), auth);
        }
        v
    }

    /// `scan_info` without resolution, colour and sides.
    pub(crate) fn scan_info(&self) -> Value {
        json!([{
            "blank_page": self.drop_blank,
            "color_mode": "color",
            "color_mode_select": ["auto", "color", "gray", "monochrome"],
            "compress": 3,
            "doc_type": "document",
            // 1 is JPEG
            "file_format": 2,
            "file_format_select": ["jpeg", "pdf"],
            "file_name_rule": {"date_format": 16, "kind": 1, "prefix": "no_title"},
            "long_page": true,
            "paper_handling": "both",
            "paper_handling_select": ["both", "single"],
            "paper_size": 0,
            "reduce_bleed_through": 2,
            "resolution": "superfine",
            "resolution_select": ["auto", "normal", "fine", "superfine", "excellent"],
            "rotate": if self.turn { 4 } else { 0 },
            "scan_mode": 1,
            "service_name": "",
        }])
    }

    /// Whether the scanner's `profile` saves to this folder with this account and these settings.
    /// The scanner leaves `ip_address` and `isRequestAuth` out when it shows its list.
    pub fn is_in(&self, profile: &Value) -> bool {
        self.differs(profile).is_empty()
    }

    /// The names of the settings the scanner's `profile` has otherwise (see
    /// [`is_in`](Self::is_in)), for the log: never what they hold.
    pub fn differs(&self, profile: &Value) -> Vec<&'static str> {
        let (have, want) = (&profile["network_folder_info"], self.info(""));
        let (have_scan, want_scan) = (&profile["scan_info"][0], &self.scan_info()[0]);
        let account = ["server_host", "folder_path", "user", "password"]
            .into_iter()
            .filter(|k| have[k] != want[k]);
        let scan = ["blank_page", "rotate"]
            .into_iter()
            .filter(|k| have_scan[k] != want_scan[k]);
        account.chain(scan).collect()
    }
}

/// Whether the scanner saves with `profile` by itself.
pub fn is_network_folder(profile: &Value) -> bool {
    profile["prof_type"].as_i64() == Some(PROF_TYPE)
}

/// Whether the scanner refused a list with this code because it could not open a shared folder:
/// wrong address, account or password.
pub fn folder_refused(code: u32) -> bool {
    matches!(code >> 16, 0x0101 | 0x0106)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_account_is_sealed_the_way_the_scanner_reads_it() {
        // printf 'scanner' | openssl enc -aes-256-cbc -K <key> -iv <iv> -base64
        assert_eq!(sealed("scanner"), "IMzjtvi7Wq15ZHxj2Zz61w==");
        // a whole block gets a block of padding
        assert_eq!(
            sealed("sixteen letters!"),
            "9EVKH+gcwbJqVLrmLnKaSy4C9BYR5zGxc6hPiFYPs04="
        );
        assert_eq!(sealed("Käse 7"), "CzRFusvD2UfAD0tn2riNtg==");
    }

    #[test]
    fn addresses_in_every_spelling() {
        let ok = |t: &str| parse_address(t).unwrap();
        let want = ("192.0.2.10".to_owned(), "/scans/post".to_owned());
        for t in [
            "//192.0.2.10/scans/post",
            r"\\192.0.2.10\scans\post\",
            "smb://192.0.2.10/scans/post/",
            " SMB://192.0.2.10//scans/post ",
        ] {
            assert_eq!(ok(t), want, "{t}");
        }
        assert_eq!(ok("//nas/Meine Scans").1, "/Meine Scans");
        for t in [
            "",
            "nas",
            "/scans",
            "//nas",
            "//nas/",
            "///scans",
            "//nas/a/../b",
        ] {
            assert_eq!(parse_address(t), Err(AddressError::Form), "{t}");
        }
        for t in ["//me:secret@nas/scans", "//nas/a?b", "//nas/a\nb"] {
            assert_eq!(parse_address(t), Err(AddressError::Character), "{t:?}");
        }
    }

    #[test]
    fn debug_output_names_no_account() {
        let f = NetworkFolder {
            server: "nas".into(),
            path: "/scans".into(),
            user: "scanner".into(),
            password: "secret".into(),
            drop_blank: true,
            turn: true,
        };
        assert_eq!(format!("{f:?}"), "NetworkFolder");
    }

    #[test]
    fn only_share_errors_count_as_such() {
        assert!(folder_refused(0x0101_0000) && folder_refused(0x0106_0001));
        assert!(!folder_refused(0xffff_ffff) && !folder_refused(0));
    }
}
