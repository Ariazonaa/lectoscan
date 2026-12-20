//! The main window's page editor: a frame of the user's own on a page, two pages joined into
//! one, pages added from files, a page moved to another document (see
//! `lectoscan_app::core::Core::recrop` and its neighbours). Each change gives a new page; the
//! window keeps the old one for undoing.

use std::path::PathBuf;

use lectoscan_app::core::{Core, Frame, FrameView, PageInfo, can_add_pdf};
use lectoscan_app::i18n::{t, tf};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt as _;

use crate::AppState;

/// Runs `work` on the core off the async threads (it decodes and encodes images).
async fn blocking<R: Send + 'static>(
    st: &State<'_, AppState>,
    work: impl FnOnce(&Core) -> Result<R, String> + Send + 'static,
) -> Result<R, String> {
    let core = st.core.clone();
    tauri::async_runtime::spawn_blocking(move || work(&core))
        .await
        .map_err(|e| tf("edit.failed", &[("error", &e.to_string())]))?
}

/// The page as scanned and its frame, for the frame editor.
#[tauri::command]
pub async fn page_frame(st: State<'_, AppState>, id: u64) -> Result<FrameView, String> {
    blocking(&st, move |core| core.page_frame(id)).await
}

/// The page cut again with the user's frame: `quad` (top left, top right, bottom right, bottom
/// left) on the page as scanned turned by `angle` degrees.
#[tauri::command]
pub async fn page_recrop(
    st: State<'_, AppState>,
    id: u64,
    angle: f32,
    quad: [[f32; 2]; 4],
) -> Result<PageInfo, String> {
    blocking(&st, move |core| core.recrop(id, Frame { angle, quad })).await
}

/// Two pages (id, turn as shown) as one: side by side or one above the other.
#[tauri::command]
pub async fn page_join(
    st: State<'_, AppState>,
    first: (u64, u16),
    second: (u64, u16),
    side_by_side: bool,
) -> Result<PageInfo, String> {
    blocking(&st, move |core| {
        core.join_pages(first, second, side_by_side)
    })
    .await
}

/// The page `id` as part of the document of the page `like`.
#[tauri::command]
pub fn page_move(st: State<'_, AppState>, id: u64, like: u64) -> Result<PageInfo, String> {
    st.core.move_to_document(id, like)
}

/// Asks for image and PDF files to add as pages. `None` if cancelled. The test build takes
/// `paths` instead (file dialogs cannot be clicked headless).
#[tauri::command]
pub async fn pick_page_files(
    app: AppHandle,
    paths: Option<Vec<String>>,
) -> Result<Option<Vec<String>>, String> {
    #[cfg(feature = "fake")]
    if let Some(p) = paths.filter(|p| !p.is_empty()) {
        return Ok(Some(p));
    }
    #[cfg(not(feature = "fake"))]
    let _ = paths;
    let kinds: &[&str] = if can_add_pdf() {
        &["jpg", "jpeg", "png", "pdf"]
    } else {
        &["jpg", "jpeg", "png"]
    };
    let picked = app
        .dialog()
        .file()
        .set_title(t("dialog.pick_pages"))
        .add_filter(t("dialog.pages_filter"), kinds)
        .blocking_pick_files();
    Ok(picked.map(|files| {
        files
            .into_iter()
            .filter_map(|f| f.into_path().ok())
            .map(|p| p.display().to_string())
            .collect()
    }))
}

/// The pages of `files` as held pages, belonging to the document of the page `like`.
#[tauri::command]
pub async fn pages_add(
    st: State<'_, AppState>,
    files: Vec<String>,
    like: Option<u64>,
) -> Result<Vec<PageInfo>, String> {
    let files: Vec<PathBuf> = files.into_iter().map(PathBuf::from).collect();
    blocking(&st, move |core| core.add_files(&files, like)).await
}
