//! COM for the Windows Runtime classes this crate calls (text recognition, PDF pages).

use std::sync::Once;

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoIncrementMTAUsage, CoInitializeEx};

/// Makes Windows Runtime calls work on this thread: it joins the multithreaded apartment (MTA);
/// a second call on the same thread is harmless.
///
/// The first call also keeps the MTA until the process ends. The `windows` crate keeps each
/// class factory once fetched (`OcrEngine`, `PdfDocument`, ...). When the last thread in the MTA
/// ended, Windows took the MTA down and unloaded the classes' DLLs (`Windows.Media.Ocr.dll`),
/// and the next call through a kept factory jumped into freed memory (access violation). The
/// threads that read and draw pages come and go, so there could be a moment without any.
pub(crate) fn init() {
    static KEEP_MTA: Once = Once::new();
    KEEP_MTA.call_once(|| {
        // SAFETY: no pointers handed over. The cookie is never handed back: the MTA stays.
        let _ = unsafe { CoIncrementMTAUsage() };
    });
    // SAFETY: plain COM initialisation, no pointers handed over.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    /// Runs the test `name` (an ignored one) alone in a process of its own and tells whether
    /// it passed: a crash takes only that process down, and no other test keeps the MTA.
    fn passes_alone(name: &str) -> bool {
        let status = Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--ignored", "--test-threads=1"])
            .env("LECTOSCAN_COM_CHILD", "1")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        status.success()
    }

    #[test]
    fn windows_runtime_calls_still_work_after_all_their_threads_ended() {
        assert!(passes_alone(
            "com::tests::calls_on_threads_one_after_the_other"
        ));
    }

    /// Lists the OCR languages and draws a PDF page on threads one after the other, none alive
    /// in between (before the fix the second thread crashed).
    #[test]
    #[ignore = "run in a process of its own by the test above"]
    fn calls_on_threads_one_after_the_other() {
        if std::env::var_os("LECTOSCAN_COM_CHILD").is_none() {
            return;
        }
        let jpeg: &[u8] = include_bytes!("../tests/fixtures/visitenkarte.jpg");
        let page = crate::PdfPage {
            jpeg,
            ccitt: None,
            mrc: None,
            width: 1004,
            height: 650,
            dpi: 300,
            rotate: 0,
            text: &[],
        };
        let pdf = crate::write_pdf(&[page]).unwrap();
        for _ in 0..3 {
            std::thread::spawn(|| {
                let _ = crate::ocr::installed_languages();
                let _ = crate::ocr::missing_languages();
            })
            .join()
            .unwrap();
        }
        for _ in 0..3 {
            let pdf = &pdf;
            std::thread::scope(|s| {
                s.spawn(move || crate::pdf_pages::render(pdf, 50, |_| Ok(())).unwrap());
            });
        }
    }
}
