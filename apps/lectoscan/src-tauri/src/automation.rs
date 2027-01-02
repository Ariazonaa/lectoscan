//! Scripts and Home Assistant in the desktop app (crate `lectoscan-automation`): the local API on
//! 127.0.0.1 and MQTT, both off until switched on in the settings. The API token and the MQTT
//! password live in the credential store; the token is shown once, when it is made.
//!
//! Scans asked for by a script or a Home Assistant button are saved right away with the profile
//! asked for; what cannot be saved goes to the main window, as nothing may be lost.

use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core, ScanResult};
use lectoscan_app::i18n::{t, tf};
use lectoscan_app::profiles::Profile;
use lectoscan_app::push::{self, Push};
use lectoscan_app::secrets::{AUTOMATION, Kind};
use lectoscan_app::settings::Automation;
use lectoscan_automation::hub::{KeepFuture, Kept};
use lectoscan_automation::mqtt::Link;
use lectoscan_automation::{Event, Hub, Keep, Source, api, mqtt};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tokio::sync::broadcast;

use crate::{AppState, set_progress, set_scanning, show_main, to_main};

/// Hands the pages a script's scan could not save to the main window.
struct ToWindow {
    app: AppHandle,
}

impl Keep for ToWindow {
    fn keep<'a>(
        &'a self,
        core: &'a Core,
        unsaved: ScanResult,
        _: Option<&'a str>,
        _: &'a Profile,
    ) -> KeepFuture<'a> {
        core.log().warn(format!(
            "automation: {} pages could not be saved, they wait in the main window",
            unsaved.pages.len()
        ));
        to_main(&self.app, unsaved);
        show_main(&self.app);
        Box::pin(async { Kept::default() })
    }
}

/// What runs.
#[derive(Default)]
struct Runners {
    api: Option<api::Running>,
    api_error: Option<String>,
    mqtt: Option<mqtt::Running>,
    mqtt_error: Option<String>,
}

/// The automation's state, managed by Tauri.
pub struct AutoState {
    pub hub: Arc<Hub>,
    run: tokio::sync::Mutex<Runners>,
}

impl AutoState {
    pub fn new(core: Arc<Core>, app: &AppHandle) -> AutoState {
        AutoState {
            hub: Hub::new(core, Arc::new(ToWindow { app: app.clone() })),
            run: tokio::sync::Mutex::new(Runners::default()),
        }
    }
}

/// What the settings card shows.
#[derive(Debug, Clone, Serialize)]
pub struct AutomationView {
    /// Where the API listens (`127.0.0.1:8765`), while it runs.
    api: Option<String>,
    /// Why it does not run, in the user's language.
    api_error: Option<String>,
    /// `off`, `connecting`, `connected` or `failed`.
    mqtt: &'static str,
    mqtt_error: Option<String>,
    has_token: bool,
    has_password: bool,
    /// A token made just now: shown once, never again.
    token: Option<String>,
}

fn store_error(e: &str) -> String {
    tf("error.password_store", &[("error", e)])
}

async fn view(st: &AutoState, token: Option<String>) -> AutomationView {
    let store = st.hub.core().secret_store();
    let has = |kind| {
        store
            .get(kind, AUTOMATION)
            .ok()
            .flatten()
            .is_some_and(|s| !s.is_empty())
    };
    let run = st.run.lock().await;
    let (mqtt, mqtt_error) = match run.mqtt.as_ref().map(mqtt::Running::link) {
        None if run.mqtt_error.is_some() => ("failed", run.mqtt_error.clone()),
        None => ("off", None),
        Some(Link::Connecting) => ("connecting", None),
        Some(Link::Connected) => ("connected", None),
        Some(Link::Failed(e)) => ("failed", Some(e)),
    };
    AutomationView {
        api: run.api.as_ref().map(|a| a.addr.to_string()),
        api_error: run.api_error.clone(),
        mqtt,
        mqtt_error,
        has_token: has(Kind::ApiToken),
        has_password: has(Kind::MqttPassword),
        token,
    }
}

/// Stops what runs and starts what the settings switch on. Returns a token made for the API
/// just now (none was stored), to show once.
pub async fn apply(app: &AppHandle) -> Option<String> {
    let st = app.state::<AutoState>();
    let hub = st.hub.clone();
    let core = hub.core().clone();
    let a = core.settings().automation;
    let store = core.secret_store();
    let mut run = st.run.lock().await;
    if let Some(r) = run.api.take() {
        r.stop().await;
    }
    if let Some(m) = run.mqtt.take() {
        m.stop().await;
    }
    run.api_error = None;
    run.mqtt_error = None;
    let mut made = None;
    if a.api {
        let token = match store.get(Kind::ApiToken, AUTOMATION) {
            Ok(Some(t)) if lectoscan_automation::token_ok(&t) => Ok(t),
            Ok(_) => lectoscan_automation::new_token().and_then(|t| {
                store.set(Kind::ApiToken, AUTOMATION, &t)?;
                made = Some(t.clone());
                Ok(t)
            }),
            Err(e) => Err(e),
        };
        match token {
            Ok(token) => {
                let cfg = api::Config {
                    bind: std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                    port: a.api_port,
                    token,
                };
                match api::start(hub.clone(), &cfg).await {
                    Ok(r) => {
                        core.log().info(format!(
                            "API: scripts reach Lectoscan at port {}",
                            r.addr.port()
                        ));
                        run.api = Some(r);
                    }
                    Err(e) => {
                        core.log().error(format!("API: not started: {e}"));
                        run.api_error = Some(tf("settings.auto.failed", &[("error", &e)]));
                    }
                }
            }
            Err(e) => run.api_error = Some(store_error(&e)),
        }
    }
    if a.mqtt && !a.mqtt_url.trim().is_empty() {
        let started =
            lectoscan_automation::installation_uuid(&AppDirs::standard().base).and_then(|uuid| {
                mqtt::start(
                    hub.clone(),
                    &mqtt::Config {
                        url: a.mqtt_url.clone(),
                        user: Some(a.mqtt_user.clone()).filter(|u| !u.is_empty()),
                        password: store.get(Kind::MqttPassword, AUTOMATION).ok().flatten(),
                        ca: None,
                        discovery_prefix: mqtt::DEFAULT_DISCOVERY_PREFIX.to_owned(),
                        uuid,
                    },
                )
            });
        match started {
            Ok(m) => run.mqtt = Some(m),
            Err(e) => {
                core.log().error(format!("MQTT: not started: {e}"));
                run.mqtt_error = Some(tf("settings.auto.failed", &[("error", &e)]));
            }
        }
    }
    made
}

