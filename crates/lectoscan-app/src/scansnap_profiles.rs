//! Reading ScanSnap Home's scan profiles and turning them into Lectoscan profiles.
//!
//! ScanSnap Home keeps all profiles in `%APPDATA%\PFU\ScanSnap Home\Managed\Profiles\PfuSsHome.xml`
//! and the root folder for relative save folders in the registry
//! (`HKCU\Software\PFU\ScanSnap Home\Config`, value `HomeFolder`). Both are only read, never
//! written. The format and the meaning of each key are described in
//! `docs/scansnap-home-profiles.md`. What cannot be taken over as is comes back as a [`Note`] per
//! profile, which the user interface turns into text in the user's language.

use std::path::{Path, PathBuf};

use roxmltree::{Document, Node};
use serde::Serialize;

use crate::profiles::{
    ColorMode, DEFAULT_PANEL_ICON, FileSize, Format, Profile, UseFor, new_id, usable_panel_icon,
};

/// One ScanSnap Home profile as a Lectoscan profile, with what could not be taken over as is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Imported {
    pub profile: Profile,
    pub notes: Vec<Note>,
}

/// What differs from ScanSnap Home (the UI turns these into text in the user's language).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Note {
    /// The profile has no name in ScanSnap Home; the name is left empty.
    MissingName,
    /// Colour mode code 2 was taken as grey (the code was never seen, so this is a guess).
    GrayUnverified,
    /// Colour mode code 3 was taken as black and white (never seen, so a guess).
    BlackWhiteUnverified,
    /// An unknown colour mode code; the profile scans in colour.
    UnknownColorMode { code: String },
    /// ScanSnap Home picks the resolution itself; the profile uses 300 dpi.
    AutoResolution,
    /// A resolution Lectoscan does not offer, rounded up to the next of 150, 200, 300 and 600 dpi.
    ResolutionRounded { from: u32, to: u16 },
    /// Reading cards or receipts (`doc_type` is `card` or `receipt`) is not available; the
    /// profile scans plain pages.
    CardOrReceipt { doc_type: String },
    /// The profile saves somewhere other than a folder (a cloud service or similar); the folder is
    /// Lectoscan's default folder.
    DestinationNotFolder,
    /// The save folder is relative to ScanSnap Home's home folder, which was not found; it is
    /// placed below Lectoscan's default folder.
    HomeFolderUnknown,
    /// ScanSnap Home's automatic file name (date plus a title read from the page) is replaced by a
    /// pattern with the date, the profile name and a number.
    AutomaticFileName,
    /// The profile's own file name rule was rebuilt approximately (the order of its parts in
    /// ScanSnap Home is not verified).
    FileNameApproximate,
    /// An unknown file type code; the profile saves PDF.
    UnknownFormat { code: String },
}

/// Why the profiles could not be read.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    /// Not Windows, or ScanSnap Home's profile file does not exist.
    #[error("ScanSnap Home profiles not found")]
    NotInstalled,
    /// The profile file exists but could not be read.
    #[error("could not read {}: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The profile file is not well-formed XML.
    #[error("the profile file is not valid XML: {0}")]
    Xml(#[from] roxmltree::Error),
    /// Well-formed XML, but not a ScanSnap Home profile file.
    #[error("not a ScanSnap Home profile file (root element <{0}>)")]
    NotProfileFile(String),
}

/// The profiles in `xml` (the text of `PfuSsHome.xml`, with or without its byte order mark), in
/// the scanner panel's order where the file lists one; profiles not listed there follow in file
/// order. `home_folder` is ScanSnap Home's root for relative save folders, if known.
pub fn parse(xml: &str, home_folder: Option<&Path>) -> Result<Vec<Imported>, ImportError> {
    let doc = Document::parse(xml.strip_prefix('\u{feff}').unwrap_or(xml))?;
    let root = doc.root_element();
    if root.tag_name().name() != "ProfileRoot" {
        return Err(ImportError::NotProfileFile(
            root.tag_name().name().to_owned(),
        ));
    }
    let profiles: Vec<Node> = child(root, "Profiles")
        .map(|p| children(p, "Profile").collect())
        .unwrap_or_default();

    // Panel order: each device lists its profiles as `<Profile>` entries, the profile id followed
    // by one more character (seen: `1`). Entries that match no profile are skipped.
    let ids: Vec<String> = profiles
        .iter()
        .map(|p| text(*p, "ProfileID").unwrap_or("").to_ascii_lowercase())
        .collect();
    let mut order: Vec<usize> = Vec::new();
    let devices = child(root, "Devices")
        .into_iter()
        .flat_map(|d| children(d, "Device"));
    for list in devices.filter_map(|d| child(d, "Profiles")) {
        for entry in children(list, "Profile") {
            let entry = entry.text().unwrap_or("").trim().to_ascii_lowercase();
            let found = ids
                .iter()
                .position(|id| !id.is_empty() && entry.starts_with(id.as_str()));
            if let Some(i) = found.filter(|i| !order.contains(i)) {
                order.push(i);
            }
        }
    }
    order.extend(
        (0..profiles.len())
            .filter(|i| !order.contains(i))
            .collect::<Vec<_>>(),
    );

    Ok(order
        .into_iter()
        .map(|i| convert(profiles[i], home_folder))
        .collect())
}

