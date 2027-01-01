//! The headless service against the test scanner: button scans are saved right away, a lost
//! connection is opened again, a stop ends it cleanly, and configuration errors say what is wrong.
//! Every value below is made up.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::secrets::{Kind, MemoryStore};
use lectoscan_automation::{Event, Hub, Job, Refused, Source};
use lectoscan_net::fake::{FakeHandle, FakeModel, FakeScanner};
use lectoscan_service::service::{self, Fallback, Options};
use serde_json::json;
use tokio::sync::watch;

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
    let d = std::env::temp_dir().join(format!("lectoscan-service-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A configuration folder: identity, settings saving into `<dir>/out` in English.
fn config(name: &str) -> PathBuf {
    let dir = temp(name);
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    write_settings(&dir, &json!({"folder": dir.join("out"), "language": "en"}));
    dir
}

fn write_settings(dir: &Path, v: &serde_json::Value) {
    std::fs::write(dir.join("settings.json"), v.to_string()).unwrap();
}

fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    v.sort();
    v
}

/// Waits until `dir` holds at least `n` PDFs (at most 60 s).
async fn wait_for_pdfs(dir: &Path, n: usize) -> Vec<PathBuf> {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let found = files(dir, "pdf");
        if found.len() >= n || Instant::now() > until {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn quick() -> Options {
    Options {
        retry: Duration::from_millis(100),
        poll: Duration::from_millis(50),
    }
}

struct Rig {
    core: Arc<Core>,
    hub: Arc<Hub>,
    h: FakeHandle,
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
    dir: PathBuf,
}

/// The service loop on `dir` against a fresh test scanner.
async fn start(dir: PathBuf) -> Rig {
    start_with(dir, |core| core).await
}

async fn start_with(dir: PathBuf, more: impl FnOnce(Core) -> Core) -> Rig {
    let (ep, h) = FakeScanner::start().await;
    let core = Core::with_endpoint(AppDirs { base: dir.clone() }, ep)
        .with_secret_store(Arc::new(MemoryStore::default()));
    let core = Arc::new(more(core));
    let (stop, rx) = watch::channel(false);
    let opts = quick();
    let hub = Hub::new(
        core.clone(),
        Arc::new(Fallback {
            folder: dir.join("unsaved"),
        }),
    );
    hub.follow_history();
    let task = {
        let hub = hub.clone();
        tokio::spawn(async move { service::run(&hub, rx, &opts).await })
    };
    Rig {
        core,
        hub,
        h,
        stop,
        task,
        dir,
    }
}

impl Rig {
    async fn stop(self) -> (Arc<Core>, PathBuf) {
        self.stop.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(60), self.task)
            .await
            .expect("the service stops")
            .unwrap();
        (self.core, self.dir)
    }

    fn log(&self) -> String {
        self.core.log().lines().join("\n")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_button_scan_is_saved_into_the_profile_folder_right_away() {
    let rig = start(config("button")).await;
    rig.h.pages(2);
    rig.h.button_after(Duration::ZERO);
    let out = rig.dir.join("out");
    let pdfs = wait_for_pdfs(&out, 1).await;
    assert_eq!(pdfs.len(), 1, "{}", rig.log());
    assert!(std::fs::read(&pdfs[0]).unwrap().starts_with(b"%PDF-"));
    assert_eq!(rig.h.sheets_fed(), 2);
    let (core, dir) = rig.stop().await;
    assert_eq!(core.held_pages(), 0, "nothing is kept in memory");
    let log = core.log().lines().join("\n");
    assert!(log.contains("scan started (panel button)"), "{log}");
    assert!(
        log.contains("service: stopping, closing the session"),
        "{log}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_connection_saves_what_arrived_and_the_next_scan_works() {
    let rig = start(config("drop")).await;
    rig.h.pages(2);
    // the connection drops while the second sheet is read: the first one has arrived
    rig.h.drop_connection_after(2);
    rig.h.button_after(Duration::ZERO);
    let out = rig.dir.join("out");
    let first = wait_for_pdfs(&out, 1).await;
    assert_eq!(
        first.len(),
        1,
        "the sheet that arrived is saved:\n{}",
        rig.log()
    );
    // the service connects again on its own; the next press scans as usual
    rig.h.pages(1);
    rig.h.button_after(Duration::ZERO);
    let both = wait_for_pdfs(&out, 2).await;
    assert_eq!(both.len(), 2, "{}", rig.log());
    let log = rig.log();
    assert!(log.contains("the scan stopped early, saving the"), "{log}");
    let (core, dir) = rig.stop().await;
    assert_eq!(core.held_pages(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_lost_before_any_page_does_not_stop_the_next_scan() {
    let rig = start(config("drop-first")).await;
    rig.h.pages(1);
    rig.h.drop_connection_after(1);
    rig.h.button_after(Duration::ZERO);
    let until = Instant::now() + Duration::from_secs(30);
    while !rig.log().contains("scan failed") && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    rig.h.pages(1);
    rig.h.button_after(Duration::ZERO);
    let pdfs = wait_for_pdfs(&rig.dir.join("out"), 1).await;
    assert_eq!(pdfs.len(), 1, "{}", rig.log());
    let (_core, dir) = rig.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_cannot_be_written_sends_the_scan_to_the_fallback_folder() {
    let dir = config("fallback");
    // a file where the folder should be: saving there fails
    std::fs::write(dir.join("blocker"), b"a file, not a folder").unwrap();
    write_settings(
        &dir,
        &json!({"folder": dir.join("blocker").join("sub"), "language": "en"}),
    );
    let rig = start(dir).await;
    rig.h.button_after(Duration::ZERO);
    let saved = wait_for_pdfs(&rig.dir.join("unsaved"), 1).await;
    assert_eq!(saved.len(), 1, "{}", rig.log());
    let log = rig.log();
    assert!(
        log.contains("could not be saved where the profile says"),
        "{log}"
    );
    let (core, dir) = rig.stop().await;
    assert_eq!(core.held_pages(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_nas_that_is_away_gets_the_scan_later_besides_the_copy_in_unsaved() {
    let dir = config("outbox");
    let nas = dir.join("out");
    std::fs::write(&nas, b"away").unwrap();
    let rig = start_with(dir, |c| c.with_rescue().with_outbox(true)).await;
    let mut events = rig.hub.subscribe();
    rig.h.pages(1);
    rig.h.button_after(Duration::ZERO);
    let unsaved = rig.dir.join("unsaved");
    assert_eq!(wait_for_pdfs(&unsaved, 1).await.len(), 1, "{}", rig.log());
    wait_log(&rig, "not sent yet: the document is kept", 1).await;
    let waits = rig.core.unsent();
    assert_eq!(waits.len(), 1);
    // the fallback folder's own trouble is not kept for it: both fail now
    let mut told = Vec::new();
    while !matches!(told.last(), Some(Event::ScanFinished { .. })) {
        told.push(events.recv().await.unwrap());
    }
    let failed = told.iter().any(|e| matches!(e, Event::ScanFailed { .. }));
    assert!(failed, "told as before: {told:?}");
    let saved = |e: &&Event| matches!(e, Event::Saved(_));
    assert_eq!(told.iter().filter(saved).count(), 1);
    assert_eq!(rig.core.held_pages(), 0);

    std::fs::remove_dir_all(&unsaved).unwrap();
    std::fs::write(&unsaved, b"away too").unwrap();
    rig.h.pages(1);
    rig.h.button_after(Duration::ZERO);
    wait_log(&rig, "not sent yet: the document is kept", 2).await;
    wait_log(&rig, "the fallback folder failed too", 1).await;
    assert_eq!(rig.core.unsent().len(), 2);

    // the NAS is back
    std::fs::remove_file(&nas).unwrap();
    for u in rig.core.unsent() {
        rig.core.unsent_now(&u.id);
    }
    assert_eq!(wait_for_pdfs(&nas, 2).await.len(), 2, "{}", rig.log());
    let (core, dir) = rig.stop().await;
    assert!(core.unsent().is_empty());
    assert_eq!((core.held_pages(), core.rescue_info().pages), (0, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_with_several_folders_saves_into_each_without_asking() {
    let dir = config("targets");
    let (nas, local) = (dir.join("nas"), dir.join("local"));
    let target = |p: &Path| json!({"kind": "folder", "path": p});
    write_settings(
        &dir,
        &json!({"folder": nas, "language": "en", "profile": "p1", "profiles": [
            {"id": "p1", "name": "Post", "folder": nas, "ask_targets": true,
             "targets": [target(&nas), target(&local)]}
        ]}),
    );
    let rig = start(dir).await;
    rig.h.pages(1);
    rig.h.button_after(Duration::ZERO);
    let first = wait_for_pdfs(&nas, 1).await;
    assert_eq!(first.len(), 1, "{}", rig.log());
    let copies = wait_for_pdfs(&local, 1).await;
    assert_eq!(copies.len(), 1, "{}", rig.log());
    assert_eq!(first[0].file_name(), copies[0].file_name());
    // the profile asks in the desktop app: here it says so once and saves where it says
    let log = rig.log();
    assert_eq!(
        log.matches("profiles ask where to save after the scan")
            .count(),
        1,
        "{log}"
    );
    // the NAS is gone: the other folder still takes the next scan, nothing goes to the
    // fallback folder
    std::fs::remove_dir_all(&nas).unwrap();
    std::fs::write(&nas, b"a file, not a folder").unwrap();
    rig.h.pages(1);
    rig.h.button_after(Duration::ZERO);
    let both = wait_for_pdfs(&local, 2).await;
    assert_eq!(both.len(), 2, "{}", rig.log());
    let (core, dir) = rig.stop().await;
    assert!(files(&dir.join("unsaved"), "pdf").is_empty());
    assert_eq!(core.held_pages(), 0);
    let recent = core.recent();
    assert_eq!(
        recent[1].entry.copies.len(),
        1,
        "the first scan's copy is listed"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A service whose saving takes `long`: its Paperless-ngx never answers, then the PDF goes into
/// `out` as "Scan 1", "Scan 2" ...
async fn start_slow(name: &str, long: Duration) -> Rig {
    let dir = config(name);
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = Vec::new();
        while let Ok((s, _)) = server.accept() {
            held.push(s);
        }
    });
    let out = dir.join("out");
    write_settings(
        &dir,
        &json!({"folder": out, "language": "en", "name_pattern": "Scan {nr}", "ocr": false,
                "crop": false, "auto_rotate": false, "drop_blank": false,
                "profile": "p1", "profiles": [
            {"id": "p1", "name": "Post", "folder": out, "name_pattern": "Scan {nr}", "ocr": false,
             "crop": false, "auto_rotate": false, "drop_blank": false, "destination": "paperless",
             "targets": [{"kind": "paperless"}], "paperless_url": url}
        ]}),
    );
    let rig = start_with(dir, |c| c.with_rescue().with_paperless_timeout(long)).await;
    let store = rig.core.secret_store();
    store.set(Kind::PaperlessToken, "p1", "made-up").unwrap();
    rig
}

impl Rig {
    /// Puts in a stack of `sheets`, presses Scan and waits until the scan (the `n`-th) is over.
    async fn stack(&self, sheets: u32, n: usize) {
        self.h.pages(sheets);
        self.h.button_after(Duration::ZERO);
        wait_log(self, "scan finished:", n).await;
    }
}

fn sizes(dir: &Path) -> Vec<(String, usize)> {
    let name = |p: &PathBuf| p.file_stem().unwrap().to_string_lossy().into_owned();
    let all = files(dir, "pdf");
    all.iter().map(|p| (name(p), pdf_pages(p))).collect()
}

/// A button in Home Assistant pressed while the service stops: scanned and saved whole as long as
/// something is still being saved, refused after that, never cut off.
#[tokio::test(flavor = "multi_thread")]
async fn a_scan_asked_for_while_the_service_stops_is_whole_or_refused() {
    let rig = start_slow("ending", Duration::from_secs(3)).await;
    let out = rig.dir.join("out");
    rig.stack(1, 1).await;
    rig.stop.send(true).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    rig.h.pages(2);
    let ask = || rig.hub.scan(Job::Profile("p1".into()), Source::Mqtt);
    let outcome = ask().await.expect("still time for it");
    assert_eq!((outcome.pages, outcome.documents.len()), (4, 1));
    let hub = rig.hub.clone();
    let fed = rig.h.sheets_fed();
    let (core, dir) = {
        tokio::time::timeout(Duration::from_secs(60), rig.task)
            .await
            .expect("the service stops")
            .unwrap();
        (rig.core, rig.dir)
    };
    rig.h.pages(1);
    let late = hub.scan(Job::Profile("p1".into()), Source::Mqtt).await;
    assert_eq!(late.err(), Some(Refused::Ending));
    assert_eq!(rig.h.sheets_fed(), fed, "nothing is fed");
    assert_eq!(sizes(&out).len(), 2);
    assert_eq!((core.held_pages(), core.rescue_info().pages), (0, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_stack_is_scanned_while_the_last_one_is_saved_and_the_order_stays() {
    let rig = start_slow("behind", Duration::from_secs(4)).await;
    let mut events = rig.hub.subscribe();
    let out = rig.dir.join("out");
    rig.stack(1, 1).await;
    rig.stack(2, 2).await;
    // a script's scan comes after both
    rig.h.pages(3);
    let hub = rig.hub.clone();
    let script =
        tokio::spawn(async move { hub.scan(Job::Profile("p1".into()), Source::Api).await });
    wait_log(&rig, "scan finished:", 3).await;
    assert!(
        files(&out, "pdf").is_empty(),
        "nothing is saved yet:\n{}",
        rig.log()
    );
    assert_eq!(rig.h.sheets_fed(), 6);
    assert_eq!(rig.hub.saving(), 2);
    let outcome = script.await.unwrap().unwrap();
    assert_eq!((outcome.pages, outcome.documents.len()), (6, 1));
    let want = [("Scan 1", 2), ("Scan 2", 4), ("Scan 3", 6)].map(|(n, p)| (n.to_owned(), p));
    assert_eq!(sizes(&out), want);
    let mut told = Vec::new();
    while let Ok(e) = events.try_recv() {
        match e {
            Event::ScanStarted { .. } => told.push("started".to_owned()),
            Event::Saved(d) => told.push(d.name),
            Event::ScanFinished {
                pages, documents, ..
            } => told.push(format!("{pages} pages, {documents} document")),
            Event::Page { .. } | Event::ScanFailed { .. } => {}
        }
    }
    assert_eq!(
        told,
        [
            "started",
            "started",
            "started",
            "Scan 1.pdf",
            "2 pages, 1 document",
            "Scan 2.pdf",
            "4 pages, 1 document",
            "Scan 3.pdf",
            "6 pages, 1 document"
        ]
    );
    let (core, dir) = rig.stop().await;
    assert_eq!((core.held_pages(), core.rescue_info().pages), (0, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_few_scans_wait_to_be_saved_and_a_stop_saves_them_all() {
    let rig = start_slow("full", Duration::from_secs(5)).await;
    let out = rig.dir.join("out");
    // one is being saved, two wait, the fourth is scanned and waits for room
    for n in 1..=4 {
        rig.stack(n, n as usize).await;
    }
    rig.h.pages(5);
    rig.h.button_after(Duration::ZERO);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(files(&out, "pdf").is_empty(), "{}", rig.log());
    assert_eq!(rig.log().matches("scan started").count(), 4);
    assert_eq!(rig.hub.saving(), 3);
    // the press is not forgotten
    wait_log(&rig, "scan finished:", 5).await;
    let (core, dir) = rig.stop().await;
    let want: Vec<(String, usize)> = (1..=5).map(|n| (format!("Scan {n}"), 2 * n)).collect();
    assert_eq!(sizes(&out), want);
    assert_eq!((core.held_pages(), core.rescue_info().pages), (0, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_while_scans_wait_to_be_saved_loses_none() {
    let rig = start_slow("behind-crash", Duration::from_secs(20)).await;
    rig.stack(1, 1).await;
    rig.stack(2, 2).await;
    let dir = rig.dir.clone();
    let on_disk = || {
        let all = std::fs::read_dir(dir.join(lectoscan_app::rescue::DIR)).unwrap();
        let folder = all.flatten().next().unwrap().path();
        files(&folder, "jpg").len()
    };
    assert_eq!(on_disk(), 6, "every page of both is on the disk");
    assert_eq!(rig.core.held_pages(), 6);
    rig.task.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_the_scanner_is_away_ends_at_once() {
    let dir = config("away");
    let rig = start(dir).await;
    // registration refused (another program holds the scanner): the loop keeps trying
    rig.h.reject_registration();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let began = Instant::now();
    let (_core, dir) = rig.stop().await;
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_during_a_scan_lets_it_finish_and_save() {
    let rig = start(config("finish")).await;
    rig.h.pages(3);
    rig.h.feed_delay(Duration::from_millis(400));
    rig.h.button_after(Duration::ZERO);
    // wait for the scan to begin, then ask to stop
    let until = Instant::now() + Duration::from_secs(30);
    while rig.h.sheets_fed() == 0 && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let out = rig.dir.join("out");
    let (core, dir) = rig.stop().await;
    let pdfs = files(&out, "pdf");
    assert_eq!(pdfs.len(), 1, "{}", core.log().lines().join("\n"));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- continuous scanning --------------------------------------------------------------------

/// A configuration whose profiles continue scanning or scan as soon as paper is in: `profiles`
/// (id, continue, paper), the first active; `timeout` seconds until a collected document is
/// saved (0: never); paper rests 1 s.
fn continuous(name: &str, profiles: &[(&str, bool, bool)], timeout: u32) -> PathBuf {
    let dir = config(name);
    let out = dir.join("out");
    let list: Vec<serde_json::Value> = profiles
        .iter()
        .map(|(id, cont, paper)| {
            json!({"id": id, "name": id, "folder": out, "drop_blank": false,
                "continue_scanning": cont, "scan_on_paper": paper})
        })
        .collect();
    write_settings(
        &dir,
        &json!({"folder": out, "language": "en", "profile": profiles[0].0, "profiles": list,
            "continue_timeout_secs": timeout, "paper_settle_secs": 1}),
    );
    dir
}

/// Waits until the log says `what` `n` times (at most 30 s).
async fn wait_log(rig: &Rig, what: &str, n: usize) {
    let until = Instant::now() + Duration::from_secs(30);
    while rig.log().matches(what).count() < n {
        assert!(Instant::now() < until, "no {n}x \"{what}\":\n{}", rig.log());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The page count of a saved PDF.
fn pdf_pages(path: &Path) -> usize {
    let pdf = String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned();
    let n = pdf
        .split("/Count ")
        .nth(1)
        .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|n| n.parse().ok());
    n.unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn continue_scanning_saves_three_scans_as_one_document_after_the_timeout() {
    let rig = start(continuous("continue", &[("p1", true, false)], 2)).await;
    let out = rig.dir.join("out");
    for (i, sheets) in [1, 2, 1].into_iter().enumerate() {
        rig.h.pages(sheets);
        rig.h.button_after(Duration::ZERO);
        wait_log(&rig, "pages held", i + 1).await;
        assert!(files(&out, "pdf").is_empty(), "nothing saved yet");
    }
    let held = Instant::now();
    let log = rig.log();
    assert!(
        log.contains(
            "continue scanning, 8 pages held; insert more paper and press Scan; saved after 2 s \
             without a new scan"
        ),
        "{log}"
    );
    let pdfs = wait_for_pdfs(&out, 1).await;
    assert_eq!(pdfs.len(), 1, "{}", rig.log());
    assert!(
        held.elapsed() >= Duration::from_millis(1500),
        "{:?}",
        held.elapsed()
    );
    assert_eq!(pdf_pages(&pdfs[0]), 8, "all pages of the three scans");
    assert!(
        rig.log()
            .contains("no new scan in time: saving the document")
    );
    let (core, dir) = rig.stop().await;
    assert_eq!(core.held_pages(), 0);
    assert_eq!(files(&dir.join("out"), "pdf").len(), 1, "saved once");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_document_waiting_without_timeout_is_saved_when_the_service_stops() {
    let rig = start(continuous("never", &[("p1", true, false)], 0)).await;
    for (i, sheets) in [1, 1].into_iter().enumerate() {
        rig.h.pages(sheets);
        rig.h.button_after(Duration::ZERO);
        wait_log(&rig, "pages held", i + 1).await;
    }
    assert!(rig.log().contains("saved when the service stops"));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(files(&rig.dir.join("out"), "pdf").is_empty());
    let (core, dir) = rig.stop().await;
    let pdfs = files(&dir.join("out"), "pdf");
    assert_eq!(pdfs.len(), 1, "{}", core.log().lines().join("\n"));
    assert_eq!(pdf_pages(&pdfs[0]), 4);
    assert_eq!(core.held_pages(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn paper_put_into_the_feeder_scans_once_and_not_again_after_a_jam() {
    let rig = start(continuous("paper", &[("p1", false, true)], 2)).await;
    rig.h.pages(0);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let out = rig.dir.join("out");
    let put_in = Instant::now();
    rig.h.pages(2);
    let pdfs = wait_for_pdfs(&out, 1).await;
    assert_eq!(pdfs.len(), 1, "{}", rig.log());
    assert!(put_in.elapsed() >= Duration::from_secs(1), "after resting");
    assert_eq!(pdf_pages(&pdfs[0]), 4);
    assert!(rig.log().contains("scan started (paper in the feeder)"));
    // the next stack jams at once: the paper stays in the feeder and is not tried again
    rig.h.jam_after(1);
    rig.h.pages(2);
    wait_log(&rig, "scan failed", 1).await;
    let fed = rig.h.sheets_fed();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(rig.h.sheets_fed(), fed);
    assert_eq!(
        rig.log()
            .matches("scan started (paper in the feeder)")
            .count(),
        2,
        "{}",
        rig.log()
    );
    // taken out and put in again: scanned
    rig.h.pages(0);
    tokio::time::sleep(Duration::from_millis(300)).await;
    rig.h.pages(1);
    let pdfs = wait_for_pdfs(&out, 2).await;
    assert_eq!(pdfs.len(), 2, "{}", rig.log());
    let (_core, dir) = rig.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn sheet_by_sheet_becomes_one_document() {
    let rig = start(continuous("sheets", &[("p1", true, true)], 2)).await;
    rig.h.pages(0);
    tokio::time::sleep(Duration::from_millis(500)).await;
    for i in 1..=3 {
        rig.h.pages(1);
        wait_log(&rig, "pages held", i).await;
    }
    assert!(
        rig.log()
            .contains("continue scanning, 6 pages held; insert more paper; saved after 2 s"),
        "{}",
        rig.log()
    );
    let pdfs = wait_for_pdfs(&rig.dir.join("out"), 1).await;
    assert_eq!(pdfs.len(), 1, "{}", rig.log());
    assert_eq!(pdf_pages(&pdfs[0]), 6);
    let (_core, dir) = rig.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn paper_does_not_start_while_another_profiles_document_waits() {
    let rig = start(continuous(
        "other",
        &[("p1", true, false), ("p2", false, true)],
        3,
    ))
    .await;
    rig.h.pages(1);
    rig.h.button_after(Duration::ZERO);
    wait_log(&rig, "pages held", 1).await;
    rig.core.select_profile("p2").unwrap();
    let fed = rig.h.sheets_fed();
    rig.h.pages(1);
    wait_log(&rig, "a document of another profile waits", 1).await;
    assert_eq!(rig.h.sheets_fed(), fed, "not scanned");
    // the waiting document is saved after its timeout, with its own profile
    let pdfs = wait_for_pdfs(&rig.dir.join("out"), 1).await;
    assert_eq!(pdfs.len(), 1, "{}", rig.log());
    assert_eq!(pdf_pages(&pdfs[0]), 2);
    let (_core, dir) = rig.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- the program itself ---------------------------------------------------------------------

fn service() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_lectoscan-service"));
    // never the real scanner or the person's secrets
    c.env_remove("LECTOSCAN_IP")
        .env_remove("LECTOSCAN_SECRETS")
        .env_remove("LECTOSCAN_CONFIG")
        .env_remove("LECTOSCAN_PAPERLESS_TOKEN")
        .env_remove("LECTOSCAN_PDF_PASSWORD")
        .env_remove("LECTOSCAN_SCANNER_PASSWORD")
        .env_remove("LECTOSCAN_FAKE")
        .env_remove("LECTOSCAN_OCR")
        .env_remove("LECTOSCAN_OCR_MODELS")
        .env_remove("LECTOSCAN_API")
        .env_remove("LECTOSCAN_API_PORT")
        .env_remove("LECTOSCAN_API_BIND")
        .env_remove("LECTOSCAN_API_TOKEN")
        .env_remove("LECTOSCAN_MQTT")
        .env_remove("LECTOSCAN_MQTT_USER")
        .env_remove("LECTOSCAN_MQTT_PASSWORD")
        .env_remove("LECTOSCAN_MQTT_CA");
    // the old names are read as well
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(|n| n.starts_with("ONYXSCAN_")) {
            c.env_remove(name);
        }
    }
    c
}

fn output(c: &mut Command) -> (Option<i32>, String, String) {
    let o = c.output().unwrap();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
fn old_names_are_read_and_the_old_folder_is_taken_over() {
    let root = temp("old-name");
    let old = root.join("onyxscan");
    std::fs::create_dir_all(&old).unwrap();
    write_settings(&old, &json!({"folder": root.join("out"), "language": "en"}));
    let new = root.join("lectoscan");
    // the folder named by the variable's old name, with the folder of the old name next to it
    let (code, out, err) =
        output(
            service()
                .env("ONYXSCAN_CONFIG", &new)
                .args(["--ip", "192.0.2.1", "check"]),
        );
    assert!(
        err.contains("ONYXSCAN_CONFIG is the old name of LECTOSCAN_CONFIG"),
        "{err}"
    );
    assert!(err.contains("copied the folder of the old name"), "{err}");
    assert!(out.contains(&new.display().to_string()), "{out}");
    // the copy (the check writes it out in full)
    let copied = std::fs::read_to_string(new.join("settings.json")).unwrap();
    assert!(copied.contains("\"language\": \"en\""), "{copied}");
    // the old folder is not needed any more, but stays; it is not paired, so the check fails
    assert!(old.join("settings.json").exists());
    assert!(err.contains("not paired yet"), "{err}");
    assert_eq!(code, Some(2));
    // the new name wins over the old one, and a folder with files is never overwritten
    write_settings(
        &old,
        &json!({"folder": root.join("other"), "language": "de"}),
    );
    let (_, out, _) = output(
        service()
            .env("ONYXSCAN_CONFIG", root.join("elsewhere"))
            .env("LECTOSCAN_CONFIG", &new)
            .args(["--ip", "192.0.2.1", "check"]),
    );
    assert!(out.contains(&new.display().to_string()), "{out}");
    assert!(
        std::fs::read_to_string(new.join("settings.json"))
            .unwrap()
            .contains("\"language\": \"en\"")
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn paddle_ocr_without_its_models_says_which_file_is_missing() {
    let dir = config("no-models");
    let (code, _, err) = output(
        service()
            .arg("--config")
            .arg(&dir)
            .args(["--ip", "192.0.2.1", "--ocr", "paddle", "--ocr-models"])
            .arg(dir.join("models"))
            .arg("run"),
    );
    assert_eq!(code, Some(2), "{err}");
    assert!(
        err.contains("PaddleOCR") && err.contains("rec.onnx"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn config_errors_say_what_is_wrong_and_exit_with_2() {
    let dir = temp("errors");
    let run = |dir: &Path| {
        // 192.0.2.1 is documentation space and never asked: the checks come first
        output(
            service()
                .arg("--config")
                .arg(dir)
                .args(["--ip", "192.0.2.1", "run"]),
        )
    };
    let (code, _, err) = run(&dir);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("no settings.json"), "{err}");

    std::fs::write(dir.join("settings.json"), "{\"folder\": ").unwrap();
    let (code, _, err) = run(&dir);
    assert_eq!(code, Some(2));
    assert!(err.contains("is not valid JSON"), "{err}");

    write_settings(&dir, &json!({"folder": dir.join("out"), "language": "en"}));
    let (code, _, err) = run(&dir);
    assert_eq!(code, Some(2));
    assert!(err.contains("not paired yet"), "{err}");

    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    write_settings(
        &dir,
        &json!({"language": "en", "profiles": [{
            "id": "p1", "name": "Rechnungen", "folder": dir.join("out"),
            "destination": "paperless", "paperless_url": "https://paperless.example"
        }]}),
    );
    let (code, _, err) = run(&dir);
    assert_eq!(code, Some(2), "{err}");
    assert!(
        err.contains("profile \"Rechnungen\" sends to Paperless-ngx but has no API token"),
        "{err}"
    );
    // with the token from the environment the check passes
    let (code, out, err) = output(
        service()
            .arg("--config")
            .arg(&dir)
            .arg("check")
            .env("LECTOSCAN_PAPERLESS_TOKEN", "made-up-token"),
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.contains("Rechnungen: 300 dpi, PDF, to Paperless-ngx"),
        "{out}"
    );
    assert!(!out.contains("made-up-token") && !err.contains("made-up-token"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_takes_the_desktop_settings_with_a_folder_of_this_machine() {
    let dir = temp("import");
    let backup = dir.join("backup.json");
    let desktop = json!({
        "format": "lectoscan-sicherung", "version": 1, "created": "2026-12-18T10:00",
        "app_version": "0.1.1",
        "identity": serde_json::from_str::<serde_json::Value>(IDENTITY).unwrap(),
        "settings": {"language": "en", "appearance": "light", "folder": "C:\\Users\\Erika\\Documents\\Scans",
            "profiles": [
                {"id": "p1", "name": "Dokument", "folder": "C:\\Users\\Erika\\Documents\\Scans"},
                {"id": "p2", "name": "Belege", "folder": "D:\\Belege", "dpi": 200}
            ], "profile": "p1"},
        "scanner": null
    });
    std::fs::write(&backup, desktop.to_string()).unwrap();
    let conf = dir.join("conf");
    let scans = dir.join("scans");
    let (code, out, err) = output(
        service()
            .arg("--config")
            .arg(&conf)
            .arg("import")
            .arg(&backup)
            .arg("--folder")
            .arg(&scans),
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("Belege: 200 dpi, PDF"), "{out}");
    assert!(
        !conf.join("identity.json").exists(),
        "the pairing only on request"
    );
    let s: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(conf.join("settings.json")).unwrap())
            .unwrap();
    for p in s["profiles"].as_array().unwrap() {
        assert_eq!(p["folder"], json!(scans), "{p}");
    }
    let (code, out, err) = output(
        service()
            .arg("--config")
            .arg(&conf)
            .arg("import")
            .arg(&backup)
            .arg("--with-identity")
            .arg("--folder")
            .arg(&scans),
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("Pairing taken over"), "{out}");
    assert!(conf.join("identity.json").exists());
    let (code, out, err) = output(service().arg("--config").arg(&conf).arg("check"));
    assert_eq!(code, Some(0), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The program against the test scanner: a button scan lands in the folder, the log goes to
/// standard output, and SIGTERM ends it cleanly.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_program_saves_a_button_scan_and_stops_on_sigterm() {
    use std::io::Read;
    let dir = config("program");
    let (ep, h) = FakeScanner::start().await;
    let mut child = service()
        .arg("--config")
        .arg(&dir)
        .arg("--ip")
        .arg(ep.ip.to_string())
        .arg("--control-port")
        .arg(ep.control_port.to_string())
        .arg("--scan-port")
        .arg(ep.scan_port.to_string())
        .arg("--discovery-port")
        .arg(ep.discovery_port.to_string())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    h.pages(1);
    h.button_after(Duration::ZERO);
    let pdfs = wait_for_pdfs(&dir.join("out"), 1).await;
    // the shell's own kill: a bare container has no kill program
    let term = Command::new("sh")
        .args(["-c", &format!("kill -TERM {}", child.id())])
        .status()
        .unwrap();
    assert!(term.success());
    let until = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        assert!(Instant::now() < until, "still running after SIGTERM");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let mut out = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert_eq!(pdfs.len(), 1, "{out}{err}");
    assert_eq!(status.code(), Some(0), "{out}{err}");
    assert!(
        out.contains(&format!("service {} started", env!("CARGO_PKG_VERSION"))),
        "{out}"
    );
    assert!(
        out.contains("saved 2 pages as PDF") || out.contains("saved 1 page as PDF"),
        "{out}"
    );
    assert!(out.contains("service: stopped"), "{out}");
    // the redacted log: no address, no folder, no identity
    assert!(!out.contains("127.0.0.1"), "{out}");
    assert!(!out.contains(&dir.display().to_string()), "{out}");
    assert!(!out.contains("1122334455667788"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A GET or POST to the eSCL server, as an AirScan client sends it: (status, Location, body).
async fn escl(port: u16, method: &str, path: &str, body: &str) -> (u16, String, Vec<u8>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let location = head
        .split("\r\n")
        .find_map(|l| l.strip_prefix("location: "))
        .unwrap_or_default()
        .to_owned();
    (status, location, raw[split + 4..].to_vec())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_airscan_job_and_the_button_take_turns() {
    let rig = start(config("escl")).await;
    let cfg = lectoscan_escl::Config {
        bind: Some("127.0.0.1".parse().unwrap()),
        port: Some(0),
        announce: false,
        ..lectoscan_escl::Config::default()
    };
    let server = lectoscan_escl::start(rig.core.clone(), &rig.dir, &cfg)
        .await
        .unwrap();
    let port = server.port;
    rig.h.pages(3);
    rig.h.feed_delay(Duration::from_millis(300));
    let settings = "<scan:ScanSettings xmlns:scan=\"http://schemas.hp.com/imaging/escl/2011/05/03\" \
                    xmlns:pwg=\"http://www.pwg.org/schemas/2010/12/sm\">\
                    <pwg:InputSource>Feeder</pwg:InputSource>\
                    <scan:DocumentFormatExt>image/jpeg</scan:DocumentFormatExt>\
                    </scan:ScanSettings>";
    let (status, location, _) = escl(port, "POST", "/eSCL/ScanJobs", settings).await;
    assert_eq!(status, 201, "{}", rig.log());
    let job = location
        .strip_prefix(&format!("http://127.0.0.1:{port}"))
        .unwrap()
        .to_owned();
    // the button is pressed while the AirScan job scans: no second scan fights for the scanner
    rig.h.button_after(Duration::ZERO);
    let mut pages = 0;
    loop {
        let (status, _, body) = escl(port, "GET", &format!("{job}/NextDocument"), "").await;
        if status != 200 {
            assert_eq!(status, 404);
            break;
        }
        assert!(body.starts_with(&[0xFF, 0xD8]));
        pages += 1;
    }
    assert_eq!(pages, 3, "every sheet goes to the AirScan client");
    assert!(files(&rig.dir.join("out"), "pdf").is_empty());
    // afterwards the button scans and saves as always
    rig.h.feed_delay(Duration::ZERO);
    rig.h.pages(1);
    rig.h.button_after(Duration::ZERO);
    let pdfs = wait_for_pdfs(&rig.dir.join("out"), 1).await;
    assert_eq!(pdfs.len(), 1, "{}", rig.log());
    server.stop().await;
    let (core, dir) = rig.stop().await;
    assert_eq!(core.held_pages(), 0);
    let log = core.log().lines().join("\n");
    assert!(log.contains("eSCL: scan job started"), "{log}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- scripts: the API and the command line ---------------------------------------------------

/// Writes the secrets file with `token` as the API token, readable by its owner only.
fn write_token(dir: &Path, token: &str) {
    let path = dir.join("secrets.json");
    std::fs::write(&path, json!({ "api_token": token }).to_string()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

/// Runs the program with `args` off the async threads (the API answers on them).
async fn cli(dir: &Path, port: u16, args: &[&str]) -> (Option<i32>, String, String) {
    let dir = dir.to_path_buf();
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    tokio::task::spawn_blocking(move || {
        output(
            service()
                .arg("--config")
                .arg(&dir)
                .arg("--api-port")
                .arg(port.to_string())
                .args(&args),
        )
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn scan_and_status_on_the_command_line_ask_the_running_service() {
    let rig = start(config("cli")).await;
    let token = lectoscan_automation::new_token().unwrap();
    write_token(&rig.dir, &token);
    let api = lectoscan_automation::api::start(
        rig.hub.clone(),
        &lectoscan_automation::api::Config {
            bind: "127.0.0.1".parse().unwrap(),
            port: 0,
            token: token.clone(),
        },
    )
    .await
    .unwrap();
    let port = api.addr.port();
    // the loop has connected
    let until = Instant::now() + Duration::from_secs(30);
    while rig.hub.status().connection != "connected" && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let (code, out, err) = cli(&rig.dir, port, &["status"]).await;
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("Scanner: ready"), "{out}");
    assert!(out.contains("Active profile: Document"), "{out}");
    assert!(out.contains("Last saved: nothing yet"), "{out}");

    rig.h.pages(2);
    let (code, out, err) = cli(&rig.dir, port, &["scan", "--profile", "Gray"]).await;
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("Scanned with \"Gray\": 4 pages"), "{out}");
    let pdfs = files(&rig.dir.join("out"), "pdf");
    assert_eq!(pdfs.len(), 1, "{out}");
    assert!(out.contains(&pdfs[0].display().to_string()), "{out}");

    let (code, out, err) = cli(&rig.dir, port, &["status", "--json"]).await;
    assert_eq!(code, Some(0), "{out}{err}");
    let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["last_scan"]["profile"], "Gray");
    assert_eq!(v["last_scan"]["pages"], 4);

    // an empty feeder: exit code 1 and the reason
    rig.h.pages(0);
    let (code, out, err) = cli(&rig.dir, port, &["scan"]).await;
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("Problem:"), "{err}");
    let (code, _, err) = cli(&rig.dir, port, &["scan", "--profile", "Nope"]).await;
    assert_eq!(code, Some(1), "{err}");

    // a wrong token: exit code 2; the token never shows
    write_token(&rig.dir, &lectoscan_automation::new_token().unwrap());
    let (code, out, err) = cli(&rig.dir, port, &["status"]).await;
    assert_eq!(code, Some(2), "{out}{err}");
    assert!(err.contains("refused the API token"), "{err}");
    assert!(!out.contains(&token) && !err.contains(&token));

    // no service listening: exit code 1
    api.stop().await;
    let (code, _, err) = cli(&rig.dir, port, &["status"]).await;
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("does not answer"), "{err}");
    // no token at all: exit code 2
    std::fs::remove_file(rig.dir.join("secrets.json")).unwrap();
    let (code, _, err) = cli(&rig.dir, port, &["status"]).await;
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("no API token"), "{err}");
    let (core, dir) = rig.stop().await;
    assert_eq!(core.held_pages(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_knows_that_the_web_interface_sets_up_a_new_service() {
    let dir = config("check-web");
    let check = || {
        let mut c = service();
        c.arg("--config")
            .arg(&dir)
            .args(["--ip", "192.0.2.9", "check"]);
        c.env("LECTOSCAN_WEB", "on");
        output(&mut c)
    };
    // not paired yet: that is done in the browser
    std::fs::remove_file(dir.join("identity.json")).unwrap();
    let (code, out, err) = check();
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("Web interface: on, port 8766"), "{out}");
    let all = format!("{out}{err}");
    assert!(all.contains("not paired yet"), "{all}");
    // a new, empty folder
    std::fs::remove_file(dir.join("settings.json")).unwrap();
    let (code, out, err) = check();
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("made at the first start"), "{out}");
    assert!(!dir.join("settings.json").exists(), "check writes nothing");
}

#[test]
fn check_tells_the_api_and_mqtt_and_refuses_a_bad_broker_address() {
    let dir = config("check-auto");
    let (code, out, err) = output(
        service()
            .arg("--config")
            .arg(&dir)
            .arg("check")
            .env("LECTOSCAN_API", "on")
            .env("LECTOSCAN_MQTT", "mqtts://broker.example:8884")
            .env("LECTOSCAN_MQTT_USER", "lecto"),
    );
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.contains("API: on, 127.0.0.1:8765, a token is made at the first start"),
        "{out}"
    );
    assert!(
        out.contains(
            "MQTT: mqtts://broker.example:8884 as \"lecto\", Home Assistant discovery under \"homeassistant\""
        ),
        "{out}"
    );
    assert!(!dir.join("secrets.json").exists(), "check writes nothing");
    let (code, out, err) = output(
        service()
            .arg("--config")
            .arg(&dir)
            .arg("check")
            .env("LECTOSCAN_MQTT", "http://broker.example"),
    );
    assert_eq!(code, Some(2), "{out}{err}");
    assert!(err.contains("unknown scheme"), "{err}");
    assert!(out.contains("API: off"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn airscan_and_home_assistant_see_the_same_installation() {
    let dir = temp("uuid");
    let a = lectoscan_escl::installation_uuid(&dir).unwrap();
    assert_eq!(lectoscan_automation::installation_uuid(&dir).unwrap(), a);
    let dir2 = temp("uuid2");
    let b = lectoscan_automation::installation_uuid(&dir2).unwrap();
    assert_eq!(lectoscan_escl::installation_uuid(&dir2).unwrap(), b);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

/// `pair` registers with a changed Wi-Fi password, from the environment or the secrets file
/// (issue #6).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pair_uses_the_configured_scanner_password() {
    let (ep, h) = FakeScanner::start_as(FakeModel::Ix500).await;
    h.ix500_password(Some("Secret12"));
    let pair = |dir: &Path, env: Option<&str>| {
        let mut c = service();
        c.arg("--config").arg(dir);
        c.args(["--ip", &ep.ip.to_string()]);
        c.args(["--control-port", &ep.control_port.to_string()]);
        c.args(["--scan-port", &ep.scan_port.to_string()]);
        c.args(["--discovery-port", &ep.discovery_port.to_string()]);
        if let Some(pw) = env {
            c.env("LECTOSCAN_SCANNER_PASSWORD", pw);
        }
        let out = c.arg("pair").output().unwrap();
        let text = String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned();
        assert!(!text.contains("Secret12"), "{text}");
        (out.status.success(), text)
    };

    let dir = config("pair-password");
    let (ok, text) = pair(&dir, None);
    assert!(!ok, "the factory password is refused: {text}");
    let (ok, text) = pair(&dir, Some("Secret12"));
    assert!(ok, "{text}");

    let secrets = dir.join("secrets.json");
    std::fs::write(
        &secrets,
        json!({"scanner_password": "Secret12"}).to_string(),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&secrets, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let (ok, text) = pair(&dir, None);
    assert!(ok, "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn with_a_full_disk_the_pages_stay_and_are_saved_when_there_is_room() {
    let dir = config("full-disk");
    let places = ["out", "unsaved", "rescue", "outbox"].map(|n| dir.join(n));
    for p in &places {
        std::fs::write(p, b"full").unwrap();
    }
    let rig = start_with(dir, |c| c.with_rescue().with_outbox(true)).await;
    rig.h.pages(1);
    rig.h.button_after(Duration::ZERO);
    wait_log(&rig, "trying again until there is room", 1).await;
    assert_eq!(rig.core.held_pages(), 2, "{}", rig.log());
    // still full
    rig.hub.retry_held().await;
    assert_eq!(rig.core.held_pages(), 2);
    for p in &places {
        std::fs::remove_file(p).unwrap();
    }
    rig.hub.retry_held().await;
    assert_eq!(wait_for_pdfs(&places[0], 1).await.len(), 1, "{}", rig.log());
    assert_eq!(rig.core.held_pages(), 0);
    let (_, dir) = rig.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_waits_for_a_scan_a_script_asked_for() {
    let rig = start(config("script")).await;
    let mut events = rig.hub.subscribe();
    rig.h.pages(3);
    rig.h.feed_delay(Duration::from_millis(400));
    let (hub, id) = (rig.hub.clone(), rig.core.settings().profile);
    tokio::spawn(async move { hub.scan(Job::Profile(id), Source::Api).await });
    while !matches!(events.recv().await.unwrap(), Event::ScanStarted { .. }) {}
    let (core, dir) = rig.stop().await;
    assert_eq!(
        files(&dir.join("out"), "pdf").len(),
        1,
        "finished and saved"
    );
    assert_eq!(core.held_pages(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_scan_leaves_the_document_held_and_the_paper_alone() {
    let rig = start(continuous("cancelled", &[("p1", true, true)], 4)).await;
    let out = rig.dir.join("out");
    rig.h.pages(0);
    wait_log(&rig, "connection: connected", 1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    rig.h.pages(1);
    wait_log(&rig, "2 pages held", 1).await;
    // the next stack is cancelled after its first sheets
    rig.h.feed_delay(Duration::from_millis(400));
    rig.h.pages(5);
    let until = Instant::now() + Duration::from_secs(30);
    while rig.h.sheets_fed() < 2 {
        assert!(Instant::now() < until, "{}", rig.log());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let running = rig.hub.can_cancel().expect("started by paper, still ours");
    assert!(rig.hub.cancel(running.id));
    let pdfs = wait_for_pdfs(&out, 1).await;
    let fed = rig.h.sheets_fed();
    assert!((2..5).contains(&fed), "{fed}");
    assert_eq!(pdf_pages(&pdfs[0]), 2 * fed as usize, "{}", rig.log());
    // the rest of the stack is still in the feeder and does not start by itself
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(rig.h.sheets_fed(), fed, "{}", rig.log());
    assert!(!rig.hub.is_scanning() && rig.hub.can_cancel().is_none());
    // the button goes on with it
    rig.h.feed_delay(Duration::ZERO);
    rig.h.button_after(Duration::ZERO);
    let (_, dir) = {
        wait_log(&rig, "pages held", 3).await;
        rig.stop().await
    };
    let all: usize = files(&dir.join("out"), "pdf")
        .iter()
        .map(|p| pdf_pages(p))
        .sum();
    assert_eq!(all, 12, "every sheet once");
    let _ = std::fs::remove_dir_all(&dir);
}
