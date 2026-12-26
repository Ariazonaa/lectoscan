//! The app with a scanner of another maker, played by SANE's own `test` backend. Linux only, and
//! only where SANE with that backend is installed (else the test says so and ends).
#![cfg(target_os = "linux")]

use lectoscan_app::core::{AppDirs, Connection, Core, Poll, sane_scanners};
use lectoscan_app::i18n::tf;
use lectoscan_app::settings::{SanePaper, SaneScanner};
use lectoscan_net::Trigger;

#[tokio::test(flavor = "multi_thread")]
async fn scans_with_the_test_backend() {
    let base = std::env::temp_dir().join(format!("lectoscan-sane-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("sane")).unwrap();
    std::fs::write(base.join("sane/dll.conf"), "test\n").unwrap();
    std::fs::write(
        base.join("settings.json"),
        r#"{"language": "en", "auto_rotate": false, "drop_blank": false}"#,
    )
    .unwrap();
    // SAFETY: the only test of this program; no other thread reads the environment yet
    unsafe { std::env::set_var("SANE_CONFIG_DIR", base.join("sane")) };
    let Ok(found) = sane_scanners().await else {
        eprintln!("no SANE here, nothing tested");
        return;
    };
    let Some(scanner) = found.into_iter().find(|s| s.name.starts_with("test")) else {
        eprintln!("SANE has no test backend here, nothing tested");
        return;
    };

    let core = Core::new(AppDirs { base: base.clone() });
    assert!(!core.is_set_up());
    core.choose_sane(Some(scanner.clone())).await.unwrap();
    assert!(core.is_set_up());
    let c = core.connect().await;
    assert_eq!(c, Connection::Connected);
    assert_eq!(
        core.connection_text(&c),
        tf("status.connected_model", &[("model", &scanner.label)])
    );
    assert_eq!(core.poll().await, Ok(Poll::Idle));

    let r = core.scan(Trigger::Pc).await;
    assert_eq!(r.error, None);
    assert!(!r.pages.is_empty());
    // after the scan it does not count as "paper is in", which would start the next one
    assert_eq!(core.poll().await, Ok(Poll::Idle));

    core.set_sane_paper(SanePaper::Letter).await.unwrap();
    assert_eq!(core.connect().await, Connection::Connected);

    // one that is gone is said by its name
    let gone = SaneScanner {
        name: "test:99".into(),
        label: "Gone 99".into(),
    };
    core.choose_sane(Some(gone)).await.unwrap();
    assert_eq!(
        core.connect().await,
        Connection::Failed(tf("sane.not_found", &[("name", "Gone 99")]))
    );
    core.choose_sane(None).await.unwrap();
    assert!(!core.is_set_up() && core.settings().sane.is_none());
    let _ = std::fs::remove_dir_all(&base);
}
