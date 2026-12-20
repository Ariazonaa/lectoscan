//! Checking a document before saving, in the main and the small window: the fields read from it
//! (corrected by hand, put back, read again, in another language) and the hints about its pages
//! (see `lectoscan_app::core::Core::review`).

use std::collections::BTreeMap;

use lectoscan_app::core::{PageMarks, ReviewView};
use lectoscan_app::i18n::tf;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State, WebviewWindow};

use crate::{AppState, lock};

/// The profile the window's document is saved with: the small window's scan's (`quick`), else
/// the active one (`None`).
fn profile_of(st: &State<'_, AppState>, quick: bool) -> Option<String> {
    if !quick {
        return None;
    }
    let q = lock(&st.quick);
    Some(
        q.as_ref()
            .map_or_else(|| st.core.settings().profile, |v| v.result.profile.clone()),
    )
}

/// The fields of the document of `pages` (in their order) and the name they give.
#[tauri::command]
pub fn review_get(st: State<'_, AppState>, quick: bool, pages: Vec<u64>) -> ReviewView {
    let profile = profile_of(&st, quick);
    st.core.review(profile.as_deref(), &pages)
}

/// Takes the window's values of the fields (by key).
#[tauri::command]
pub fn review_set(
    st: State<'_, AppState>,
    quick: bool,
    pages: Vec<u64>,
    values: BTreeMap<String, String>,
) -> Result<ReviewView, String> {
    let profile = profile_of(&st, quick);
    st.core.review_set(profile.as_deref(), &pages, &values)
}

/// The file name the window's values give while they are typed; nothing is stored.
#[tauri::command]
pub fn review_preview(
    st: State<'_, AppState>,
    quick: bool,
    pages: Vec<u64>,
    values: BTreeMap<String, String>,
) -> String {
    let profile = profile_of(&st, quick);
    st.core.review_preview(profile.as_deref(), &pages, &values)
}

/// The fields as read again.
#[tauri::command]
pub fn review_reset(st: State<'_, AppState>, quick: bool, pages: Vec<u64>) -> ReviewView {
    let profile = profile_of(&st, quick);
    st.core.review_reset(profile.as_deref(), &pages)
}

/// How far reading again is, for the window that asked.
#[derive(Clone, Serialize)]
struct Progress {
    done: usize,
    total: usize,
}

/// Reads the pages of `order` (id, turn as shown) again, in `language` when given (empty: as
/// set); tells the window `review-progress` after each page.
#[tauri::command]
pub async fn review_read_again(
    app: AppHandle,
    window: WebviewWindow,
    st: State<'_, AppState>,
    quick: bool,
    order: Vec<(u64, u16)>,
    language: Option<String>,
) -> Result<ReviewView, String> {
    let profile = profile_of(&st, quick);
    let core = st.core.clone();
    let label = window.label().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        core.read_again(
            profile.as_deref(),
            &order,
            language.as_deref(),
            |done, total| {
                let _ = app.emit_to(label.as_str(), "review-progress", Progress { done, total });
            },
        )
    })
    .await
    .map_err(|e| tf("review.failed", &[("error", &e.to_string())]))?
}

/// The hints about the held pages `ids`.
#[tauri::command]
pub fn page_marks(st: State<'_, AppState>, ids: Vec<u64>) -> Vec<PageMarks> {
    st.core.page_marks(&ids)
}