/// One `<Profile>` element as a Lectoscan profile.
fn convert(node: Node, home_folder: Option<&Path>) -> Imported {
    let mut notes = Vec::new();
    let mut p = Profile {
        id: new_id(),
        crop: true,
        ..Profile::default()
    };
    let config = child(node, "Config");
    let setting = |tag: &str| config.and_then(|c| text(c, tag));
    let flag = |tag: &str| match setting(tag) {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    };

    match text(node, "ProfileName") {
        Some(name) if !name.is_empty() => p.name = name.to_owned(),
        _ => notes.push(Note::MissingName),
    }

    // the icon on the panel: the same number as `icon_id` in the scanner's list
    p.panel_icon = text(node, "ProfileIcon")
        .and_then(|i| i.parse::<u16>().ok())
        .map_or(DEFAULT_PANEL_ICON, usable_panel_icon);

    if let Some(dest) = child(node, "Destination") {
        let kind = text(dest, "Type");
        let folder = text(dest, "Folder").filter(|f| !f.is_empty());
        if kind.is_some_and(|k| k != "0") {
            notes.push(Note::DestinationNotFolder);
        } else if let Some(folder) = folder {
            p.folder = if is_absolute(folder) {
                PathBuf::from(folder)
            } else if let Some(home) = home_folder {
                home.join(folder)
            } else {
                notes.push(Note::HomeFolderUnknown);
                p.folder.join(folder)
            };
        }
    }

    match setting("TypFN") {
        None => {}
        Some("1") => {
            let mut parts: Vec<&str> = Vec::new();
            if let Some(custom) = setting("TypFNCustom").filter(|c| !c.is_empty()) {
                parts.push(custom);
            }
            for (tag, placeholder) in [
                ("TypFNUseDate", "{datum}"),
                ("TypFNUseTime", "{zeit}"),
                ("TypFNUseFileCounter", "{nr}"),
            ] {
                if flag(tag) == Some(true) {
                    parts.push(placeholder);
                }
            }
            if !parts.is_empty() {
                p.name_pattern = parts.join("_");
            }
            notes.push(Note::FileNameApproximate);
        }
        // 0 is the automatic name; an unknown code is not taken over either
        Some(_) => {
            if !p.name.is_empty() {
                p.name_pattern = format!("{{datum}} {} {{nr}}", p.name);
            }
            notes.push(Note::AutomaticFileName);
        }
    }

    if let Some(reso) = setting("Reso").and_then(|r| r.parse::<u32>().ok()) {
        match reso {
            0 => {
                p.dpi = 300;
                notes.push(Note::AutoResolution);
            }
            150 | 200 | 300 | 600 => p.dpi = reso as u16,
            _ => {
                let to = nearest_dpi(reso);
                p.dpi = to;
                notes.push(Note::ResolutionRounded { from: reso, to });
            }
        }
    }

    match setting("ColMode") {
        None => {}
        Some("1") => p.color = ColorMode::Color,
        // ScanSnap Home's automatic colour: Lectoscan decides per page as well
        Some("0") => p.color = ColorMode::Auto,
        Some("2") => {
            p.color = ColorMode::Gray;
            notes.push(Note::GrayUnverified);
        }
        Some("3") => {
            p.color = ColorMode::BlackWhite;
            notes.push(Note::BlackWhiteUnverified);
        }
        Some(code) => {
            p.color = ColorMode::Color;
            notes.push(Note::UnknownColorMode {
                code: code.to_owned(),
            });
        }
    }

    match setting("ScanBtnSet") {
        Some("0") => p.duplex = true,
        Some("1") => p.duplex = false,
        _ => {}
    }

    match setting("Format") {
        None => {}
        Some("0") => p.format = Format::Pdf,
        Some("1") => p.format = Format::Jpeg,
        Some(code) => {
            p.format = Format::Pdf;
            notes.push(Note::UnknownFormat {
                code: code.to_owned(),
            });
        }
    }

    if let Some(q) = setting("Qtbl").and_then(|q| q.parse::<u8>().ok()) {
        p.file_size = file_size(q);
    }

    if let Some(v) = flag("Searchable") {
        p.ocr = v;
    }
    if let Some(v) = flag("BlnkSkip") {
        p.drop_blank = v;
    }
    if let Some(v) = flag("Rotate") {
        p.auto_rotate = v;
    }

    // the document type: the word in <Config>, else the code next to it (2 card, 3 receipt)
    let doc_type = match setting("DocType") {
        Some(word) => word.to_ascii_lowercase(),
        None => match text(node, "DocType") {
            Some("2") => "card".to_owned(),
            Some("3") => "receipt".to_owned(),
            _ => String::new(),
        },
    };
    p.use_for = Some(imported_use(&doc_type, &p.name, p.panel_icon));
    if doc_type == "card" || doc_type == "receipt" {
        notes.push(Note::CardOrReceipt { doc_type });
    }

    Imported { profile: p, notes }
}

