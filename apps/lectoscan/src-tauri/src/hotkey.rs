//! The "Scan" keyboard shortcut (setting `scan_hotkey`): registered with the system through
//! `tauri-plugin-global-shortcut`, so it works with the window hidden. A shortcut another program
//! holds already cannot be registered; the settings show that (see [`HotkeyView`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use lectoscan_app::diag::Log;
use lectoscan_app::hotkey;
use lectoscan_app::settings::Settings;
use serde::Serialize;
use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_global_shortcut::{GlobalShortcutExt as _, ShortcutState};

/// What the settings show about the shortcut.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HotkeyView {
    /// `off`, `active`, `paused` (while its field is being typed in), `taken` (another program
    /// holds it) or `failed` (the system refused it for another reason).
    pub state: &'static str,
    /// The shortcut as written in the settings (`Ctrl+Alt+S`).
    pub keys: String,
    /// The system's own words when registering failed.
    pub error: Option<String>,
}

/// The shortcut's state, kept by the app.
#[derive(Default)]
pub struct HotkeyState {
    view: Mutex<HotkeyView>,
    /// Set from the press until its scan is over: a key held down or pressed again meanwhile
    /// starts nothing.
    busy: AtomicBool,
    /// Set while the shortcut's field in the settings has the focus: the shortcut stays
    /// unregistered, so pressing it there records it instead of starting a scan.
    paused: AtomicBool,
}

impl HotkeyState {
    /// The state as the settings show it.
    pub fn view(&self) -> HotkeyView {
        self.view.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, v: HotkeyView) {
        *self.view.lock().unwrap_or_else(|e| e.into_inner()) = v;
    }

    /// Claims the shortcut for one scan; `false` while a scan it started still runs.
    pub fn start(&self) -> bool {
        !self.busy.swap(true, Ordering::SeqCst)
    }

    /// The scan the shortcut started is over.
    pub fn done(&self) {
        self.busy.store(false, Ordering::SeqCst);
    }

    /// Pauses the shortcut (its field has the focus) or ends the pause; see [`apply`].
    pub fn pause(&self, pause: bool) {
        self.paused.store(pause, Ordering::SeqCst);
    }

    fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }
}

/// The plugin; `pressed` runs on every press of the registered shortcut (not on its release).
pub fn plugin(pressed: fn(&AppHandle)) -> TauriPlugin<Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(move |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                pressed(app);
            }
        })
        .build()
}

/// What registering `keys` came to, from the plugin's error (see [`apply`]).
fn outcome(keys: &str, result: Result<(), String>) -> HotkeyView {
    match result {
        Ok(()) => HotkeyView {
            state: "active",
            keys: keys.to_owned(),
            error: None,
        },
        Err(e) => HotkeyView {
            // global-hotkey: "HotKey already registered" when Windows says another program
            // holds the combination (and when this app holds it twice, which `apply` avoids)
            state: if e.contains("already registered") {
                "taken"
            } else {
                "failed"
            },
            keys: keys.to_owned(),
            error: Some(e),
        },
    }
}

/// Registers the shortcut the settings ask for, in place of any earlier one, or none when it is
/// off or paused (see [`HotkeyState::pause`]). Returns what the settings show.
pub fn apply(app: &AppHandle, settings: &Settings, log: &Log) -> HotkeyView {
    let paused = app.try_state::<HotkeyState>().is_some_and(|st| st.paused());
    let gs = app.global_shortcut();
    if let Err(e) = gs.unregister_all() {
        log.warn(format!("scan shortcut: removing the old one failed: {e}"));
    }
    let keys = hotkey::normalize(&settings.scan_hotkey_keys)
        .unwrap_or_else(|| settings.scan_hotkey_keys.clone());
    let view = if !settings.scan_hotkey {
        HotkeyView {
            state: "off",
            keys,
            error: None,
        }
    } else if paused {
        HotkeyView {
            state: "paused",
            keys,
            error: None,
        }
    } else {
        let v = outcome(
            &keys,
            gs.register(hotkey::plugin_form(&keys).as_str())
                .map_err(|e| e.to_string()),
        );
        match v.state {
            "active" => log.info(format!("scan shortcut {keys} is active")),
            _ => log.warn(format!(
                "scan shortcut {keys} not registered: {}",
                v.error.as_deref().unwrap_or_default()
            )),
        }
        v
    };
    if let Some(st) = app.try_state::<HotkeyState>() {
        st.set(view.clone());
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_held_by_another_program_is_taken() {
        let v = outcome(
            "Ctrl+Alt+S",
            Err("HotKey already registered: HotKey { mods: ... }".into()),
        );
        assert_eq!((v.state, v.keys.as_str()), ("taken", "Ctrl+Alt+S"));
        assert!(v.error.is_some());
        let v = outcome("Ctrl+Alt+S", Err("Unable to register hotkey: 5".into()));
        assert_eq!(v.state, "failed");
        assert_eq!(outcome("Ctrl+Alt+S", Ok(())).state, "active");
    }

    #[test]
    fn one_scan_per_press_at_a_time() {
        let st = HotkeyState::default();
        assert!(st.start());
        assert!(!st.start(), "held or pressed again during the scan");
        st.done();
        assert!(st.start());
    }
}
