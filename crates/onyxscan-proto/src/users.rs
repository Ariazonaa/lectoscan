//! The scanner's user and profile list (0x0100 read, 0x0110 write) and how to add Onyxscan to it.
//!
//! Rules learnt on the iX1600 (see `docs/protocol/ix1600-notes.md`): existing users and profiles must
//! stay unchanged and in place, `select` can only be changed on the panel, profiles are stored per
//! selected user, and ScanSnap Home writes the keys as `conn_user{select, users}`, `profiles`, `version`.

use std::net::Ipv4Addr;

use serde_json::{Map, Value, json};

/// Name shown on the touch panel for our user and profile.
pub const NAME: &str = "Onyxscan";

/// What identifies Onyxscan in the list.
#[derive(Debug, Clone, Copy)]
pub struct OwnUser<'a> {
    /// Host ID as 16 lowercase hex characters.
    pub host_id_hex: &'a str,
    /// Our user ID (32 hex), owner of our profile.
    pub user_id: &'a str,
    /// Our profile ID (32 hex).
    pub prof_id: &'a str,
    /// Our IPv4 address, stored in the profile.
    pub host_ip: Ipv4Addr,
}

/// Why a list cannot be written safely.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ListError {
    /// The list has no `conn_user` object or no `users` array.
    #[error("list without users (conn_user/users missing)")]
    MissingConnUser,
    /// `conn_user` has no `select`.
    #[error("list without a selection: is a computer selected on the panel?")]
    MissingSelect,
    /// The list has no `profiles` array.
    #[error("list without profiles (profiles missing)")]
    MissingProfiles,
    /// Our host ID belongs to an entry that is not Onyxscan (e.g. the borrowed ScanSnap Home identity).
    #[error(
        "the identity belongs to another computer on the scanner; use an identity of Onyxscan's own"
    )]
    ForeignHost,
    /// Our user ID owns a profile that is not ours.
    #[error("the user ID owns profiles of someone else; use an identity of Onyxscan's own")]
    ForeignProfile,
    /// The new list would change an existing entry (should never happen; checked anyway).
    #[error("the new list would change existing entries ({0}); nothing written")]
    Unsafe(&'static str),
}

/// Host ID of the user selected on the panel.
pub fn selected_host(list: &Value) -> Option<&str> {
    list.get("conn_user")?.get("select")?.get("id")?.as_str()
}

fn own_entry(me: &OwnUser) -> Value {
    json!({"name": NAME, "app_ver": 1, "prof_stat": 1, "scloud_user": "",
        "host_id": me.host_id_hex, "icon_id": 9, "color_id": 2})
}

/// Color, both sides, 300 dpi: used when the scanner offers no profile to copy.
fn builtin_template() -> Value {
    json!({"classification_type": 1, "color_id": 2, "disp_order": 1, "feed": "normal",
        "feed_select": ["normal", "continuous", "manual"], "host_address": "", "icon_id": 7,
        "operate_limit": 0, "prof_desc": "", "prof_id": "", "prof_name": NAME, "prof_revision": 0,
        "prof_type": 0, "scan_info": [{"color_mode": "color",
            "color_mode_select": ["auto", "color", "gray", "monochrome"], "doc_type": "document",
            "paper_handling": "both", "paper_handling_select": ["both", "single"],
            "resolution": "superfine",
            "resolution_select": ["auto", "normal", "fine", "superfine", "excellent"],
            "service_name": ""}],
        "scan_limit": 0, "sdk_prof": 0, "use_default": true, "user_id": "", "user_name": NAME})
}

fn own_profile(me: &OwnUser, template: &Value, disp_order: i64) -> Value {
    let mut p = template.clone();
    if let Some(o) = p.as_object_mut() {
        for (k, v) in [
            ("prof_id", json!(me.prof_id)),
            ("prof_name", json!(NAME)),
            ("prof_desc", json!("")),
            ("user_name", json!(NAME)),
            ("user_id", json!(me.user_id)),
            ("host_address", json!(me.host_ip.to_string())),
            ("color_id", json!(2)),
            ("disp_order", json!(disp_order)),
        ] {
            o.insert(k.to_owned(), v);
        }
    }
    p
}

