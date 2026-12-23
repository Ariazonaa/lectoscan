//! The PaddleOCR models (see `lectoscan_app::text_models`): whether they are here, fetching and
//! deleting them from the settings.

use lectoscan_app::core::Core;
use lectoscan_app::text_models::Info;
use serde::Serialize;
use tauri::{AppHandle, Emitter as _, State};

use crate::AppState;
use crate::raw_scans::blocking;

/// How far the download is, as `text-models-progress`.
#[derive(Clone, Serialize)]
struct Progress {
    done: u64,
    total: u64,
}

/// Whether the models are here and in use.
#[tauri::command]
pub async fn text_models_info(st: State<'_, AppState>) -> Result<Info, String> {
    blocking(&st.core, Core::text_models_info).await
}

/// Fetches them and reads with them from then on.
#[tauri::command]
pub async fn text_models_fetch(app: AppHandle, st: State<'_, AppState>) -> Result<Info, String> {
    let core = st.core.clone();
    let mut shown = 0;
    core.fetch_text_models(|done, total| {
        // about every 2 %
        if done - shown >= total / 50 || done == total {
            shown = done;
            let _ = app.emit("text-models-progress", Progress { done, total });
        }
    })
    .await
}

/// Deletes them; the system's text recognition reads again.
#[tauri::command]
pub async fn text_models_remove(st: State<'_, AppState>) -> Result<Info, String> {
    blocking(&st.core, Core::remove_text_models).await?
}
