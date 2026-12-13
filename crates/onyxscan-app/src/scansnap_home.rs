//! ScanSnap Home holds the scanner while it runs (the scanner then refuses Onyxscan's
//! registration). This finds and ends its programs, Windows only.
//!
//! Only programs whose file lies directly in ScanSnap Home's folder are touched; programs in
//! subfolders (its WIA service, drivers) and anything elsewhere stay. Nothing is uninstalled and
//! its autostart is left as it is: after the next sign-in ScanSnap Home runs again.

use std::path::{Path, PathBuf};

/// `C:\Program Files (x86)\PFU\ScanSnap\Home` (from `%ProgramFiles(x86)%`).
pub fn default_dir() -> PathBuf {
    let base = std::env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
    base.join("PFU").join("ScanSnap").join("Home")
}

/// Whether a program of ScanSnap Home runs (in [`default_dir`]).
pub fn running() -> bool {
    !running_in(&default_dir()).is_empty()
}

/// File names of the running programs whose file lies directly in `dir`, sorted, each once.
pub fn running_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = imp::processes_in(dir)
        .into_iter()
        .map(|(_, name)| name)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Ends ScanSnap Home (the programs in [`default_dir`]); returns how many were ended.
pub fn end() -> Result<usize, String> {
    end_in(&default_dir())
}

/// Ends every running program whose file lies directly in `dir` and waits until they are gone.
/// Looks again a few times, because one of them may start another while it is being ended.
/// Returns how many processes were ended.
pub fn end_in(dir: &Path) -> Result<usize, String> {
    let mut ended = 0;
    for _ in 0..4 {
        let found = imp::processes_in(dir);
        if found.is_empty() {
            return Ok(ended);
        }
        let mut refused = Vec::new();
        for (pid, name) in found {
            match imp::terminate(pid) {
                Ok(()) => ended += 1,
                Err(e) => refused.push(format!("{name} ({e})")),
            }
        }
        if !refused.is_empty() {
            return Err(format!(
                "ScanSnap Home ließ sich nicht ganz beenden: {}",
                refused.join(", ")
            ));
        }
    }
    let left = running_in(dir);
    if left.is_empty() {
        Ok(ended)
    } else {
        Err(format!(
            "ScanSnap Home startet immer wieder: {}",
            left.join(", ")
        ))
    }
}

/// Lowercase, without `\\?\` and trailing separators, for comparing Windows paths.
#[cfg_attr(not(windows), allow(dead_code))]
fn normal(p: &Path) -> PathBuf {
    let s = p.to_string_lossy().to_lowercase().replace('/', "\\");
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    PathBuf::from(s.trim_end_matches('\\'))
}

/// Whether `exe` lies directly in `dir` (same folder, whole names, any case).
#[cfg_attr(not(windows), allow(dead_code))]
fn directly_in(exe: &Path, dirs: &[PathBuf]) -> bool {
    normal(exe)
        .parent()
        .is_some_and(|parent| dirs.iter().any(|d| d == parent))
}

/// `dir` as given and, if it exists, with links and short names resolved.
#[cfg_attr(not(windows), allow(dead_code))]
fn forms_of(dir: &Path) -> Vec<PathBuf> {
    let mut forms = vec![normal(dir)];
    if let Ok(real) = std::fs::canonicalize(dir) {
        let real = normal(&real);
        if !forms.contains(&real) {
            forms.push(real);
        }
    }
    forms
}

#[cfg(windows)]
mod imp {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::{Path, PathBuf};

    use windows_sys::Win32::Foundation::{
        CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    };

    use super::{directly_in, forms_of};