/// Compact JSON for 0x0110: the current list with Onyxscan's user entry in its place (appended if
/// new). Our profile is added only when our user is the one selected on the panel, because
/// profiles belong to the selected user. `template` is used for a new profile when the list has no
/// own profile; otherwise the first existing profile with `scan_info`, else a built-in one.
pub fn build_list(
    current: &Value,
    me: &OwnUser,
    template: Option<&Value>,
) -> Result<String, ListError> {
    let conn = current
        .get("conn_user")
        .and_then(Value::as_object)
        .ok_or(ListError::MissingConnUser)?;
    let select = conn.get("select").ok_or(ListError::MissingSelect)?;
    let old_users = conn
        .get("users")
        .and_then(Value::as_array)
        .ok_or(ListError::MissingConnUser)?;
    let old_profiles = current
        .get("profiles")
        .and_then(Value::as_array)
        .cloned()
        .ok_or(ListError::MissingProfiles)?;
    let host_of = |u: &Value| u.get("host_id").and_then(Value::as_str).map(str::to_owned);
    let ours = |u: &Value| host_of(u).as_deref() == Some(me.host_id_hex);
    if old_users
        .iter()
        .any(|u| ours(u) && u.get("name").and_then(Value::as_str) != Some(NAME))
    {
        return Err(ListError::ForeignHost);
    }
    let owner = |p: &Value| p.get("user_id").and_then(Value::as_str) == Some(me.user_id);
    let is_own_profile = |p: &Value| p.get("prof_id").and_then(Value::as_str) == Some(me.prof_id);
    // A profile of ours must carry our prof_id, and our prof_id must not belong to someone else.
    if old_profiles.iter().any(|p| owner(p) != is_own_profile(p)) {
        return Err(ListError::ForeignProfile);
    }

    let entry = own_entry(me);
    let mut users: Vec<Value> = old_users
        .iter()
        .map(|u| {
            if u.get("host_id").and_then(Value::as_str) == Some(me.host_id_hex) {
                entry.clone()
            } else {
                u.clone()
            }
        })
        .collect();
    if !users.contains(&entry) {
        users.push(entry);
    }

    let mine = |p: &Value| p.get("user_id").and_then(Value::as_str) == Some(me.user_id);
    let others: Vec<Value> = old_profiles.iter().filter(|p| !mine(p)).cloned().collect();
    let profiles = if selected_host(current) == Some(me.host_id_hex) {
        let tpl = old_profiles
            .iter()
            .find(|p| p.get("prof_id").and_then(Value::as_str) == Some(me.prof_id))
            .or(template)
            .or_else(|| others.iter().find(|p| p.get("scan_info").is_some()))
            .cloned()
            .unwrap_or_else(builtin_template);
        let order = others
            .iter()
            .filter_map(|p| p.get("disp_order")?.as_i64())
            .max()
            .unwrap_or(0)
            + 1;
        let mut v = others.clone();
        v.push(own_profile(me, &tpl, order));
        v
    } else {
        old_profiles.clone()
    };

    // Safety, entry by entry against the original: every old user stays as it was, except our own
    // Onyxscan entry, which may be refreshed in place; at most our entry is appended.
    let users_ok = (users.len() == old_users.len() || users.len() == old_users.len() + 1)
        && old_users.iter().zip(&users).all(|(old, new)| {
            if ours(old) {
                new == &own_entry(me)
            } else {
                new == old
            }
        })
        && users[old_users.len()..].iter().all(|u| u == &own_entry(me));
    if !users_ok {
        return Err(ListError::Unsafe("users"));
    }
    // Profiles: either unchanged, or the old list without our own profile plus our profile at the end.
    let kept: Vec<&Value> = old_profiles.iter().filter(|p| !is_own_profile(p)).collect();
    let profiles_ok = if profiles == old_profiles {
        true
    } else {
        profiles.len() == kept.len() + 1
            && profiles.iter().zip(&kept).all(|(new, old)| new == *old)
            && profiles.last().is_some_and(is_own_profile)
    };
    if !profiles_ok {
        return Err(ListError::Unsafe("profiles"));
    }

    let mut conn_out = Map::new();
    conn_out.insert("select".into(), select.clone());
    conn_out.insert("users".into(), Value::Array(users));
    let mut out = Map::new();
    out.insert("conn_user".into(), Value::Object(conn_out));
    out.insert("profiles".into(), Value::Array(profiles));
    out.insert(
        "version".into(),
        current.get("version").cloned().unwrap_or(json!(3)),
    );
    Ok(Value::Object(out).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::net::Ipv4Addr;

    const ME: &str = "1122334455667788";

    fn me() -> OwnUser<'static> {
        OwnUser {
            host_id_hex: ME,
            user_id: "aaaabbbbccccddddeeeeffff00001111",
            prof_id: "99998888777766665555444433332222",
            host_ip: Ipv4Addr::new(192, 0, 2, 7),
        }
    }

    fn profile(id: &str, user: &str) -> Value {
        json!({"classification_type":1,"color_id":1,"disp_order":1,"feed":"continuous",
            "host_address":"192.0.2.9","prof_id":id,"prof_name":"P","scan_info":[{"color_mode":"auto"}],
            "user_id":user,"user_name":"U"})
    }

    fn list(selected: &str) -> Value {
        json!({"conn_user":{"select":{"id":selected,"kind":1},"users":[
            {"app_ver":1,"host_id":"aaaaaaaaaaaaaaaa","name":"PC-A"},
            {"app_ver":1,"host_id":"bbbbbbbbbbbbbbbb","name":"PC-B"},
            {"app_ver":1,"host_id":"cccccccccccccccc","name":"PC-C"}]},
            "profiles":[profile("p1","ua"), profile("p2","ua")],"version":3})
    }

    fn parse(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn appends_user_and_keeps_old_entries_in_place() {
        let cur = list("aaaaaaaaaaaaaaaa");
        let out = parse(&build_list(&cur, &me(), None).unwrap());
        let users = out["conn_user"]["users"].as_array().unwrap();
        assert_eq!(users.len(), 4);
        assert_eq!(
            users[..3],
            cur["conn_user"]["users"].as_array().unwrap()[..]
        );
        assert_eq!(users[3]["host_id"], ME);
        assert_eq!(users[3]["name"], "Onyxscan");
        assert_eq!(out["conn_user"]["select"], cur["conn_user"]["select"]);
    }

    #[test]
    fn profiles_unchanged_when_another_user_is_selected() {
        let cur = list("aaaaaaaaaaaaaaaa");
        let out = parse(&build_list(&cur, &me(), None).unwrap());
        assert_eq!(out["profiles"], cur["profiles"]);
    }

    #[test]
    fn existing_entry_is_replaced_not_duplicated() {
        let mut cur = list("aaaaaaaaaaaaaaaa");
        cur["conn_user"]["users"][1] =
            json!({"app_ver":1,"host_id":ME,"name":"Onyxscan","icon_id":1});
        let out = parse(&build_list(&cur, &me(), None).unwrap());
        let users = out["conn_user"]["users"].as_array().unwrap();
        assert_eq!(users.len(), 3);
        assert_eq!(users[1]["host_id"], ME);
        assert_eq!(users[1]["name"], "Onyxscan");
        assert_eq!(users[0], cur["conn_user"]["users"][0]);
    }

    #[test]
    fn own_profile_written_when_we_are_selected() {
        let mut cur = list(ME);
        cur["conn_user"]["users"][2] = json!({"app_ver":1,"host_id":ME,"name":"Onyxscan"});
        cur["profiles"] = json!([]);
        let tpl = profile("tpl", "someone");
        let out = parse(&build_list(&cur, &me(), Some(&tpl)).unwrap());
        let p = &out["profiles"][0];
        assert_eq!(out["profiles"].as_array().unwrap().len(), 1);
        assert_eq!(p["prof_id"], me().prof_id);
        assert_eq!(p["user_id"], me().user_id);
        assert_eq!(p["prof_name"], "Onyxscan");
        assert_eq!(p["user_name"], "Onyxscan");
        assert_eq!(p["host_address"], "192.0.2.7");
        assert_eq!(p["color_id"], 2);
        assert_eq!(p["disp_order"], 1);
        assert_eq!(p["scan_info"], tpl["scan_info"]);
    }

    #[test]
    fn builtin_template_when_nothing_else() {
        let mut cur = list(ME);
        cur["conn_user"]["users"][0] = json!({"app_ver":1,"host_id":ME,"name":"Onyxscan"});
        cur["profiles"] = json!([]);
        let out = parse(&build_list(&cur, &me(), None).unwrap());
        assert_eq!(out["profiles"][0]["scan_info"][0]["paper_handling"], "both");
    }

    #[test]
    fn key_order_as_scansnap_home_writes_it() {
        let s = build_list(&list("aaaaaaaaaaaaaaaa"), &me(), None).unwrap();
        assert!(s.starts_with("{\"conn_user\":{\"select\":"), "{s}");
        let p = s.find("\"profiles\"").unwrap();
        let v = s.find("\"version\"").unwrap();
        assert!(s.find("\"users\"").unwrap() < p && p < v);
        assert!(!s.contains(": "), "compact");
    }

    #[test]
    fn missing_select_is_refused() {
        let mut cur = list("aaaaaaaaaaaaaaaa");
        cur["conn_user"].as_object_mut().unwrap().remove("select");
        assert_eq!(build_list(&cur, &me(), None), Err(ListError::MissingSelect));
        let none = json!({"profiles":[]});
        assert_eq!(
            build_list(&none, &me(), None),
            Err(ListError::MissingConnUser)
        );
    }

    #[test]
    fn foreign_entry_with_our_host_id_is_refused() {
        // e.g. the borrowed ScanSnap Home identity: its host ID belongs to the PC's own entry
        let mut cur = list("aaaaaaaaaaaaaaaa");
        cur["conn_user"]["users"][0]["host_id"] = json!(ME);
        assert_eq!(build_list(&cur, &me(), None), Err(ListError::ForeignHost));
    }

    #[test]
    fn foreign_profile_with_our_user_id_is_refused() {
        let mut cur = list(ME);
        cur["conn_user"]["users"][2] = json!({"app_ver":1,"host_id":ME,"name":"Onyxscan"});
        cur["profiles"][1]["user_id"] = json!(me().user_id);
        assert_eq!(
            build_list(&cur, &me(), None),
            Err(ListError::ForeignProfile)
        );
    }

    #[test]
    fn foreign_profile_with_our_prof_id_is_refused() {
        let mut cur = list("aaaaaaaaaaaaaaaa");
        cur["profiles"][0]["prof_id"] = json!(me().prof_id);
        assert_eq!(
            build_list(&cur, &me(), None),
            Err(ListError::ForeignProfile)
        );
    }

    #[test]
    fn missing_profiles_array_is_refused() {
        let mut cur = list("aaaaaaaaaaaaaaaa");
        cur.as_object_mut().unwrap().remove("profiles");
        assert_eq!(
            build_list(&cur, &me(), None),
            Err(ListError::MissingProfiles)
        );
    }

    #[test]
    fn messages_are_plain_english() {
        assert!(
            ListError::ForeignHost
                .to_string()
                .contains("another computer")
        );
        assert!(ListError::MissingSelect.to_string().contains("panel"));
    }

    #[test]
    fn selected_host_reads_select_id() {
        assert_eq!(selected_host(&list(ME)), Some(ME));
        assert_eq!(selected_host(&json!({})), None);
    }
}
