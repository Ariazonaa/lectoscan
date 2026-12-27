//! Text for finished PDFs of any program (see [`lectoscan_doc::pdf_ocr`]), for the local API, the
//! web interface and the app alike: one file is read at a time, a few more wait.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lectoscan_doc::pdf_ocr::{PdfOcrError, Searchable, make_searchable};
use serde::Serialize;
use tokio::sync::{OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};

use crate::files;
use crate::i18n::{t, tf};

/// The largest PDF taken, in bytes.
pub const MAX_PDF: usize = 200 << 20;
/// How long a client may take to send one.
pub const PDF_WAIT: Duration = Duration::from_secs(300);
/// PDFs taken at a time: one is read, the others wait.
const PLACES: usize = 4;

/// Where PDFs wait to be read.
pub struct PdfText {
    reading: Arc<tokio::sync::Mutex<()>>,
    places: Arc<Semaphore>,
    /// Stops the file [`PdfText::file`] is at.
    file: Mutex<Arc<AtomicBool>>,
}

impl Default for PdfText {
    fn default() -> Self {
        Self {
            reading: Arc::default(),
            places: Arc::new(Semaphore::new(PLACES)),
            file: Mutex::default(),
        }
    }
}

/// Leave to read one PDF.
pub struct Turn {
    _place: OwnedSemaphorePermit,
    _reading: OwnedMutexGuard<()>,
}

/// Stops the reading when it is dropped.
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Turn {
    /// Reads `pdf`; dropping the future stops it. `languages` instead of those in the settings.
    pub async fn read(
        self,
        pdf: impl AsRef<[u8]> + Send + 'static,
        languages: Option<Vec<String>>,
    ) -> Result<Searchable, PdfOcrError> {
        self.read_until(pdf, languages, Arc::default()).await
    }

    /// The same, also ended by setting `stop`.
    pub async fn read_until(
        self,
        pdf: impl AsRef<[u8]> + Send + 'static,
        languages: Option<Vec<String>>,
        stop: Arc<AtomicBool>,
    ) -> Result<Searchable, PdfOcrError> {
        let stop = Stop(stop);
        let stopped = stop.0.clone();
        let job = tokio::task::spawn_blocking(move || {
            // the next one starts when this one has really ended
            let _turn = self;
            if stopped.load(Ordering::Relaxed) {
                return Err(PdfOcrError::Stopped);
            }
            make_searchable(pdf.as_ref(), languages.as_deref(), &stopped)
        });
        // a file that crashes the reading is no good one
        job.await.unwrap_or(Err(PdfOcrError::Damaged))
    }
}

/// How a file of the user's went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Done {
    /// The new file; `None` if there was no text to add.
    pub path: Option<PathBuf>,
    /// The same in words.
    pub text: String,
}

impl PdfText {
    /// Waits until no other PDF is read; `None` if too many wait already.
    pub async fn turn(&self) -> Option<Turn> {
        let place = self.places.clone().try_acquire_owned().ok()?;
        Some(Turn {
            _place: place,
            _reading: self.reading.clone().lock_owned().await,
        })
    }

    /// Makes the PDF `path` searchable: a new file beside it, the original stays as it is.
    pub async fn file(&self, path: &Path) -> Result<Done, String> {
        let name = name_of(path);
        let failed = |why: String| format!("{name}: {why}");
        let stop = Arc::new(AtomicBool::new(false));
        *self.file.lock().unwrap_or_else(|p| p.into_inner()) = stop.clone();
        let turn = self
            .turn()
            .await
            .ok_or_else(|| failed(t("pdf_text.error.busy")))?;
        let from = path.to_owned();
        let pdf = tokio::task::spawn_blocking(move || {
            let size = std::fs::metadata(&from).map_err(|e| e.to_string())?.len();
            if size > MAX_PDF as u64 {
                return Err(t("pdf_text.error.too_large"));
            }
            std::fs::read(&from).map_err(|e| e.to_string())
        });
        let pdf = pdf.await.map_err(|e| e.to_string()).and_then(|r| r);
        let read = turn.read_until(pdf.map_err(failed)?, None, stop).await;
        let done = read.map_err(|e| failed(message(e)))?;
        let to = path.to_owned();
        let saved = tokio::task::spawn_blocking(move || saved_beside(&to, &done)).await;
        saved.map_err(|e| failed(e.to_string()))?
    }

    /// Stops the file [`PdfText::file`] is at.
    pub fn stop_file(&self) {
        let stop = self.file.lock().unwrap_or_else(|p| p.into_inner());
        stop.store(true, Ordering::Relaxed);
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Writes what was made of the PDF `original` beside it, if it got text.
pub fn saved_beside(original: &Path, new: &Searchable) -> Result<Done, String> {
    let name = name_of(original);
    let text = outcome(&name, new);
    if new.added == 0 {
        return Ok(Done { path: None, text });
    }
    let stem = original.file_stem().unwrap_or_default().to_string_lossy();
    let stem = format!("{stem}{}", t("pdf_text.suffix"));
    let dir = original.parent().unwrap_or(Path::new("."));
    let path = files::write_unique(dir, &stem, "pdf", &new.pdf).map_err(|e| {
        tf(
            "pdf_text.error.write",
            &[("name", &name), ("error", &e.to_string())],
        )
    })?;
    Ok(Done {
        path: Some(path),
        text,
    })
}

/// How it went for the PDF `name`, for people.
pub fn outcome(name: &str, d: &Searchable) -> String {
    if d.added > 0 {
        let (added, pages) = (d.added.to_string(), d.pages.to_string());
        tf(
            "pdf_text.done",
            &[("name", name), ("n", &added), ("pages", &pages)],
        )
    } else if d.had_text > 0 && d.had_text == d.pages {
        tf("pdf_text.had_text", &[("name", name)])
    } else {
        tf("pdf_text.none", &[("name", name)])
    }
}

/// How it went, for the log: no names.
pub fn log_line(d: &Searchable, took: Duration) -> String {
    let left = d.pages - d.read - d.had_text;
    format!(
        "PDF with {} pages: {} read in {:.1} s, {} had text, {left} left alone",
        d.pages,
        d.read,
        took.as_secs_f32(),
        d.had_text,
    )
}

/// Why a PDF was not read, for people.
pub fn message(e: PdfOcrError) -> String {
    match e {
        PdfOcrError::NoPdf => t("pdf_text.error.no_pdf"),
        PdfOcrError::Protected => t("pdf_text.error.protected"),
        PdfOcrError::Damaged => t("pdf_text.error.damaged"),
        PdfOcrError::TooLong | PdfOcrError::TooMuch => t("pdf_text.error.too_much"),
        PdfOcrError::Stopped => t("pdf_text.stopped"),
        PdfOcrError::NoTextRecognition => t("pdf_text.error.no_ocr"),
    }
}
