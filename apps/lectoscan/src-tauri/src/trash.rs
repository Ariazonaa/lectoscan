//! Moves a deleted document's files to the system's recycle bin, where the user gets them back.

use std::path::Path;

/// Moves the file `path` to the recycle bin. Where there is none (a network drive), Windows asks
/// before it deletes for good, the others refuse.
pub fn put(path: &Path) -> Result<(), String> {
    system(path)?;
    if path.exists() {
        return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).to_string());
    }
    Ok(())
}

#[cfg(windows)]
fn system(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW,
    };
    use windows::core::PCWSTR;

    // the list of files ends with an empty one
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let flags =
        FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING;
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: flags.0 as u16,
        ..Default::default()
    };
    // SAFETY: `op` and the list it points to live until the call returns
    let code = unsafe { SHFileOperationW(&mut op) };
    match code {
        0 => Ok(()),
        // some codes are its own, but the usual ones (in use, no access) are the system's
        n => Err(std::io::Error::from_raw_os_error(n).to_string()),
    }
}

#[cfg(target_os = "macos")]
fn system(path: &Path) -> Result<(), String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|e| e.localizedDescription().to_string())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn system(path: &Path) -> Result<(), String> {
    use gio::prelude::FileExt as _;

    gio::File::for_path(path)
        .trash(gio::Cancellable::NONE)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On the build machines only: everyone else would find the file in their recycle bin.
    #[test]
    fn a_file_goes_to_the_recycle_bin() {
        if std::env::var_os("CI").is_none() {
            return;
        }
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        let name = format!("Lectoscan Prüfung {}.pdf", std::process::id());
        let file = Path::new(&home.unwrap()).join(name);
        std::fs::write(&file, "x").unwrap();
        assert_eq!(put(&file), Ok(()));
        assert!(!file.exists());
        assert!(put(&file).is_err(), "nothing there any more");
    }
}
