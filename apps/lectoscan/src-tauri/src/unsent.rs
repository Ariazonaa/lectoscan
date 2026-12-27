//! Finished documents a place did not take yet (see `lectoscan_app::outbox`): the page "Recently
//! saved" shows them. `history-changed` tells the windows when one changed.

use lectoscan_app::core::{Core, Unsent};
use lectoscan_app::i18n::t;
use tauri::State;

use crate::AppState;
use crate::raw_scans::blocking;

/// What waits, oldest first.
#[tauri::command]
pub async fn unsent_list(st: State<'_, AppState>) -> Result<Vec<Unsent>, String> {
    blocking(&st.core, Core::unsent).await
}

/// Tries `id` at once.
#[tauri::command]
pub async fn unsent_now(st: State<'_, AppState>, id: String) -> Result<(), String> {
    there(blocking(&st.core, move |c| c.unsent_now(&id)).await?)
}

/// Throws `id` away.
#[tauri::command]
pub async fn unsent_drop(st: State<'_, AppState>, id: String) -> Result<(), String> {
    there(blocking(&st.core, move |c| c.unsent_drop(&id)).await?)
}

/// Opens the kept file of `id` (the first of several JPEGs) with the system's program.
#[tauri::command]
pub async fn unsent_open(st: State<'_, AppState>, id: String) -> Result<(), String> {
    let file = blocking(&st.core, move |c| c.unsent_file(&id)).await?;
    let (file, _) = file.ok_or_else(|| t("unsent.gone"))?;
    crate::open_path(&file.display().to_string());
    Ok(())
}

fn there(found: bool) -> Result<(), String> {
    if found { Ok(()) } else { Err(t("unsent.gone")) }
}
