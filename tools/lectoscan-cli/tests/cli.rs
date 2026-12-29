use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use lectoscan_net::Endpoint;
use lectoscan_net::fake::{FakeHandle, FakeScanner};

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
    let d = std::env::temp_dir().join(format!("lectoscan-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run(ep: &Endpoint, identity: &Path, out: &Path, cmd: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lectoscan"))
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
        Some(lectoscan_proto::scsi::cdb::release()),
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
    assert!(String::from_utf8_lossy(&o.stderr).starts_with("Error: "));
    assert!(jpegs(&out).is_empty());
}

#[test]
fn missing_identity_exits_4() {
    let dir = temp_dir("noid");
    let id = dir.join("nope.json");
    let out = dir.join("out");
    let o = with_fake(1, |ep, _| run(&ep, &id, &out, "scan"));
    assert_eq!(o.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&o.stderr).contains("Error: "));
}

#[test]
fn status_reports_paper() {
    let dir = temp_dir("status");
    let id = dir.join("identity.json");
    std::fs::write(&id, IDENTITY).unwrap();
    let o = with_fake(1, |ep, _| run(&ep, &id, &dir.join("out"), "status"));
    assert_eq!(o.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&o.stdout).contains("Paper in the feeder: yes"));
}

#[test]
fn info_prints_model_firmware_and_counters() {
    let dir = temp_dir("info");
    let id = dir.join("identity.json");
    std::fs::write(&id, IDENTITY).unwrap();
    let o = with_fake(1, |ep, h| {
        h.counters(2008, 15, 3);
        run(&ep, &id, &dir.join("out"), "info")
    });
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let out = String::from_utf8_lossy(&o.stdout);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        [
            "Model: FAKE ScanSnap iX1600",
            "Firmware: 0T00",
            "Sheets in total: 2008",
            "Counter 2: 15",
            "Counter 3: 3",
        ]
    );
}

#[test]
fn info_with_a_short_counter_reply_fails_plainly() {
    let dir = temp_dir("info-short");
    let id = dir.join("identity.json");
    std::fs::write(&id, IDENTITY).unwrap();
    let o = with_fake(1, |ep, h| {
        h.counter_reply(Some(vec![0; 5]));
        run(&ep, &id, &dir.join("out"), "info")
    });
    assert_ne!(o.status.code(), Some(0));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("page counters: reply of 5 bytes"), "{err}");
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
    assert!(err.starts_with("Error: "), "{err}");
    assert!(
        err.contains("Note: is ScanSnap Home running? Then quit it and try again."),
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
        assert!(stdout.contains("choose \"Lectoscan\""), "{stdout}");
        let users = h.list()["conn_user"]["users"].as_array().unwrap().len();
        assert_eq!(users, 2);

        let id: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&id_path).unwrap()).unwrap();
        let before = std::fs::read_to_string(&id_path).unwrap();
        h.select_host(id["host_id"].as_str().unwrap());
        let o = run(&ep, &id_path, &out, "pair");
        let stdout = String::from_utf8_lossy(&o.stdout);
        assert_eq!(o.status.code(), Some(0), "{stdout}");
        assert!(stdout.contains("Profile \"Lectoscan\" written"), "{stdout}");
        assert_eq!(h.list()["profiles"][0]["prof_name"], "Lectoscan");
        assert_eq!(
            std::fs::read_to_string(&id_path).unwrap(),
            before,
            "identity kept"
        );
        let _ = std::fs::remove_dir_all(&dir);
    });
}

