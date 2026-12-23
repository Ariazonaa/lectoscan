//! MQTT with Home Assistant discovery: the scanner's state, the document saved last, an event
//! per saved or failed scan, and a button per profile that scans with it.
//!
//! Topics, `<id>` being the first eight hex digits of the installation's UUID (no serial number,
//! no address):
//!
//! - `lectoscan/<id>/availability`: `online`, `offline` (retained; the broker sets `offline` when
//!   Lectoscan goes away without saying so)
//! - `lectoscan/<id>/state`: `{"connected", "scanning", "paper", "connection", "profile",
//!   "pages_total"}` (retained)
//! - `lectoscan/<id>/last`: the document saved last, `{"name", "pages", "time", "profile"}`
//!   (retained)
//! - `lectoscan/<id>/event`: `{"event_type": "scan_saved" | "scan_failed", ...}`
//! - `lectoscan/<id>/scan/<profile>`: `PRESS` here scans with that profile (retained messages
//!   are ignored)
//! - `homeassistant/<component>/lectoscan_<id>/<object>/config`: discovery (retained)
//!
//! Never the text of a document, never a file's content or path.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lectoscan_app::i18n::{t, tf};
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::hub::{Document, Event, Hub, Job, ProfileView, Source, Status};

pub mod client;

/// Home Assistant's discovery prefix unless set otherwise.
pub const DEFAULT_DISCOVERY_PREFIX: &str = "homeassistant";
/// How often the state is compared with what was published.
const TICK: Duration = Duration::from_secs(1);
/// Pause before the next try when the broker cannot be reached.
const RETRY: Duration = Duration::from_secs(5);
/// What the buttons send.
pub const PRESS: &str = "PRESS";
/// How often the broker hears from Lectoscan at least (a ping when nothing else is sent).
const KEEP_ALIVE: Duration = Duration::from_secs(30);

/// How to reach the broker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// `mqtt://host[:port]` (1883) or `mqtts://host[:port]` (8883, TLS).
    pub url: String,
    pub user: Option<String>,
    pub password: Option<String>,
    /// More certificate authorities (a PEM file) for `mqtts://`, besides the system's.
    pub ca: Option<PathBuf>,
    /// Home Assistant's discovery prefix.
    pub discovery_prefix: String,
    /// The installation's UUID (see [`crate::installation_uuid`]).
    pub uuid: String,
}

/// The broker's address from [`Config::url`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broker {
    pub host: String,
    pub port: u16,
    pub tls: bool,
}

/// Reads `mqtt://host:port` or `mqtts://host:port`; a bare `host[:port]` is plain MQTT.
pub fn parse_url(url: &str) -> Result<Broker, String> {
    let url = url.trim();
    let (tls, rest) = match url.split_once("://") {
        Some((scheme, rest)) => match scheme.to_ascii_lowercase().as_str() {
            "mqtt" | "tcp" => (false, rest),
            "mqtts" | "ssl" | "tls" => (true, rest),
            other => {
                return Err(format!(
                    "unknown scheme \"{other}\": use mqtt:// or mqtts://"
                ));
            }
        },
        None => (false, url),
    };
    if rest.contains('@') {
        return Err("put the user name and password into their own fields, not the address".into());
    }
    let rest = rest.trim_end_matches('/');
    if rest.is_empty() || rest.contains('/') || rest.contains('?') {
        return Err("the broker's address must be host or host:port".into());
    }
    let default = if tls { 8883 } else { 1883 };
    let (host, port) = if let Some(v6) = rest.strip_prefix('[') {
        let (ip, tail) = v6
            .split_once(']')
            .ok_or_else(|| "an IPv6 address needs its closing bracket".to_owned())?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse().map_err(|_| format!("\"{p}\" is no port"))?,
            None if tail.is_empty() => default,
            None => return Err("the broker's address must be host or host:port".into()),
        };
        (ip.to_owned(), port)
    } else {
        match rest.rsplit_once(':') {
            Some((h, p)) => (
                h.to_owned(),
                p.parse().map_err(|_| format!("\"{p}\" is no port"))?,
            ),
            None => (rest.to_owned(), default),
        }
    };
    if host.is_empty() || port == 0 {
        return Err("the broker's address must be host or host:port".into());
    }
    Ok(Broker { host, port, tls })
}

/// The topic names of one installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topics {
    /// `lectoscan/<id>`
    pub base: String,
    /// The discovery prefix.
    pub discovery: String,
    /// `lectoscan_<id>`: the device's identifier and the discovery node.
    pub node: String,
}

