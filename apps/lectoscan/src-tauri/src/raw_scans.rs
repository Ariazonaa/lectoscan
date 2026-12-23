//! Raw scans kept after saving (see `lectoscan_app::raw_scans`): a saved document opened again
//! from them, what is kept for the settings, and the hourly clearing.

use std::sync::Arc;
use std::time::Duration;

use lectoscan_app::core::{Core, PageInfo};
use lectoscan_app::raw_scans::Info;
use tauri::{AppHandle, Manager as _, State};

use crate::AppState;

/// How often those whose time is up are looked for.
const TIDY_EVERY: Duration = Duration::from_secs(3600);

/// Runs `work` on the core off the main thread (it reads, writes or prepares pages).
pub(crate) async fn blocking<R: Send + 'static>(
    core: &Arc<Core>,
    work: impl FnOnce(&Core) -> R + Send + 'static,
) -> Result<R, String> {
    let core = core.clone();
    tauri::async_runtime::spawn_blocking(move || work(&core))
        .await
        .map_err(|e| e.to_string())
}

/// Deletes those that are no longer to be kept, now and every hour while the app runs.
pub async fn tidy(core: Arc<Core>) {
    loop {
        let _ = blocking(&core, Core::tidy_raw_scans).await;
        tokio::time::sleep(TIDY_EVERY).await;
    }
}

/// The pages of the recently saved document `id` for the main window, prepared again from its
/// raw scans with the active profile.
#[tauri::command]
pub async fn recent_again(
    app: AppHandle,
    st: State<'_, AppState>,
    id: u64,
) -> Result<Vec<PageInfo>, String> {
    let pages = blocking(&st.core, move |core| core.recent_again(id)).await??;
    if app.get_webview_window("main").is_none() {
        // closed meanwhile: nobody would ever free them
        st.core
            .discard(&pages.iter().map(|p| p.id).collect::<Vec<_>>());
    }
    Ok(pages)
}

/// What is kept now.
#[tauri::command]
pub async fn raw_scans_info(st: State<'_, AppState>) -> Result<Info, String> {
    blocking(&st.core, Core::raw_scans_info).await
}

/// Deletes all of them now.
#[tauri::command]
pub async fn raw_scans_delete(st: State<'_, AppState>) -> Result<Info, String> {
    blocking(&st.core, Core::delete_raw_scans).await?
}
