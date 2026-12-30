//! Windows: checks for the WebView2 runtime before Tauri starts.
//!
//! Without the runtime Tauri ends with exit code 101 and the user sees nothing (seen in Windows
//! Sandbox, where WebView2 is only a folder). A native message box says what is missing instead.
//! It comes before the settings are read, so it speaks the system's language.

use lectoscan_app::i18n::{detect, text, text_f};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_YESNO, MESSAGEBOX_RESULT,
    MESSAGEBOX_STYLE, MessageBoxW, SW_SHOWNORMAL,
};
use windows::core::{HSTRING, w};

/// Microsoft's download link for the WebView2 bootstrapper (the same one the installer uses).
const DOWNLOAD: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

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
    let lang = detect();
    if message(&text(lang, "webview.missing"), MB_YESNO | MB_ICONERROR) != IDYES {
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
            &text_f(lang, "webview.no_browser", &[("url", DOWNLOAD)]),
            MB_OK | MB_ICONINFORMATION,
        );
    }
    false
}

/// Shows `text` as an error, before or without a window of the app.
pub fn error(text: &str) {
    message(text, MB_OK | MB_ICONERROR);
}

fn message(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    // SAFETY: plain Win32 call with valid, NUL-terminated strings and no owner window.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from("Lectoscan"),
            style | MB_SETFOREGROUND,
        )
    }
}
