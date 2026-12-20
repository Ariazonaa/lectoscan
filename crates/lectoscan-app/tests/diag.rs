//! The log and the diagnostics file: redacted when written, rotated, and free of private data.
//! Every value below is made up.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_app::diag::{
    Environment, FILE_NAME, Log, OLD_FILE_NAME, Redactor, Secret, folder_name,
};
use lectoscan_net::Trigger;
use lectoscan_net::fake::FakeScanner;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-diag-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Private values of every kind the log must never hold.
const SECRETS: &[&str] = &[
    "192.0.2.44",
    "198.51.100.7",
    "fe80::1c2d:3e4f:5a6b:7c8d",
    "2001:db8::17",
    "02:00:00:aa:bb:cc",
    "02-00-00-AA-BB-CD",
    "0200000000ab",
    "a1b2c3d4e5f60718",
    "3f2504e0-4f89-11d3-9a0c-0305e82c3301",
    "XQ12RT3456",
    "Erika Musterfrau",
    "ERIKAS-PC",
    "Steuer 2026",
    "Befund.pdf",
    "Vertrag Miete.pdf",
    "Privat",
    "erika",
    "user-77",
    "prof-42",
];

/// Lines as the app could write them, with the values above in them.
fn lines() -> Vec<String> {
    [
        "connection: scanner at 192.0.2.44 answers, host 198.51.100.7",
        "connection: failed: unreachable fe80::1c2d:3e4f:5a6b:7c8d and [2001:db8::17]:53218",
        "registration from 02:00:00:aa:bb:cc, then 02-00-00-AA-BB-CD, raw 0200000000ab",
        "host a1b2c3d4e5f60718 user user-77 profile prof-42",
        "job 3f2504e0-4f89-11d3-9a0c-0305e82c3301 on the scanner XQ12RT3456",
        "saving failed: Ordner C:\\Users\\Erika Musterfrau\\Documents\\Steuer 2026 nicht erreichbar",
        "saving failed: no rights in D:\\Privat\\Arzt\\Befund.pdf (os error 5)",
        "file /home/erika/scans/Vertrag Miete.pdf, share \\\\ERIKAS-PC\\scans",
        "computer ERIKAS-PC, user Erika Musterfrau",
        "again 192.0.2.44 and 02:00:00:aa:bb:cc",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}

fn protect_known(log: &Log) {
    log.protect(Secret::User, "Erika Musterfrau");
    log.protect(Secret::Pc, "ERIKAS-PC");
    log.protect_path(Path::new(
        "C:\\Users\\Erika Musterfrau\\Documents\\Steuer 2026",
    ));
    log.protect_identity(
        r#"{"host_id": "a1b2c3d4e5f60718", "host_mac": "0200000000ab", "host_port": 55265,
            "json_calls": [{"sub": "0x0410", "request": {"current_user_id": "user-77"}},
                           {"sub": "0x0610", "request": {"prof_id": "prof-42"}}]}"#,
    );
}

fn assert_clean(what: &str, text: &str) {
    for s in SECRETS {
        assert!(
            !text.to_ascii_lowercase().contains(&s.to_ascii_lowercase()),
            "{what} holds {s:?}:\n{text}"
        );
    }
}

