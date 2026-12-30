//! What becomes of a start that fails: people see why, and the log has it. The app has no console,
//! so without this it would just be gone.
//!
//! - An error or a panic before the main window is there: a message with the reason.
//! - A crash in native code (a driver, the web view; Windows): what and where goes into
//!   `crash.txt` beside the log, which the next start writes into it.
//! - A start that ended without either: `starting` was left there, and the next start says so.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use lectoscan_app::diag::Log;
use lectoscan_app::i18n::tf;

const CRASH: &str = "crash.txt";
const STARTING: &str = "starting";

/// The log's folder.
static FOLDER: OnceLock<PathBuf> = OnceLock::new();
/// The main window was drawn, or the app runs without one: failures from here on are no failed
/// starts.
static STARTED: AtomicBool = AtomicBool::new(false);

/// From here on failures are told. `logs`: the log's folder.
pub fn watch(logs: PathBuf) {
    let main = std::thread::current().id();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        if std::thread::current().id() == main && !STARTED.load(Ordering::SeqCst) {
            failed(&info.to_string());
        }
    }));
    let _ = FOLDER.set(logs);
    #[cfg(windows)]
    native::watch();
}

/// The only running Lectoscan starts now: logs what the last one left, and leaves its own mark
/// until [`done`].
pub fn begin(log: &Arc<Log>) {
    let Some(dir) = FOLDER.get() else { return };
    for line in left(dir) {
        log.error(line);
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(STARTING), "");
}

/// The start came to its end.
pub fn done() {
    if !STARTED.swap(true, Ordering::SeqCst)
        && let Some(dir) = FOLDER.get()
    {
        let _ = std::fs::remove_file(dir.join(STARTING));
    }
}

/// What a run before this one left in `dir`, for the log; it is gone then.
fn left(dir: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    let crash = dir.join(CRASH);
    if let Ok(text) = std::fs::read_to_string(&crash) {
        lines.push(format!("the last run crashed: {}", text.trim()));
        let _ = std::fs::remove_file(&crash);
    }
    if std::fs::remove_file(dir.join(STARTING)).is_ok() {
        lines.push("the last start did not come to its end".to_owned());
    }
    lines
}

/// Says that Lectoscan could not start, and why.
pub fn failed(why: &str) {
    let folder = FOLDER.get().map(|d| d.display().to_string());
    let text = tf(
        "start.failed",
        &[("error", why), ("folder", &folder.unwrap_or_default())],
    );
    eprintln!("{text}");
    #[cfg(windows)]
    crate::webview_check::error(&text);
}

#[cfg(windows)]
mod native {
    use std::ffi::c_void;
    use std::io::Write as _;
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::Diagnostics::Debug::{
        EXCEPTION_POINTERS, SetUnhandledExceptionFilter,
    };
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };
    use windows::core::PCWSTR;

    /// `EXCEPTION_CONTINUE_SEARCH`: Windows goes on as without us (its own report, the end).
    const GO_ON: i32 = 0;

    pub fn watch() {
        // SAFETY: the function lives as long as the program.
        unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
    }

    /// The program's or library's name around `at`, and how far into it.
    fn place(at: *const c_void) -> String {
        let mut module = HMODULE::default();
        // SAFETY: with FROM_ADDRESS the name is an address that is only looked up.
        let found = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                PCWSTR(at.cast()),
                &mut module,
            )
        };
        if found.is_err() {
            return "an unknown place".to_owned();
        }
        let mut name = [0u16; 512];
        // SAFETY: a module found above, and a buffer with its length.
        let n = unsafe { GetModuleFileNameW(Some(module), &mut name) } as usize;
        let path = String::from_utf16_lossy(&name[..n]);
        // without the folder: it may have the user's name
        let file = path.rsplit('\\').next().unwrap_or_default();
        format!("{file}+{:#x}", at as usize - module.0 as usize)
    }

    unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
        static ONCE: AtomicBool = AtomicBool::new(false);
        if ONCE.swap(true, Ordering::SeqCst) {
            return GO_ON;
        }
        // SAFETY: Windows passes valid pointers for the time of this call.
        let record = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) };
        let what = record.map_or_else(String::new, |r| {
            format!(
                "code {:#010x} in {}",
                r.ExceptionCode.0,
                place(r.ExceptionAddress)
            )
        });
        // not through the log: the crash may have happened while it was held
        if let Some(dir) = super::FOLDER.get() {
            let _ = std::fs::create_dir_all(dir);
            if let Ok(mut f) = std::fs::File::create(dir.join(super::CRASH)) {
                let _ = writeln!(f, "{} {what}", env!("CARGO_PKG_VERSION"));
            }
        }
        if !super::STARTED.load(Ordering::SeqCst) && cfg!(not(test)) {
            super::failed(&what);
        }
        GO_ON
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lectoscan-start-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_next_start_says_once_what_the_last_one_left() {
        let d = temp("left");
        assert!(left(&d).is_empty());
        std::fs::write(d.join(STARTING), "").unwrap();
        assert_eq!(left(&d), ["the last start did not come to its end"]);
        std::fs::write(d.join(CRASH), "0.11.0 code 0xc0000005 in x.dll+0x10\n").unwrap();
        assert_eq!(
            left(&d),
            ["the last run crashed: 0.11.0 code 0xc0000005 in x.dll+0x10"]
        );
        assert!(left(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Run by the test below in a process of its own, which it takes down.
    #[cfg(windows)]
    #[test]
    #[ignore = "crashes"]
    fn crash() {
        use windows::Win32::System::Diagnostics::Debug::{
            RaiseException, SEM_NOGPFAULTERRORBOX, SetErrorMode,
        };
        let Some(dir) = std::env::var_os("LECTOSCAN_TEST_CRASH") else {
            return;
        };
        watch(dir.into());
        // SAFETY: no window from Windows about it, then an access violation as a driver makes it.
        unsafe {
            SetErrorMode(SEM_NOGPFAULTERRORBOX);
            RaiseException(0xc000_0005, 0, None);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_native_crash_leaves_what_and_where() {
        let d = temp("crash");
        let done = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "start::tests::crash"])
            .env("LECTOSCAN_TEST_CRASH", &d)
            .output()
            .unwrap();
        assert!(!done.status.success());
        let said = left(&d);
        assert_eq!(said.len(), 1, "{said:?}");
        let version = env!("CARGO_PKG_VERSION");
        let start = format!("the last run crashed: {version} code 0xc0000005 in ");
        assert!(said[0].starts_with(&start), "{said:?}");
        assert!(said[0].to_lowercase().contains(".dll+0x"), "{said:?}");
        assert!(!said[0].contains('\\'), "no folder: {said:?}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
