//! ScanSnap Home holds the scanner while it runs (the scanner then refuses Lectoscan's
//! registration). This finds and ends its programs, on Windows and macOS.
//!
//! Windows: only programs directly in ScanSnap Home's folder or Manager's monitor in Driver;
//! programs in subfolders (its WIA service, drivers) and anything elsewhere stay. macOS: the
//! programs inside an app bundle `ScanSnap Home.app` below the folder (`/Applications`), asked
//! to quit (SIGTERM). Nothing is uninstalled and its autostart is left as it is: after the next
//! sign-in ScanSnap Home runs again.

use std::path::{Path, PathBuf};

use crate::i18n::tf;

/// The name of ScanSnap Home's app bundle on macOS.
pub const MAC_BUNDLE: &str = "ScanSnap Home.app";

/// Windows: `C:\Program Files (x86)\PFU\ScanSnap\Home` (from `%ProgramFiles(x86)%`); macOS:
/// `/Applications`, where ScanSnap Home's bundle lies (also in a folder of its own).
#[cfg(target_os = "macos")]
pub fn default_dir() -> PathBuf {
    PathBuf::from("/Applications")
}

/// Windows: `C:\Program Files (x86)\PFU\ScanSnap\Home` (from `%ProgramFiles(x86)%`); macOS:
/// `/Applications`, where ScanSnap Home's bundle lies (also in a folder of its own).
#[cfg(not(target_os = "macos"))]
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

/// The program of ScanSnap Manager that keeps talking to the scanner, beside the folder of ScanSnap
/// Home in `Driver`. It stays in the notification area when its window is closed.
const MANAGER: &str = "PfuSsMon.exe";
pub const MANAGER_NAME: &str = "ScanSnap Manager";
const HOME_NAME: &str = "ScanSnap Home";

/// The running programs that talk to a scanner on USB too (Windows, whose scanner driver lets
/// several in): ScanSnap Home's and ScanSnap Manager's.
pub fn rivals() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let home = default_dir();
    let mut found = running_in(&home);
    let manager = running_in(&home.with_file_name("Driver"));
    found.extend(
        manager
            .into_iter()
            .filter(|n| n.eq_ignore_ascii_case(MANAGER)),
    );
    found
}

/// What a person calls one of the [`rivals`].
pub fn rival_name(file: &str) -> &'static str {
    if file.eq_ignore_ascii_case(MANAGER) {
        MANAGER_NAME
    } else {
        HOME_NAME
    }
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
    end_matching(dir, HOME_NAME, |_| true)
}

/// Manager shares Driver with unrelated programs. Only its monitor may be ended.
pub fn end_manager_in(home: &Path) -> Result<usize, String> {
    if !cfg!(windows) {
        return Err(crate::i18n::t("ssh.windows_only"));
    }
    end_matching(&home.with_file_name("Driver"), MANAGER_NAME, |n| {
        n.eq_ignore_ascii_case(MANAGER)
    })
}

fn end_matching(
    dir: &Path,
    program: &str,
    matches: impl Fn(&str) -> bool,
) -> Result<usize, String> {
    let mut ended = 0;
    for _ in 0..4 {
        let mut found = imp::processes_in(dir);
        found.retain(|(_, name)| matches(name));
        if found.is_empty() {
            return Ok(ended);
        }
        let mut refused = Vec::new();
        for (pid, name) in found {
            #[cfg(windows)]
            let result = imp::terminate(pid, dir, &name);
            #[cfg(not(windows))]
            let result = imp::terminate(pid);
            match result {
                Ok(()) => ended += 1,
                Err(e) => refused.push(format!("{name} ({e})")),
            }
        }
        if !refused.is_empty() {
            return Err(tf(
                "ssh.not_ended",
                &[("program", program), ("programs", &refused.join(", "))],
            ));
        }
    }
    let mut left = running_in(dir);
    left.retain(|name| matches(name));
    if left.is_empty() {
        Ok(ended)
    } else {
        Err(tf(
            "ssh.restarts",
            &[("program", program), ("programs", &left.join(", "))],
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
    use crate::i18n::t;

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

    fn image_path(h: &Handle) -> Option<PathBuf> {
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
                && let Some(h) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)
                && let Some(path) = image_path(&h)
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

    #[test]
    fn an_exited_process_does_not_need_a_readable_image_path() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "exit", "0"])
            .spawn()
            .unwrap();
        let h = open(child.id(), PROCESS_SYNCHRONIZE).unwrap();
        child.wait().unwrap();
        assert!(image_path(&h).is_none());
        assert_eq!(terminate_handle(&h, Path::new("unused"), "unused"), Ok(()));
    }

    /// Ends the process and waits up to 5 s until it is gone.
    pub fn terminate(pid: u32, dir: &Path, name: &str) -> Result<(), String> {
        let Some(h) = open(
            pid,
            PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
        ) else {
            // gone meanwhile is fine; anything else (no rights) is reported
            let e = std::io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(87) => Ok(()), // ERROR_INVALID_PARAMETER: no such process any more
                _ => Err(plain(&e)),
            };
        };
        terminate_handle(&h, dir, name)
    }

    fn terminate_handle(h: &Handle, dir: &Path, name: &str) -> Result<(), String> {
        // A PID may have been reused since enumeration. Check the very handle we terminate.
        let Some(path) = image_path(h) else {
            // SAFETY: the handle has SYNCHRONIZE access. It may have exited during the query.
            if unsafe { WaitForSingleObject(h.0, 0) } == WAIT_OBJECT_0 {
                return Ok(());
            }
            return Err(t("ssh.does_not_end"));
        };
        if !directly_in(&path, &forms_of(dir))
            || path.file_name().and_then(|n| n.to_str()) != Some(name)
        {
            return Ok(());
        }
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
            Err(t("ssh.does_not_end"))
        }
    }

    fn plain(e: &std::io::Error) -> String {
        if e.raw_os_error() == Some(5) {
            return t("ssh.no_rights");
        }
        let text = e.to_string();
        match text.find(" (os error") {
            Some(i) => text[..i].to_owned(),
            None => text,
        }
    }
}