impl Topics {
    pub fn new(uuid: &str, discovery_prefix: &str) -> Topics {
        let id = crate::short_id(uuid);
        let discovery = discovery_prefix.trim().trim_matches('/');
        Topics {
            base: format!("lectoscan/{id}"),
            discovery: if discovery.is_empty() {
                DEFAULT_DISCOVERY_PREFIX.to_owned()
            } else {
                discovery.to_owned()
            },
            node: format!("lectoscan_{id}"),
        }
    }

    pub fn availability(&self) -> String {
        format!("{}/availability", self.base)
    }

    pub fn state(&self) -> String {
        format!("{}/state", self.base)
    }

    pub fn last(&self) -> String {
        format!("{}/last", self.base)
    }

    pub fn event(&self) -> String {
        format!("{}/event", self.base)
    }

    /// The command topic of the profile with the topic key `key` (see [`profile_key`]).
    pub fn command(&self, key: &str) -> String {
        format!("{}/scan/{key}", self.base)
    }

    /// The discovery topic of `object` of `component`.
    pub fn config(&self, component: &str, object: &str) -> String {
        format!(
            "{}/{component}/{}/{object}/config",
            self.discovery, self.node
        )
    }

    /// Home Assistant's birth and last-will topic.
    pub fn ha_status(&self) -> String {
        format!("{}/status", self.discovery)
    }
}

/// A profile's id as a topic level: letters, digits, `-` and `_` only.
pub fn profile_key(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The device every entity belongs to.
fn device(t: &Topics, version: &str, model: Option<&str>) -> Value {
    json!({
        "identifiers": [t.node],
        "name": "Lectoscan",
        "manufacturer": "Lectoscan",
        "model": model.unwrap_or("ScanSnap"),
        "sw_version": version,
    })
}

/// What Home Assistant shows as the source of the discovery.
fn origin(version: &str) -> Value {
    json!({
        "name": "Lectoscan",
        "sw_version": version,
        "support_url": "https://lectoscan.com/guide.html#automation",
    })
}

/// One entity's discovery message: `fields` with the parts every entity has.
fn entity(
    t: &Topics,
    version: &str,
    model: Option<&str>,
    object: &str,
    mut fields: Value,
) -> Value {
    if let Value::Object(m) = &mut fields {
        m.insert("unique_id".into(), json!(format!("{}_{object}", t.node)));
        m.insert("availability_topic".into(), json!(t.availability()));
        m.insert("has_entity_name".into(), json!(true));
        m.insert("device".into(), device(t, version, model));
        m.insert("origin".into(), origin(version));
    }
    fields
}

/// The object id of a profile's button.
pub fn button_object(key: &str) -> String {
    format!("scan_{key}")
}

/// Every discovery message (topic, payload) for `profiles`, in the user's language: three
/// binary sensors, the last document, the event entity and a button per profile. `model`: the
/// scanner's name, once known.
pub fn discovery(
    tp: &Topics,
    profiles: &[ProfileView],
    version: &str,
    model: Option<&str>,
) -> Vec<(String, Value)> {
    let flag = |key: &str| format!("{{{{ 'ON' if value_json.{key} else 'OFF' }}}}");
    let mut out = vec![
        (
            tp.config("binary_sensor", "scanning"),
            entity(
                tp,
                version,
                model,
                "scanning",
                json!({
                    "name": t("automation.ha.scanning"),
                    "state_topic": tp.state(),
                    "value_template": flag("scanning"),
                    "device_class": "running",
                    "icon": "mdi:scanner",
                }),
            ),
        ),
        (
            tp.config("binary_sensor", "paper"),
            entity(
                tp,
                version,
                model,
                "paper",
                json!({
                    "name": t("automation.ha.paper"),
                    "state_topic": tp.state(),
                    "value_template": flag("paper"),
                    "icon": "mdi:tray-full",
                }),
            ),
        ),
        (
            tp.config("binary_sensor", "connected"),
            entity(
                tp,
                version,
                model,
                "connected",
                json!({
                    "name": t("automation.ha.connected"),
                    "state_topic": tp.state(),
                    "value_template": flag("connected"),
                    "device_class": "connectivity",
                    "entity_category": "diagnostic",
                }),
            ),
        ),
        (
            tp.config("sensor", "last_document"),
            entity(
                tp,
                version,
                model,
                "last_document",
                json!({
                    "name": t("automation.ha.last"),
                    "state_topic": tp.last(),
                    "value_template": "{{ value_json.name }}",
                    "json_attributes_topic": tp.last(),
                    "icon": "mdi:file-document-outline",
                }),
            ),
        ),
        (
            tp.config("event", "scan"),
            entity(
                tp,
                version,
                model,
                "scan",
                json!({
                    "name": t("automation.ha.event"),
                    "state_topic": tp.event(),
                    "event_types": ["scan_saved", "scan_failed"],
                    "icon": "mdi:file-check-outline",
                }),
            ),
        ),
    ];
    for p in profiles {
        let key = profile_key(&p.id);
        let object = button_object(&key);
        out.push((
            tp.config("button", &object),
            entity(
                tp,
                version,
                model,
                &object,
                json!({
                    "name": tf("automation.ha.button", &[("name", &p.name)]),
                    "command_topic": tp.command(&key),
                    "payload_press": PRESS,
                    "icon": "mdi:scanner",
                }),
            ),
        ));
    }
    out
}

/// The state topic's payload.
pub fn state_payload(s: &Status) -> Value {
    json!({
        "connected": s.connected,
        "scanning": s.scanning,
        "paper": s.paper,
        "connection": s.connection,
        "profile": s.profile,
        "pages_total": s.pages_total,
    })
}

/// The last document's payload: its name, pages, time and profile; no path, no text.
pub fn last_payload(d: Option<&Document>) -> Value {
    match d {
        Some(d) => json!({
            "name": d.name,
            "pages": d.pages,
            "time": d.time,
            "profile": d.profile,
        }),
        None => json!({ "name": "", "pages": 0, "time": null, "profile": "" }),
    }
}

/// The event topic's payload for `e`, if it is one Home Assistant hears of.
pub fn event_payload(e: &Event) -> Option<Value> {
    match e {
        Event::Saved(d) => {
            let mut v = last_payload(Some(d));
            v["event_type"] = json!("scan_saved");
            Some(v)
        }
        Event::ScanFailed {
            profile, message, ..
        } => Some(json!({
            "event_type": "scan_failed",
            "profile": profile,
            "message": message,
        })),
        _ => None,
    }
}

/// The TLS setup for `mqtts://`: the system's certificate store (and the authorities in `ca`),
/// with the ring crypto the rest of the app uses.
/// ring as in the rest of the app (see `lectoscan_app::paperless`); rustls marks it deprecated
/// only because it lacks the post-quantum key exchange.
#[allow(deprecated)]
fn tls_config(ca: Option<&Path>) -> Result<rustls::ClientConfig, String> {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = match ca {
        None => rustls_platform_verifier::Verifier::new(provider.clone()),
        Some(path) => {
            let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .collect::<Result<_, _>>()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if certs.is_empty() {
                return Err(format!("{} holds no certificate", path.display()));
            }
            rustls_platform_verifier::Verifier::new_with_extra_roots(certs, provider.clone())
        }
    }
    .map_err(|e| format!("TLS: {e}"))?;
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth())
}