    /// Closes a handle when dropped.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful Open/Create call and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn open(pid: u32, access: u32) -> Option<Handle> {
        // SAFETY: plain call; a null result means failure.
        let h = unsafe { OpenProcess(access, 0, pid) };
        (!h.is_null()).then_some(Handle(h))
    }

    fn image_path(pid: u32) -> Option<PathBuf> {
        let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut buf = vec![0u16; 32_768];
        let mut len = buf.len() as u32;
        // SAFETY: `buf` holds `len` u16; the call writes at most that many and updates `len`.
        let ok = unsafe {
            QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
        };
        (ok != 0).then(|| PathBuf::from(OsString::from_wide(&buf[..len as usize])))
    }

    /// Process id and file name of every process whose file lies directly in `dir`.
    pub fn processes_in(dir: &Path) -> Vec<(u32, String)> {
        let dirs = forms_of(dir);
        let own = std::process::id();
        // SAFETY: plain call; INVALID_HANDLE_VALUE means failure.
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let snap = Handle(snap);
        // SAFETY: PROCESSENTRY32W is plain data; all zeros is a valid value.
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = Vec::new();
        // SAFETY: `entry` is initialised with its size, as the API requires.
        let mut more = unsafe { Process32FirstW(snap.0, &mut entry) } != 0;
        while more {
            let pid = entry.th32ProcessID;
            if pid != own
                && pid != 0
                && let Some(path) = image_path(pid)
                && directly_in(&path, &dirs)
            {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                found.push((pid, name));
            }
            // SAFETY: as above.
            more = unsafe { Process32NextW(snap.0, &mut entry) } != 0;
        }
        found
    }

    /// Ends the process and waits up to 5 s until it is gone.
    pub fn terminate(pid: u32) -> Result<(), String> {
        let Some(h) = open(pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) else {
            // gone meanwhile is fine; anything else (no rights) is reported
            let e = std::io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(87) => Ok(()), // ERROR_INVALID_PARAMETER: no such process any more
                _ => Err(plain(&e)),
            };
        };
        // SAFETY: valid handle with PROCESS_TERMINATE access.
        if unsafe { TerminateProcess(h.0, 1) } == 0 {
            let e = std::io::Error::last_os_error();
            // ERROR_ACCESS_DENIED also comes when the process is already exiting
            // SAFETY: valid handle with SYNCHRONIZE access.
            if unsafe { WaitForSingleObject(h.0, 0) } == WAIT_OBJECT_0 {
                return Ok(());
            }
            return Err(plain(&e));
        }
        // SAFETY: valid handle with SYNCHRONIZE access.
        if unsafe { WaitForSingleObject(h.0, 5_000) } == WAIT_OBJECT_0 {
            Ok(())
        } else {
            Err("endet nicht".into())
        }
    }

    fn plain(e: &std::io::Error) -> String {
        if e.raw_os_error() == Some(5) {
            return "keine Rechte".into();
        }
        let text = e.to_string();
        match text.find(" (os error") {
            Some(i) => text[..i].to_owned(),
            None => text,
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    pub fn processes_in(_dir: &Path) -> Vec<(u32, String)> {
        Vec::new()
    }

    pub fn terminate(_pid: u32) -> Result<(), String> {
        Err("nur unter Windows".into())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn paths_compare_by_whole_folder_names_in_any_case() {
        let home = [normal(Path::new(
            r"C:\Program Files (x86)\PFU\ScanSnap\Home\",
        ))];
        assert!(directly_in(
            Path::new(r"C:\PROGRAM FILES (X86)\PFU\ScanSnap\Home\PfuSshMain.exe"),
            &home
        ));
        assert!(directly_in(
            Path::new(r"\\?\C:\Program Files (x86)\PFU\ScanSnap\Home\SshTaskTray.exe"),
            &home
        ));
        assert!(!directly_in(
            Path::new(r"C:\Program Files (x86)\PFU\ScanSnap\Home2\PfuSshMain.exe"),
            &home
        ));
        assert!(!directly_in(
            Path::new(
                r"C:\Program Files (x86)\PFU\ScanSnap\Home\SSDriver\fi5110\SsWiaRestartSvc.exe"
            ),
            &home
        ));
        assert!(!directly_in(
            Path::new(r"C:\Windows\System32\PING.EXE"),
            &home
        ));
    }
}
