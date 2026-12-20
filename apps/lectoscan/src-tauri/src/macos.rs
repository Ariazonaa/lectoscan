//! macOS: the app menu at the top of the screen and the Dock icon.
//!
//! The menu has Tauri's usual items (so that copy and paste work in the windows), but its "Quit"
//! goes through Lectoscan's own quit, which asks before discarding scanned pages; the system's
//! "Quit" item would end the app at once. Lectoscan lives in the menu bar: it shows a Dock icon
//! only while the main window is open.

use lectoscan_app::i18n::t;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{ActivationPolicy, AppHandle, Wry};

/// The id of the menu's own "Quit" item.
pub const QUIT_ID: &str = "app-quit";

/// The app menu in the active language.
fn app_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let text = |key: &str| Some(t(key));
    let quit = MenuItem::with_id(app, QUIT_ID, t("menu.quit"), true, Some("CmdOrCtrl+Q"))?;
    let lectoscan = Submenu::with_items(
        app,
        "Lectoscan",
        true,
        &[
            &PredefinedMenuItem::about(app, text("menu.about").as_deref(), None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, text("menu.hide").as_deref())?,
            &PredefinedMenuItem::hide_others(app, text("menu.hide_others").as_deref())?,
            &PredefinedMenuItem::show_all(app, text("menu.show_all").as_deref())?,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        t("menu.edit"),
        true,
        &[
            &PredefinedMenuItem::undo(app, text("menu.undo").as_deref())?,
            &PredefinedMenuItem::redo(app, text("menu.redo").as_deref())?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, text("menu.cut").as_deref())?,
            &PredefinedMenuItem::copy(app, text("menu.copy").as_deref())?,
            &PredefinedMenuItem::paste(app, text("menu.paste").as_deref())?,
            &PredefinedMenuItem::select_all(app, text("menu.select_all").as_deref())?,
        ],
    )?;
    let window = Submenu::with_items(
        app,
        t("menu.window"),
        true,
        &[
            &PredefinedMenuItem::minimize(app, text("menu.minimize").as_deref())?,
            &PredefinedMenuItem::close_window(app, text("menu.close").as_deref())?,
        ],
    )?;
    Menu::with_items(app, &[&lectoscan, &edit, &window])
}

/// Sets the app menu in the active language (at the start and after a language change).
pub fn set_menu(app: &AppHandle) {
    match app_menu(app) {
        Ok(menu) => {
            let _ = app.set_menu(menu);
        }
        Err(e) => eprintln!("Lectoscan: app menu not set: {e}"),
    }
}

/// Shows the Dock icon (and the app menu) while `visible`, otherwise Lectoscan is only the menu
/// bar icon.
pub fn dock(app: &AppHandle, visible: bool) {
    let policy = if visible {
        ActivationPolicy::Regular
    } else {
        ActivationPolicy::Accessory
    };
    let _ = app.set_activation_policy(policy);
}
