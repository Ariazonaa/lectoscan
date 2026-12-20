//! Panics reach the log, redacted (own test binary: the panic hook is global).

use std::sync::Arc;

use lectoscan_app::diag::{Log, install_panic_hook};

#[test]
fn a_panic_is_logged_without_private_data() {
    let log = Arc::new(Log::in_memory());
    install_panic_hook(log.clone());
    let r = std::thread::Builder::new()
        .name("worker".into())
        .spawn(|| panic!(r"cannot open D:\Privat\Arzt at 192.0.2.44"))
        .unwrap()
        .join();
    assert!(r.is_err());
    let lines = log.lines().join("\n");
    assert!(
        lines.contains("ERROR panic in thread worker at diag_panic.rs:"),
        "{lines}"
    );
    assert!(lines.contains("cannot open <folder> at <ip-1>"), "{lines}");
    assert!(
        !lines.contains("Privat") && !lines.contains("192.0.2.44"),
        "{lines}"
    );
}
