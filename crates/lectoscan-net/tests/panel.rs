//! Several Lectoscan profiles on the panel (0x0110) and the profile selected there (0x0200),
//! against the fake scanner.

use lectoscan_net::fake::FakeScanner;
use lectoscan_net::{
    Error, Identity, NetworkFolder, PanelProfile, panel_prof_id, selected_profile, write_profiles,
};
use lectoscan_proto::users::ListError;
use serde_json::{Value, json};

const OTHER: &str = "aaaaaaaaaaaaaaaa";
const ME: &str = "1122334455667788";
const USER: &str = "aaaabbbbccccddddeeeeffff00001111";
const PROF: &str = "99998888777766665555444433332222";

fn identity() -> Identity {
    Identity {
        host_id: [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
        host_mac: [0x02, 0, 0, 0, 0, 0x01],
        host_port: 55265,
        user_id: USER.into(),
        prof_id: PROF.into(),
    }
}

fn list(selected: &str, profiles: Value) -> Value {
    json!({"conn_user":{"select":{"id":selected,"kind":1},"users":[
        {"app_ver":1,"host_id":OTHER,"name":"PC-A"},
        {"app_ver":1,"host_id":ME,"name":"Lectoscan"},
        {"app_ver":1,"host_id":"bbbbbbbbbbbbbbbb","name":"PC-B"}]},
        "profiles":profiles,"version":3})
}

fn other_profile(id: &str) -> Value {
    json!({"prof_id":id,"prof_name":"Dokument","user_id":"ua","disp_order":1,
        "scan_info":[{"color_mode":"auto","paper_handling":"both"}]})
}

fn own_profile(id: &str) -> Value {
    json!({"prof_id":id,"prof_name":"Alt","user_id":USER,"disp_order":2,
        "scan_info":[{"color_mode":"color","paper_handling":"both","resolution":"superfine"}]})
}

fn set() -> Vec<PanelProfile> {
    vec![
        PanelProfile::new(PROF, "Dokument", 300, true, true),
        PanelProfile::new(&panel_prof_id(PROF, "p1"), "Grau", 200, false, true),
        PanelProfile::new(&panel_prof_id(PROF, "p2"), "Vorderseite", 150, true, false),
    ]
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| p["prof_id"].as_str().unwrap().to_owned())
        .collect()
}

fn finish_tail(cmds: &[(u32, Option<u16>)]) -> bool {
    cmds.ends_with(&[(0x12, None), (0x11, None)])
}

#[tokio::test]
async fn several_profiles_written_others_untouched_old_ones_removed() {
    let (ep, h) = FakeScanner::start().await;
    let old_gone = panel_prof_id(PROF, "p-removed");
    let before = list(
        ME,
        json!([
            other_profile("o1"),
            own_profile(&old_gone),
            other_profile("o2")
        ]),
    );
    h.initial_list(before.clone());
    let mut backup = None;
    let r = write_profiles(ep, &identity(), &set(), |b| {
        backup = Some(b.to_owned());
        Ok(())
    })
    .await
    .unwrap();
    assert!(r.profile_written && r.read_back);
    assert_eq!((r.users, r.profiles), (3, 5));
    let l = h.list();
    let users = l["conn_user"]["users"].as_array().unwrap();
    assert_eq!(users.len(), 3);
    assert_eq!(
        users[0], before["conn_user"]["users"][0],
        "others unchanged"
    );
    assert_eq!(
        users[2], before["conn_user"]["users"][2],
        "others unchanged"
    );
    assert_eq!(users[1]["host_id"], ME, "our entry refreshed in place");
    assert_eq!(l["conn_user"]["select"], before["conn_user"]["select"]);
    let s = set();
    assert_eq!(
        ids(&l["profiles"]),
        ["o1", "o2", &s[0].prof_id, &s[1].prof_id, &s[2].prof_id]
    );
    assert_eq!(l["profiles"][0], other_profile("o1"));
    assert_eq!(l["profiles"][1], other_profile("o2"));
    assert_eq!(l["profiles"][3]["prof_name"], "Grau");
    assert_eq!(l["profiles"][3]["scan_info"][0]["color_mode"], "gray");
    assert_eq!(l["profiles"][4]["scan_info"][0]["paper_handling"], "single");
    let b: Value = serde_json::from_str(&backup.unwrap()).unwrap();
    assert_eq!(b, before, "backup is the list before writing");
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
            (0x41, Some(0x0100)),
        ],
        "same sequence as pairing"
    );
    assert!(!h.pairing());
}

#[tokio::test]
async fn writing_again_replaces_the_set() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(ME, json!([other_profile("o1")])));
    write_profiles(ep, &identity(), &set(), |_| Ok(()))
        .await
        .unwrap();
    let fewer = [PanelProfile::new(
        &panel_prof_id(PROF, "p2"),
        "Nur vorne",
        150,
        true,
        false,
    )];
    let r = write_profiles(ep, &identity(), &fewer, |_| Ok(()))
        .await
        .unwrap();
    assert_eq!(r.profiles, 2);
    let l = h.list();
    assert_eq!(ids(&l["profiles"]), ["o1", &fewer[0].prof_id]);
    assert_eq!(l["profiles"][1]["prof_name"], "Nur vorne");
}

