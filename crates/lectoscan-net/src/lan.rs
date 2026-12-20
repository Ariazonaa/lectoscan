//! Whether macOS keeps Lectoscan off the local network. Since macOS 15 an app may reach devices
//! on the local network only after the user allowed it (System Settings, Privacy & Security,
//! Local Network); until then, or when it was denied, every packet and connection to a local
//! address fails with "No route to host". The network code reports what its sends and
//! connections met here, and the app words "scanner not found" accordingly.

use std::sync::atomic::{AtomicBool, Ordering};

/// The last send or connection to the local network failed the way a denied permission fails.
static DENIED: AtomicBool = AtomicBool::new(false);

/// `EHOSTUNREACH` on macOS ("No route to host").
const EHOSTUNREACH_MACOS: i32 = 65;

/// Whether `e` is how a send or connection fails while macOS denies the local network: "No route
/// to host". Never on other systems, which have no such permission.
pub fn is_denied_error(e: &std::io::Error) -> bool {
    cfg!(target_os = "macos") && e.raw_os_error() == Some(EHOSTUNREACH_MACOS)
}

/// Notes how a send or connection to the local network went (`Ok` or its error).
pub fn note<T>(result: &std::io::Result<T>) {
    let now = DENIED.load(Ordering::Relaxed);
    DENIED.store(after(now, result), Ordering::Relaxed);
}

/// The state after `result`: a success clears it, a "No route to host" sets it, other errors
/// leave it as it was.
fn after<T>(denied: bool, result: &std::io::Result<T>) -> bool {
    match result {
        Ok(_) => false,
        Err(e) => denied || is_denied_error(e),
    }
}

/// Whether macOS seems to deny Lectoscan the local network: the last send or connection failed
/// with "No route to host" and none worked since. Always `false` on other systems.
pub fn denied() -> bool {
    DENIED.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn other() -> std::io::Error {
        std::io::Error::from(std::io::ErrorKind::TimedOut)
    }

    #[test]
    fn no_route_to_host_means_denied_on_macos_only() {
        let e = std::io::Error::from_raw_os_error(EHOSTUNREACH_MACOS);
        let mac = cfg!(target_os = "macos");
        assert_eq!(is_denied_error(&e), mac);
        assert!(!is_denied_error(&other()));
        assert_eq!(after::<()>(false, &Err(e)), mac);
        assert!(
            !after::<()>(false, &Err(other())),
            "other errors set nothing"
        );
        assert!(after::<()>(true, &Err(other())), "nor do they clear it");
        assert!(!after(true, &Ok(())), "a send that worked clears it");
    }
}
