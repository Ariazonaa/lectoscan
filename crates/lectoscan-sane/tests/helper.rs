//! SANE in its helper process, with SANE's own `test` backend: it answers as in this process, and
//! a driver that crashes or hangs takes nothing with it. A program of its own, as it starts itself
//! as the helper. Where SANE with that backend is missing it says so and ends.

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() {
    if lectoscan_sane::start() {
        return;
    }
    linux::run();
}

#[cfg(target_os = "linux")]
mod linux {
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use lectoscan_net::{Error, ScanSettings, Stop};
    use lectoscan_sane::{End, Paper, Scanner, devices, helper_pid};

    fn signal(name: &str) {
        let pid = helper_pid().expect("a helper runs").to_string();
        let done = Command::new("kill").args([name, &pid]).status().unwrap();
        assert!(done.success());
    }

    fn crashed(e: &Error, how: &str) {
        let Error::Unreachable(io) = e else {
            panic!("{e:?}");
        };
        assert_eq!(io.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
        assert!(e.to_string().contains(how), "{e}");
    }

    pub fn run() {
        let dir = std::env::temp_dir().join(format!("lectoscan-helper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("dll.conf"), "test\n").unwrap();
        // SAFETY: no other thread runs yet
        unsafe { std::env::set_var("SANE_CONFIG_DIR", &dir) };
        let found = match devices() {
            Ok(f) if f.iter().any(|f| f.name.starts_with("test")) => f,
            r => {
                assert!(helper_pid().is_some(), "the helper answered");
                eprintln!("no SANE with the test backend here, nothing more tested: {r:?}");
                return;
            }
        };
        let name = &found
            .iter()
            .find(|f| f.name.starts_with("test"))
            .unwrap()
            .name;
        let first = helper_pid().unwrap();
        assert_ne!(first, std::process::id());
        // SANE is not in this process at all
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        assert!(!maps.contains("libsane"), "loaded here");

        let s = Scanner::open(name).unwrap();
        let go = AtomicBool::new(false);
        let mut pages = Vec::new();
        let settings = ScanSettings::DEFAULT;
        let end = s
            .scan_each(settings, Paper::A4, &go, |p| pages.push(p))
            .unwrap();
        assert!(!pages.is_empty(), "{end:?}");
        assert!(pages.iter().all(|p| p.jpeg.starts_with(&[0xff, 0xd8])));
        assert_eq!(helper_pid(), Some(first), "one helper for all of it");
        // an error comes through and the helper stays
        assert!(Scanner::open("test:99").is_err());
        assert_eq!(helper_pid(), Some(first));

        // stopped before it began
        let stop = AtomicBool::new(true);
        let end = s.scan_each(settings, Paper::A4, &stop, |_| ()).unwrap();
        assert!(matches!(end, End::Cancelled | End::Glass), "{end:?}");

        // the person stops it: no page, and no other scan is stopped by that
        let (stop, no) = (Stop::default(), AtomicBool::new(false));
        stop.ask();
        let end = s
            .scan_until(settings, Paper::A4, &stop, &no, |_| ())
            .unwrap();
        assert!(matches!(end, End::Cancelled | End::Glass), "{end:?}");
        let mut pages = 0;
        s.scan_each(settings, Paper::A4, &no, |_| pages += 1)
            .unwrap();
        assert!(pages > 0);

        // it crashes while nobody uses it: nobody notices
        signal("-ABRT");
        std::thread::sleep(Duration::from_millis(200));
        assert!(Scanner::open(name).is_ok());
        assert_ne!(helper_pid(), Some(first));

        // it crashes in the middle of a question: an error, and the next one works
        signal("-STOP");
        let pid = helper_pid().unwrap().to_string();
        let killer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            Command::new("kill").args(["-ABRT", &pid]).status().unwrap();
            Command::new("kill").args(["-CONT", &pid]).status().unwrap();
        });
        crashed(&Scanner::open(name).unwrap_err(), "crashed (signal 6)");
        killer.join().unwrap();
        assert!(Scanner::open(name).is_ok());

        // it hangs in a scan somebody stops: given up after a while
        signal("-STOP");
        let stop = AtomicBool::new(false);
        let began = Instant::now();
        let e = std::thread::scope(|t| {
            t.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                stop.store(true, Ordering::SeqCst);
            });
            s.scan_each(settings, Paper::A4, &stop, |_| ()).unwrap_err()
        });
        crashed(&e, "does not answer");
        assert!(began.elapsed() < Duration::from_secs(30));
        assert!(Scanner::open(name).is_ok());

        // asked to stop as systemd does it, it goes on
        signal("-TERM");
        std::thread::sleep(Duration::from_millis(200));
        let before = helper_pid();
        assert!(Scanner::open(name).is_ok());
        assert_eq!(helper_pid(), before);
        let _ = std::fs::remove_dir_all(&dir);
        println!("SANE in its helper: all ok");
    }
}