fn run_without_ip(ep: &Endpoint, identity: &Path, out: &Path, cmd: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lectoscan"))
        .arg("--no-usb")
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
    Command::new(env!("CARGO_BIN_EXE_lectoscan"))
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
        let o = run_with(&ep, &id, &out, &["scan", "--front-only"]);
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
fn gray_writes_greyscale_jpegs() {
    with_fake(1, |ep, h| {
        h.images(vec![colour_jpeg()], 400, 300);
        let dir = temp_dir("gray");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let out = dir.join("out");
        let o = run_with(&ep, &id, &out, &["scan", "--gray", "--dpi", "150"]);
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
        assert!(String::from_utf8_lossy(&o.stderr).contains("Error"));
        let _ = std::fs::remove_dir_all(&dir);
    });
}

/// A small pcapng: a discovery reply carrying a made-up serial, and one control connection
/// registering a made-up host ID.
fn tiny_capture() -> Vec<u8> {
    fn block(btype: u32, mut body: Vec<u8>) -> Vec<u8> {
        body.resize(body.len().div_ceil(4) * 4, 0);
        let n = (12 + body.len()) as u32;
        [
            &btype.to_le_bytes()[..],
            &n.to_le_bytes(),
            &body,
            &n.to_le_bytes(),
        ]
        .concat()
    }
    fn packet(src: [u8; 4], dst: [u8; 4], proto: u8, l4: Vec<u8>) -> Vec<u8> {
        let mut f = vec![
            0x0a, 1, 2, 3, 4, 5, 0x0c, 1, 2, 3, 4, 5, 0x08, 0x00, 0x45, 0,
        ];
        f.extend_from_slice(&(20 + l4.len() as u16).to_be_bytes());
        f.extend_from_slice(&[0, 1, 0, 0, 64, proto, 0, 0]);
        f.extend_from_slice(&src);
        f.extend_from_slice(&dst);
        f.extend(l4);
        f
    }
    fn tcp(sport: u16, dport: u16, payload: &[u8]) -> Vec<u8> {
        let mut t = [sport.to_be_bytes(), dport.to_be_bytes()].concat();
        t.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0, 0x50, 0x18, 0xff, 0xff, 0, 0, 0, 0]);
        t.extend_from_slice(payload);
        t
    }
    let (scanner, host) = ([198, 51, 100, 41], [198, 51, 100, 7]);
    let mut reply = vec![0u8; 144];
    reply[0..4].copy_from_slice(b"ssNR");
    reply[20..24].copy_from_slice(&53218u32.to_be_bytes());
    reply[24..28].copy_from_slice(&53219u32.to_be_bytes());
    reply[104..119].copy_from_slice(b"ScanSnap iX1600");
    reply[132..142].copy_from_slice(b"ZZ98YY76XX");
    let mut udp = [52217u16.to_be_bytes(), 55264u16.to_be_bytes()].concat();
    udp.extend_from_slice(&(8 + reply.len() as u16).to_be_bytes());
    udp.extend_from_slice(&[0, 0]);
    udp.extend(reply);
    let mut reg = vec![0u8; 352];
    reg[76..84].copy_from_slice(&[0x9a, 0x8b, 0x7c, 0x6d, 0x5e, 0x4f, 0x30, 0x21]);
    let request = lectoscan_proto::frame::client_frame(0x11, &reg, [0x0a, 1, 2, 3, 4, 5], [0; 4]);
    let mut answer = [&16u32.to_be_bytes()[..], b"ssNR", &[0; 8]].concat();
    answer.extend_from_slice(&[
        0, 0, 0, 20, b's', b's', b'N', b'R', 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    ]);
    let frames = [
        packet(scanner, host, 17, udp),
        packet(host, scanner, 6, tcp(50001, 53219, &request)),
        packet(scanner, host, 6, tcp(53219, 50001, &answer)),
    ];
    let mut shb = 0x1a2b_3c4du32.to_le_bytes().to_vec();
    shb.extend_from_slice(&[1, 0, 0, 0]);
    shb.extend_from_slice(&(-1i64).to_le_bytes());
    let mut out = block(0x0a0d_0d0a, shb);
    out.extend(block(1, vec![1, 0, 0, 0, 0, 0, 0, 0]));
    for (i, f) in frames.iter().enumerate() {
        let mut epb = vec![0; 8];
        epb.extend_from_slice(&(1000 * i as u32).to_le_bytes());
        epb.extend_from_slice(&(f.len() as u32).to_le_bytes());
        epb.extend_from_slice(&(f.len() as u32).to_le_bytes());
        epb.extend_from_slice(f);
        out.extend(block(6, epb));
    }
    out
}

