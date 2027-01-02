//! Notifications: what goes out when a scan fails or is saved, and that the secret goes to no other
//! server and into no log.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::i18n::t;
use lectoscan_app::push::{self, Push, Service};
use lectoscan_app::secrets::MemoryStore;
use lectoscan_automation::Hub;
use lectoscan_automation::hub::{Event, Forget, Source};

type Seen = Arc<Mutex<Vec<String>>>;

/// A server on this computer that answers every request with `status` and keeps it.
fn server(status: u16) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Seen::default();
    let kept = seen.clone();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let Ok(mut s) = s else { return };
            let (mut all, mut buf) = (Vec::new(), [0; 4096]);
            loop {
                let n = s.read(&mut buf).unwrap_or(0);
                all.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&all).into_owned();
                let whole = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                    let length = head.lines().find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())?
                    });
                    body.len() >= length.unwrap_or(0)
                });
                if whole || n == 0 {
                    kept.lock().unwrap().push(text);
                    break;
                }
            }
            let _ = write!(
                s,
                "HTTP/1.1 {status} X\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            );
        }
    });
    (url, seen)
}

fn core(name: &str) -> (Arc<Core>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("lectoscan-push-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("settings.json"), r#"{"language": "en"}"#).unwrap();
    let core = Core::new(AppDirs { base: dir.clone() })
        .with_secret_store(Arc::new(MemoryStore::default()));
    (Arc::new(core), dir)
}

fn ntfy(url: &str) -> Push {
    Push {
        service: Service::Ntfy,
        server: url.into(),
        to: "scans".into(),
        saved: false,
    }
}

fn failed(message: &str) -> Event {
    Event::ScanFailed {
        profile: "Briefe".into(),
        source: Source::Button,
        message: message.into(),
    }
}

async fn until(seen: &Seen, n: usize) {
    let limit = Instant::now() + Duration::from_secs(20);
    while seen.lock().unwrap().len() < n {
        assert!(Instant::now() < limit, "{:?}", seen.lock().unwrap());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_scan_is_told_once_and_an_empty_feeder_not_at_all() {
    let (url, seen) = server(200);
    let (core, dir) = core("failed");
    let hub = Hub::new(core.clone(), Arc::new(Forget));
    tokio::spawn(lectoscan_automation::push::follow(hub.clone()));
    tokio::time::sleep(Duration::from_millis(50)).await;
    // off: nothing
    hub.emit(failed("while it is off"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    push::save(&core, ntfy(&url), Some("made-up-token")).unwrap();
    hub.emit(failed(&t("net.feeder_empty")));
    hub.emit(failed("Papierstau, größer"));
    hub.emit(failed("Papierstau, größer"));
    hub.emit(failed("another one"));
    until(&seen, 2).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let got = seen.lock().unwrap().clone();
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].contains("Briefe: Papierstau, größer"), "{}", got[0]);
    assert!(got[0].contains("Bearer made-up-token"));
    assert!(got[1].contains("another one"));
    let log = core.log().lines().join("\n");
    assert!(!log.contains("made-up-token"), "{log}");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_secret_goes_to_the_server_it_was_typed_for_only() {
    let ((first, _), (second, seen)) = (server(200), server(200));
    let (core, dir) = core("secret");
    push::save(&core, ntfy(&first), Some("made-up-token")).unwrap();
    assert!(push::has_token(&core));
    // another server without typing it again: sent without, and then gone
    push::test(&core, ntfy(&second), None).await.unwrap();
    assert!(!seen.lock().unwrap()[0].contains("made-up-token"));
    assert_eq!(push::save(&core, ntfy(&second), Some("")), Ok(None));
    assert!(!push::has_token(&core));
    // a service that needs one says so and stores nothing
    let gotify = Push {
        service: Service::Gotify,
        ..ntfy(&second)
    };
    let e = push::save(&core, gotify, None).unwrap_err();
    assert_eq!(e, t("push.error.missing"));
    assert_eq!(core.settings().push.service, Service::Ntfy);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_is_said() {
    let (url, _) = server(403);
    let (core, dir) = core("refused");
    let e = push::test(&core, ntfy(&url), None).await.unwrap_err();
    assert!(e.contains("403"), "{e}");
    let e = push::test(&core, ntfy("http://127.0.0.1:1"), None)
        .await
        .unwrap_err();
    assert!(!e.contains("127.0.0.1"), "no address in it: {e}");
    let _ = std::fs::remove_dir_all(dir);
}
