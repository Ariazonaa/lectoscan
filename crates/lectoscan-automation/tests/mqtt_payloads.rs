//! The MQTT messages as Home Assistant reads them, compared with the files in `snapshots/`: the
//! discovery of every entity, the state, the last document and the events. A change here
//! changes what users' automations see, so it must be deliberate (`LECTOSCAN_BLESS=1` writes the
//! files anew). Every value below is made up.

use std::path::{Path, PathBuf};

use lectoscan_app::i18n::{Lang, set_language};
use lectoscan_app::profiles::Destination;
use lectoscan_automation::hub::{Document, Event, ProfileView, Source, Status};
use lectoscan_automation::mqtt::{self, Topics};
use serde_json::{Value, json};

const UUID: &str = "4F1C2D3E-0000-4000-8000-00000000ABCD";

fn snapshot(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/snapshots")
        .join(name)
}

/// Compares `v` with the snapshot `name` (or writes it with `LECTOSCAN_BLESS=1`).
fn check(name: &str, v: &Value) {
    let path = snapshot(name);
    let text = format!("{}\n", serde_json::to_string_pretty(v).unwrap());
    if std::env::var_os("LECTOSCAN_BLESS").is_some() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .replace("\r\n", "\n");
    assert_eq!(text, want, "{name} differs from its snapshot");
}

fn profiles() -> Vec<ProfileView> {
    vec![
        ProfileView {
            id: "p1a2b3".into(),
            name: "Dokumente".into(),
            active: true,
            automatic: false,
        },
        ProfileView {
            id: "p4c5d6".into(),
            name: "Belege".into(),
            active: false,
            automatic: false,
        },
    ]
}

fn document() -> Document {
    Document {
        id: 7,
        name: "2026-12-18 Scan 001.pdf".into(),
        pages: 3,
        time: "2026-12-18T09:30:00Z".into(),
        profile: "Dokumente".into(),
        destination: Destination::Folder,
        files: vec!["/srv/scans/2026-12-18 Scan 001.pdf".into()],
        paperless_task: None,
        webdav: None,
        s3: None,
    }
}

#[test]
fn discovery_messages() {
    set_language(Lang::De);
    let t = Topics::new(UUID, "homeassistant");
    let list: Vec<Value> = mqtt::discovery(&t, &profiles(), "0.1.1", Some("ScanSnap iX1600"))
        .into_iter()
        .map(|(topic, payload)| json!({ "topic": topic, "payload": payload }))
        .collect();
    check("discovery.json", &Value::Array(list.clone()));
    // a button per profile, named in the user's language; no serial number anywhere
    let text = serde_json::to_string(&list).unwrap();
    assert!(text.contains("Scannen: Dokumente"));
    assert!(text.contains("homeassistant/button/lectoscan_4f1c2d3e/scan_p4c5d6/config"));
    assert!(!text.to_lowercase().contains("serial"));
}

#[test]
fn state_last_document_and_events() {
    set_language(Lang::De);
    let status = Status {
        connection: "connected",
        connected: true,
        scanning: false,
        paper: Some(true),
        profile: "Dokumente".into(),
        last_scan: Some(document()),
        pages_total: Some(2008),
        version: "0.1.2",
    };
    let saved = Event::Saved(document());
    let failed = Event::ScanFailed {
        profile: "Belege".into(),
        source: Source::Mqtt,
        message: "Papierstau".into(),
    };
    check(
        "payloads.json",
        &json!({
            "state": mqtt::state_payload(&status),
            "last": mqtt::last_payload(Some(&document())),
            "last_none": mqtt::last_payload(None),
            "event_saved": mqtt::event_payload(&saved),
            "event_failed": mqtt::event_payload(&failed),
        }),
    );
    // never a path on MQTT
    let last = mqtt::last_payload(Some(&document())).to_string();
    assert!(!last.contains("/srv/scans"), "{last}");
    let event = mqtt::event_payload(&saved).unwrap().to_string();
    assert!(!event.contains("/srv/scans"), "{event}");
    // progress and start are no Home Assistant events
    assert_eq!(
        mqtt::event_payload(&Event::Page { done: 1, total: 2 }),
        None
    );
}
