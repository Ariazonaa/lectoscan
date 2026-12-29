//! The user's own program after each saved document, with real scripts and the test scanner.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Core};
use lectoscan_automation::{Hub, Job, Source};
use lectoscan_net::fake::{FakeHandle, FakeScanner};
use lectoscan_service::{after, service::Fallback};

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 0,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

async fn rig(name: &str) -> (Arc<Hub>, FakeHandle, PathBuf) {
    let dir = std::env::temp_dir().join(format!("lectoscan-after-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("identity.json"), IDENTITY).unwrap();
    let settings = serde_json::json!({"folder": dir.join("out"), "language": "en", "ocr": false,
        "name_pattern": "A & B (50%) {nr}"});
    std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
    let (ep, h) = FakeScanner::start().await;
    let core = Arc::new(Core::with_endpoint(AppDirs { base: dir.clone() }, ep));
    core.connect().await;
    let folder = dir.join("unsaved");
    let hub = Hub::new(core, Arc::new(Fallback { folder }));
    hub.follow_history();
    (hub, h, dir)
}

/// A script that does `windows` (PowerShell) or `unix` (sh).
fn script(dir: &Path, windows: &str, unix: &str) -> PathBuf {
    if cfg!(windows) {
        let p = dir.join("my script.ps1");
        std::fs::write(&p, windows).unwrap();
        return p;
    }
    let p = dir.join("my script");
    std::fs::write(&p, format!("#!/bin/sh\n{unix}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    p
}

async fn scan(hub: &Arc<Hub>, h: &FakeHandle) -> String {
    h.pages(1);
    hub.scan(Job::Paper, Source::Paper).await.unwrap();
    let last = hub.core().recent_entries().remove(0);
    last.files[0].display().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn it_runs_for_each_document_with_its_files() {
    let (hub, h, dir) = rig("each").await;
    let told = dir.join("told.txt");
    let program = script(
        &dir,
        r#"[IO.File]::AppendAllText("$PSScriptRoot\told.txt", "$($args.Count)|$($args[0])|$env:LECTOSCAN_PAGES`n")"#,
        r#"echo "$#|$1|$LECTOSCAN_PAGES" >> "$(dirname "$0")/told.txt""#,
    );
    assert_eq!(after::check(&program), Ok(()));
    let running = after::start(&hub, program, after::LIMIT);
    let files = [scan(&hub, &h).await, scan(&hub, &h).await];
    running.stop().await;
    let text = std::fs::read_to_string(&told).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    for (line, file) in lines.iter().zip(&files) {
        // one argument, whatever the name holds
        assert_eq!(*line, format!("1|{file}|2"), "in the order they were saved");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_fails_or_hangs_does_not_stop_the_next() {
    let (hub, h, dir) = rig("fails").await;
    let program = script(
        &dir,
        "if (Test-Path \"$PSScriptRoot\\once\") { New-Item \"$PSScriptRoot\\twice\" | Out-Null; exit 3 }\n\
         New-Item \"$PSScriptRoot\\once\" | Out-Null; Start-Sleep 60",
        "d=$(dirname \"$0\"); if [ -e \"$d/once\" ]; then touch \"$d/twice\"; exit 3; fi; touch \"$d/once\"; exec sleep 60",
    );
    let running = after::start(&hub, program, Duration::from_secs(8));
    scan(&hub, &h).await;
    scan(&hub, &h).await;
    let start = std::time::Instant::now();
    running.stop().await;
    assert!(
        start.elapsed() < Duration::from_secs(40),
        "ended at the limit"
    );
    assert!(
        dir.join("twice").exists(),
        "the second document had its turn"
    );
    let log = std::fs::read_to_string(dir.join("logs/lectoscan.log")).unwrap();
    assert!(log.contains("took over 8 s and was ended"), "{log}");
    assert!(log.contains("the program failed"), "{log}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_program_that_is_not_there_is_told_at_the_start() {
    let e = after::check(Path::new("/no/such/program")).unwrap_err();
    assert!(e.starts_with("--after-save: "), "{e}");
    assert!(
        after::check(Path::new("program")).is_err(),
        "a full path only"
    );
}
