//! MQTT against a real broker, as Home Assistant sees it: the discovery messages arrive, a button
//! press scans with the test scanner and saves, the event and the last document follow, a deleted
//! profile's button goes away, a clean stop says `offline`, and a crash leaves `offline` through
//! the last will.
//!
//! Needs a broker without login: `LECTOSCAN_TEST_MQTT=host:port` (for example Mosquitto in a
//! container: `docker run --rm -p 1883:1883 eclipse-mosquitto:2 mosquitto -c
//! /mosquitto-no-auth.conf`). Without it the test only says it was skipped. Every value below
//! is made up.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::secrets::MemoryStore;
use lectoscan_automation::hub::Forget;
use lectoscan_automation::mqtt::client::{Conn, Incoming, Options};
use lectoscan_automation::mqtt::{self, Link, Topics, button_object, profile_key};
use lectoscan_automation::{Hub, short_id};
use lectoscan_net::fake::FakeScanner;
use serde_json::{Value, json};

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-mqtt-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A message seen by the watching client.
#[derive(Debug, Clone)]
struct Seen {
    topic: String,
    payload: Vec<u8>,
}

impl Seen {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.payload).unwrap_or(Value::Null)
    }
}

/// A client of the test's own.
fn options(host: &str, port: u16, id: &str) -> Options {
    Options {
        host: host.to_owned(),
        port,
        tls: None,
        client_id: id.to_owned(),
        user: None,
        password: None,
        will: None,
        keep_alive: Duration::from_secs(30),
    }
}

/// A unique client id.
fn client_id(what: &str) -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    format!("{what}-{}-{n}", std::process::id())
}

/// Publishes one message over a connection of its own and waits until the broker has it (the
/// answer to a ping comes after it).
async fn publish(host: &str, port: u16, topic: &str, payload: &[u8], retain: bool) {
    let mut c = Conn::connect(&options(host, port, &client_id("pub")))
        .await
        .unwrap();
    c.publish(topic, payload, retain).await.unwrap();
    c.ping().await.unwrap();
    while let Some(Ok(got)) = c.recv().await {
        // PINGRESP
        if got == Incoming::Other(13) {
            break;
        }
    }
    c.disconnect().await;
}

/// A second client, as Home Assistant: hears everything below `lectoscan/` and the discovery.
struct Watcher {
    host: String,
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Watcher {
    async fn start(host: &str, port: u16, id: &str) -> Watcher {
        let mut c = Conn::connect(&options(host, port, &client_id("watcher")))
            .await
            .unwrap();
        c.subscribe(&[
            format!("lectoscan/{id}/#"),
            format!("homeassistant/+/lectoscan_{id}/+/config"),
        ])
        .await
        .unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let task = {
            let seen = seen.clone();
            tokio::spawn(async move {
                while let Some(Ok(got)) = c.recv().await {
                    if let Incoming::Publish {
                        topic,
                        payload,
                        qos,
                        id,
                        ..
                    } = got
                    {
                        seen.lock().unwrap().push(Seen { topic, payload });
                        if let (1, Some(id)) = (qos, id) {
                            let _ = c.ack(id).await;
                        }
                    }
                }
            })
        };
        // subscribed before anything is published
        tokio::time::sleep(Duration::from_millis(500)).await;
        Watcher {
            host: host.to_owned(),
            port,
            seen,
            task,
        }
    }

    async fn publish(&self, topic: &str, payload: &[u8], retain: bool) {
        publish(&self.host, self.port, topic, payload, retain).await;
    }

    /// Waits up to 30 s for a message `pick` accepts.
    async fn wait(&self, what: &str, pick: impl Fn(&Seen) -> bool) -> Seen {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(s) = self.seen.lock().unwrap().iter().find(|s| pick(s)) {
                return s.clone();
            }
            assert!(
                Instant::now() < until,
                "no {what}; seen: {:#?}",
                self.seen
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|s| s.topic.clone())
                    .collect::<Vec<_>>()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn clear(&self) {
        self.seen.lock().unwrap().clear();
    }

    /// Takes every retained message of this test off the broker.
    async fn clean_up(&self, topics: &[String]) {
        for t in topics {
            self.publish(t, b"", true).await;
        }
        self.task.abort();
    }
}

/// What the broker keeps for `topic` (retained), as a client that subscribes now gets it; live
/// messages reach the subscribers without the retain flag, so only a new subscriber tells.
async fn retained(host: &str, port: u16, topic: &str) -> Option<Vec<u8>> {
    let mut c = Conn::connect(&options(host, port, &client_id("probe")))
        .await
        .unwrap();
    c.subscribe(&[topic.to_owned()]).await.unwrap();
    let got = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(Ok(got)) = c.recv().await {
            if let Incoming::Publish {
                payload,
                retain: true,
                ..
            } = got
            {
                return Some(payload);
            }
        }
        None
    })
    .await
    .ok()
    .flatten();
    c.disconnect().await;
    got
}

