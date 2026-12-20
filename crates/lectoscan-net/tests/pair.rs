use std::time::Duration;

use lectoscan_net::fake::FakeScanner;
use lectoscan_net::{Error, Identity, pair};
use lectoscan_proto::users::ListError;
use serde_json::{Value, json};

const OTHER: &str = "aaaaaaaaaaaaaaaa";

fn identity() -> Identity {
    Identity {
        host_id: [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
        host_mac: [0x02, 0, 0, 0, 0, 0x01],
        host_port: 55265,
        user_id: "aaaabbbbccccddddeeeeffff00001111".into(),
        prof_id: "99998888777766665555444433332222".into(),
    }
}

fn me_hex() -> String {
    "1122334455667788".into()
}

fn list(selected: &str, with_me: bool, profiles: Value) -> Value {
    let mut users = vec![
        json!({"app_ver":1,"host_id":OTHER,"name":"PC-A"}),
        json!({"app_ver":1,"host_id":"bbbbbbbbbbbbbbbb","name":"PC-B"}),
    ];
    if with_me {
        users.push(json!({"app_ver":1,"host_id":me_hex(),"name":"Lectoscan"}));
    }
    json!({"conn_user":{"select":{"id":selected,"kind":1},"users":users},"profiles":profiles,"version":3})
}

fn other_profile() -> Value {
    json!({"prof_id":"p1","prof_name":"Dokument","user_id":"ua","disp_order":1,
        "scan_info":[{"color_mode":"auto","paper_handling":"both"}]})
}

fn finish_tail(cmds: &[(u32, Option<u16>)]) -> bool {
    cmds.ends_with(&[(0x12, None), (0x11, None)])
}

#[tokio::test]
async fn other_user_selected_appends_user_and_keeps_profiles() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(OTHER, false, json!([other_profile()])));
    let r = pair(ep, &identity(), |_| Ok(())).await.unwrap();
    assert!(!r.profile_written);
    let l = h.list();
    let users = l["conn_user"]["users"].as_array().unwrap();
    assert_eq!(users.len(), 3);
    assert_eq!(users[2]["name"], "Lectoscan");
    assert_eq!(users[2]["host_id"], me_hex());
    assert_eq!(l["profiles"], json!([other_profile()]));
    assert_eq!((r.users, r.profiles), (3, 1));
    assert!(r.read_back);
    assert_eq!(
        h.control_cmds(),
        vec![
            (0x13, None),
            (0x41, Some(0x0100)),
            (0x12, None),
            (0x11, None),
            (0x41, Some(0x0100)),
            (0x41, Some(0x0110)),
            (0x41, Some(0x0100)),
            (0x12, None),
            (0x11, None),
            (0x41, Some(0x0100)), // counts for the report, as ScanSnap Home also reads after finishing
        ]
    );
    assert!(!h.pairing(), "pairing finished");
}

#[tokio::test]
async fn own_user_selected_writes_own_profile() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(&me_hex(), true, json!([])));
    let r = pair(ep, &identity(), |_| Ok(())).await.unwrap();
    assert!(r.profile_written);
    let p = &h.list()["profiles"][0];
    assert_eq!(p["prof_id"], identity().prof_id);
    assert_eq!(p["user_id"], identity().user_id);
    assert_eq!(p["prof_name"], "Lectoscan");
}

#[tokio::test]
async fn rejected_list_still_finishes_pairing() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(OTHER, false, json!([])));
    h.reject_list();
    let e = pair(ep, &identity(), |_| Ok(())).await.unwrap_err();
    assert!(matches!(e, Error::ListRejected(0xffff_ffff)), "{e:?}");
    assert!(finish_tail(&h.control_cmds()), "{:?}", h.control_cmds());
    assert!(!h.pairing());
    assert_eq!(h.list()["conn_user"]["users"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn dropped_pair_future_still_finishes() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(OTHER, false, json!([])));
    h.delay_list_write(Duration::from_secs(5));
    let r = tokio::time::timeout(
        Duration::from_millis(600),
        pair(ep, &identity(), |_| Ok(())),
    )
    .await;
    assert!(r.is_err(), "future dropped while 0x0110 is pending");
    for _ in 0..50 {
        if finish_tail(&h.control_cmds()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(finish_tail(&h.control_cmds()), "{:?}", h.control_cmds());
    assert!(!h.pairing());
}

#[tokio::test]
async fn backup_is_saved_before_writing() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(OTHER, false, json!([other_profile()])));
    let mut seen = None;
    pair(ep, &identity(), |b| {
        seen = Some((b.to_owned(), h.control_cmds()));
        Ok(())
    })
    .await
    .unwrap();
    let (backup, cmds) = seen.unwrap();
    assert!(!cmds.contains(&(0x41, Some(0x0110))));
    assert!(
        !cmds.contains(&(0x11, None)),
        "backup before pairing starts"
    );
    let b: Value = serde_json::from_str(&backup).unwrap();
    assert_eq!(b["conn_user"]["users"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn failing_backup_aborts_before_pairing() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(OTHER, false, json!([])));
    let e = pair(ep, &identity(), |_| {
        Err(Error::Identity("Platte voll".into()))
    })
    .await
    .unwrap_err();
    assert!(matches!(e, Error::Identity(_)), "{e:?}");
    assert!(!h.control_cmds().contains(&(0x11, None)));
}

#[tokio::test]
async fn list_without_select_is_refused_before_pairing() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(json!({"conn_user":{"users":[]},"profiles":[],"version":3}));
    let e = pair(ep, &identity(), |_| Ok(())).await.unwrap_err();
    assert!(
        matches!(e, Error::UserList(ListError::MissingSelect)),
        "{e:?}"
    );
    assert!(!h.control_cmds().contains(&(0x11, None)));
}

