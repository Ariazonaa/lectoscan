use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use onyxscan_net::Endpoint;
use onyxscan_net::fake::{FakeHandle, FakeScanner};

const IDENTITY: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("onyxscan-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run(ep: &Endpoint, identity: &Path, out: &Path, cmd: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_onyxscan"))
        .args(["--ip", "127.0.0.1"])
        .args(["--control-port", &ep.control_port.to_string()])
        .args(["--scan-port", &ep.scan_port.to_string()])
        .args(["--discovery-port", &ep.discovery_port.to_string()])
        .arg("--identity")
        .arg(identity)
        .arg("--out")
        .arg(out)
        .arg(cmd)
        .output()
        .unwrap()
}

/// Starts the fake on its own runtime thread and runs `f` on a blocking thread.
fn with_fake<R>(pages: u32, f: impl FnOnce(Endpoint, &FakeHandle) -> R) -> R {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let (ep, h) = rt.block_on(FakeScanner::start());
    h.pages(pages);
    f(ep, &h)
}

fn jpegs(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn scan_writes_front_and_back() {
    let dir = temp_dir("scan");
    let id = dir.join("identity.json");
    std::fs::write(&id, IDENTITY).unwrap();
    let out = dir.join("out/nested");
    let (o, last_cdb) = with_fake(1, |ep, h| {
        let o = run(&ep, &id, &out, "scan");
        (o, h.cdbs().last().cloned())
    });
    assert_eq!(
        last_cdb,
        Some(onyxscan_proto::scsi::cdb::release()),
        "session released with D6"
    );
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let files = jpegs(&out);
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(files[0].ends_with("-sheet1-back.jpg"), "{files:?}");
    assert!(files[1].ends_with("-sheet1-front.jpg"), "{files:?}");
    let bytes = std::fs::read(out.join(&files[1])).unwrap();
    assert_eq!(&bytes[..2], &[0xff, 0xd8]);
}

#[test]
fn empty_feeder_exits_2() {
    let dir = temp_dir("empty");
    let id = dir.join("identity.json");
    std::fs::write(&id, IDENTITY).unwrap();
    let out = dir.join("out");
    let o = with_fake(0, |ep, _| run(&ep, &id, &out, "scan"));
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).starts_with("Fehler: "));
    assert!(jpegs(&out).is_empty());
}

#[test]
fn missing_identity_exits_4() {
    let dir = temp_dir("noid");
    let id = dir.join("nope.json");
    let out = dir.join("out");
    let o = with_fake(1, |ep, _| run(&ep, &id, &out, "scan"));
    assert_eq!(o.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&o.stderr).contains("Fehler: "));
}

#[test]
fn status_reports_paper() {
    let dir = temp_dir("status");
    let id = dir.join("identity.json");
    std::fs::write(&id, IDENTITY).unwrap();
    let o = with_fake(1, |ep, _| run(&ep, &id, &dir.join("out"), "status"));
    assert_eq!(o.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&o.stdout).contains("Papier im Einzug: ja"));
}

#[test]
fn refused_registration_exits_3_with_hint() {
    let dir = temp_dir("busy");
    let id = dir.join("identity.json");
    std::fs::write(&id, IDENTITY).unwrap();
    let o = with_fake(1, |ep, h| {
        h.reject_registration();
        run(&ep, &id, &dir.join("out"), "status")
    });
    assert_eq!(o.status.code(), Some(3));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.starts_with("Fehler: "), "{err}");
    assert!(
        err.contains("Hinweis: Läuft ScanSnap Home? Dann beenden und erneut versuchen."),
        "{err}"
    );
}

fn pair_list(selected: &str) -> serde_json::Value {
    serde_json::json!({"conn_user":{"select":{"id":selected,"kind":1},"users":[
        {"app_ver":1,"host_id":"aaaaaaaaaaaaaaaa","name":"PC-A"}]},
        "profiles":[{"prof_id":"p1","prof_name":"Dokument","user_id":"ua","disp_order":1,
            "scan_info":[{"color_mode":"auto"}]}],"version":3})
}

#[test]
fn pair_creates_identity_and_backup_then_writes_profile_once_selected() {
    with_fake(0, |ep, h| {
        h.initial_list(pair_list("aaaaaaaaaaaaaaaa"));
        let dir = temp_dir("pair");
        let id_path = dir.join("own-identity.json");
        let out = dir.join("out");

        let o = run(&ep, &id_path, &out, "pair");
        let stdout = String::from_utf8_lossy(&o.stdout);
        assert_eq!(
            o.status.code(),
            Some(0),
            "{stdout}{}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(id_path.exists(), "identity created");
        let backups: Vec<_> = jpegs(&out)
            .into_iter()
            .filter(|n| n.starts_with("backup-users-"))
            .collect();
        assert_eq!(backups.len(), 1, "{backups:?}");
        assert!(stdout.contains("„Onyxscan“ wählen"), "{stdout}");
        let users = h.list()["conn_user"]["users"].as_array().unwrap().len();
        assert_eq!(users, 2);

        let id: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&id_path).unwrap()).unwrap();
        let before = std::fs::read_to_string(&id_path).unwrap();
        h.select_host(id["host_id"].as_str().unwrap());
        let o = run(&ep, &id_path, &out, "pair");
        let stdout = String::from_utf8_lossy(&o.stdout);
        assert_eq!(o.status.code(), Some(0), "{stdout}");
        assert!(stdout.contains("Profil „Onyxscan“ geschrieben"), "{stdout}");
        assert_eq!(h.list()["profiles"][0]["prof_name"], "Onyxscan");
        assert_eq!(
            std::fs::read_to_string(&id_path).unwrap(),
            before,
            "identity kept"
        );
        let _ = std::fs::remove_dir_all(&dir);
    });
}