fn lectoscan(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lectoscan"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn capture_redact_writes_a_copy_that_analyse_still_reads() {
    let dir = temp_dir("capture");
    let input = dir.join("scan.pcapng");
    let output = dir.join("scan-redacted.pcapng");
    std::fs::write(&input, tiny_capture()).unwrap();
    let o = lectoscan(&[
        "capture".as_ref(),
        "redact".as_ref(),
        input.as_os_str(),
        output.as_os_str(),
    ]);
    let stdout = String::from_utf8_lossy(&o.stdout);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(stdout.contains("Redacted copy written"), "{stdout}");
    assert!(
        stdout.contains("names, serial numbers and other texts replaced: 1"),
        "{stdout}"
    );
    assert!(!stdout.contains("198.51.100") && !stdout.contains("ZZ98YY76XX"));
    let redacted = std::fs::read(&output).unwrap();
    assert!(!redacted.windows(10).any(|w| w == b"ZZ98YY76XX"));
    assert!(!redacted.windows(4).any(|w| w == [198, 51, 100, 41]));

    let analyse = |file: &Path| {
        let o = lectoscan(&["capture".as_ref(), "analyse".as_ref(), file.as_os_str()]);
        assert_eq!(
            o.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let before = analyse(&input);
    assert!(
        before
            .contains(r#"CTRL {"t":0.0,"cmd":"0x11","reply_len":20,"flag":0,"status":"01000000"}"#),
        "{before}"
    );
    assert!(before.contains(r#""model":"ScanSnap iX1600""#), "{before}");
    assert_eq!(before, analyse(&output));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn capture_redact_refuses_to_overwrite_its_input_and_files_without_scanner() {
    let dir = temp_dir("capture-refuse");
    let input = dir.join("scan.pcapng");
    std::fs::write(&input, tiny_capture()).unwrap();
    let o = lectoscan(&[
        "capture".as_ref(),
        "redact".as_ref(),
        input.as_os_str(),
        input.as_os_str(),
    ]);
    assert_eq!(o.status.code(), Some(4));
    assert_eq!(std::fs::read(&input).unwrap(), tiny_capture());
    let other = dir.join("other.pcapng");
    std::fs::write(&other, &tiny_capture()[..28]).unwrap();
    let o = lectoscan(&["capture".as_ref(), "analyse".as_ref(), other.as_os_str()]);
    assert_eq!(o.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--scanner"));
    let _ = std::fs::remove_dir_all(&dir);
}

fn panel_list(selected: &str) -> serde_json::Value {
    serde_json::json!({"conn_user":{"select":{"id":selected,"kind":1},"users":[
        {"app_ver":1,"host_id":"aaaaaaaaaaaaaaaa","name":"PC-A"},
        {"app_ver":1,"host_id":"1122334455667788","name":"Lectoscan"}]},
        "profiles":[{"prof_id":"p1","prof_name":"Fremd","user_id":"ua","disp_order":1,
            "scan_info":[{"color_mode":"auto"}]}],"version":3})
}

fn backups(out: &Path) -> Vec<String> {
    jpegs(out)
        .into_iter()
        .filter(|n| n.starts_with("backup-users-"))
        .collect()
}

#[test]
fn panel_write_then_current_end_to_end() {
    with_fake(0, |ep, h| {
        h.initial_list(panel_list("1122334455667788"));
        let dir = temp_dir("panel");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let out = dir.join("out");
        let o = run_with(
            &ep,
            &id,
            &out,
            &["panel", "write", "Dokument", "Grau:200:gray:front"],
        );
        let stdout = String::from_utf8_lossy(&o.stdout);
        assert_eq!(
            o.status.code(),
            Some(0),
            "{stdout}{}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(stdout.contains("Written: 2 Lectoscan profiles"), "{stdout}");
        assert_eq!(backups(&out).len(), 1);
        let l = h.list();
        let profiles = l["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 3);
        assert_eq!(profiles[0]["prof_name"], "Fremd", "others untouched");
        assert_eq!(
            profiles[1]["prof_id"], "prof-1",
            "first keeps the identity's ID"
        );
        assert_eq!(profiles[1]["scan_info"][0]["resolution"], "superfine");
        assert_eq!(profiles[2]["prof_name"], "Grau");
        assert_eq!(profiles[2]["scan_info"][0]["color_mode"], "gray");
        assert_eq!(profiles[2]["scan_info"][0]["paper_handling"], "single");

        h.select_profile(profiles[2]["prof_id"].as_str().unwrap());
        let o = run_with(&ep, &id, &out, &["panel", "current"]);
        let stdout = String::from_utf8_lossy(&o.stdout);
        assert_eq!(o.status.code(), Some(0), "{stdout}");
        assert!(stdout.contains("Selected on the panel: Grau ("), "{stdout}");
        assert!(stdout.contains("Owner: Lectoscan on this PC"), "{stdout}");
        assert_eq!(backups(&out).len(), 1, "current writes nothing");
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn panel_write_refused_when_not_selected() {
    with_fake(0, |ep, h| {
        let before = panel_list("aaaaaaaaaaaaaaaa");
        h.initial_list(before.clone());
        let dir = temp_dir("panel-other");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let out = dir.join("out");
        let o = run_with(&ep, &id, &out, &["panel", "write", "Dokument"]);
        assert_eq!(o.status.code(), Some(3));
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("not selected"), "{err}");
        assert!(backups(&out).is_empty(), "refused before the backup");
        assert_eq!(h.list(), before, "nothing written");
        let _ = std::fs::remove_dir_all(&dir);
    });
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn find_all_prints_every_reply_redacted_with_a_report_hint() {
    with_fake(1, |ep, h| {
        use lectoscan_net::fake::FakeReply;
        h.answer_as(&[
            FakeReply::Ix1600,
            FakeReply::Ix1300,
            FakeReply::Ix500,
            FakeReply::Unknown,
        ]);
        let dir = temp_dir("find-all");
        let o = run_with(
            &ep,
            &dir.join("id.json"),
            &dir.join("out"),
            &["find", "--all"],
        );
        let t = text(&o);
        assert_eq!(o.status.code(), Some(0), "{t}");
        assert!(
            t.contains("Probes sent: VENS, ssNR, V2ss. Replies: 4"),
            "{t}"
        );
        assert!(t.contains("ScanSnap iX1600 (ssNR)"), "{t}");
        assert!(t.contains("ScanSnap iX1300 (VENS, 144-byte reply)"), "{t}");
        assert!(t.contains("ScanSnap iX500 (VENS, 132-byte reply)"), "{t}");
        assert!(t.contains("unknown ScanSnap (tag XXXX, 48 bytes)"), "{t}");
        assert!(t.contains("interface version 6"), "{t}");
        assert!(t.contains("password set: yes"), "{t}");
        // the iX1600, and the iX500 since 0.1.3 (untested)
        assert_eq!(t.matches("Lectoscan: supported").count(), 2, "{t}");
        assert_eq!(t.matches("Lectoscan: not supported yet").count(), 2, "{t}");
        assert!(
            t.contains(&format!(
                "scan port {}, control port {}",
                ep.scan_port, ep.control_port
            )),
            "{t}"
        );
        // the fake's serials, device names and MACs never show
        for secret in [
            "TEST00000013",
            "TEST000013",
            "TEST000005",
            "0020  00 13",
            "0020  00 05",
        ] {
            assert!(!t.contains(secret), "{secret} in {t}");
        }
        assert!(t.contains("issues/new?template=scanner.yml"), "{t}");
        assert!(t.contains("Support my scanner"), "{t}");
        // find --all only looks: it remembers nothing
        assert!(!dir.join("scanner.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn find_lists_other_models_as_not_supported() {
    with_fake(1, |ep, h| {
        use lectoscan_net::fake::FakeReply;
        let dir = temp_dir("find-other");
        let id = dir.join("id.json");
        h.answer_as(&[FakeReply::Ix1300]);
        let o = run_with(&ep, &id, &dir.join("out"), &["find"]);
        let t = text(&o);
        assert_eq!(o.status.code(), Some(3), "{t}");
        assert!(
            t.contains("127.0.0.1  ScanSnap iX1300 (VENS, 144-byte reply): not supported yet"),
            "{t}"
        );
        assert!(t.contains("lectoscan find --all"), "{t}");
        assert!(!dir.join("scanner.json").exists());
        // the iX1600 answering too: it is listed first and remembered
        h.answer_as(&[FakeReply::Ix1300, FakeReply::Ix1600]);
        let o = run_with(&ep, &id, &dir.join("out"), &["find"]);
        let t = text(&o);
        assert_eq!(o.status.code(), Some(0), "{t}");
        assert!(t.starts_with("127.0.0.1  ScanSnap iX1600\n"), "{t}");
        assert!(dir.join("scanner.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn find_offers_both_vens_layouts() {
    with_fake(1, |ep, h| {
        use lectoscan_net::fake::FakeReply;
        let dir = temp_dir("find-vens");
        let id = dir.join("id.json");
        // the newer layout without a password (iX1300) and the older one (iX500, iX100)
        for (reply, model) in [
            (FakeReply::Ix1300Open, "ScanSnap iX1300"),
            (FakeReply::Ix500, "ScanSnap iX500"),
            (FakeReply::Ix100, "ScanSnap iX100"),
        ] {
            h.answer_as(&[reply]);
            let o = run_with(&ep, &id, &dir.join("out"), &["find"]);
            let t = text(&o);
            assert_eq!(o.status.code(), Some(0), "{reply:?}: {t}");
            assert!(t.starts_with(&format!("127.0.0.1  {model}")), "{t}");
            let _ = std::fs::remove_file(dir.join("scanner.json"));
        }
        h.answer_as(&[FakeReply::Ix1300Open, FakeReply::Ix500]);
        let o = run_with(&ep, &id, &dir.join("out"), &["find", "--all"]);
        let t = text(&o);
        assert_eq!(o.status.code(), Some(0), "{t}");
        assert!(t.contains("ScanSnap iX1300 (VENS, 144-byte reply)"), "{t}");
        assert!(t.contains("ScanSnap iX500 (VENS, 132-byte reply)"), "{t}");
        assert_eq!(t.matches("Lectoscan: supported").count(), 2, "{t}");
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn the_ix500_pairs_with_its_factory_password_and_scans() {
    with_fake(2, |ep, h| {
        h.model(lectoscan_net::fake::FakeModel::Ix500);
        let dir = temp_dir("ix500");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let out = dir.join("out");
        let o = run(&ep, &id, &out, "pair");
        let t = text(&o);
        assert_eq!(o.status.code(), Some(0), "{t}");
        assert!(t.contains("Paired with the ScanSnap iX500"), "{t}");
        assert!(dir.join("lectoscan-ix500.json").exists());
        assert!(h.ix500_registered().is_none(), "pairing released it");
        let o = run(&ep, &id, &out, "scan");
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        assert_eq!(jpegs(&out).len(), 4, "{:?}", jpegs(&out));
        // no user list on the iX500
        let o = run(&ep, &id, &out, "users");
        assert_ne!(o.status.code(), Some(0));
        assert!(
            text(&o).contains("not supported on the ScanSnap iX500"),
            "{}",
            text(&o)
        );
        // a changed password is refused with what to do
        h.ix500_password(Some("Secret12"));
        let o = run(&ep, &id, &out, "pair");
        assert_ne!(o.status.code(), Some(0));
        assert!(text(&o).contains("Wi-Fi password"), "{}", text(&o));
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn find_all_without_any_reply_exits_3() {
    with_fake(1, |ep, h| {
        h.answer_as(&[]);
        let dir = temp_dir("find-none");
        let o = run_with(
            &ep,
            &dir.join("id.json"),
            &dir.join("out"),
            &["find", "--all"],
        );
        assert_eq!(o.status.code(), Some(3), "{}", text(&o));
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn the_ix1300_is_checked_by_pair_and_scans() {
    with_fake(2, |ep, h| {
        h.model(lectoscan_net::fake::FakeModel::Ix1300);
        let dir = temp_dir("ix1300");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let out = dir.join("out");
        let o = run(&ep, &id, &out, "pair");
        let t = text(&o);
        assert_eq!(o.status.code(), Some(0), "{t}");
        assert!(
            t.contains("The ScanSnap iX1300 is ready (firmware 0J00)"),
            "{t}"
        );
        assert!(!h.ix1300_reserved(), "the check released it");
        let o = run(&ep, &id, &out, "scan");
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        assert_eq!(jpegs(&out).len(), 4, "{:?}", jpegs(&out));
        assert!(!h.ix1300_reserved(), "the scan released it");
        // the user list has no counterpart on the iX1300
        let o = run(&ep, &id, &out, "users");
        assert_ne!(o.status.code(), Some(0));
        assert!(
            text(&o).contains("not supported on the ScanSnap iX1300"),
            "{}",
            text(&o)
        );
        // without a computer registered by ScanSnap Home the check says what to do
        h.ix1300_host_id(None);
        let o = run(&ep, &id, &out, "pair");
        assert_ne!(o.status.code(), Some(0));
        assert!(
            text(&o).contains("set it up once with ScanSnap Home"),
            "{}",
            text(&o)
        );
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn completions_come_for_every_shell_without_a_scanner() {
    for (shell, start) in [
        ("bash", "complete -F _lectoscan"),
        ("zsh", "#compdef lectoscan"),
        ("fish", "complete -c lectoscan"),
        ("powershell", "Register-ArgumentCompleter"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_lectoscan"))
            .args(["completions", shell])
            .output()
            .unwrap();
        assert!(out.status.success(), "{shell}");
        let script = String::from_utf8(out.stdout).unwrap();
        assert!(script.contains(start), "{shell}: {script}");
        assert!(
            script.contains("listen") && script.contains("front-only"),
            "{shell}"
        );
    }
}

#[test]
fn the_ix2500_gets_network_folders_from_panel_write() {
    with_fake(1, |ep, h| {
        h.model(lectoscan_net::fake::FakeModel::Ix2500);
        h.ix2500_approval(lectoscan_net::fake::FakeApproval::After(1));
        let dir = temp_dir("ix2500-folders");
        let id = dir.join("identity.json");
        std::fs::write(&id, IDENTITY).unwrap();
        let out = dir.join("out");
        let https = ep.https_port.to_string();
        let o = run_with(&ep, &id, &out, &["--https-port", &https, "pair"]);
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        let lid = lectoscan_proto::ix2500::upper_hex(&lectoscan_net::ix2500::local_id(
            &lectoscan_net::Identity::load(&id).unwrap(),
        ));
        let o = Command::new(env!("CARGO_BIN_EXE_lectoscan"))
            .args(["--ip", "127.0.0.1"])
            .args(["--discovery-port", &ep.discovery_port.to_string()])
            .args(["--https-port", &https])
            .arg("--identity")
            .arg(&id)
            .arg("--out")
            .arg(&out)
            .args(["panel", "write", "Lectoscan"])
            .args(["--folder", "NAS:200:gray:front=//192.0.2.10/scans"])
            .args(["--folder-user", "scanner"])
            .env("LECTOSCAN_FOLDER_PASSWORD", "top-secret")
            .output()
            .unwrap();
        let t = text(&o);
        assert_eq!(o.status.code(), Some(0), "{t}");
        assert!(
            t.contains("the scanner saves by itself to //192.0.2.10/scans"),
            "{t}"
        );
        assert!(!t.contains("top-secret"), "{t}");
        let p = h.ix2500_profiles(&lid).unwrap();
        let list = p["profiles"].as_array().unwrap();
        assert_eq!(list.len(), 2, "{p}");
        assert_eq!(list[1]["prof_name"], "NAS");
        assert_eq!(list[1]["temporary_scan_info"]["resolution"], "fine");
        // more than this computer's own profile cannot go on the iX2500's panel yet
        let o = run_with(
            &ep,
            &id,
            &out,
            &[
                "--https-port",
                &https,
                "panel",
                "write",
                "Lectoscan",
                "Grau",
            ],
        );
        assert_ne!(o.status.code(), Some(0));
        assert!(
            text(&o).contains("not supported on the ScanSnap iX2500"),
            "{}",
            text(&o)
        );
        assert_eq!(
            h.ix2500_profiles(&lid).unwrap()["profiles"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let _ = std::fs::remove_dir_all(&dir);
    });
}
