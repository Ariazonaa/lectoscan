//! The notification after saving while no Lectoscan window is in view: a Windows toast, a Linux
//! desktop notification (D-Bus `org.freedesktop.Notifications`). Its text names the file and
//! its folder only (see `lectoscan_app::after_save::notification_text`); a click opens the file.
//!
//! `tauri-plugin-notification` cannot tell a click on desktop systems, so both talk to the
//! system directly. Each new notification replaces the one before.

use std::path::PathBuf;

/// Shows `body` under the title "Lectoscan"; a click opens `click`. `app_id` is the app's
/// identifier, which the installer gives the Start menu shortcut (Windows shows toasts only
/// for a known app). Runs in a thread of its own: the system may take a moment.
pub fn show(app_id: String, body: String, click: Option<PathBuf>) {
    std::thread::spawn(move || {
        if let Err(e) = imp::show(&app_id, &body, click) {
            eprintln!("Lectoscan: notification not shown: {e}");
        }
    });
}

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use lectoscan_app::after_save::{Launch, Runner as _, System, toast_xml};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::{HSTRING, IInspectable};

    /// The toast shown last, kept so that its click handler lives while it can be clicked.
    static LAST: Mutex<Option<ToastNotification>> = Mutex::new(None);

    pub fn show(app_id: &str, body: &str, click: Option<PathBuf>) -> windows::core::Result<()> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(toast_xml(body)))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        // the same tag: a new one replaces the one before in the notification centre
        toast.SetTag(&HSTRING::from("saved"))?;
        toast.SetGroup(&HSTRING::from("lectoscan"))?;
        if let Some(path) = click {
            toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
                move |_, _| {
                    let _ = System.run(&Launch::Open(path.clone()));
                    Ok(())
                },
            ))?;
        }
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))?
            .Show(&toast)?;
        *LAST.lock().unwrap_or_else(|p| p.into_inner()) = Some(toast);
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::{Mutex, Once, OnceLock};
    use std::time::Duration;

    use lectoscan_app::after_save::{Launch, Runner as _, System, escape_markup};
    use lectoscan_app::i18n::t;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::Value;

    const NAME: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";

    /// The session bus, and what a click on each notification opens.
    struct Bus {
        conn: Connection,
        clicks: Mutex<HashMap<u32, PathBuf>>,
        /// The id of the notification shown last: the next one replaces it.
        last: Mutex<u32>,
    }

    fn bus() -> Option<&'static Bus> {
        static BUS: OnceLock<Option<Bus>> = OnceLock::new();
        let bus = BUS
            .get_or_init(|| {
                let conn = zbus::blocking::connection::Builder::session()
                    .ok()?
                    .method_timeout(Duration::from_secs(5))
                    .build()
                    .ok()?;
                Some(Bus {
                    conn,
                    clicks: Mutex::new(HashMap::new()),
                    last: Mutex::new(0),
                })
            })
            .as_ref()?;
        static LISTEN: Once = Once::new();
        LISTEN.call_once(|| {
            std::thread::spawn(move || listen(bus));
        });
        Some(bus)
    }

    fn proxy(conn: &Connection) -> zbus::Result<Proxy<'static>> {
        Proxy::new(conn, NAME, PATH, NAME)
    }

    /// Opens what a clicked notification names, for as long as Lectoscan runs.
    fn listen(bus: &'static Bus) {
        let Ok(proxy) = proxy(&bus.conn) else {
            return;
        };
        let Ok(signals) = proxy.receive_signal("ActionInvoked") else {
            return;
        };
        for msg in signals {
            let Ok((id, key)) = msg.body().deserialize::<(u32, String)>() else {
                continue;
            };
            if key != "default" {
                continue;
            }
            let path = bus
                .clicks
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&id);
            if let Some(path) = path {
                let _ = System.run(&Launch::Open(path));
            }
        }
    }

    pub fn show(_app_id: &str, body: &str, click: Option<PathBuf>) -> Result<(), String> {
        let bus = bus().ok_or("no session bus")?;
        let proxy = proxy(&bus.conn).map_err(|e| e.to_string())?;
        let open = t("common.open");
        // "default" is the click on the notification itself
        let actions: Vec<&str> = if click.is_some() {
            vec!["default", open.as_str()]
        } else {
            Vec::new()
        };
        let hints: HashMap<&str, Value> = HashMap::new();
        let replaces = *bus.last.lock().unwrap_or_else(|p| p.into_inner());
        let id: u32 = proxy
            .call(
                "Notify",
                &(
                    "Lectoscan",
                    replaces,
                    "",
                    "Lectoscan",
                    escape_markup(body),
                    actions,
                    hints,
                    -1i32,
                ),
            )
            .map_err(|e| e.to_string())?;
        *bus.last.lock().unwrap_or_else(|p| p.into_inner()) = id;
        let mut clicks = bus.clicks.lock().unwrap_or_else(|p| p.into_inner());
        clicks.clear();
        if let Some(path) = click {
            clicks.insert(id, path);
        }
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use std::path::PathBuf;

    pub fn show(_app_id: &str, _body: &str, _click: Option<PathBuf>) -> Result<(), String> {
        Ok(())
    }
}