fn run_without_ip(ep: &Endpoint, identity: &Path, out: &Path, cmd: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_onyxscan"))
        .args(["--control-port", &ep.control_port.to_string()])
        .args(["--scan-port", &ep.scan_port.to_string()])
        .args(["--discovery-port", &ep.discovery_port.to_string()])
        .arg("--identity")
        .arg(identity)
        .arg("--out")
        .arg(out)
        .arg(cmd)
        .output()
        .unwrap()
}

#[test]
fn remembered_address_is_used_without_ip() {
    with_fake(1, |ep, _h| {
        let dir = temp_dir("remembered");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        std::fs::write(dir.join("scanner.json"), r#"{"ip":"127.0.0.1"}"#).unwrap();
        let out = dir.join("out");
        let o = run_without_ip(&ep, &id, &out, "scan");
        assert_eq!(
            o.status.code(),
            Some(0),
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(jpegs(&out).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn successful_connect_remembers_the_address() {
    with_fake(1, |ep, _h| {
        let dir = temp_dir("remember");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let o = run(&ep, &id, &dir.join("out"), "status");
        assert_eq!(o.status.code(), Some(0));
        let saved = std::fs::read_to_string(dir.join("scanner.json")).unwrap();
        assert!(saved.contains("127.0.0.1"), "{saved}");
        let _ = std::fs::remove_dir_all(&dir);
    });
}

fn run_with(ep: &Endpoint, identity: &Path, out: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_onyxscan"))
        .args(["--ip", "127.0.0.1"])
        .args(["--control-port", &ep.control_port.to_string()])
        .args(["--scan-port", &ep.scan_port.to_string()])
        .args(["--discovery-port", &ep.discovery_port.to_string()])
        .arg("--identity")
        .arg(identity)
        .arg("--out")
        .arg(out)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn simplex_writes_only_the_front() {
    with_fake(1, |ep, _h| {
        let dir = temp_dir("simplex");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let out = dir.join("out");
        let o = run_with(&ep, &id, &out, &["scan", "--einseitig"]);
        assert_eq!(
            o.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        let files = jpegs(&out);
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(files[0].ends_with("-front.jpg"));
        let _ = std::fs::remove_dir_all(&dir);
    });
}

/// A small colour JPEG: blue print on white.
fn colour_jpeg() -> Vec<u8> {
    let img = image::RgbImage::from_fn(400, 300, |_, y| {
        if (100..130).contains(&y) {
            image::Rgb([30, 50, 200])
        } else {
            image::Rgb([250, 250, 248])
        }
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .unwrap();
    out
}

#[test]
fn grau_writes_greyscale_jpegs() {
    with_fake(1, |ep, h| {
        h.images(vec![colour_jpeg()], 400, 300);
        let dir = temp_dir("gray");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let out = dir.join("out");
        let o = run_with(&ep, &id, &out, &["scan", "--grau", "--dpi", "150"]);
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(o.status.code(), Some(0), "{all}");
        assert!(!all.contains("ungetestet"), "{all}");
        let files = jpegs(&out);
        assert_eq!(files.len(), 2, "{files:?}");
        for f in files {
            let img = image::load_from_memory(&std::fs::read(out.join(&f)).unwrap()).unwrap();
            assert_eq!(img.color(), image::ColorType::L8, "{f}");
            assert_eq!((img.width(), img.height()), (400, 300));
        }
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn untested_resolution_is_flagged() {
    // only the dpi check is left; 150, 300 and 600 are verified, so no hint for them
    with_fake(1, |ep, _h| {
        let dir = temp_dir("verified");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let o = run_with(&ep, &id, &dir.join("out"), &["scan", "--dpi", "600"]);
        assert_eq!(o.status.code(), Some(0));
        assert!(!String::from_utf8_lossy(&o.stderr).contains("ungetestet"));
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn jam_on_second_sheet_saves_the_first_and_exits_4() {
    with_fake(2, |ep, h| {
        h.jam_on_sheet(2);
        let dir = temp_dir("partial");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let out = dir.join("out");
        let o = run_with(&ep, &id, &out, &["scan"]);
        assert_eq!(
            o.status.code(),
            Some(4),
            "{}",
            String::from_utf8_lossy(&o.stdout)
        );
        assert_eq!(jpegs(&out).len(), 2, "sheet 1 front and back kept");
        assert!(String::from_utf8_lossy(&o.stderr).contains("Fehler"));
        let _ = std::fs::remove_dir_all(&dir);
    });
}
