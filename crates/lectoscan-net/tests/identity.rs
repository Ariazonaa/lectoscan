use lectoscan_net::{Error, Identity};

/// A temp file that is removed again when the test ends.
struct TempFile(std::path::PathBuf);

impl AsRef<std::path::Path> for TempFile {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write(name: &str, text: &str) -> TempFile {
    let p = std::env::temp_dir().join(format!("lectoscan-test-{}-{name}.json", std::process::id()));
    std::fs::write(&p, text).unwrap();
    TempFile(p)
}

const GOOD: &str = r#"{
  "host_id": "1122334455667788",
  "host_mac": "020000000001",
  "host_port": 55265,
  "json_calls": [
    {"sub": "0x0410", "request": {"current_user_id": "user-1"}},
    {"sub": "0x0610", "request": {"prof_id": "prof-1"}}
  ]
}"#;

#[test]
fn loads_invented_identity() {
    let p = write("good", GOOD);
    let id = Identity::load(&p).unwrap();
    assert_eq!(id.host_id, 0x1122334455667788u64.to_be_bytes());
    assert_eq!(id.host_mac, [2, 0, 0, 0, 0, 1]);
    assert_eq!(id.host_port, 55265);
    assert_eq!(
        (id.user_id.as_str(), id.prof_id.as_str()),
        ("user-1", "prof-1")
    );
}

#[test]
fn missing_and_malformed_are_identity_errors() {
    let missing = std::env::temp_dir().join("lectoscan-test-does-not-exist.json");
    assert!(matches!(Identity::load(&missing), Err(Error::Identity(_))));
    let p = write("junk", "not json");
    assert!(matches!(Identity::load(&p), Err(Error::Identity(_))));
    let p = write("shortid", &GOOD.replace("1122334455667788", "1122"));
    assert!(matches!(Identity::load(&p), Err(Error::Identity(_))));
    let p = write("nohex", &GOOD.replace("020000000001", "02000000000g"));
    assert!(matches!(Identity::load(&p), Err(Error::Identity(_))));
    let p = write("noprof", &GOOD.replace("0x0610", "0x0611"));
    assert!(matches!(Identity::load(&p), Err(Error::Identity(_))));
}

#[test]
fn sign_characters_are_not_hex() {
    let f = write(
        "plus",
        &GOOD.replace("1122334455667788", "+f22334455667788"),
    );
    assert!(matches!(Identity::load(&f), Err(Error::Identity(_))));
}

#[test]
fn reads_identity_from_a_json_value() {
    let v: serde_json::Value = serde_json::from_str(GOOD).unwrap();
    let id = Identity::from_value(&v).unwrap();
    assert_eq!(id, Identity::load(write("value", GOOD)).unwrap());
    let bad = serde_json::json!({"host_id": "11"});
    assert!(matches!(
        Identity::from_value(&bad),
        Err(Error::Identity(_))
    ));
}