fn pdfs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "pdf"))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn home_assistant_sees_the_scanner_and_its_buttons_scan() {
    let Ok(addr) = std::env::var("LECTOSCAN_TEST_MQTT") else {
        eprintln!("skipped: set LECTOSCAN_TEST_MQTT=host:port to test against a broker");
        return;
    };
    let (host, port) = addr.rsplit_once(':').expect("host:port");
    let port: u16 = port.parse().unwrap();
    let dir = temp("broker");
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    std::fs::write(
        dir.join("settings.json"),
        json!({"folder": dir.join("out"), "language": "de"}).to_string(),
    )
    .unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(
        Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
            .with_secret_store(Arc::new(MemoryStore::default())),
    );
    // a fresh installation each run: nothing retained from an earlier one
    let uuid = lectoscan_automation::installation_uuid(&dir).unwrap();
    let id = short_id(&uuid);
    let topics = Topics::new(&uuid, "homeassistant");
    let hub = Hub::new(core.clone(), Arc::new(Forget));
    hub.follow_history();
    assert!(matches!(
        core.connect().await,
        lectoscan_app::core::Connection::Connected
    ));
    let watcher = Watcher::start(host, port, &id).await;
    let cfg = mqtt::Config {
        url: format!("mqtt://{addr}"),
        user: None,
        password: None,
        ca: None,
        discovery_prefix: "homeassistant".into(),
        uuid: uuid.clone(),
    };
    // a retained command waiting at the broker is no button press
    h.pages(2);
    let gray = hub
        .profiles()
        .into_iter()
        .find(|p| p.name == "Grau")
        .unwrap();
    let command = topics.command(&profile_key(&gray.id));
    watcher.publish(&command, b"PRESS", true).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let running = mqtt::start(hub.clone(), &cfg).unwrap();

    // online, discovery for every entity and every profile's button, the state
    let online = watcher
        .wait("online", |s| {
            s.topic == topics.availability() && s.payload == b"online"
        })
        .await;
    assert_eq!(online.payload, b"online");
    assert_eq!(
        retained(host, port, &topics.availability())
            .await
            .as_deref(),
        Some(&b"online"[..]),
        "online is retained"
    );
    let profiles = hub.profiles();
    assert_eq!(profiles.len(), 5);
    for p in &profiles {
        let topic = topics.config("button", &button_object(&profile_key(&p.id)));
        let config = watcher
            .wait("a button", |s| s.topic == topic && !s.payload.is_empty())
            .await
            .json();
        assert_eq!(config["name"], format!("Scannen: {}", p.name));
        assert_eq!(config["command_topic"], topics.command(&profile_key(&p.id)));
        assert_eq!(
            config["device"]["identifiers"][0],
            format!("lectoscan_{id}")
        );
    }
    for (component, object) in [
        ("binary_sensor", "scanning"),
        ("binary_sensor", "paper"),
        ("binary_sensor", "connected"),
        ("sensor", "last_document"),
        ("event", "scan"),
    ] {
        let topic = topics.config(component, object);
        watcher
            .wait(object, |s| s.topic == topic && !s.payload.is_empty())
            .await;
    }
    let state = watcher
        .wait("state", |s| s.topic == topics.state())
        .await
        .json();
    assert_eq!(state["connected"], true);
    assert_eq!(state["scanning"], false);
    assert_eq!(state["pages_total"], 1234, "read when the session opened");
    assert!(matches!(running.link(), Link::Connected));

    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        pdfs(&dir.join("out")).is_empty() && !core.is_scanning(),
        "no scan from a retained message"
    );
    watcher.publish(&command, b"", true).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    // the button scans with its profile; the event and the last document follow
    watcher.publish(&command, b"PRESS", false).await;
    let event = watcher
        .wait("scan_saved", |s| {
            s.topic == topics.event() && s.json()["event_type"] == "scan_saved"
        })
        .await;
    let e = event.json();
    assert_eq!(e["profile"], "Grau");
    assert_eq!(e["pages"], 4);
    let saved = pdfs(&dir.join("out"));
    assert_eq!(saved.len(), 1);
    assert_eq!(
        e["name"],
        saved[0].file_name().unwrap().to_string_lossy().as_ref()
    );
    let text = String::from_utf8_lossy(&event.payload).into_owned();
    assert!(
        !text.contains(&dir.display().to_string()),
        "no path: {text}"
    );
    watcher
        .wait("last", |s| {
            s.topic == topics.last() && s.json()["pages"] == 4
        })
        .await;
    let last: Value = serde_json::from_slice(
        &retained(host, port, &topics.last())
            .await
            .expect("the last document is retained"),
    )
    .unwrap();
    assert_eq!(last["profile"], "Grau");
    assert_eq!(
        retained(host, port, &topics.event()).await,
        None,
        "events are not retained"
    );
    assert_eq!(core.settings().active().unwrap().name, "Dokument");

    // an empty feeder: scan_failed
    h.pages(0);
    let photo = profiles.iter().find(|p| p.name == "Foto").unwrap();
    watcher
        .publish(&topics.command(&profile_key(&photo.id)), b"PRESS", false)
        .await;
    let failed = watcher
        .wait("scan_failed", |s| {
            s.topic == topics.event() && s.json()["event_type"] == "scan_failed"
        })
        .await
        .json();
    assert_eq!(failed["profile"], "Foto");
    assert!(failed["message"].as_str().is_some_and(|m| !m.is_empty()));

    // a deleted profile's button goes away
    let simplex = profiles.iter().find(|p| p.name == "Einseitig").unwrap();
    let gone = topics.config("button", &button_object(&profile_key(&simplex.id)));
    core.delete_profile(&simplex.id).unwrap();
    watcher
        .wait("the button removed", |s| {
            s.topic == gone && s.payload.is_empty()
        })
        .await;

    // a clean stop says offline
    watcher.clear();
    running.stop().await;
    watcher
        .wait("offline", |s| {
            s.topic == topics.availability() && s.payload == b"offline"
        })
        .await;

    // a crash: the broker tells the last will
    let running = mqtt::start(hub.clone(), &cfg).unwrap();
    watcher
        .wait("online again", |s| {
            s.topic == topics.availability() && s.payload == b"online"
        })
        .await;
    watcher.clear();
    running.kill();
    watcher
        .wait("the last will", |s| {
            s.topic == topics.availability() && s.payload == b"offline"
        })
        .await;
    assert_eq!(
        retained(host, port, &topics.availability())
            .await
            .as_deref(),
        Some(&b"offline"[..]),
        "the last will is retained"
    );

    let mut kept = vec![topics.availability(), topics.state(), topics.last()];
    for p in &profiles {
        kept.push(topics.config("button", &button_object(&profile_key(&p.id))));
    }
    for (component, object) in [
        ("binary_sensor", "scanning"),
        ("binary_sensor", "paper"),
        ("binary_sensor", "connected"),
        ("sensor", "last_document"),
        ("event", "scan"),
    ] {
        kept.push(topics.config(component, object));
    }
    watcher.clean_up(&kept).await;
    core.shutdown().await;
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}
