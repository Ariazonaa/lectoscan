//! The scanner's user and profile list (0x0100) and the profile selected on the panel (0x0200):
//! reading them and building the list Lectoscan writes back. Whatever the scanner sends, a list
//! that is written keeps every other user unchanged and in place.

#![no_main]

use std::net::Ipv4Addr;

use libfuzzer_sys::fuzz_target;
use lectoscan_proto::users::{
    OwnUser, PanelProfile, build_list, build_panel_list, panel_prof_id, parse_selected_profile,
    selected_host,
};
use serde_json::Value;

const HOST: &str = "1122334455667788";
const USER: &str = "aaaabbbbccccddddeeeeffff00001111";
const PROF: &str = "99998888777766665555444433332222";

fn users(v: &Value) -> Vec<Value> {
    v["conn_user"]["users"].as_array().cloned().unwrap_or_default()
}

fn check(current: &Value, written: &str) {
    let out: Value = serde_json::from_str(written).expect("written list is JSON");
    let (old, new) = (users(current), users(&out));
    assert!(new.len() == old.len() || new.len() == old.len() + 1);
    for (o, n) in old.iter().zip(&new) {
        if o.get("host_id").and_then(Value::as_str) != Some(HOST) {
            assert_eq!(o, n, "another user changed");
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(v) = serde_json::from_slice::<Value>(data) else {
        return;
    };
    let _ = selected_host(&v);
    if let Ok(Some(p)) = parse_selected_profile(&v) {
        assert!(p.dpi.is_none_or(|d| [150, 200, 300, 600].contains(&d)));
    }
    let me = OwnUser {
        host_id_hex: HOST,
        user_id: USER,
        prof_id: PROF,
        host_ip: Ipv4Addr::new(192, 0, 2, 7),
    };
    for template in [None, Some(&v)] {
        if let Ok(s) = build_list(&v, &me, template) {
            check(&v, &s);
        }
        let profiles = [
            PanelProfile::new(PROF, "Lectoscan", 300, true, true),
            PanelProfile::new(&panel_prof_id(PROF, "b"), "Grau", 600, false, false),
        ];
        if let Ok(s) = build_panel_list(&v, &me, &profiles, template) {
            check(&v, &s);
        }
    }
});
