//! Makes finished PDFs of any program searchable from the main window (see
//! `lectoscan_app::pdf_text`): the window asks for the files and has one after the other read.

use lectoscan_app::i18n::t;
use lectoscan_app::pdf_text::Done;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt as _;

use crate::AppState;

/// Asks for PDF files. `None` if cancelled. The test build takes `paths` instead (file dialogs
/// cannot be clicked headless).
#[tauri::command]
pub async fn pdf_text_pick(
    app: AppHandle,
    paths: Option<Vec<String>>,
) -> Result<Option<Vec<String>>, String> {
    #[cfg(feature = "fake")]
    if let Some(p) = paths.filter(|p| !p.is_empty()) {
        return Ok(Some(p));
    }
    #[cfg(not(feature = "fake"))]
    let _ = paths;
    let picked = app
        .dialog()
        .file()
        .set_title(t("pdf_text.pick"))
        .add_filter(t("pdf_text.filter"), &["pdf"])
        .blocking_pick_files();
    Ok(picked.map(|files| {
        files
            .into_iter()
            .filter_map(|f| f.into_path().ok())
            .map(|p| p.display().to_string())
            .collect()
    }))
}

/// Reads the PDF `path` and saves it with its text beside the original.
#[tauri::command]
pub async fn pdf_text_read(st: State<'_, AppState>, path: String) -> Result<Done, String> {
    let core = st.core.clone();
    let done = core.pdf_text().file(std::path::Path::new(&path)).await;
    match &done {
        Ok(d) if d.path.is_some() => core.log().info("a finished PDF got its text"),
        Ok(_) => core.log().info("a finished PDF had no text to add"),
        Err(_) => core
            .log()
            .warn("a finished PDF could not be given its text"),
    }
    done
}

/// Stops the file being read.
#[tauri::command]
pub fn pdf_text_stop(st: State<'_, AppState>) {
    st.core.pdf_text().stop_file();
}

/// Shows a file made by [`pdf_text_read`] in its folder.
#[tauri::command]
pub fn pdf_text_show(path: String) {
    if crate::openable(&path, false) {
        crate::show_in_folder(std::path::Path::new(&path));
    }
}