/// The connection's state, for the settings and `check`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Connected,
    /// Not connected, with the reason (English, as logged).
    Failed(String),
}

/// A running MQTT connection.
pub struct Running {
    link: Arc<Mutex<Link>>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Running {
    pub fn link(&self) -> Link {
        lock(&self.link).clone()
    }

    /// Says `offline`, disconnects and stops.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
    }

    /// Ends at once without a word, as a crash would (tests: the broker publishes the last
    /// will).
    pub fn kill(self) {
        self.task.abort();
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Starts publishing for `hub`; the connection is kept up (tried again every few seconds)
/// until [`Running::stop`].
pub fn start(hub: Arc<Hub>, cfg: &Config) -> Result<Running, String> {
    let broker = parse_url(&cfg.url)?;
    let topics = Topics::new(&cfg.uuid, &cfg.discovery_prefix);
    let tls = if broker.tls {
        Some(Arc::new(tls_config(cfg.ca.as_deref())?))
    } else if cfg.ca.is_some() {
        return Err("a certificate file needs an mqtts:// address".into());
    } else {
        None
    };
    let user = cfg.user.clone().filter(|u| !u.is_empty());
    let password = cfg.password.clone().filter(|p| !p.is_empty());
    if let Some(p) = &password {
        hub.core().log().protect(lectoscan_app::diag::Secret::Id, p);
    }
    let opts = client::Options {
        host: broker.host,
        port: broker.port,
        tls,
        client_id: format!("lectoscan-{}", crate::short_id(&cfg.uuid)),
        // a password without a user name is not allowed in MQTT 3.1.1
        password: user.as_ref().and(password),
        user,
        will: Some((topics.availability(), b"offline".to_vec(), true)),
        keep_alive: KEEP_ALIVE,
    };
    let link = Arc::new(Mutex::new(Link::Connecting));
    let (stop, rx) = watch::channel(false);
    let task = tokio::spawn(run(hub, opts, topics, rx, link.clone()));
    Ok(Running { link, stop, task })
}

/// What has been published, to publish again only what changed.
#[derive(Default)]
struct Published {
    state: Option<Value>,
    /// The profiles' ids and names the buttons were made for.
    profiles: Option<Vec<(String, String)>>,
    /// The scanner's name the entities were made with.
    model: Option<&'static str>,
}

/// What the buttons depend on.
fn button_names(profiles: &[ProfileView]) -> Vec<(String, String)> {
    profiles
        .iter()
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect()
}

/// A message to send: topic, payload, retained.
type Out = (String, Vec<u8>, bool);

/// What to publish, decided without waiting for the network: the messages are collected in
/// `outbox` and sent by [`run`].
struct Session {
    hub: Arc<Hub>,
    topics: Topics,
    published: Published,
    outbox: Vec<Out>,
    version: &'static str,
}

impl Session {
    fn send(&mut self, topic: String, payload: Vec<u8>, retain: bool) {
        self.outbox.push((topic, payload, retain));
    }

    fn send_json(&mut self, topic: String, v: &Value, retain: bool) {
        self.send(topic, v.to_string().into_bytes(), retain);
    }

    /// Everything, after (re)connecting or Home Assistant's restart.
    fn publish_all(&mut self) {
        self.send(self.topics.availability(), b"online".to_vec(), true);
        self.published = Published::default();
        self.publish_discovery();
        self.publish_state();
        let last = self.hub.status().last_scan;
        self.send_json(self.topics.last(), &last_payload(last.as_ref()), true);
    }

    fn model(&self) -> Option<&'static str> {
        self.hub.core().model().map(|m| m.name)
    }

    fn publish_discovery(&mut self) {
        let model = self.model();
        let profiles = self.hub.profiles();
        let now: BTreeSet<String> = profiles
            .iter()
            .map(|p| button_object(&profile_key(&p.id)))
            .collect();
        // buttons of profiles deleted meanwhile go away
        let gone: Vec<String> = self
            .published
            .profiles
            .iter()
            .flatten()
            .map(|(id, _)| button_object(&profile_key(id)))
            .filter(|object| !now.contains(object))
            .collect();
        for object in gone {
            self.send(self.topics.config("button", &object), Vec::new(), true);
        }
        for (topic, payload) in discovery(&self.topics, &profiles, self.version, model) {
            self.send_json(topic, &payload, true);
        }
        self.published.profiles = Some(button_names(&profiles));
        self.published.model = model;
    }

    fn publish_state(&mut self) {
        let state = state_payload(&self.hub.status());
        if self.published.state.as_ref() != Some(&state) {
            self.send_json(self.topics.state(), &state, true);
            self.published.state = Some(state);
        }
    }

    /// Something changed: the state, the profiles, the scanner.
    fn tick(&mut self) {
        self.publish_state();
        if self.published.profiles.as_ref() != Some(&button_names(&self.hub.profiles()))
            || self.published.model != self.model()
        {
            self.publish_discovery();
        }
    }

    fn on_event(&mut self, e: &Event) {
        if let Event::Saved(d) = e {
            self.send_json(self.topics.last(), &last_payload(Some(d)), true);
        }
        if let Some(p) = event_payload(e) {
            self.send_json(self.topics.event(), &p, false);
        }
        self.publish_state();
    }

    fn on_message(&mut self, topic: &str, payload: &[u8], retain: bool) {
        if topic == self.topics.ha_status() {
            if payload == b"online" {
                self.publish_all();
            }
            return;
        }
        let commands = format!("{}/scan/", self.topics.base);
        if let Some(key) = topic.strip_prefix(&commands) {
            // a retained command would scan at every connect; an empty message is how a retained
            // one is taken off the broker, and reaches the subscribers too
            if retain
                || !String::from_utf8_lossy(payload)
                    .trim()
                    .eq_ignore_ascii_case(PRESS)
            {
                return;
            }
            let Some(profile) = self
                .hub
                .profiles()
                .into_iter()
                .find(|q| profile_key(&q.id) == key)
            else {
                self.hub
                    .core()
                    .log()
                    .warn("MQTT: a scan was asked for a profile that does not exist");
                return;
            };
            self.hub
                .core()
                .log()
                .info("MQTT: scan asked for by a button");
            let hub = self.hub.clone();
            tokio::spawn(async move {
                if let Err(r) = hub.scan(Job::Profile(profile.id), Source::Mqtt).await {
                    hub.core()
                        .log()
                        .warn(format!("MQTT: scan not started: {}", r.message()));
                }
            });
            return;
        }
        // buttons left from an earlier run whose profile is gone (retained at the broker)
        let prefix = format!("{}/button/{}/", self.topics.discovery, self.topics.node);
        if let Some(object) = topic
            .strip_prefix(&prefix)
            .and_then(|r| r.strip_suffix("/config"))
            && !payload.is_empty()
        {
            let current = self
                .hub
                .profiles()
                .iter()
                .any(|q| button_object(&profile_key(&q.id)) == object);
            if !current {
                self.send(topic.to_owned(), Vec::new(), true);
            }
        }
    }

    fn subscriptions(&self) -> Vec<String> {
        vec![
            format!("{}/scan/+", self.topics.base),
            self.topics.ha_status(),
            format!(
                "{}/button/{}/+/config",
                self.topics.discovery, self.topics.node
            ),
        ]
    }
}

/// Sends what `s` collected.
async fn flush(s: &mut Session, conn: &mut client::Conn) -> Result<(), String> {
    for (topic, payload, retain) in std::mem::take(&mut s.outbox) {
        conn.publish(&topic, &payload, retain).await?;
    }
    Ok(())
}

/// Waits until a stop is asked for (or nobody can ask any more).
async fn stop_asked(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|s| *s).await;
}