#[test]
fn generated_identity_is_new_and_saved_once() {
    let a = Identity::generate([0x02, 0, 0, 0, 0, 1]);
    let b = Identity::generate([0x02, 0, 0, 0, 0, 1]);
    assert_ne!(a.host_id, b.host_id);
    assert_ne!(a.user_id, b.user_id);
    assert_eq!(a.user_id.len(), 32);
    assert_eq!(a.prof_id.len(), 32);
    assert!(
        a.user_id
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    let dir = std::env::temp_dir().join(format!("lectoscan-id-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("identity.json");
    let _ = std::fs::remove_file(&path);
    a.save_new(&path).unwrap();
    assert_eq!(Identity::load(&path).unwrap(), a);
    assert!(b.save_new(&path).is_err(), "never overwrite");
    assert_eq!(Identity::load(&path).unwrap(), a);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn borrowed_identity_is_refused_before_pairing() {
    // our host ID belongs to a real PC entry (like the borrowed ScanSnap Home identity)
    let (ep, h) = FakeScanner::start().await;
    let mut l = list(OTHER, false, json!([other_profile()]));
    l["conn_user"]["users"][0]["host_id"] = json!(me_hex());
    h.initial_list(l.clone());
    let e = pair(ep, &identity(), |_| Ok(())).await.unwrap_err();
    assert!(
        matches!(e, Error::UserList(ListError::ForeignHost)),
        "{e:?}"
    );
    assert!(e.to_string().contains("another computer"), "{e}");
    assert!(
        !h.control_cmds().contains(&(0x11, None)),
        "pairing never started"
    );
    assert_eq!(h.list(), l, "nothing written");
}

#[test]
fn list_rejected_message_names_likely_causes() {
    let m = Error::ListRejected(0xffff_ffff).to_string();
    assert!(m.contains("too many users"), "{m}");
}

#[tokio::test]
async fn read_failure_after_a_good_write_is_not_an_error() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(OTHER, false, json!([other_profile()])));
    h.fail_list_read_after_write();
    let r = pair(ep, &identity(), |_| Ok(())).await.unwrap();
    assert_eq!(
        (r.users, r.profiles),
        (3, 1),
        "counts from the written list"
    );
    assert!(!r.read_back, "caller can tell that the check read failed");
    assert!(!h.pairing());
}

#[tokio::test]
async fn pairing_works_while_another_user_is_selected_on_the_panel() {
    // the real iX1600 accepts the pairing registration (flag 5) in this state;
    // only a normal connect (flag 0) is refused with fffffff9
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(OTHER, false, json!([other_profile()])));
    h.not_selected();
    let r = pair(ep, &identity(), |_| Ok(())).await.unwrap();
    assert!(!r.profile_written);
    assert_eq!(r.users, 3, "two other PCs plus Lectoscan");
}

#[tokio::test]
async fn reading_the_list_changes_nothing() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(OTHER, false, json!([other_profile()])));
    let before = h.list();
    let text = lectoscan_net::read_users(ep, &identity()).await.unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["conn_user"]["users"].as_array().unwrap().len(), 2);
    assert_eq!(h.list(), before);
    assert!(
        h.control_cmds()
            .iter()
            .all(|(c, s)| *c != 0x11 && *s != Some(0x0110)),
        "{:?}",
        h.control_cmds()
    );
}

/// A list where this computer was paired under the app's old name and is selected, with its
/// single profile.
fn old_name_list() -> Value {
    let mut l = list(&me_hex(), false, json!([]));
    l["conn_user"]["users"]
        .as_array_mut()
        .unwrap()
        .push(json!({"app_ver":1,"host_id":me_hex(),"name":"Onyxscan","icon_id":9}));
    l["profiles"] = json!([other_profile(), {"prof_id":identity().prof_id,"prof_name":"Onyxscan",
        "user_name":"Onyxscan","user_id":identity().user_id,"disp_order":2,
        "scan_info":[{"color_mode":"color","paper_handling":"both"}]}]);
    l
}

#[tokio::test]
async fn rename_shows_the_old_user_with_the_new_name() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(old_name_list());
    let mut backup = String::new();
    let r = lectoscan_net::rename_user(ep, &identity(), |b| {
        backup = b.to_owned();
        Ok(())
    })
    .await
    .unwrap();
    assert!(r.read_back);
    assert!(backup.contains("\"Onyxscan\""), "backup first: {backup}");
    let l = h.list();
    let users = l["conn_user"]["users"].as_array().unwrap();
    assert_eq!(users.len(), 3);
    assert_eq!(users[2]["name"], "Lectoscan");
    assert_eq!(users[2]["icon_id"], 9);
    assert_eq!(
        users[..2],
        old_name_list()["conn_user"]["users"].as_array().unwrap()[..2]
    );
    assert_eq!(l["profiles"][0], other_profile());
    assert_eq!(l["profiles"][1]["prof_name"], "Lectoscan");
    assert_eq!(l["profiles"][1]["user_name"], "Lectoscan");
    assert!(!h.pairing(), "pairing finished");
}

#[tokio::test]
async fn rename_writes_nothing_without_the_old_name() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(&me_hex(), true, json!([])));
    let before = h.list();
    let e = lectoscan_net::rename_user(ep, &identity(), |_| Ok(()))
        .await
        .unwrap_err();
    assert!(matches!(e, Error::UserList(ListError::NotOldName)), "{e:?}");
    assert_eq!(h.list(), before);
    assert!(
        !h.control_cmds().contains(&(0x41, Some(0x0110))),
        "no write"
    );
}
