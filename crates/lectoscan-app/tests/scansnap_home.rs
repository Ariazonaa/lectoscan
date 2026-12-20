//! Ending ScanSnap Home, tried on a harmless copy of `ping.exe` in a temp folder: only programs
//! whose file lies directly in the given folder are ended.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use lectoscan_app::scansnap_home;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lectoscan-ssh-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn system_ping() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(root).join("System32").join("PING.EXE")
}

/// A ping that runs about a minute.
fn long_ping(exe: &std::path::Path) -> Child {
    Command::new(exe)
        .args(["-n", "60", "127.0.0.1"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn ended(child: &mut Child, within: Duration) -> bool {
    let until = Instant::now() + within;
    while Instant::now() < until {
        if child.try_wait().unwrap().is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn ends_only_programs_from_the_folder() {
    let dir = temp("end");
    let copy = dir.join("PfuSshMain.exe");
    std::fs::copy(system_ping(), &copy).unwrap();
    let sub = dir.join("SSDriver");
    std::fs::create_dir_all(&sub).unwrap();
    let in_sub = sub.join("PfuSshMain.exe");
    std::fs::copy(system_ping(), &in_sub).unwrap();

    let mut dummy = long_ping(&copy);
    let mut deeper = long_ping(&in_sub);
    let mut outside = long_ping(&system_ping());
    std::thread::sleep(Duration::from_millis(300));

    assert_eq!(scansnap_home::running_in(&dir), vec!["PfuSshMain.exe"]);
    assert_eq!(scansnap_home::end_in(&dir), Ok(1));
    assert!(ended(&mut dummy, Duration::from_secs(5)), "copy ended");
    assert!(scansnap_home::running_in(&dir).is_empty());
    assert!(
        deeper.try_wait().unwrap().is_none(),
        "program in a subfolder keeps running"
    );
    assert!(
        outside.try_wait().unwrap().is_none(),
        "same program elsewhere keeps running"
    );

    let _ = deeper.kill();
    let _ = outside.kill();
    let _ = deeper.wait();
    let _ = outside.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_running_ends_nothing() {
    let dir = temp("empty");
    assert!(scansnap_home::running_in(&dir).is_empty());
    assert_eq!(scansnap_home::end_in(&dir), Ok(0));
    assert!(scansnap_home::running_in(&dir.join("fehlt")).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn folder_name_must_match_whole() {
    // "…\Home" must not match programs in "…\Home2"
    let dir = temp("prefix");
    let home = dir.join("Home");
    let home2 = dir.join("Home2");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&home2).unwrap();
    let exe = home2.join("SshTaskTray.exe");
    std::fs::copy(system_ping(), &exe).unwrap();
    let mut other = long_ping(&exe);
    std::thread::sleep(Duration::from_millis(300));
    assert!(scansnap_home::running_in(&home).is_empty());
    assert_eq!(scansnap_home::end_in(&home), Ok(0));
    assert!(other.try_wait().unwrap().is_none());
    let _ = other.kill();
    let _ = other.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_standard_folder_is_scansnap_homes() {
    let d = scansnap_home::default_dir();
    assert!(d.ends_with(r"PFU\ScanSnap\Home"), "{}", d.display());
}