/// How one connection ended.
enum End {
    /// A stop was asked for.
    Stop,
    /// The connection broke, with the reason.
    Lost(String),
}

/// Serves one open connection until it breaks or a stop is asked for.
async fn serve(
    s: &mut Session,
    conn: &mut client::Conn,
    events: &mut broadcast::Receiver<Event>,
    stop: &mut watch::Receiver<bool>,
) -> End {
    if let Err(e) = conn.subscribe(&s.subscriptions()).await {
        return End::Lost(e);
    }
    s.publish_all();
    let mut tick = tokio::time::interval(TICK);
    let mut last_sent = Instant::now();
    let mut last_heard = Instant::now();
    loop {
        let step: Result<(), String> = tokio::select! {
            () = stop_asked(stop) => return End::Stop,
            got = conn.recv() => match got {
                Some(Ok(client::Incoming::Publish { topic, payload, retain, qos, id })) => {
                    last_heard = Instant::now();
                    s.on_message(&topic, &payload, retain);
                    match (qos, id) {
                        (1, Some(id)) => conn.ack(id).await,
                        _ => Ok(()),
                    }
                }
                Some(Ok(client::Incoming::Other(_))) => {
                    last_heard = Instant::now();
                    Ok(())
                }
                Some(Err(e)) => Err(e),
                None => Err("the connection ended".to_owned()),
            },
            e = events.recv() => match e {
                Ok(e) => {
                    s.on_event(&e);
                    Ok(())
                }
                Err(broadcast::error::RecvError::Lagged(_)) => Ok(()),
                Err(broadcast::error::RecvError::Closed) => return End::Stop,
            },
            _ = tick.tick() => {
                s.tick();
                if last_heard.elapsed() > KEEP_ALIVE * 3 / 2 {
                    Err("the broker stopped answering".to_owned())
                } else if last_sent.elapsed() >= KEEP_ALIVE && s.outbox.is_empty() {
                    last_sent = Instant::now();
                    conn.ping().await
                } else {
                    Ok(())
                }
            }
        };
        if !s.outbox.is_empty() {
            last_sent = Instant::now();
        }
        if let Err(e) = step.and(flush(s, conn).await) {
            return End::Lost(e);
        }
    }
}

