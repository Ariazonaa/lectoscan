//! Pages that were scanned but not saved when Lectoscan ended (see `lectoscan_app::rescue`): the
//! main window offers them.

use lectoscan_app::core::{Core, RescueInfo};
use tauri::{AppHandle, State};

use crate::AppState;
use crate::raw_scans::blocking;

/// What an earlier run left.
#[tauri::command]
pub async fn rescue_info(st: State<'_, AppState>) -> Result<RescueInfo, String> {
    blocking(&st.core, Core::rescue_info).await
}

/// Opens those pages in the main window, as a scan's pages come there.
#[tauri::command]
pub async fn rescue_open(app: AppHandle, st: State<'_, AppState>) -> Result<(), String> {
    let result = blocking(&st.core, Core::rescue_open).await?;
    crate::to_main(&app, result);
    Ok(())
}

/// Throws them away.
#[tauri::command]
pub async fn rescue_drop(st: State<'_, AppState>) -> Result<(), String> {
    blocking(&st.core, Core::rescue_drop).await
}