/// The file size for ScanSnap Home's `Qtbl`, which looks like the JPEG quality of its
/// compression level (seen: 67 in its document profiles, at the default level 3; 95 in its photo,
/// card and receipt profiles): the level around it.
fn file_size(qtbl: u8) -> FileSize {
    match qtbl {
        90.. => FileSize::Highest,
        75..=89 => FileSize::High,
        60..=74 => FileSize::Normal,
        45..=59 => FileSize::Small,
        _ => FileSize::Smallest,
    }
}

/// What an imported profile is for (see [`UseFor`]): by ScanSnap Home's document type, else by
/// a name that says it (Visitenkarten, Quittungen, Fotoalbum …), else by its panel icon.
fn imported_use(doc_type: &str, name: &str, icon: u16) -> UseFor {
    match doc_type {
        "card" => return UseFor::Cards,
        "receipt" => return UseFor::Receipts,
        "photo" => return UseFor::Photos,
        _ => {}
    }
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if has(&["visitenkarte", "business card", "card"]) {
        UseFor::Cards
    } else if has(&["quittung", "beleg", "kassenbon", "receipt"]) {
        UseFor::Receipts
    } else if has(&["foto", "photo", "bilder"]) {
        UseFor::Photos
    } else {
        UseFor::from_icon(icon)
    }
}

/// The next resolution Lectoscan offers at or above `dpi` (never less sharp than in ScanSnap
/// Home), at most 600.
fn nearest_dpi(dpi: u32) -> u16 {
    [150u16, 200, 300, 600]
        .into_iter()
        .find(|&d| u32::from(d) >= dpi)
        .unwrap_or(600)
}

/// Whether a folder from the profile file is absolute: a drive (`D:\`), a network path
/// (`\\server`) or a root path. Checked by hand so the result does not depend on the system the
/// code runs on.
fn is_absolute(folder: &str) -> bool {
    let b = folder.as_bytes();
    folder.starts_with('\\')
        || folder.starts_with('/')
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'))
}

/// The first child element of `node` called `tag`.
fn child<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    children(node, tag).next()
}

/// All child elements of `node` called `tag`.
fn children<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children()
        .filter(move |n| n.is_element() && n.tag_name().name() == tag)
}

/// The trimmed text of the child element `tag`; `None` if there is no such element.
fn text<'a>(node: Node<'a, '_>, tag: &str) -> Option<&'a str> {
    child(node, tag).map(|n| n.text().unwrap_or("").trim())
}

/// The profiles of the ScanSnap Home installed for this Windows user, read without changing
/// anything (ScanSnap Home may be running).
pub fn read_installed() -> Result<Vec<Imported>, ImportError> {
    #[cfg(windows)]
    {
        let path = installed::profile_file().ok_or(ImportError::NotInstalled)?;
        let xml = installed::read_shared(&path)?;
        parse(&xml, installed::home_folder().as_deref())
    }
    #[cfg(not(windows))]
    Err(ImportError::NotInstalled)
}