async fn run(
    hub: Arc<Hub>,
    opts: client::Options,
    topics: Topics,
    mut stop: watch::Receiver<bool>,
    link: Arc<Mutex<Link>>,
) {
    let mut events = hub.subscribe();
    let mut s = Session {
        hub: hub.clone(),
        topics,
        published: Published::default(),
        outbox: Vec::new(),
        version: env!("CARGO_PKG_VERSION"),
    };
    let mut last_error: Option<String> = None;
    loop {
        let opened = tokio::select! {
            () = stop_asked(&mut stop) => break,
            c = client::Conn::connect(&opts) => c,
        };
        let why = match opened {
            Ok(mut conn) => {
                last_error = None;
                *lock(&link) = Link::Connected;
                hub.core().log().info("MQTT: connected to the broker");
                // events from while it was away are old news; the state is published anew
                events = events.resubscribe();
                match serve(&mut s, &mut conn, &mut events, &mut stop).await {
                    End::Stop => {
                        // say goodbye, so the broker does not need the last will
                        s.outbox.clear();
                        let _ = conn
                            .publish(&s.topics.availability(), b"offline", true)
                            .await;
                        conn.disconnect().await;
                        break;
                    }
                    End::Lost(e) => e,
                }
            }
            Err(e) => e,
        };
        s.outbox.clear();
        if last_error.as_deref() != Some(why.as_str()) {
            hub.core()
                .log()
                .warn(format!("MQTT: no connection to the broker: {why}"));
            last_error = Some(why.clone());
        }
        *lock(&link) = Link::Failed(why);
        tokio::select! {
            () = stop_asked(&mut stop) => break,
            () = tokio::time::sleep(RETRY) => {}
        }
    }
    hub.core().log().info("MQTT: stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn home_assistant_learns_the_model_when_the_scanner_connects() {
        use lectoscan_app::core::{AppDirs, Core};
        use lectoscan_net::fake::{FakeModel, FakeScanner};
        let dir = std::env::temp_dir().join(format!("lectoscan-mqtt-model-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let identity = json!({
            "host_id": "1122334455667788",
            "host_mac": "020000000001",
            "host_port": 0,
            "json_calls": [
                {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
                {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
            ]
        });
        std::fs::write(dir.join("identity.json"), identity.to_string()).unwrap();
        let (ep, _h) = FakeScanner::start_as(FakeModel::Ix1500).await;
        let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
        let mut s = Session {
            hub: Hub::new(core.clone(), Arc::new(crate::hub::Forget)),
            topics: Topics::new("4f1c2d3e-0000-4000-8000-000000000000", "homeassistant"),
            published: Published::default(),
            outbox: Vec::new(),
            version: "0.0.0",
        };
        // the model each entity names
        let named = |s: &mut Session| -> Vec<Value> {
            std::mem::take(&mut s.outbox)
                .iter()
                .filter(|(topic, _, _)| topic.ends_with("/config"))
                .map(|(_, p, _)| {
                    serde_json::from_slice::<Value>(p).unwrap()["device"]["model"].clone()
                })
                .collect()
        };
        s.publish_all();
        let first = named(&mut s);
        assert!(
            !first.is_empty() && first.iter().all(|m| m == "ScanSnap"),
            "{first:?}"
        );
        core.connect().await;
        s.tick();
        let then = named(&mut s);
        assert_eq!(then.len(), first.len());
        assert!(then.iter().all(|m| m == "ScanSnap iX1500"), "{then:?}");
        s.tick();
        assert!(named(&mut s).is_empty(), "told once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broker_addresses() {
        let b = |s: &str| parse_url(s).unwrap();
        assert_eq!(
            b("mqtt://broker.lan"),
            Broker {
                host: "broker.lan".into(),
                port: 1883,
                tls: false
            }
        );
        assert_eq!(b("mqtts://192.0.2.5").port, 8883);
        assert!(b("MQTTS://192.0.2.5:9000").tls);
        assert_eq!(b("192.0.2.5:1884").port, 1884);
        assert_eq!(b("mqtt://[2001:db8::1]:1883/").host, "2001:db8::1");
        assert_eq!(b("mqtt://[2001:db8::1]").port, 1883);
        for bad in [
            "",
            "http://broker",
            "mqtt://user:pw@broker",
            "mqtt://broker:x",
            "mqtt://broker/topic",
            "mqtt://:1883",
        ] {
            assert!(parse_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn topics_carry_the_short_id_only() {
        let t = Topics::new("4F1C2D3E-0000-4000-8000-00000000ABCD", "homeassistant/");
        assert_eq!(t.availability(), "lectoscan/4f1c2d3e/availability");
        assert_eq!(
            t.config("button", "scan_p1"),
            "homeassistant/button/lectoscan_4f1c2d3e/scan_p1/config"
        );
        assert_eq!(profile_key("p 1/+#"), "p_1___");
        assert_eq!(Topics::new("abc", " ").discovery, "homeassistant");
    }
}
