//! Pages that were scanned but not saved when Lectoscan ended (see `lectoscan_app::rescue`): the
//! main window offers them.

use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use lectoscan_app::core::{Core, RescueInfo, Shown};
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

/// The main window's pages are one pile for as long as Lectoscan runs.
static PILE: LazyLock<u64> = LazyLock::new(|| {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default().as_millis() as u64
});

/// Keeps on the disk how the main window shows its pages, and which were taken out (`away`).
#[tauri::command]
pub async fn keep_edits(
    st: State<'_, AppState>,
    pages: Vec<Shown>,
    away: Vec<u64>,
) -> Result<(), String> {
    blocking(&st.core, move |core| core.keep_edits(*PILE, &pages, &away)).await
}
