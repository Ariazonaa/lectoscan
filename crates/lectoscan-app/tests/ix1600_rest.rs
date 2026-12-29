//! An iX1600 nobody uses is not asked for its status, which would switch its display on again; it
//! tells by itself when somebody presses Scan. Every value below is made up.

use std::path::{Path, PathBuf};
use std::time::Duration;

use lectoscan_app::core::{AppDirs, Connection, Core, Poll};
use lectoscan_net::fake::{FakeHandle, FakeScanner};

/// Host port 0: a free port, so the tests can run side by side.
const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 0,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

const AFTER: Duration = Duration::from_millis(400);

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-rest-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("identity.json"), IDENTITY).unwrap();
    d
}

async fn run(dir: &Path) -> (Core, FakeHandle) {
    let (ep, h) = FakeScanner::start().await;
    let dirs = AppDirs { base: dir.into() };
    let core = Core::with_endpoint(dirs, ep).with_rest_after(AFTER);
    assert_eq!(core.connect().await, Connection::Connected);
    (core, h)
}

/// Polls for `d` and says how often the scanner was asked in the second half.
async fn asked(core: &Core, h: &FakeHandle, d: Duration) -> usize {
    let count = || h.cdbs().iter().filter(|c| c[0] == 0xC2).count();
    let half = tokio::time::Instant::now() + d / 2;
    let mut before = None;
    while tokio::time::Instant::now() < half + d / 2 {
        assert_eq!(core.poll().await, Ok(Poll::Idle));
        if tokio::time::Instant::now() > half {
            before.get_or_insert_with(count);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    count() - before.unwrap()
}

#[tokio::test]
async fn it_rests_and_a_press_wakes_it_also_after_a_restart() {
    let dir = temp("press");
    let (core, h) = run(&dir).await;
    // nothing was heard yet: a firewall may be in the way
    assert!(asked(&core, &h, AFTER * 4).await > 5);
    h.tell(0x30).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(asked(&core, &h, AFTER * 4).await, 0);
    // the button: its message comes, then the status has the press
    h.button_after(Duration::ZERO);
    assert_eq!(core.poll().await, Ok(Poll::Idle), "still resting");
    h.tell(1).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(core.poll().await, Ok(Poll::Button));
    core.shutdown().await;

    let (core, h) = run(&dir).await;
    assert_eq!(asked(&core, &h, AFTER * 4).await, 0, "remembered");
    core.wake();
    let before = h.cdbs().len();
    assert_eq!(core.poll().await, Ok(Poll::Idle));
    assert!(h.cdbs().len() > before, "the app is used");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn scripts_and_home_assistant_keep_it_awake() {
    // they are told about paper as soon as it is in
    for mqtt in [false, true] {
        let dir = temp(if mqtt { "mqtt" } else { "api" });
        std::fs::write(dir.join("scanner-tells"), "").unwrap();
        let (core, h) = run(&dir).await;
        let mut s = core.settings();
        (s.automation.api, s.automation.mqtt) = (!mqtt, mqtt);
        core.set_settings(s).unwrap();
        assert!(asked(&core, &h, AFTER * 4).await > 5);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tokio::test]
async fn a_scanner_that_never_answers_the_keep_alive_is_left_alone_too() {
    let silence = Duration::from_millis(900);
    let dir = temp("mute");
    std::fs::write(dir.join("scanner-tells"), "").unwrap();
    let (core, h) = run(&dir).await;
    let core = core.with_rest_silence(silence);
    h.mute(true);
    // silent for longer than that before it is left alone
    core.wake();
    tokio::time::sleep(silence).await;
    core.wake();
    assert_eq!(asked(&core, &h, AFTER * 6).await, 0);
    core.shutdown().await;

    // one that did answer and stops is looked for
    let (core, h) = run(&dir).await;
    let core = core.with_rest_silence(silence);
    assert_eq!(asked(&core, &h, AFTER * 3).await, 0);
    h.mute(true);
    let before = h.cdbs().len();
    let _ = asked(&core, &h, silence * 2).await;
    assert!(h.cdbs().len() > before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn it_is_asked_again_when_its_messages_stop_arriving() {
    let dir = temp("firewall");
    std::fs::write(dir.join("scanner-tells"), "").unwrap();
    let (core, h) = run(&dir).await;
    h.button_after(Duration::ZERO);
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(core.poll().await, Ok(Poll::Button), "the status has it");
    // no message came with it
    tokio::time::sleep(Duration::from_millis(5100)).await;
    let _ = core.poll().await;
    assert!(!dir.join("scanner-tells").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_profile_that_scans_as_soon_as_paper_is_in_keeps_it_awake() {
    let dir = temp("paper");
    std::fs::write(dir.join("scanner-tells"), "").unwrap();
    let (core, h) = run(&dir).await;
    let mut s = core.settings();
    s.profiles[0].scan_on_paper = true;
    core.set_settings(s).unwrap();
    assert!(asked(&core, &h, AFTER * 4).await > 5);
    let _ = std::fs::remove_dir_all(&dir);
}