#[tokio::test]
async fn not_selected_is_refused_before_anything_is_written() {
    let (ep, h) = FakeScanner::start().await;
    let before = list(OTHER, json!([other_profile("o1")]));
    h.initial_list(before.clone());
    let mut backed_up = false;
    let e = write_profiles(ep, &identity(), &set(), |_| {
        backed_up = true;
        Ok(())
    })
    .await
    .unwrap_err();
    assert!(matches!(e, Error::NotSelected), "{e:?}");
    assert!(!backed_up, "refused before the backup");
    assert!(!h.control_cmds().contains(&(0x11, None)), "no pairing");
    assert_eq!(h.list(), before);
}

#[tokio::test]
async fn foreign_profile_with_our_user_id_is_refused() {
    let (ep, h) = FakeScanner::start().await;
    let mut p = other_profile("o1");
    p["user_id"] = json!(USER);
    let before = list(ME, json!([p]));
    h.initial_list(before.clone());
    let e = write_profiles(ep, &identity(), &set(), |_| Ok(()))
        .await
        .unwrap_err();
    assert!(
        matches!(e, Error::UserList(ListError::ForeignProfile)),
        "{e:?}"
    );
    assert!(!h.control_cmds().contains(&(0x41, Some(0x0110))));
    assert_eq!(h.list(), before);
}

#[tokio::test]
async fn rejected_write_still_finishes_pairing() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(ME, json!([])));
    h.reject_list();
    let e = write_profiles(ep, &identity(), &set(), |_| Ok(()))
        .await
        .unwrap_err();
    assert!(matches!(e, Error::ListRejected(0xffff_ffff)), "{e:?}");
    assert!(finish_tail(&h.control_cmds()), "{:?}", h.control_cmds());
    assert!(!h.pairing());
}

#[tokio::test]
async fn selected_profile_follows_the_panel() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(ME, json!([other_profile("o1")])));
    write_profiles(ep, &identity(), &set(), |_| Ok(()))
        .await
        .unwrap();
    // nothing tapped yet: the first profile
    let p = selected_profile(ep, &identity()).await.unwrap().unwrap();
    assert_eq!(p.prof_id, "o1");

    let grau = panel_prof_id(PROF, "p1");
    h.select_profile(&grau);
    let p = selected_profile(ep, &identity()).await.unwrap().unwrap();
    assert_eq!(p.prof_id, grau);
    assert_eq!(p.name, "Grau");
    assert_eq!(p.user_id.as_deref(), Some(USER));
    assert_eq!(
        (p.dpi, p.color, p.duplex),
        (Some(200), Some(false), Some(true))
    );
    assert!(
        h.control_cmds()
            .ends_with(&[(0x13, None), (0x41, Some(0x0200))]),
        "read only: {:?}",
        h.control_cmds()
    );
}

#[tokio::test]
async fn no_profile_on_the_panel_gives_none() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(ME, json!([])));
    assert_eq!(selected_profile(ep, &identity()).await.unwrap(), None);
}

#[test]
fn futures_are_send_for_the_app() {
    fn send<T: Send>(_: &T) {}
    let ep = lectoscan_net::Endpoint {
        ip: std::net::Ipv4Addr::LOCALHOST,
        control_port: 1,
        scan_port: 2,
        discovery_port: 3,
        https_port: 4,
    };
    let id = identity();
    let profiles = set();
    send(&write_profiles(ep, &id, &profiles, |_| Ok(())));
    send(&selected_profile(ep, &id));
    send(&lectoscan_net::pair(ep, &id, |_| Ok(())));
}

fn with_folder() -> Vec<PanelProfile> {
    let mut all = set();
    all.push(PanelProfile {
        folder: Some(NetworkFolder {
            server: "192.0.2.10".into(),
            path: "/scans".into(),
            user: "scanner".into(),
            password: "secret".into(),
            drop_blank: true,
            turn: false,
        }),
        ..PanelProfile::new(&panel_prof_id(PROF, "nas"), "NAS", 300, true, true)
    });
    all
}

#[tokio::test]
async fn a_network_folder_is_written_and_its_account_stays_out_of_the_backup() {
    let (ep, h) = FakeScanner::start().await;
    h.initial_list(list(ME, json!([other_profile("o1")])));
    write_profiles(ep, &identity(), &with_folder(), |_| Ok(()))
        .await
        .unwrap();
    let shown = h.list();
    let nas = shown["profiles"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(nas["prof_type"], 3);
    let folder = with_folder().pop().unwrap().folder.unwrap();
    assert!(folder.is_in(&nas));

    let sealed = nas["network_folder_info"]["password"].as_str().unwrap();
    let mut backup = String::new();
    write_profiles(ep, &identity(), &with_folder(), |text| {
        backup = text.to_owned();
        Ok(())
    })
    .await
    .unwrap();
    assert!(backup.contains("/scans") && !backup.contains(sealed));
}

#[tokio::test]
async fn a_folder_the_scanner_cannot_open_is_named_and_changes_nothing() {
    let (ep, h) = FakeScanner::start().await;
    let before = list(ME, json!([other_profile("o1")]));
    h.initial_list(before.clone());
    h.folder_password("something else");
    let e = write_profiles(ep, &identity(), &with_folder(), |_| Ok(()))
        .await
        .unwrap_err();
    assert!(matches!(e, Error::FolderRefused(0x0101_0000)), "{e:?}");
    assert_eq!(h.list(), before);
    assert!(finish_tail(&h.control_cmds()));
}
