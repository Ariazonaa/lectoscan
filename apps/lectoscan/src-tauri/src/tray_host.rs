//! Linux: is there a notification area that shows the tray icon?
//!
//! On Linux the icon goes through libayatana-appindicator. That needs a session D-Bus (without
//! one its set-up blocks the main thread forever) and a StatusNotifier host to show the icon
//! (KDE, XFCE, GNOME only with the AppIndicator extension). Without a host the icon is
//! invisible, so closing the main window has to quit Lectoscan instead of hiding it.

use std::sync::mpsc;
use std::time::Duration;

use zbus::blocking::Connection;
use zbus::blocking::fdo::DBusProxy;
use zbus::names::BusName;

/// Bus name owned by the StatusNotifier watcher whenever a tray host runs.
const WATCHER: &str = "org.kde.StatusNotifierWatcher";

/// The session bus, if there is one, for asking about the tray host.
pub struct TrayHost {
    bus: Option<Connection>,
}

impl TrayHost {
    /// Connects to the session bus; gives up after two seconds.
    pub fn connect() -> Self {
        // Like GLib (which libayatana-appindicator uses): the bus comes from
        // DBUS_SESSION_BUS_ADDRESS or $XDG_RUNTIME_DIR/bus. zbus would also try
        // /run/user/<uid>/bus, a bus GLib does not see, so do not let it.
        let has_address = ["DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR"]
            .iter()
            .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()));
        if !has_address {
            return Self { bus: None };
        }
        // In a thread: a bus that accepts the socket but never answers must not stop the start.
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let bus = zbus::blocking::connection::Builder::session()
                .and_then(|b| b.method_timeout(Duration::from_secs(1)).build());
            let _ = tx.send(bus.ok());
        });
        let bus = rx.recv_timeout(Duration::from_secs(2)).ok().flatten();
        Self { bus }
    }

    /// The session bus answers; only then may the tray icon be set up.
    pub fn has_bus(&self) -> bool {
        self.bus.is_some()
    }

    /// A tray host runs right now. Asked on every close rather than once at start: after
    /// logging in, Lectoscan (autostart) can be up before the desktop's panel.
    pub fn present(&self) -> bool {
        let Some(bus) = &self.bus else { return false };
        let Ok(name) = BusName::try_from(WATCHER) else {
            return false;
        };
        DBusProxy::new(bus)
            .ok()
            .and_then(|p| p.name_has_owner(name).ok())
            .unwrap_or(false)
    }
}
