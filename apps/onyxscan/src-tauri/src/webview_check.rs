//! Windows: checks for the WebView2 runtime before Tauri starts.
//!
//! Without the runtime Tauri ends with exit code 101 and the user sees nothing (seen in Windows
//! Sandbox, where WebView2 is only a folder). A native message box says what is missing instead.

use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_YESNO, MESSAGEBOX_RESULT,
    MESSAGEBOX_STYLE, MessageBoxW, SW_SHOWNORMAL,
};
use windows::core::{HSTRING, w};

/// Microsoft's download link for the WebView2 bootstrapper (the same one the installer uses).
const DOWNLOAD: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

const MESSAGE: &str = "Onyxscan braucht die Microsoft-WebView2-Laufzeit. \
Sie ist auf diesem PC nicht installiert.\n\n\
Abhilfe: das Onyxscan-Setup mit Internetverbindung noch einmal ausführen oder die \
WebView2-Laufzeit von Microsoft installieren (kostenlos). Danach Onyxscan neu starten.\n\n\
Installationsprogramm von Microsoft jetzt herunterladen?";

/// Whether a usable WebView2 runtime is installed (or set via
/// `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`).
fn runtime_present() -> bool {
    tauri::webview_version().is_ok_and(|v| !v.trim().is_empty())
}

/// `true` if WebView2 is there. Otherwise shows the message, offers the download and returns
/// `false`; the app should then end.
pub fn ensure() -> bool {
    if runtime_present() {
        return true;
    }
    if message(MESSAGE, MB_YESNO | MB_ICONERROR) != IDYES {
        return false;
    }
    // opens the default browser (`explorer <url>` showed the Documents folder for this URL)
    // SAFETY: plain Win32 call with valid, NUL-terminated strings.
    let opened = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(DOWNLOAD),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    // values up to 32 are error codes, e.g. no browser installed
    if opened.0 as isize <= 32 {
        message(
            &format!(
                "Kein Browser gefunden. Das Installationsprogramm gibt es hier:\n\n{DOWNLOAD}"
            ),
            MB_OK | MB_ICONINFORMATION,
        );
    }
    false
}

fn message(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    // SAFETY: plain Win32 call with valid, NUL-terminated strings and no owner window.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from("Onyxscan"),
            style | MB_SETFOREGROUND,
        )
    }
}