/// Stops the API and says `offline` to the broker (quitting).
pub async fn stop(app: &AppHandle) {
    let st = app.state::<AutoState>();
    let mut run = st.run.lock().await;
    if let Some(r) = run.api.take() {
        r.stop().await;
    }
    if let Some(m) = run.mqtt.take() {
        m.stop().await;
    }
}

/// Shows scans a script or Home Assistant started in the windows' status, as a button scan.
pub async fn follow_scans(app: AppHandle) {
    let mut events = app.state::<AutoState>().hub.subscribe();
    let mut ours = false;
    loop {
        match events.recv().await {
            Ok(Event::ScanStarted {
                source: Source::Api | Source::Mqtt,
                ..
            }) => {
                ours = true;
                set_scanning(&app, true);
            }
            Ok(Event::Page { done, total }) if ours => {
                set_progress(
                    &app,
                    lectoscan_app::core::ScanProgress::Preparing { done, total },
                );
            }
            Ok(Event::ScanFinished {
                source: Source::Api | Source::Mqtt,
                ..
            }) => {
                if ours {
                    set_scanning(&app, false);
                }
                ours = false;
            }
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

#[tauri::command]
pub async fn automation_get(st: State<'_, AutoState>) -> Result<AutomationView, String> {
    Ok(view(&st, None).await)
}

/// Stores the automation settings and the MQTT password (`None`: unchanged, empty: removed),
/// then starts or stops the API and MQTT.
#[tauri::command]
pub async fn automation_set(
    app: AppHandle,
    st: State<'_, AutoState>,
    automation: Automation,
    mqtt_password: Option<String>,
) -> Result<AutomationView, String> {
    if automation.api_port == 0 {
        return Err(t("settings.auto.bad_port"));
    }
    if automation.mqtt {
        mqtt::parse_url(&automation.mqtt_url)
            .map_err(|e| tf("settings.auto.bad_url", &[("error", &e)]))?;
    }
    let core = app.state::<AppState>().core.clone();
    if let Some(p) = mqtt_password {
        let store = core.secret_store();
        let done = if p.is_empty() {
            store.delete(Kind::MqttPassword, AUTOMATION)
        } else {
            store.set(Kind::MqttPassword, AUTOMATION, &p)
        };
        done.map_err(|e| store_error(&e))?;
    }
    let mut s = core.settings();
    s.automation = automation;
    core.set_settings(s)?;
    let made = apply(&app).await;
    Ok(view(&st, made).await)
}

/// The notifications on the phone as the settings show them.
#[derive(Debug, Clone, Serialize)]
pub struct PushView {
    #[serde(flatten)]
    push: Push,
    /// A secret is stored.
    has_token: bool,
}

#[tauri::command]
pub fn push_get(st: State<'_, AppState>) -> PushView {
    PushView {
        push: st.core.settings().push,
        has_token: push::has_token(&st.core),
    }
}

/// Stores the notifications and their secret (`None`: unchanged).
#[tauri::command]
pub fn push_set(
    st: State<'_, AppState>,
    push: Push,
    token: Option<String>,
) -> Result<PushView, String> {
    push::save(&st.core, push, token.as_deref())?;
    Ok(push_get(st))
}

/// Sends a test message with what is typed, without storing it.
#[tauri::command]
pub async fn push_test(
    st: State<'_, AppState>,
    push: Push,
    token: Option<String>,
) -> Result<(), String> {
    push::test(&st.core, push, token.as_deref()).await
}

/// Makes a new API token (the old one stops working at once); shown once.
#[tauri::command]
pub async fn automation_new_token(st: State<'_, AutoState>) -> Result<AutomationView, String> {
    let token = lectoscan_automation::new_token()?;
    st.hub
        .core()
        .secret_store()
        .set(Kind::ApiToken, AUTOMATION, &token)
        .map_err(|e| store_error(&e))?;
    if let Some(r) = st.run.lock().await.api.as_ref() {
        r.set_token(&token);
    }
    st.hub
        .core()
        .log()
        .protect(lectoscan_app::diag::Secret::Id, &token);
    st.hub.core().log().info("API: a new token was made");
    Ok(view(&st, Some(token)).await)
}