#[cfg(windows)]
mod installed {
    use std::ffi::OsString;
    use std::io::Read;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};

    use super::ImportError;

    /// `%APPDATA%\PFU\ScanSnap Home\Managed\Profiles\PfuSsHome.xml`, if it exists. Only this file
    /// is read; the `Configs` folder next to `Managed` holds account data and is never touched.
    pub(super) fn profile_file() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(dirs::config_dir)?;
        let path = base
            .join("PFU")
            .join("ScanSnap Home")
            .join("Managed")
            .join("Profiles")
            .join("PfuSsHome.xml");
        path.is_file().then_some(path)
    }

    /// The file's text, opened for reading only and sharing read, write and delete, so a running
    /// ScanSnap Home is not disturbed.
    pub(super) fn read_shared(path: &Path) -> Result<String, ImportError> {
        // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
        const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
        let err = |source| ImportError::Read {
            path: path.to_owned(),
            source,
        };
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(SHARE_ALL)
            .open(path)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => ImportError::NotInstalled,
                _ => err(e),
            })?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(err)?;
        String::from_utf8(bytes)
            .map_err(|e| err(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
    }

    /// ScanSnap Home's root for relative save folders:
    /// `HKCU\Software\PFU\ScanSnap Home\Config`, value `HomeFolder`. Read only.
    pub(super) fn home_folder() -> Option<PathBuf> {
        let wide = |s: &str| -> Vec<u16> {
            std::ffi::OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let key = wide(r"Software\PFU\ScanSnap Home\Config");
        let value = wide("HomeFolder");
        let mut size: u32 = 0;
        // SAFETY: the strings are NUL-terminated UTF-16; with no buffer the call only reports the
        // needed size in bytes into `size`.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if status != 0 || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let mut size = u32::try_from(buf.len() * 2).ok()?;
        // SAFETY: `buf` holds `size` bytes; the call writes at most that many and updates `size`.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != 0 {
            return None;
        }
        buf.truncate(size as usize / 2);
        while buf.last() == Some(&0) {
            buf.pop();
        }
        let folder = PathBuf::from(OsString::from_wide(&buf));
        (!folder.as_os_str().is_empty()).then_some(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One setting element as ScanSnap Home writes it (with the attributes it always carries).
    fn el(tag: &str, value: &str) -> String {
        format!(r#"<{tag} RESTRCTION="0" SET="0">{value}</{tag}>"#)
    }

    /// A profile with the given id and name, a `<Config>` with `config` and any other raw XML.
    fn profile(id: &str, name: &str, config: &[(&str, &str)], other: &str) -> String {
        let config: String = config.iter().map(|(k, v)| el(k, v)).collect();
        format!(
            "<Profile><ProfileID>{id}</ProfileID>{}<UserName>TEST-PC</UserName>{other}\
             <Config>{config}</Config></Profile>",
            el("ProfileName", name)
        )
    }

    fn destination(kind: &str, folder: &str) -> String {
        format!(
            "<Destination>{}{}{}</Destination>",
            el("Type", kind),
            el("Folder", folder),
            el("RegisterToHome", "1")
        )
    }

    /// A whole file with `profiles` and an optional panel order (raw entries of the device list).
    fn file(profiles: &[String], panel: Option<&[&str]>) -> String {
        let devices = panel.map_or(String::new(), |ids| {
            let entries: String = ids
                .iter()
                .map(|id| format!("<Profile>{id}</Profile>"))
                .collect();
            format!(
                "<Devices><Device><DeviceName>iX1600</DeviceName><Profiles>\
                 <Selected>{}</Selected>{entries}</Profiles></Device>\
                 <ProfileSynchronizeMode>0</ProfileSynchronizeMode></Devices>",
                ids.first().map_or("", |s| &s[..s.len().min(32)])
            )
        });
        format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<ProfileRoot>\
             <XMLConfigMajorVersion>1</XMLConfigMajorVersion><Modify>0</Modify>\
             <Profiles>{}</Profiles>{devices}</ProfileRoot>",
            profiles.concat()
        )
    }

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const C: &str = "cccccccccccccccccccccccccccccccc";

    /// The single profile of a file with one profile built from `config` and `other`.
    fn one(config: &[(&str, &str)], other: &str, home: Option<&Path>) -> Imported {
        let mut list = parse(&file(&[profile(A, "Test", config, other)], None), home).unwrap();
        assert_eq!(list.len(), 1);
        list.remove(0)
    }

    fn default_folder() -> PathBuf {
        Profile::default().folder
    }

    fn names(list: &[Imported]) -> Vec<&str> {
        list.iter().map(|i| i.profile.name.as_str()).collect()
    }

    #[test]
    fn the_byte_order_mark_is_accepted() {
        let xml = file(&[profile(A, "Dokumente", &[], "")], None);
        assert!(xml.starts_with('\u{feff}'));
        let list = parse(&xml, None).unwrap();
        assert_eq!(names(&list), ["Dokumente"]);
        // and without it
        let list = parse(xml.trim_start_matches('\u{feff}'), None).unwrap();
        assert_eq!(names(&list), ["Dokumente"]);
    }

    #[test]
    fn without_a_panel_order_the_file_order_is_kept() {
        let xml = file(
            &[
                profile(A, "Eins", &[], ""),
                profile(B, "Zwei", &[], ""),
                profile(C, "Drei", &[], ""),
            ],
            None,
        );
        assert_eq!(names(&parse(&xml, None).unwrap()), ["Eins", "Zwei", "Drei"]);
    }

    #[test]
    fn the_panel_order_wins_and_unlisted_profiles_follow_in_file_order() {
        // the device list holds each id plus one more digit; an unknown id is skipped
        let c1 = format!("{C}1");
        let a1 = format!("{A}1");
        let unknown = format!("{}1", "d".repeat(32));
        let xml = file(
            &[
                profile(A, "Eins", &[], ""),
                profile(B, "Zwei", &[], ""),
                profile(C, "Drei", &[], ""),
            ],
            Some(&[&c1, &unknown, &a1]),
        );
        assert_eq!(names(&parse(&xml, None).unwrap()), ["Drei", "Eins", "Zwei"]);
    }

    #[test]
    fn a_relative_folder_goes_below_the_home_folder() {
        let home = PathBuf::from("ScanSnapHome");
        let i = one(&[], &destination("0", "Briefe"), Some(&home));
        assert_eq!(i.profile.folder, home.join("Briefe"));
        assert!(!i.notes.contains(&Note::HomeFolderUnknown));
    }

    #[test]
    fn an_absolute_folder_is_kept_with_or_without_home_folder() {
        let home = PathBuf::from("ScanSnapHome");
        for folder in [r"D:\Archiv\Briefe", r"\\nas\scans\post", "/srv/scans"] {
            for h in [None, Some(home.as_path())] {
                let i = one(&[], &destination("0", folder), h);
                assert_eq!(i.profile.folder, PathBuf::from(folder));
                assert!(i.notes.is_empty(), "{folder}: {:?}", i.notes);
            }
        }
    }

    #[test]
    fn a_relative_folder_without_home_folder_goes_below_the_default_folder() {
        let i = one(&[], &destination("0", "Briefe"), None);
        assert_eq!(i.profile.folder, default_folder().join("Briefe"));
        assert_eq!(i.notes, [Note::HomeFolderUnknown]);
    }

    #[test]
    fn a_destination_other_than_a_folder_keeps_the_default_folder() {
        let home = PathBuf::from("ScanSnapHome");
        let i = one(&[], &destination("3", "Briefe"), Some(&home));
        assert_eq!(i.profile.folder, default_folder());
        assert_eq!(i.notes, [Note::DestinationNotFolder]);
    }

    #[test]
    fn the_automatic_file_name_becomes_a_pattern_with_the_profile_name() {
        let i = one(&[("TypFN", "0"), ("TypFNUseFileCounter", "1")], "", None);
        assert_eq!(i.profile.name_pattern, "{datum} Test {nr}");
        assert_eq!(i.notes, [Note::AutomaticFileName]);
    }

    #[test]
    fn an_own_file_name_rule_is_rebuilt_approximately() {
        let rule = |date: &str, time: &str, counter: &str| {
            one(
                &[
                    ("TypFN", "1"),
                    ("TypFNCustom", "Rechnung"),
                    ("TypFNUseDate", date),
                    ("TypFNDateFormat", "6"),
                    ("TypFNUseTime", time),
                    ("TypFNFileCounterDigits", "3"),
                    ("TypFNUseFileCounter", counter),
                ],
                "",
                None,
            )
        };
        let i = rule("1", "0", "1");
        assert_eq!(i.profile.name_pattern, "Rechnung_{datum}_{nr}");
        assert_eq!(i.notes, [Note::FileNameApproximate]);
        assert_eq!(
            rule("1", "1", "1").profile.name_pattern,
            "Rechnung_{datum}_{zeit}_{nr}"
        );
        assert_eq!(rule("0", "0", "0").profile.name_pattern, "Rechnung");
    }

    #[test]
    fn an_own_file_name_rule_without_parts_keeps_the_default_pattern() {
        let i = one(&[("TypFN", "1"), ("TypFNCustom", "  ")], "", None);
        assert_eq!(i.profile.name_pattern, Profile::default().name_pattern);
        assert_eq!(i.notes, [Note::FileNameApproximate]);
    }

    #[test]
    fn resolutions() {
        let dpi = |reso: &str| {
            let i = one(&[("Reso", reso)], "", None);
            (i.profile.dpi, i.notes)
        };
        assert_eq!(dpi("150"), (150, vec![]));
        assert_eq!(dpi("300"), (300, vec![]));
        assert_eq!(dpi("600"), (600, vec![]));
        assert_eq!(dpi("0"), (300, vec![Note::AutoResolution]));
        assert_eq!(dpi("200"), (200, vec![]));
        // rounded up: never less sharp than in ScanSnap Home
        assert_eq!(
            dpi("250"),
            (300, vec![Note::ResolutionRounded { from: 250, to: 300 }])
        );
        assert_eq!(
            dpi("400"),
            (600, vec![Note::ResolutionRounded { from: 400, to: 600 }])
        );
        assert_eq!(
            dpi("100"),
            (150, vec![Note::ResolutionRounded { from: 100, to: 150 }])
        );
        assert_eq!(
            dpi("1200"),
            (
                600,
                vec![Note::ResolutionRounded {
                    from: 1200,
                    to: 600
                }]
            )
        );
    }

    #[test]
    fn colour_modes() {
        let color = |code: &str| {
            let i = one(&[("ColMode", code)], "", None);
            (i.profile.color, i.notes)
        };
        assert_eq!(color("1"), (ColorMode::Color, vec![]));
        assert_eq!(color("0"), (ColorMode::Auto, vec![]));
        assert_eq!(color("2"), (ColorMode::Gray, vec![Note::GrayUnverified]));
        assert_eq!(
            color("3"),
            (ColorMode::BlackWhite, vec![Note::BlackWhiteUnverified])
        );
        assert_eq!(
            color("7"),
            (
                ColorMode::Color,
                vec![Note::UnknownColorMode { code: "7".into() }]
            )
        );
    }

    #[test]
    fn sides_format_ocr_blank_pages_and_rotation() {
        let i = one(
            &[
                ("ScanBtnSet", "0"),
                ("Format", "0"),
                ("Searchable", "1"),
                ("BlnkSkip", "1"),
                ("Rotate", "1"),
            ],
            "",
            None,
        );
        let p = &i.profile;
        assert!(p.duplex && p.ocr && p.drop_blank && p.auto_rotate && p.crop);
        assert_eq!(p.format, Format::Pdf);
        assert!(i.notes.is_empty());

        let i = one(
            &[
                ("ScanBtnSet", "1"),
                ("Format", "1"),
                ("Searchable", "0"),
                ("BlnkSkip", "0"),
                ("Rotate", "0"),
            ],
            "",
            None,
        );
        let p = &i.profile;
        assert!(!p.duplex && !p.ocr && !p.drop_blank && !p.auto_rotate);
        assert!(p.crop, "Lectoscan always crops by default");
        assert_eq!(p.format, Format::Jpeg);
        assert!(i.notes.is_empty());

        let i = one(&[("Format", "4")], "", None);
        assert_eq!(i.profile.format, Format::Pdf);
        assert_eq!(i.notes, [Note::UnknownFormat { code: "4".into() }]);
    }

    #[test]
    fn the_compression_level_becomes_the_file_size() {
        // `Qtbl` looks like the JPEG quality of ScanSnap Home's compression level: 67 for its
        // document profiles (level 3, the default), 95 for photos, cards and receipts
        for (qtbl, want) in [
            ("95", FileSize::Highest),
            ("80", FileSize::High),
            ("67", FileSize::Normal),
            ("50", FileSize::Small),
            ("33", FileSize::Smallest),
        ] {
            let i = one(&[("Qtbl", qtbl)], "", None);
            assert_eq!(i.profile.file_size, want, "{qtbl}");
            assert!(i.notes.is_empty());
        }
        // missing or unreadable: the normal size
        assert_eq!(one(&[], "", None).profile.file_size, FileSize::Normal);
        assert_eq!(
            one(&[("Qtbl", "x")], "", None).profile.file_size,
            FileSize::Normal
        );
    }

    #[test]
    fn cards_and_receipts_become_plain_profiles_with_a_note() {
        for kind in ["card", "receipt"] {
            let i = one(&[("DocType", kind)], "", None);
            assert_eq!(
                i.notes,
                [Note::CardOrReceipt {
                    doc_type: kind.into()
                }]
            );
        }
        assert!(one(&[("DocType", "photo")], "", None).notes.is_empty());
        assert!(one(&[("DocType", "document")], "", None).notes.is_empty());
        // without the text in <Config>, the code next to it counts (2 card, 3 receipt)
        let i = one(&[], &el("DocType", "3"), None);
        assert_eq!(
            i.notes,
            [Note::CardOrReceipt {
                doc_type: "receipt".into()
            }]
        );
    }

    #[test]
    fn missing_elements_take_the_profile_defaults() {
        let xml = file(
            &[
                "<Profile><ProfileID>x</ProfileID><ProfileName>Nur Name</ProfileName></Profile>"
                    .to_owned(),
            ],
            None,
        );
        let list = parse(&xml, None).unwrap();
        let p = &list[0].profile;
        let d = Profile::default();
        assert_eq!(p.name, "Nur Name");
        assert_eq!(
            (
                &p.folder,
                &p.name_pattern,
                p.dpi,
                p.color,
                p.duplex,
                p.format
            ),
            (
                &d.folder,
                &d.name_pattern,
                d.dpi,
                d.color,
                d.duplex,
                d.format
            )
        );
        assert_eq!(
            (p.ocr, p.drop_blank, p.auto_rotate, p.crop),
            (d.ocr, d.drop_blank, d.auto_rotate, d.crop)
        );
        assert!(list[0].notes.is_empty());

        let xml = file(
            &["<Profile><ProfileID>x</ProfileID></Profile>".to_owned()],
            None,
        );
        let list = parse(&xml, None).unwrap();
        assert_eq!(list[0].profile.name, "");
        assert_eq!(list[0].notes, [Note::MissingName]);
    }

    #[test]
    fn every_profile_gets_a_new_id() {
        let xml = file(
            &[profile(A, "Eins", &[], ""), profile(B, "Zwei", &[], "")],
            None,
        );
        let list = parse(&xml, None).unwrap();
        assert!(list.iter().all(|i| i.profile.id.starts_with('p')));
        assert_ne!(list[0].profile.id, list[1].profile.id);
        assert!(list.iter().all(|i| i.profile.id != A && i.profile.id != B));
    }

    #[test]
    fn other_elements_are_ignored() {
        let other = format!(
            "<!-- comment --><Description>{}</Description><Labels><Label>x</Label></Labels>\
             <SomethingNew a=\"1\"><Reso>150</Reso></SomethingNew>{}<TemporaryScanInfo>\
             <Reso>150</Reso></TemporaryScanInfo>",
            "<b>not markup</b>".replace('<', "&lt;"),
            destination("0", r"D:\Scans"),
        );
        let i = one(
            &[("Reso", "600"), ("Office", "1"), ("PDFPassword", "0")],
            &other,
            None,
        );
        assert_eq!(i.profile.dpi, 600);
        assert_eq!(i.profile.folder, PathBuf::from(r"D:\Scans"));
        assert!(i.notes.is_empty());
    }

    #[test]
    fn a_broken_file_is_an_error() {
        let xml = file(&[profile(A, "Eins", &[], "")], None);
        let broken = &xml[..xml.len() - 20];
        assert!(matches!(parse(broken, None), Err(ImportError::Xml(_))));
        assert!(matches!(parse("", None), Err(ImportError::Xml(_))));
        assert!(matches!(
            parse("<Settings><Profiles/></Settings>", None),
            Err(ImportError::NotProfileFile(root)) if root == "Settings"
        ));
    }

    #[test]
    fn a_file_with_a_dtd_is_refused() {
        // no entities at all: neither external ones (XXE) nor nested ones (billion laughs)
        let profiles = "<Profiles><Profile><ProfileName>&x;</ProfileName></Profile></Profiles>";
        for dtd in [
            r#"<!DOCTYPE ProfileRoot [<!ENTITY x SYSTEM "file:///C:/Windows/win.ini">]>"#,
            r#"<!DOCTYPE ProfileRoot [<!ENTITY a "aaaaaaaa"><!ENTITY x "&a;&a;&a;&a;&a;&a;">]>"#,
            "<!DOCTYPE ProfileRoot>",
        ] {
            let xml = format!("<?xml version=\"1.0\"?>{dtd}<ProfileRoot>{profiles}</ProfileRoot>");
            assert!(
                matches!(parse(&xml, None), Err(ImportError::Xml(_))),
                "{dtd}"
            );
        }
    }

    #[test]
    fn a_file_without_profiles_gives_an_empty_list() {
        assert!(parse(&file(&[], None), None).unwrap().is_empty());
    }

    #[test]
    fn the_use_comes_from_the_document_type_the_name_or_the_icon() {
        let uses = |items: &[(&str, &str, u16)]| -> Vec<UseFor> {
            items
                .iter()
                .map(|(t, n, i)| imported_use(t, n, *i))
                .collect()
        };
        use UseFor::*;
        assert_eq!(
            uses(&[
                ("card", "Scan", 7),
                ("receipt", "Scan", 7),
                ("photo", "Scan", 7),
                ("", "Visitenkarten", 7),
                ("document", "Quittungen", 7),
                ("", "Belege 2026", 7),
                ("", "Fotoalbum", 7),
                ("", "Briefe", 2),
                ("", "Briefe", 24),
                ("", "Briefe", 12),
                ("", "Briefe", 7),
                ("", "Zeitschrift", 15),
            ]),
            [
                Cards, Receipts, Photos, Cards, Receipts, Receipts, Photos, Cards, Receipts,
                Photos, Documents, Nothing
            ]
        );
        let i = one(&[("DocType", "card")], "", None);
        assert_eq!(i.profile.use_for, Some(Cards));
    }

    #[test]
    fn the_profile_icon_becomes_the_panel_icon() {
        let icon = |other: &str| one(&[], other, None).profile.panel_icon;
        assert_eq!(icon(&el("ProfileIcon", "24")), 24);
        assert_eq!(icon(&el("ProfileIcon", " 12 ")), 12);
        assert_eq!(icon(""), 7, "missing: the document icon");
        for broken in ["", "x", "-3", "0", "100", "70000"] {
            assert_eq!(icon(&el("ProfileIcon", broken)), 7, "{broken:?}");
        }
        assert!(one(&[], &el("ProfileIcon", "x"), None).notes.is_empty());
        // each profile keeps its own
        let xml = file(
            &[
                profile(A, "Dokumente", &[], &el("ProfileIcon", "7")),
                profile(B, "Visitenkarten", &[], &el("ProfileIcon", "2")),
                profile(C, "Fotos", &[], &el("ProfileIcon", "12")),
            ],
            None,
        );
        let icons: Vec<u16> = parse(&xml, None)
            .unwrap()
            .iter()
            .map(|i| i.profile.panel_icon)
            .collect();
        assert_eq!(icons, [7, 2, 12]);
    }

    #[test]
    fn notes_carry_their_kind_for_the_user_interface() {
        let json = serde_json::to_string(&Note::ResolutionRounded { from: 200, to: 300 }).unwrap();
        assert_eq!(json, r#"{"kind":"resolution_rounded","from":200,"to":300}"#);
        let json = serde_json::to_string(&Note::BlackWhiteUnverified).unwrap();
        assert_eq!(json, r#"{"kind":"black_white_unverified"}"#);
    }

    #[cfg(not(windows))]
    #[test]
    fn other_systems_have_no_scansnap_home() {
        assert!(matches!(read_installed(), Err(ImportError::NotInstalled)));
    }
}