/// Whether the program file `exe` belongs to ScanSnap Home for macOS: it lies below `dir` inside
/// an app bundle named [`MAC_BUNDLE`] (the main program and the helpers in the bundle).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn in_mac_bundle(exe: &Path, dir: &Path) -> bool {
    exe.strip_prefix(dir).is_ok_and(|rest| {
        let parts: Vec<_> = rest.components().collect();
        // the bundle is a folder: something lies inside it
        parts.len() > 1
            && parts[..parts.len() - 1]
                .iter()
                .any(|c| c.as_os_str() == MAC_BUNDLE)
    })
}

/// The process IDs and program files in the output of `ps -o pid=,comm=` (macOS writes the
/// program's full path).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_ps(out: &str) -> Vec<(u32, PathBuf)> {
    out.lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (pid, exe) = l.split_once(' ')?;
            let exe = exe.trim();
            if !exe.starts_with('/') {
                return None;
            }
            Some((pid.parse().ok()?, PathBuf::from(exe)))
        })
        .collect()
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::Path;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use crate::i18n::t;

    /// The running programs of ScanSnap Home below `dir` (see [`super::in_mac_bundle`]), never
    /// Lectoscan itself.
    pub fn processes_in(dir: &Path) -> Vec<(u32, String)> {
        // `dir` as given and with links resolved (`/var` is `/private/var`)
        let real = std::fs::canonicalize(dir).ok();
        processes_where(|exe| {
            super::in_mac_bundle(exe, dir)
                || real
                    .as_deref()
                    .is_some_and(|r| super::in_mac_bundle(exe, r))
        })
    }

    /// The running programs whose file `exe` takes (`ps`), never this process, with their file
    /// names.
    fn processes_where(exe: impl Fn(&Path) -> bool) -> Vec<(u32, String)> {
        let Ok(out) = Command::new("/bin/ps")
            .args(["-axww", "-o", "pid=,comm="])
            .output()
        else {
            return Vec::new();
        };
        let me = std::process::id();
        super::parse_ps(&String::from_utf8_lossy(&out.stdout))
            .into_iter()
            .filter(|(pid, path)| *pid != me && exe(path))
            .map(|(pid, path)| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                (pid, name)
            })
            .collect()
    }

    /// Whether the process `pid` still runs (`kill -0`).
    fn alive(pid: u32) -> bool {
        Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// Asks the process to quit (SIGTERM) and waits up to 5 s until it is gone.
    pub fn terminate(pid: u32) -> Result<(), String> {
        let out = Command::new("/bin/kill")
            .args(["-TERM", &pid.to_string()])
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            if !alive(pid) {
                return Ok(());
            }
            let said = String::from_utf8_lossy(&out.stderr);
            return Err(if said.contains("not permitted") {
                t("ssh.no_rights")
            } else {
                said.trim().to_owned()
            });
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if !alive(pid) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(t("ssh.does_not_end"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A `sleep` of the system's own, started by a shell that ends at once (like ScanSnap
        /// Home it is no child of this process, which would keep it as a zombie): found by its
        /// program file and asked to quit. Nothing is copied and no app bundle is made, so
        /// nothing reaches Launch Services or Gatekeeper.
        #[test]
        fn a_running_program_is_found_and_ended() {
            let out = Command::new("/bin/sh")
                .args(["-c", "/bin/sleep 60 >/dev/null 2>&1 & echo $!"])
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            let pid: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
            let sleep = Path::new("/bin/sleep");
            let until = Instant::now() + Duration::from_secs(5);
            while !processes_where(|e| e == sleep)
                .iter()
                .any(|(p, _)| *p == pid)
                && Instant::now() < until
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            let found = processes_where(|e| e == sleep);
            assert!(found.contains(&(pid, "sleep".to_owned())), "{found:?}");
            assert_eq!(terminate(pid), Ok(()));
            assert!(!alive(pid));
            assert!(
                !processes_where(|e| e == sleep)
                    .iter()
                    .any(|(p, _)| *p == pid)
            );
            // the bundle rule finds nothing of it
            assert!(processes_in(Path::new("/bin")).is_empty());
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use std::path::Path;

    use crate::i18n::t;

    pub fn processes_in(_dir: &Path) -> Vec<(u32, String)> {
        Vec::new()
    }

    pub fn terminate(_pid: u32) -> Result<(), String> {
        Err(t("ssh.windows_only"))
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