#[test]
fn a_log_fed_with_private_values_holds_none_of_them() {
    let dir = temp("redact");
    let log = Log::new(dir.join("logs"));
    protect_known(&log);
    for l in lines() {
        log.warn(l);
    }
    let memory = log.lines().join("\n");
    let file = std::fs::read_to_string(dir.join("logs").join(FILE_NAME)).unwrap();
    assert_clean("memory", &memory);
    assert_clean("file", &file);
    assert_clean("text", &log.text());
    // what is left still reads
    assert!(
        memory.contains("connection: scanner at <ip-1> answers, host <ip-2>"),
        "{memory}"
    );
    // the identity's MAC was registered: it is found first, in any spelling
    assert!(
        memory.contains("registration from <mac-2>, then <mac-3>, raw <mac-1>"),
        "{memory}"
    );
    assert!(memory.contains("computer <pc>, user <user>"), "{memory}");
    assert!(
        memory.contains("Ordner <folder> nicht erreichbar"),
        "{memory}"
    );
    assert!(
        memory.contains("no rights in <folder> (os error 5)"),
        "{memory}"
    );
    assert!(memory.contains("on the scanner <serial-1>"), "{memory}");
    // the same value always gets the same placeholder
    assert!(memory.contains("again <ip-1> and <mac-2>"), "{memory}");
    let mut r = Redactor::new();
    assert_eq!(
        r.redact("02:00:00:00:00:0b and 02-00-00-00-00-0B"),
        "<mac-1> and <mac-1>"
    );
    assert_eq!(memory.lines().count(), lines().len());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ordinary_words_numbers_and_versions_stay() {
    let mut r = Redactor::new();
    for text in [
        "Lectoscan 0.1.0 started on windows x86_64",
        "scan finished: 4 pages, 2 of them blank",
        "saved 3 pages as PDF with text recognition into folder \"Scans\"",
        "WebView2 131.0.2903.112, Windows 11 Pro 24H2 (build 26100.4061)",
        "ScanSnap iX1600, firmware 0M00, at 12:30:45, ports 53218/53219",
        "update check: https://github.com/Ariazonaa/lectoscan/releases answered 404",
        "loopback 127.0.0.1 and 0.0.0.0 say nothing",
    ] {
        assert_eq!(r.redact(text), text);
    }
}

#[test]
fn folders_are_named_by_their_last_part_only() {
    assert_eq!(folder_name(Path::new("/home/x/Scans")), "Scans");
    assert_eq!(folder_name(Path::new("/")), "<folder>");
}

#[test]
fn the_file_moves_aside_at_its_limit_and_one_older_file_is_kept() {
    let dir = temp("rotate");
    let log = Log::with_limit(Some(dir.clone()), 2_000);
    for i in 0..200 {
        log.info(format!(
            "event number {i:04} with some words to fill the line"
        ));
    }
    let now = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    let old = std::fs::read_to_string(dir.join(OLD_FILE_NAME)).unwrap();
    assert!(
        now.len() <= 2_000 && old.len() <= 2_000,
        "{} {}",
        now.len(),
        old.len()
    );
    assert!(now.contains("event number 0199"));
    assert!(!now.contains("event number 0000") && !old.contains("event number 0000"));
    let files = std::fs::read_dir(&dir).unwrap().count();
    assert_eq!(files, 2, "the current and one older file");
    // the diagnostics take both, older first
    let text = log.text();
    assert!(text.find(old.lines().next().unwrap()) < text.find(now.lines().next().unwrap()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_log_without_a_folder_keeps_the_lines_in_memory() {
    let log = Log::in_memory();
    log.info("hello");
    assert_eq!(log.lines().len(), 1);
    assert!(log.text().contains("hello"));
}

/// A sink the test can read afterwards.
#[derive(Clone, Default)]
struct Sink(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Sink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Sink {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

#[test]
fn a_mirrored_log_writes_the_same_redacted_lines_to_the_sink() {
    let log = Log::in_memory();
    log.info("before the mirror");
    let sink = Sink::default();
    log.mirror(Box::new(sink.clone()), false);
    protect_known(&log);
    log.info("scanner at 192.0.2.41 for ERIKAS-PC");
    log.error("folder C:\\Users\\Erika Musterfrau\\Documents\\Steuer 2026 is gone");
    let out = sink.text();
    assert_clean("mirror", &out);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines.len(),
        2,
        "only lines written after the mirror:\n{out}"
    );
    assert_eq!(lines, log.lines()[1..], "the same lines as the log keeps");
    assert!(
        lines[0].contains("INFO  scanner at <ip-1> for <pc>"),
        "{out}"
    );
    assert!(lines[1].contains("ERROR folder <folder> is gone"), "{out}");
}

#[test]
fn a_mirror_for_the_journal_marks_each_line_with_its_level() {
    let log = Log::in_memory();
    let sink = Sink::default();
    log.mirror(Box::new(sink.clone()), true);
    log.info("a");
    log.warn("b");
    log.error("c");
    let out = sink.text();
    let lines: Vec<&str> = out.lines().collect();
    // sd-daemon(3) prefixes: informational, warning, error
    assert!(
        lines[0].starts_with("<6>") && lines[0].ends_with("INFO  a"),
        "{out}"
    );
    assert!(
        lines[1].starts_with("<4>") && lines[1].ends_with("WARN  b"),
        "{out}"
    );
    assert!(
        lines[2].starts_with("<3>") && lines[2].ends_with("ERROR c"),
        "{out}"
    );
    assert!(
        !log.lines()[0].starts_with('<'),
        "the kept lines carry no prefix"
    );
}

const IDENTITY: &str = r#"{
  "host_id": "a1b2c3d4e5f60718",
  "host_mac": "0200000000ab",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-77"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-42"}}
  ]
}"#;

#[tokio::test]
async fn the_diagnostics_tell_what_happened_without_private_data() {
    let dir = temp("report");
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, _h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    let folder = dir.join("Erika Musterfrau").join("Scans");
    let mut s = core.settings();
    s.folder = folder.clone();
    s.crop = false;
    s.auto_rotate = false;
    s.ocr = false;
    core.set_settings(s).unwrap();
    core.connect().await;
    let r = core.scan(Trigger::Pc).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let order: Vec<(u64, u16)> = r.pages.iter().map(|p| (p.id, 0)).collect();
    core.save_pdf(&order, Some("Befund"))
        .await
        .unwrap()
        .path
        .unwrap();
    // a save into a folder that cannot exist logs the error with its path
    std::fs::write(dir.join("blocker"), b"x").unwrap();
    let blocked = dir.join("blocker").join("Privat");
    assert!(
        core.save_pdf_in(&order, Some("Vertrag Miete"), &blocked)
            .await
            .is_err()
    );
    let text = core.diagnostics(&Environment {
        os: "Testsystem 1 (build 7)".into(),
        webview: Some("WebView2 131.0.2903.112".into()),
    });
    for s in [
        "a1b2c3d4e5f60718",
        "0200000000ab",
        "user-77",
        "prof-42",
        "Erika Musterfrau",
        "Befund",
        "Vertrag Miete",
        "Privat",
        &dir.display().to_string(),
    ] {
        assert!(!text.contains(s), "the diagnostics hold {s:?}:\n{text}");
    }
    assert!(
        text.lines()
            .any(|l| l.starts_with("Lectoscan ") && l.ends_with(env!("CARGO_PKG_VERSION"))),
        "{text}"
    );
    for s in [
        "Testsystem 1 (build 7)",
        "WebView2 131.0.2903.112",
        "FAKE ScanSnap iX1600, firmware 0T00",
        "Connection",
        "connected",
        "Profiles: 5, active: profile 1 of 5",
        "5: 300 dpi, colour, both sides, PDF/A, text recognition on, drop blank pages on, turn on, crop on, to the folder, automatic",
        "300 dpi, colour, both sides, PDF",
        "scan started (from the PC)",
        "scan finished: 2 pages",
        "saved 2 pages as PDF into folder \"Scans\"",
        "saving 2 pages as PDF failed",
    ] {
        assert!(text.contains(s), "the diagnostics lack {s:?}:\n{text}");
    }
    // the fake's counters (1234) plus the sheet scanned
    assert!(
        text.lines().any(|l| l.starts_with("Page counters")
            && l.ends_with("total 1235, second 1235, third 1235")),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_empty_feeder_is_a_note_not_an_error() {
    let dir = temp("empty-feeder");
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let (ep, h) = FakeScanner::start().await;
    h.pages(0);
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    core.connect().await;
    let r = core.scan(Trigger::Button).await;
    assert!(r.pages.is_empty());
    assert!(r.error.is_some(), "the window still says there is no paper");
    let text = core.diagnostics(&Environment {
        os: "Testsystem 1 (build 7)".into(),
        webview: None,
    });
    assert!(
        text.contains("INFO  scan: no paper in the feeder"),
        "missing note:
{text}"
    );
    assert!(
        !text.contains("ERROR"),
        "an empty feeder is no error:
{text}"
    );
    assert!(
        !text.contains("scan finished: 0 pages"),
        "no summary for a scan that did not start:
{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
